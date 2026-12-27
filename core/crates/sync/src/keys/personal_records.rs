// Sealed personal records (0114, The sealed record; Record ids on the wire): written under the PK version signed
// under the account's current `av`, opened under PK at their own version through the rings, and named on the wire by
// a key derived from the root of the PK chain. Which copies count is the engine's to judge.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;
use sha2::{Digest, Sha256};
use tablepro_keys::KeysError;
use tablepro_keys::body::{parse_sealed, sealed_json};
use tablepro_keys::encoding::{KeyPurpose, Origin, Version};
use tablepro_keys::json::{self, JsonValue};
use tablepro_keys::keys::ScopeKey;
use tablepro_keys::record::{self as sealing, RecordIdKey, RecordPlaintext, RecordReader, RecordScope};
use tablepro_keys::scope_key::Start;

use super::KeyService;
use crate::api::error::SyncError;
use crate::api::key_flows::{
    OpenedRecord, OpenedRecords, RecordBody, RecordIds, RecordToOpen, RecordToSeal, SealedOut,
};
use crate::api::state::StateTxn;

impl KeyService {
    // The version with start 1 the newest one descends from: version 1, or the first after a kind 3 reset.
    async fn pk_root(&self, txn: &mut dyn StateTxn, newest: Version) -> Result<Version, SyncError> {
        let mut version = newest;
        loop {
            let record = self.verified_record_at(txn, KeyPurpose::Personal, version).await?;
            if record.start == Start::Over || version == Version::FIRST {
                return Ok(version);
            }
            version = version.previous().ok_or(KeysError::Ring)?;
        }
    }

    async fn id_key(&self, txn: &mut dyn StateTxn, newest: Version) -> Result<(Version, RecordIdKey), SyncError> {
        let root = self.pk_root(txn, newest).await?;
        let key = self.personal_key(txn, KeyPurpose::Personal, root).await?;
        Ok((root, sealing::record_id_key(&key, &self.origin, self.account)?))
    }

    pub(crate) async fn record_ids(&self) -> Result<Option<RecordIds>, SyncError> {
        let _serial = self.serialized().await;
        self.finish_cut_off_sign_out().await?;
        self.check_trusted()?;
        let mut txn = self.begin().await?;
        let Some(row) = self.personal_row(txn.as_mut(), KeyPurpose::Personal).await? else {
            return Ok(None);
        };
        let (root, key) = self.id_key(txn.as_mut(), row.version).await?;
        Ok(Some(RecordIds {
            root,
            key: Arc::new(key),
        }))
    }

    pub(crate) async fn seal_records(
        &self,
        kv: Version,
        records: Vec<RecordToSeal>,
    ) -> Result<Vec<SealedOut>, SyncError> {
        let _serial = self.serialized().await;
        self.finish_cut_off_sign_out().await?;
        let mut txn = self.begin().await?;
        let writing = self.writing_version(txn.as_mut(), KeyPurpose::Personal).await?;
        if writing != kv {
            return Err(SyncError::NotAllowed {
                what: "seal a record under a version it is not written under now",
            });
        }
        let key = self.personal_key(txn.as_mut(), KeyPurpose::Personal, kv).await?;
        let scope = RecordScope::Personal(self.account);
        records
            .iter()
            .map(|record| sealed_out(&key, &self.origin, scope, kv, record))
            .collect()
    }

    pub(crate) async fn open_records(&self, records: Vec<RecordToOpen>) -> Result<OpenedRecords, SyncError> {
        let _serial = self.serialized().await;
        self.finish_cut_off_sign_out().await?;
        self.check_trusted()?;
        let mut txn = self.begin().await?;
        let newest = self
            .personal_row(txn.as_mut(), KeyPurpose::Personal)
            .await?
            .map(|row| row.version)
            .ok_or(SyncError::NotAllowed {
                what: "open a personal record before holding the personal key",
            })?;
        if records.is_empty() {
            return Ok(OpenedRecords {
                newest,
                records: Vec::new(),
            });
        }
        let (_, ids) = self.id_key(txn.as_mut(), newest).await?;
        let mut keys: HashMap<Version, ScopeKey> = HashMap::new();
        let mut out = Vec::with_capacity(records.len());
        for record in records {
            let opened = self.open_one(txn.as_mut(), &ids, newest, &mut keys, &record).await;
            out.push(opened);
        }
        Ok(OpenedRecords { newest, records: out })
    }

    async fn open_one(
        &self,
        txn: &mut dyn StateTxn,
        ids: &RecordIdKey,
        newest: Version,
        keys: &mut HashMap<Version, ScopeKey>,
        record: &RecordToOpen,
    ) -> Result<OpenedRecord, SyncError> {
        let text = serde_json::to_vec(&record.fields).map_err(|_| SyncError::Malformed { what: "sealed fields" })?;
        let sealed = parse_sealed(&text)?;
        if sealed.kv > newest {
            return Err(KeysError::Step {
                held: newest.get(),
                offered: sealed.kv.get(),
            }
            .into());
        }
        let key = match keys.get(&sealed.kv) {
            Some(key) => key,
            None => {
                let key = self.personal_key(txn, KeyPurpose::Personal, sealed.kv).await?;
                keys.entry(sealed.kv).or_insert(key)
            }
        };
        let plaintext = sealing::open_record(
            key,
            &self.origin,
            RecordReader::Personal {
                account: self.account,
                ids,
            },
            record.kind.as_str(),
            &record.wire_id,
            &sealed,
        )?;
        opened_record(sealed.kv, &plaintext)
    }
}

pub(crate) fn sealed_out(
    key: &ScopeKey,
    origin: &Origin,
    scope: RecordScope,
    kv: Version,
    record: &RecordToSeal,
) -> Result<SealedOut, SyncError> {
    let fields = match &record.body {
        RecordBody::Fields(fields) => Some(to_json_value(fields)?),
        RecordBody::Deleted => None,
    };
    let body = match &fields {
        Some(fields) => sealing::RecordBody::Fields(fields),
        None => sealing::RecordBody::Deleted,
    };
    let plaintext = sealing::record_plaintext(&record.local_id, record.rv, body)?;
    let sealed = sealing::seal_record(
        key,
        origin,
        scope,
        record.kind.as_str(),
        &record.wire_id,
        kv,
        &plaintext,
    )?;
    Ok(SealedOut {
        fields: serde_json::from_str(&sealed_json(&sealed))
            .map_err(|_| SyncError::Malformed { what: "sealed fields" })?,
        digest: Sha256::digest(plaintext.as_bytes()).into(),
    })
}

pub(crate) fn opened_record(kv: Version, plaintext: &RecordPlaintext) -> Result<OpenedRecord, SyncError> {
    let body = match plaintext.fields() {
        Some(fields) => sealing::RecordBody::Fields(fields),
        None => sealing::RecordBody::Deleted,
    };
    // The plaintext as this build writes it, which a write this device sent is remembered by.
    let digest = Sha256::digest(sealing::record_plaintext(plaintext.id(), plaintext.rv(), body)?.as_bytes()).into();
    Ok(OpenedRecord {
        kv,
        rv: plaintext.rv(),
        local_id: plaintext.id().to_owned(),
        body: match plaintext.fields() {
            Some(fields) => RecordBody::Fields(from_json_value(fields)?),
            None => RecordBody::Deleted,
        },
        digest,
    })
}

fn to_json_value(value: &Value) -> Result<JsonValue, SyncError> {
    let text = serde_json::to_vec(value).map_err(|_| SyncError::Malformed { what: "JSON value" })?;
    Ok(json::parse(&text)?)
}

fn from_json_value(value: &JsonValue) -> Result<Value, SyncError> {
    serde_json::from_str(&value.to_json()).map_err(|_| SyncError::Malformed { what: "JSON value" })
}
