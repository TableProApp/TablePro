// A team's vaults for the apps (0160). A vault's key is `vault_key`'s, in `keys.rs`.

use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_sync::api::key_flows::{TeamFlows, VaultMaker};
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::vaults::{TeamVaults, Vault, VaultAdded};
use tablepro_sync_host::names::Names;

use super::SyncService;
use super::key_records::{account_arg, team_arg, team_text};
use super::keys::{ShownAsInfo, TeamRoleTag, VaultPersonInfo};
use crate::error::CoreError;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamVaultsInfo {
    // Oldest first, the team's first one among them.
    pub vaults: Vec<VaultInfo>,
    // How many the team may have, its first one included.
    pub limit: Option<u32>,
    // Whether to offer making one: the server takes a new one, or it doesn't say and its first vault has a name.
    pub can_make: bool,
    // Everyone in the team, in the order they joined, also who shares no vault with this account. None when the list
    // couldn't be read.
    pub team_people: Option<Vec<TeamPersonInfo>>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamPersonInfo {
    pub person: VaultPersonInfo,
    // Their role in the team, the only one its first vault takes. None when this version doesn't know it.
    pub role: Option<TeamRoleTag>,
    pub has_seat: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct VaultInfo {
    pub id: String,
    pub name: String,
    // The team's first one: it can't be deleted, and its roles are the team's.
    pub is_first: bool,
    // None for a team owner or admin who is not in it.
    pub role: Option<TeamRoleTag>,
    pub people: Vec<VaultMemberInfo>,
    pub made_by: Option<VaultPersonInfo>,
    pub has_key: bool,
    // This account may delete it: its Owner, or its creator while nothing was sealed in it.
    pub can_delete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct VaultMemberInfo {
    pub person: VaultPersonInfo,
    pub role: TeamRoleTag,
    // Without a seat the vault is closed to them, and their place stays.
    pub has_seat: bool,
    pub has_keys: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum VaultAddedTag {
    // They have the key, or this device sends it by itself, since this person compared them before.
    KeyFollows,
    // Someone with the key confirms them: `confirm_member`. This device may not have it, and `vault_key` says so.
    Confirm,
}

// This device hasn't got the vault's key, so taking this person out may lose what is in the vault, for everyone.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct VaultRemovalRiskInfo {
    // Who has the key and may confirm this account first: the person being taken out too, and this account when another
    // of its computers has the key. Empty when nobody is known to.
    pub confirmers: Vec<VaultPersonInfo>,
}

// Everyone in a vault is in its team, whose list has the names.
pub(super) fn person(account: AccountId, team: TeamId, names: &Names, me: AccountId) -> VaultPersonInfo {
    let person = names.person(team, account);
    VaultPersonInfo {
        account: account.to_wire(),
        name: person.name,
        email: person.email,
        is_self: account == me,
    }
}

pub(crate) fn team_people(team: TeamId, names: &Names, me: AccountId) -> Option<Vec<TeamPersonInfo>> {
    let members = names.members(team)?;
    Some(
        members
            .iter()
            .map(|member| TeamPersonInfo {
                person: person(member.account, team, names, me),
                role: member.role.map(TeamRoleTag::from),
                has_seat: member.has_seat,
            })
            .collect(),
    )
}

pub(crate) fn vault_info(vault: &Vault, team: TeamId, names: &Names, me: AccountId) -> VaultInfo {
    let made_by = match vault.maker {
        VaultMaker::Account(maker) => Some(maker),
        VaultMaker::Gone | VaultMaker::Unread => None,
    };
    let is_first = vault.id == team;
    let made_it = made_by == Some(me) && vault.role.is_some_and(|role| role.manages_keys());
    VaultInfo {
        id: team_text(vault.id),
        name: vault.name.clone(),
        is_first,
        role: vault.role.map(TeamRoleTag::from),
        people: vault
            .people
            .iter()
            .map(|member| VaultMemberInfo {
                person: person(member.account, team, names, me),
                role: member.role.into(),
                has_seat: member.has_seat,
                has_keys: member.has_keys,
            })
            .collect(),
        made_by: made_by.map(|maker| person(maker, team, names, me)),
        has_key: vault.has_key,
        can_delete: !is_first && (vault.role == Some(Role::Owner) || made_it && vault.unused),
    }
}

// An older server doesn't say whether it takes a new vault. It names a team's first vault only while it does.
pub(crate) fn can_make(vaults: &TeamVaults, first_named: bool) -> bool {
    let room = vaults
        .limit
        .is_none_or(|limit| u32::try_from(vaults.vaults.len()).is_ok_and(|count| count < limit));
    room && vaults.creation_open.unwrap_or(first_named)
}

#[uniffi::export]
impl SyncService {
    // `sync.not_found` from a server that keeps vaults closed to the team: the app then shows nothing of vaults.
    pub async fn team_vaults(&self, team: String) -> Result<TeamVaultsInfo, CoreError> {
        let team = team_arg(&team)?;
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let vaults = engine.sync.team_vaults(team).await?;
            let named = engine.sync.first_vault_named(team).await?;
            let names = engine.names(account.as_ref(), &[team]).await;
            let me = engine.keys.account();
            Ok(TeamVaultsInfo {
                can_make: can_make(&vaults, named),
                limit: vaults.limit,
                vaults: vaults
                    .vaults
                    .iter()
                    .map(|vault| vault_info(vault, team, &names, me))
                    .collect(),
                team_people: team_people(team, &names, me),
            })
        })
        .await
    }

    // The new vault's id. This device starts its key: `vault_key` says what that waits for. After a lost answer the same
    // name gives the same vault. `owner` is the team's Owner as shown, none when this account is the Owner or the list
    // didn't load: one compared under another name is compared again first.
    pub async fn make_vault(
        &self,
        team: String,
        name: String,
        owner: Option<ShownAsInfo>,
    ) -> Result<String, CoreError> {
        let team = team_arg(&team)?;
        self.on_engine(move |engine| async move {
            Ok(team_text(
                engine.sync.make_vault(team, name, owner.map(Into::into)).await?.id,
            ))
        })
        .await
    }

    pub async fn rename_vault(&self, vault: String, name: String) -> Result<(), CoreError> {
        let vault = team_arg(&vault)?;
        self.on_engine(move |engine| async move { engine.sync.rename_vault(vault, name).await.map(|_| ()) })
            .await
    }

    // Adds someone of the team, or changes their role.
    pub async fn put_vault_person(
        &self,
        vault: String,
        account: String,
        role: TeamRoleTag,
        shown_as: ShownAsInfo,
    ) -> Result<VaultAddedTag, CoreError> {
        let (vault, account) = (team_arg(&vault)?, account_arg(&account)?);
        self.on_engine(move |engine| async move {
            Ok(
                match engine
                    .sync
                    .put_vault_person(vault, account, role.into(), shown_as.into())
                    .await?
                {
                    VaultAdded::KeyFollows => VaultAddedTag::KeyFollows,
                    VaultAdded::Confirm => VaultAddedTag::Confirm,
                },
            )
        })
        .await
    }

    // What to say before taking someone else out, None when there is nothing to say. Leaving has
    // `only_this_account_has_vault_key`.
    pub async fn vault_removal_risk(
        &self,
        vault: String,
        account: String,
    ) -> Result<Option<VaultRemovalRiskInfo>, CoreError> {
        let (vault, removed) = (team_arg(&vault)?, account_arg(&account)?);
        let account = self.names_account();
        self.on_engine(move |engine| async move {
            let Some(risk) = engine.sync.vault_removal_risk(vault, removed).await? else {
                return Ok(None);
            };
            let names = engine.names(account.as_ref(), &[vault]).await;
            let me = engine.keys.account();
            Ok(Some(VaultRemovalRiskInfo {
                confirmers: risk
                    .confirmers
                    .into_iter()
                    .map(|who| person(who, vault, &names, me))
                    .collect(),
            }))
        })
        .await
    }

    // Takes someone out, or this account when it leaves. `sync.vault_key_at_risk` when that may lose what is in the vault
    // and `knowing` is false: pass true only once the person read the warning and goes on.
    pub async fn remove_vault_person(&self, vault: String, account: String, knowing: bool) -> Result<(), CoreError> {
        let (vault, account) = (team_arg(&vault)?, account_arg(&account)?);
        self.on_engine(move |engine| async move { engine.sync.remove_vault_person(vault, account, knowing).await })
            .await
    }

    // Leaving then loses what is in the vault for everyone in it.
    pub async fn only_this_account_has_vault_key(&self, vault: String) -> Result<bool, CoreError> {
        let vault = team_arg(&vault)?;
        self.on_engine(move |engine| async move {
            let me = engine.keys.account();
            Ok(engine.keys.team_keys(vault).await?.only_holder(me))
        })
        .await
    }

    // For good. `sync.step_up_required` carries the challenge until the Owner's step-up is fresh.
    pub async fn delete_vault(&self, vault: String) -> Result<(), CoreError> {
        let vault = team_arg(&vault)?;
        self.on_engine(move |engine| async move { engine.sync.delete_vault(vault).await })
            .await
    }
}
