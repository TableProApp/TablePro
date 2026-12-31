// The keys live editing opens its messages with (0164, Encryption).

use tablepro_keys::encoding::{TeamId, Version};

use super::secrets;
use super::service_facts::{FactsCache, ServiceFacts};
use crate::api::error::SyncError;
use crate::api::ids::ScopeName;
use crate::api::key_flows::{HeldVaultKey, VaultKeyAt};
use crate::api::state::StateTxn;
use crate::keys::KeyService;

impl KeyService {
    pub(super) async fn key_at(&self, vault: TeamId, version: Version) -> Result<VaultKeyAt, SyncError> {
        if self.may_handle_secrets().is_err() {
            return Ok(VaultKeyAt::NotYet);
        }
        let mut txn = self.begin().await?;
        let book = self.load_team(&mut *txn, vault).await?;
        book.check_anchor()?;
        if let Some(newest) = book.row().map(|row| row.version) {
            let mut cache = FactsCache::default();
            let mut facts = ServiceFacts {
                service: self,
                txn: &mut *txn,
                scope: ScopeName::Team(vault),
                cache: &mut cache,
            };
            match secrets::team_key(self, vault, &book, &mut facts, version, newest).await {
                Ok(key) => {
                    let record = book.version_record(version).cloned().ok_or(SyncError::Malformed {
                        what: "a team key without its version record",
                    })?;
                    return Ok(VaultKeyAt::Held(HeldVaultKey { record, key }));
                }
                // No wrap to this account's keys, or a ring that leads nowhere.
                Err(SyncError::NotAllowed { .. } | SyncError::Keys(_)) => {}
                Err(error) => return Err(error),
            }
        }
        self.waits_for(&mut *txn, vault).await
    }

    async fn waits_for(&self, txn: &mut dyn StateTxn, vault: TeamId) -> Result<VaultKeyAt, SyncError> {
        Ok(if self.needs_newer_suite(txn, vault).await? {
            VaultKeyAt::NeedsUpdate
        } else {
            VaultKeyAt::NotYet
        })
    }
}
