// A team's vaults as a person changes them (0160). The server decides who may; this device adds the key's part: it
// starts the key of a vault it made, and wraps it to someone it added and already compared.

use std::sync::PoisonError;

use tablepro_keys::encoding::{AccountId, TeamId};
use uuid::Uuid;

use super::ServiceSync;
use crate::api::control::PassReason;
use crate::api::error::SyncError;
use crate::api::ids::{IdempotencyKey, ScopeName};
use crate::api::key_flows::{MemberKeyStatus, MemberKeys, ShownAs, VaultKey, VaultKeyEnd};
use crate::api::scopes::Role;
use crate::api::state::StateIdentity;
use crate::api::transport::{DpopKey, Proof, TransportError};
use crate::api::vaults::{TeamVaults, Vault, VaultAdded, VaultRemovalRisk};

impl ServiceSync {
    pub async fn team_vaults(&self, team: TeamId) -> Result<TeamVaults, SyncError> {
        let listed = self.transport.vaults(team).await?;
        let mut keyless = self.keyless_vaults.lock().unwrap_or_else(PoisonError::into_inner);
        for vault in &listed.vaults {
            if vault.has_key {
                keyless.remove(&vault.id);
            } else {
                keyless.insert(vault.id);
            }
        }
        drop(keyless);
        Ok(listed)
    }

    // A server names a team's first vault only while it is open to the team.
    pub async fn first_vault_named(&self, team: TeamId) -> Result<bool, SyncError> {
        let scopes = self.team_scopes().await?;
        Ok(scopes
            .iter()
            .any(|row| row.scope == ScopeName::Team(team) && row.name.is_some()))
    }

    // Made again with the same name after a lost answer, it is the vault the first call made, whatever refused the calls
    // between. The app's next start forgets that, and the vault then shows in the list.
    // `owner` is the team's Owner as the app shows them, who gets the key too.
    pub async fn make_vault(&self, team: TeamId, name: String, owner: Option<ShownAs>) -> Result<Vault, SyncError> {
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
                // The team takes no vault, or the account left the one this key made.
                if matches!(error, TransportError::NotFound) {
                    self.vault_answered(&asked);
                }
                return Err(error.into());
            }
        };
        self.keys.request_vault_key(vault.id, owner).await?;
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
        shown_as: ShownAs,
    ) -> Result<VaultAdded, SyncError> {
        let proof = self.vault_proof().await?;
        let has_key = self.has_vault_key(vault, account).await?;
        self.transport.put_vault_person(vault, account, role, proof).await?;
        let follows = self.keys.confirm_once_read(vault, account, shown_as).await? || has_key;
        self.journal.pass_soon(PassReason::Person);
        Ok(if follows {
            VaultAdded::KeyFollows
        } else {
            VaultAdded::Confirm
        })
    }

    // Whether someone who only gets another role has the key. The server's list says they are still in the vault: who has
    // the key is as this device last pulled it.
    async fn has_vault_key(&self, vault: TeamId, account: AccountId) -> Result<bool, SyncError> {
        if !matches!(self.keys.vault_key(vault).await?, None | Some(VaultKey::Held { .. })) {
            return Ok(false);
        }
        let keys = self.keys.team_keys(vault).await?;
        let holds = |member: &MemberKeys| member.account == account && member.status == MemberKeyStatus::Holder;
        if !keys.holder || !keys.members.iter().any(holds) {
            return Ok(false);
        }
        let scopes = self.team_scopes().await?;
        let team = scopes
            .iter()
            .find(|row| row.scope == ScopeName::Team(vault))
            .and_then(|row| row.team)
            .unwrap_or(vault);
        let listed = self.transport.vaults(team).await?;
        Ok(listed
            .vaults
            .iter()
            .any(|row| row.id == vault && row.people.iter().any(|person| person.account == account)))
    }

    // What the app says before it takes someone else out. None when this device has the key, or the vault has none yet.
    pub async fn vault_removal_risk(
        &self,
        vault: TeamId,
        account: AccountId,
    ) -> Result<Option<VaultRemovalRisk>, SyncError> {
        if self.is_own(account) {
            return Ok(None);
        }
        let confirmers = match self.keys.vault_key(vault).await? {
            Some(VaultKey::Held { .. } | VaultKey::Starting { .. }) => return Ok(None),
            Some(VaultKey::Reading) if self.keys.starts_vault_key(vault).await? => return Ok(None),
            // The person named may have started it since.
            Some(VaultKey::NoKey { by }) if by != account => return Ok(None),
            Some(VaultKey::Unconfirmed {
                ends: VaultKeyEnd::Confirm { by, .. } | VaultKeyEnd::OwnerSetsUpKeys { by, .. },
            }) => by,
            // Another computer of this account may have it.
            Some(VaultKey::Unconfirmed {
                ends: VaultKeyEnd::HolderSigns { people, .. },
            }) if people.iter().any(|who| self.is_own(*who)) => {
                people.into_iter().filter(|who| self.is_own(*who)).collect()
            }
            Some(_) => Vec::new(),
            None => {
                // A team's first vault, which may have no key at all.
                let keys = self.keys.team_keys(vault).await?;
                let has_one = keys.version.is_some() || self.team_hidden(ScopeName::Team(vault)).await?;
                if keys.holder || !(has_one || self.may_have_unread_key(vault).await?) {
                    return Ok(None);
                }
                keys.members
                    .iter()
                    .filter(|member| member.status == MemberKeyStatus::Holder && member.role.manages_keys())
                    .map(|member| member.account)
                    .collect()
            }
        };
        Ok(Some(VaultRemovalRisk { confirmers }))
    }

    // A vault no scopes answer listed yet, as one made or joined a moment ago: only the team's list says whether it has a
    // key.
    async fn may_have_unread_key(&self, vault: TeamId) -> Result<bool, SyncError> {
        let scopes = self.team_scopes().await?;
        let read = scopes.iter().any(|row| row.scope == ScopeName::Team(vault));
        let keyless = self.keyless_vaults.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(!read && !keyless.contains(&vault))
    }

    fn is_own(&self, account: AccountId) -> bool {
        matches!(self.state.identity(), StateIdentity::Service { account: own, .. } if *own == account)
    }

    async fn removal_may_lose_key(&self, vault: TeamId, account: AccountId) -> Result<bool, SyncError> {
        if self.is_own(account) {
            return Ok(self.keys.team_keys(vault).await?.only_holder(account));
        }
        Ok(self.vault_removal_risk(vault, account).await?.is_some())
    }

    // `knowing` says the person was told that this may lose what is in the vault, and goes on.
    pub async fn remove_vault_person(&self, vault: TeamId, account: AccountId, knowing: bool) -> Result<(), SyncError> {
        if !knowing && self.removal_may_lose_key(vault, account).await? {
            return Err(SyncError::VaultKeyAtRisk);
        }
        let proof = self.keys.dpop_key().await?.map_or(Proof::None, Proof::Dpop);
        // First, since the answer may not come.
        self.keys.confirm_no_more(vault, account).await;
        self.transport.remove_vault_person(vault, account, proof).await?;
        if !self.is_own(account)
            && let Err(error) = self.keys.rotate_without(vault, account).await
        {
            tracing::debug!(%error, "the key waits for the next pass after a removal");
        }
        self.journal.pass_soon(PassReason::Person);
        Ok(())
    }

    pub async fn delete_vault(&self, vault: TeamId) -> Result<(), SyncError> {
        let proof = self.vault_proof().await?;
        self.transport.delete_vault(vault, proof).await?;
        self.journal.pass_soon(PassReason::Person);
        Ok(())
    }

    pub(super) async fn vault_proof(&self) -> Result<DpopKey, SyncError> {
        self.keys
            .dpop_key()
            .await?
            .ok_or(SyncError::Transport(TransportError::DeviceNotApproved))
    }
}
