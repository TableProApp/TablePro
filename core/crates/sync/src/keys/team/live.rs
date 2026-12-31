// The keys live editing opens and seals its messages with (0164, Encryption).

use tablepro_keys::KeysError;
use tablepro_keys::encoding::{TeamId, Version};
use tablepro_keys::keys::ScopeKey;
use tablepro_keys::scope_key::Start;

use super::book::TeamBook;
use super::secrets;
use super::service_facts::{FactsCache, ServiceFacts};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::key_flows::{HeldVaultKey, VaultKeyAt};
use crate::keys::KeyService;

impl KeyService {
    // A batch goes up at once, so what refuses a push refuses it too: a restart that waits for the person's words, a
    // rotation that is due, a newer suite, a role that only reads. A version that waits for the person to accept a
    // changed key holds this one back too. The row still says that this one is in order.
    pub(super) async fn live_sealing_key(&self, vault: TeamId) -> Result<HeldVaultKey, SyncError> {
        let mut txn = self.begin().await?;
        let (book, version) = self.sealing_book(&mut *txn, vault).await?;
        let mut cache = FactsCache::default();
        let mut facts = ServiceFacts {
            service: self,
            txn: &mut *txn,
            scope: ScopeName::Team(vault),
            cache: &mut cache,
        };
        match book.held_behind_key_change(&mut facts).await? {
            Some((_, Start::Over)) => return Err(KeysError::RestartHeld.into()),
            Some((_, Start::Next)) => {
                return Err(SyncError::NotAllowed {
                    what: "seal under a team key before the words of whoever changed it are compared",
                });
            }
            None => {}
        }
        let key = secrets::team_key(self, vault, &book, &mut facts, version, version).await?;
        held_key(&book, version, key)
    }

    pub(super) async fn key_at(&self, vault: TeamId, version: Version) -> Result<VaultKeyAt, SyncError> {
        if self.may_handle_secrets().is_err() {
            return Ok(VaultKeyAt::NotYet);
        }
        let mut txn = self.begin().await?;
        let book = self.load_team(&mut *txn, vault).await?;
        book.check_anchor()?;
        let newest = book.row().map(|row| row.version);
        if let Some(newest) = newest {
            let mut cache = FactsCache::default();
            let mut facts = ServiceFacts {
                service: self,
                txn: &mut *txn,
                scope: ScopeName::Team(vault),
                cache: &mut cache,
            };
            match secrets::team_key(self, vault, &book, &mut facts, version, newest).await {
                Ok(key) => return Ok(VaultKeyAt::Held(held_key(&book, version, key)?)),
                // No wrap to this account's keys, or a ring that leads nowhere.
                Err(SyncError::NotAllowed { .. } | SyncError::Keys(_)) => {}
                Err(error) => return Err(error),
            }
        }
        // An update brings no key for a version this suite already went past.
        let is_past = newest.is_some_and(|newest| version < newest);
        Ok(if !is_past && self.needs_newer_suite(&mut *txn, vault).await? {
            VaultKeyAt::NeedsUpdate
        } else {
            VaultKeyAt::NotYet
        })
    }
}

fn held_key(book: &TeamBook, version: Version, key: ScopeKey) -> Result<HeldVaultKey, SyncError> {
    let record = book.version_record(version).cloned().ok_or(SyncError::Malformed {
        what: "a team key without its version record",
    })?;
    Ok(HeldVaultKey { record, key })
}
