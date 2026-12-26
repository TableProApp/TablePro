// A team's items and its marker (0152, The sealed record): written under the TK version the device advanced to, opened
// under TK at their own version through the rings. Which copies count is the engine's to judge.

use std::collections::HashMap;

use tablepro_keys::KeysError;
use tablepro_keys::body::parse_sealed;
use tablepro_keys::encoding::{TeamId, Version};
use tablepro_keys::keys::ScopeKey;
use tablepro_keys::record::{RecordReader, RecordScope, open_record};
use tablepro_records::secret_key::first_secret_key;

use super::book::TeamBook;
use super::facts::TeamFacts;
use super::secrets;
use super::service_facts::{FactsCache, ServiceFacts};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::key_flows::{OpenedRecord, OpenedRecords, RecordBody, RecordToOpen, RecordToSeal, SealedOut};
use crate::keys::KeyService;
use crate::keys::personal_records::{opened_record, sealed_out};

impl KeyService {
    pub(super) async fn seal_items(
        &self,
        team: TeamId,
        kv: Version,
        records: &[RecordToSeal],
    ) -> Result<Vec<SealedOut>, SyncError> {
        let mut txn = self.begin().await?;
        let (book, version) = self.sealing_book(&mut *txn, team).await?;
        if version != kv {
            return Err(SyncError::NotAllowed {
                what: "seal a team item under a version it is not written under now",
            });
        }
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope: ScopeName::Team(team),
            cache: &mut cache,
        };
        let key = secrets::team_key(self, team, &book, &mut facts, kv, kv).await?;
        records
            .iter()
            .map(|record| sealed_out(&key, self.origin(), RecordScope::Team(team), kv, record))
            .collect()
    }

    pub(super) async fn holds_newest(&self, team: TeamId) -> Result<bool, SyncError> {
        if self.is_unanchored() || self.is_rebuilding() {
            return Ok(false);
        }
        let mut txn = self.begin().await?;
        if self.own_account(&mut *txn).await?.is_none() {
            return Ok(false);
        }
        let book = self.load_team(&mut *txn, team).await?;
        if book.check_anchor().is_err() {
            return Ok(false);
        }
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope: ScopeName::Team(team),
            cache: &mut cache,
        };
        book.own_holds(&mut facts).await
    }

    pub(super) async fn open_items(&self, team: TeamId, records: &[RecordToOpen]) -> Result<OpenedRecords, SyncError> {
        self.may_handle_secrets()?;
        let mut txn = self.begin().await?;
        let book = self.load_team(&mut *txn, team).await?;
        book.check_anchor()?;
        let newest = book.row().map(|row| row.version).ok_or(SyncError::NotAllowed {
            what: "open a team item before this device holds the team key",
        })?;
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope: ScopeName::Team(team),
            cache: &mut cache,
        };
        let mut keys: HashMap<Version, ScopeKey> = HashMap::new();
        let mut out = Vec::with_capacity(records.len());
        for record in records {
            out.push(self.open_item(team, &book, &mut facts, newest, &mut keys, record).await);
        }
        Ok(OpenedRecords { newest, records: out })
    }

    async fn open_item(
        &self,
        team: TeamId,
        book: &TeamBook,
        facts: &mut dyn TeamFacts,
        newest: Version,
        keys: &mut HashMap<Version, ScopeKey>,
        record: &RecordToOpen,
    ) -> Result<OpenedRecord, SyncError> {
        let text = serde_json::to_vec(&record.fields).map_err(|_| SyncError::Malformed { what: "sealed fields" })?;
        let sealed = parse_sealed(&text)?;
        let key = match keys.get(&sealed.kv) {
            Some(key) => key,
            None => {
                let key = secrets::team_key(self, team, book, facts, sealed.kv, newest).await?;
                keys.entry(sealed.kv).or_insert(key)
            }
        };
        let plaintext = open_record(
            key,
            self.origin(),
            RecordReader::Team(team),
            record.kind.as_str(),
            &record.wire_id,
            &sealed,
        )?;
        let opened = opened_record(sealed.kv, &plaintext)?;
        if let RecordBody::Fields(fields) = &opened.body
            && first_secret_key(fields).is_some()
        {
            return Err(KeysError::Encoding {
                what: "a team item that names a secret",
            }
            .into());
        }
        Ok(opened)
    }
}
