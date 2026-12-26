// Sealed personal records under a test PK (0114): each version's key is drawn from the account and the version, so
// two fakes of one account seal and open each other's records, and a test can read or forge what the server holds.

use serde_json::Value;
use sha2::{Digest, Sha256};
use tablepro_keys::KeysError;
use tablepro_keys::body::{parse_sealed, sealed_json};
use tablepro_keys::encoding::{AccountId, Origin, Version};
use tablepro_keys::json::{self, JsonValue};
use tablepro_keys::keys::ScopeKey;
use tablepro_keys::record::{self as sealing, RecordIdKey, RecordReader, RecordScope};
use tablepro_sync::api::error::SyncError;
use tablepro_sync::api::ids::KindName;
use tablepro_sync::api::key_flows::{
    OpenedRecord, OpenedRecords, RecordBody, RecordIds, RecordToOpen, RecordToSeal, SealedOut,
};

// A test account's personal keys: PK at each version from 1 to `newest`, the root its ids come from.
#[derive(Debug, Clone)]
pub struct TestPersonalKeys {
    pub origin: Origin,
    pub account: AccountId,
    pub newest: Version,
    pub root: Version,
}

impl TestPersonalKeys {
    pub fn new(origin: Origin, account: AccountId) -> Self {
        Self {
            origin,
            account,
            newest: Version::FIRST,
            root: Version::FIRST,
        }
    }

    pub fn pk(&self, version: Version) -> ScopeKey {
        let mut hasher = Sha256::new();
        hasher.update(b"tablepro-sync-testing personal key");
        hasher.update(self.account.0.as_bytes());
        hasher.update(version.get().to_be_bytes());
        ScopeKey::from_bytes(hasher.finalize().into())
    }

    pub fn id_key(&self) -> RecordIdKey {
        sealing::record_id_key(&self.pk(self.root), &self.origin, self.account).unwrap_or_else(|_| {
            // The label and the origin always frame; an id key is never missing.
            RecordIdKey::from_bytes([0; 32])
        })
    }

    pub fn record_ids(&self) -> RecordIds {
        RecordIds {
            root: self.root,
            key: std::sync::Arc::new(self.id_key()),
        }
    }

    pub fn wire_id(&self, kind: &str, local_id: &str) -> String {
        self.id_key().wire_id(kind, local_id).unwrap_or_default()
    }

    pub fn seal(&self, kv: Version, records: &[RecordToSeal]) -> Result<Vec<SealedOut>, SyncError> {
        if kv > self.newest {
            return Err(SyncError::Keys(KeysError::Step {
                held: self.newest.get(),
                offered: kv.get(),
            }));
        }
        let key = self.pk(kv);
        records
            .iter()
            .map(|record| {
                let fields = match &record.body {
                    RecordBody::Fields(fields) => Some(to_json(fields)?),
                    RecordBody::Deleted => None,
                };
                let body = match &fields {
                    Some(fields) => sealing::RecordBody::Fields(fields),
                    None => sealing::RecordBody::Deleted,
                };
                let plaintext = sealing::record_plaintext(&record.local_id, record.rv, body)?;
                let sealed = sealing::seal_record(
                    &key,
                    &self.origin,
                    RecordScope::Personal(self.account),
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
            })
            .collect()
    }

    // One record's sealed body, as another device of the account writes it.
    pub fn seal_one(&self, kind: &str, local_id: &str, kv: Version, rv: Version, body: RecordBody) -> Value {
        let record = RecordToSeal {
            kind: KindName::parse(kind).unwrap_or_else(|_| KindName::of(tablepro_records::Kind::Connection)),
            wire_id: self.wire_id(kind, local_id),
            local_id: local_id.to_owned(),
            rv,
            body,
        };
        self.seal(kv, &[record])
            .ok()
            .and_then(|mut sealed| sealed.pop())
            .map_or(Value::Null, |sealed| sealed.fields)
    }

    pub fn open(&self, records: &[RecordToOpen]) -> OpenedRecords {
        let ids = self.id_key();
        OpenedRecords {
            newest: self.newest,
            records: records.iter().map(|record| self.open_one(&ids, record)).collect(),
        }
    }

    fn open_one(&self, ids: &RecordIdKey, record: &RecordToOpen) -> Result<OpenedRecord, SyncError> {
        let text = serde_json::to_vec(&record.fields).map_err(|_| SyncError::Malformed { what: "sealed fields" })?;
        let sealed = parse_sealed(&text)?;
        if sealed.kv > self.newest {
            return Err(SyncError::Keys(KeysError::Step {
                held: self.newest.get(),
                offered: sealed.kv.get(),
            }));
        }
        let plaintext = sealing::open_record(
            &self.pk(sealed.kv),
            &self.origin,
            RecordReader::Personal {
                account: self.account,
                ids,
            },
            record.kind.as_str(),
            &record.wire_id,
            &sealed,
        )?;
        let body = match plaintext.fields() {
            Some(fields) => sealing::RecordBody::Fields(fields),
            None => sealing::RecordBody::Deleted,
        };
        let digest = Sha256::digest(sealing::record_plaintext(plaintext.id(), plaintext.rv(), body)?.as_bytes()).into();
        Ok(OpenedRecord {
            kv: sealed.kv,
            rv: plaintext.rv(),
            local_id: plaintext.id().to_owned(),
            body: match plaintext.fields() {
                Some(fields) => RecordBody::Fields(
                    serde_json::from_str(&fields.to_json()).map_err(|_| SyncError::Malformed { what: "JSON value" })?,
                ),
                None => RecordBody::Deleted,
            },
            digest,
        })
    }

    // What a sealed body holds, read as this account's device would; None when it does not open.
    pub fn read(&self, kind: &str, wire_id: &str, fields: &Value) -> Option<OpenedRecord> {
        let record = RecordToOpen {
            kind: KindName::parse(kind).ok()?,
            wire_id: wire_id.to_owned(),
            fields: fields.clone(),
        };
        self.open(&[record]).records.pop()?.ok()
    }
}

fn to_json(value: &Value) -> Result<JsonValue, SyncError> {
    let text = serde_json::to_vec(value).map_err(|_| SyncError::Malformed { what: "JSON value" })?;
    Ok(json::parse(&text)?)
}
