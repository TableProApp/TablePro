// A team's vaults as a person changes them (0160). The server decides who may; this device adds the key's part: it
// starts the key of a vault it made, and wraps it to someone it added and already compared.

use std::sync::PoisonError;

use tablepro_keys::encoding::{AccountId, TeamId};
use uuid::Uuid;

use super::ServiceSync;
use crate::api::control::PassReason;
use crate::api::error::SyncError;
use crate::api::ids::{IdempotencyKey, ScopeName};
use crate::api::scopes::Role;
use crate::api::transport::{DpopKey, Proof, TransportError};
use crate::api::vaults::{TeamVaults, Vault, VaultAdded};

// Whether the server may have done what the call asked, or still be at it, so a retry has to be the same call.
fn unanswered(error: &TransportError) -> bool {
    match error {
        TransportError::Network { .. } | TransportError::IdempotencyInProgress => true,
        TransportError::Server { status, .. } => *status >= 500 || (200..300).contains(status),
        _ => false,
    }
}

impl ServiceSync {
    pub async fn team_vaults(&self, team: TeamId) -> Result<TeamVaults, SyncError> {
        Ok(self.transport.vaults(team).await?)
    }

    // A server names a team's first vault only while it is open to the team.
    pub async fn first_vault_named(&self, team: TeamId) -> Result<bool, SyncError> {
        let scopes = self.team_scopes().await?;
        Ok(scopes
            .iter()
            .any(|row| row.scope == ScopeName::Team(team) && row.name.is_some()))
    }

    // Made again with the same name after a lost answer, it is the vault the first call made. The app's next start
    // forgets that, and the vault then shows in the list.
    pub async fn make_vault(&self, team: TeamId, name: String) -> Result<Vault, SyncError> {
        let proof = self.vault_proof().await?;
        let asked = (team, name);
        let key = {
            let mut making = self.making_vaults.lock().unwrap_or_else(PoisonError::into_inner);
            making
                .entry(asked.clone())
                .or_insert_with(|| IdempotencyKey(Uuid::new_v4().to_string()))
                .clone()
        };
        let made = self.transport.create_vault(team, asked.1.clone(), key, proof).await;
        let vault = match made {
            Ok(vault) => vault,
            Err(error) => {
                if !unanswered(&error) {
                    self.vault_answered(&asked);
                }
                return Err(error.into());
            }
        };
        self.keys.request_vault_key(vault.id).await?;
        self.vault_answered(&asked);
        self.journal.pass_soon(PassReason::Person);
        Ok(vault)
    }

    fn vault_answered(&self, asked: &(TeamId, String)) {
        self.making_vaults
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(asked);
    }

    pub async fn rename_vault(&self, vault: TeamId, name: String) -> Result<Vault, SyncError> {
        let proof = self.vault_proof().await?;
        let renamed = self.transport.rename_vault(vault, name, proof).await?;
        self.journal.pass_soon(PassReason::Person);
        Ok(renamed)
    }

    pub async fn put_vault_person(
        &self,
        vault: TeamId,
        account: AccountId,
        role: Role,
    ) -> Result<VaultAdded, SyncError> {
        let proof = self.vault_proof().await?;
        self.transport.put_vault_person(vault, account, role, proof).await?;
        let follows = self.keys.confirm_once_read(vault, account).await?;
        self.journal.pass_soon(PassReason::Person);
        Ok(if follows {
            VaultAdded::KeyFollows
        } else {
            VaultAdded::Confirm
        })
    }

    pub async fn remove_vault_person(&self, vault: TeamId, account: AccountId) -> Result<(), SyncError> {
        let proof = self.keys.dpop_key().await?.map_or(Proof::None, Proof::Dpop);
        self.transport.remove_vault_person(vault, account, proof).await?;
        self.keys.confirm_no_more(vault, account).await;
        self.journal.pass_soon(PassReason::Person);
        Ok(())
    }

    pub async fn delete_vault(&self, vault: TeamId) -> Result<(), SyncError> {
        let proof = self.vault_proof().await?;
        self.transport.delete_vault(vault, proof).await?;
        self.journal.pass_soon(PassReason::Person);
        Ok(())
    }

    async fn vault_proof(&self) -> Result<DpopKey, SyncError> {
        self.keys
            .dpop_key()
            .await?
            .ok_or(SyncError::Transport(TransportError::DeviceNotApproved))
    }
}
