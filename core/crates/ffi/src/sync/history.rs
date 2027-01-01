// The earlier versions of a vault's items (core ADR 0161). Nothing of them is kept on this computer, so each call needs
// the network and answers `sync.network` without it.

use serde_json::Value;
use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_storage::TeamLibraryItem;
use tablepro_sync::adapters::library::DriverNames;
use tablepro_sync::api::DeviceRowId;
use tablepro_sync::api::history::{HistoryAccess, ItemVersion, VersionContent};
use tablepro_sync::api::team_library::{TeamItem, TeamItemRef};
use tablepro_sync_host::names::{DeviceRows, Names};

use super::SyncService;
use super::key_records::team_arg;
use super::keys::VaultPersonInfo;
use super::service_records::digest_arg;
use super::team_library::{
    TeamLibraryItemInfo, TeamLibraryItemRef, TeamPublishInfo, item_info, item_ref, item_ref_info, publish_info,
};
use super::vaults::person;
use crate::error::CoreError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ItemHistoryAccessTag {
    // Show nothing of it: the server keeps no versions, or the vault isn't encrypted.
    Unavailable,
    // The server wasn't reached since the app started. Ask again after the next pass.
    Unknown,
    // `can_clear_vault`: the whole vault's in one call, which an older server doesn't have.
    Available {
        can_restore: bool,
        can_clear: bool,
        can_clear_vault: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ItemVersionStateTag {
    Readable,
    // The item was deleted at this point and brought back since.
    Deleted,
    // It doesn't open, or isn't where it belongs among the others.
    Unreadable,
}

// Who, which device and when are the server's word, and nothing here can check it: show them, and build no warning and no
// permission on them. What the version says is sealed. It takes someone who holds or once held the vault's key to forge
// it, so an app shows the address a restore puts back, and asks first.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ItemVersionInfo {
    pub version: u64,
    pub written_at_ms: i64,
    // None once the account is deleted.
    pub written_by: Option<VaultPersonInfo>,
    // The name of a device of this account. The server names nobody else's.
    pub device_name: Option<String>,
    pub this_device: bool,
    pub state: ItemVersionStateTag,
    // The item as it was, and what `restore_item_version` takes. Both None unless it is readable.
    pub item: Option<TeamLibraryItemInfo>,
    pub digest: Option<String>,
    // The vault's password is sealed for another address than this version's, or went with the connection, so it has to be
    // typed again after a restore, unless this computer has one for that address that it hasn't sent.
    pub asks_password: bool,
}

// What a restore changes for everyone is a version's `item` against `current`: `connection` of each has the host, port,
// user and tunnel. With no `current`, or none of the connection in `team_library`, all of it is new to this computer, so
// the app shows the whole address before it asks, not a comparison.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ItemHistoryInfo {
    // The item as the vault has it. `team_library` has this computer's copy, which keeps the old value of one that waits
    // for approval or was refused here. None once the item is deleted.
    pub current: Option<TeamLibraryItemInfo>,
    // What `restore_item_version` takes as `current_digest`. None when `current` is.
    pub current_digest: Option<String>,
    // This computer has an edit of the item that the vault doesn't have yet. A restore takes its place, so the app says so
    // before it asks.
    pub unsent_edit: bool,
    // Newest first. `current` isn't one of them.
    pub versions: Vec<ItemVersionInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DeletedVaultItemInfo {
    pub item: TeamLibraryItemRef,
    // As this computer last had it. None when it never did.
    pub last: Option<TeamLibraryItemInfo>,
}

// What naming a version takes, read once for all of them.
pub(super) struct Naming<'a> {
    pub(super) vault: TeamId,
    pub(super) names: &'a Names,
    pub(super) rows: &'a DeviceRows,
    pub(super) me: AccountId,
    pub(super) this_row: Option<&'a DeviceRowId>,
    pub(super) drivers: DriverNames,
}

pub(super) fn item_of(item: &TeamLibraryItemRef, fields: Value, drivers: DriverNames) -> TeamLibraryItemInfo {
    let TeamItemRef { kind, id } = item_ref(item.clone());
    let item = TeamItem {
        item: TeamLibraryItem { kind, id, fields },
        updated_by: None,
        updated_at_ms: None,
    };
    item_info(item, drivers)
}

pub(super) fn version_info(version: ItemVersion, item: &TeamLibraryItemRef, naming: &Naming<'_>) -> ItemVersionInfo {
    let server_says = version.writer_name;
    let written_by = version.writer.map(|writer| {
        let person = person(writer, naming.vault, naming.names, naming.me);
        VaultPersonInfo {
            name: person.name.or(server_says),
            ..person
        }
    });
    let (state, content) = match version.content {
        VersionContent::Readable { digest, fields } => (ItemVersionStateTag::Readable, Some((digest, fields))),
        VersionContent::Deleted => (ItemVersionStateTag::Deleted, None),
        VersionContent::Unreadable => (ItemVersionStateTag::Unreadable, None),
    };
    let (digest, fields) = content.unzip();
    ItemVersionInfo {
        version: version.version,
        written_at_ms: version.written_at_ms,
        written_by,
        device_name: version.device.as_ref().and_then(|row| naming.rows.row_name(row)),
        this_device: version.device.is_some() && version.device.as_ref() == naming.this_row,
        state,
        item: fields.map(|fields| item_of(item, fields, naming.drivers)),
        digest: digest.map(hex::encode),
        asks_password: version.asks_password,
    }
}

#[uniffi::export]
impl SyncService {
    pub async fn item_history_access(&self, vault: String) -> Result<ItemHistoryAccessTag, CoreError> {
        let vault = team_arg(&vault)?;
        self.on_engine(move |engine| async move {
            Ok(match engine.sync.history_access(vault).await? {
                HistoryAccess::Unavailable => ItemHistoryAccessTag::Unavailable,
                HistoryAccess::Unknown => ItemHistoryAccessTag::Unknown,
                HistoryAccess::Available {
                    restores,
                    clears,
                    clears_vault,
                } => ItemHistoryAccessTag::Available {
                    can_restore: restores,
                    can_clear: clears,
                    can_clear_vault: clears_vault,
                },
            })
        })
        .await
    }

    // The item's earlier versions, each with what it says. `sync.not_found` where there is no history.
    pub async fn item_versions(&self, vault: String, item: TeamLibraryItemRef) -> Result<ItemHistoryInfo, CoreError> {
        let vault = team_arg(&vault)?;
        let account = self.names_account();
        let drivers = self.driver_names();
        self.on_engine(move |engine| async move {
            let history = engine.sync.item_versions(vault, &item_ref(item.clone())).await?;
            let naming = Naming {
                vault,
                names: &engine.names(account.as_ref(), &[vault]).await,
                rows: &engine.device_rows(account.as_ref()).await,
                me: engine.keys.account(),
                this_row: engine.binding.as_ref().map(|binding| &binding.device_row),
                drivers,
            };
            Ok(ItemHistoryInfo {
                current: history.current.map(|fields| item_of(&item, fields, drivers)),
                current_digest: history.current_digest,
                unsent_edit: history.unsent_edit,
                versions: history
                    .versions
                    .into_iter()
                    .map(|version| version_info(version, &item, &naming))
                    .collect(),
            })
        })
        .await
    }

    // Writes the version over the copy the vault has now, or brings a deleted item back, and answers as any edit does. No
    // `edits` means the vault already has it like this, though this computer can hold another value in review. A value in
    // review that the version changes for everyone is answered by it. `digest` is the version's as it was shown, and
    // `current_digest` the one shown with it: `sync.changed` when the server doesn't have that version any more, or the
    // vault has another copy by now. Then read `item_versions` again and ask again. When the versions load but the
    // vault can't be read, nothing tells: the restore goes up later as any edit does, merged with what changed meanwhile.
    // `sync.team_library.needs_approval` for a connection this computer never took, as it waits for approval or was
    // refused: it is in `approvals` then, and is decided first.
    pub async fn restore_item_version(
        &self,
        vault: String,
        item: TeamLibraryItemRef,
        digest: String,
        current_digest: Option<String>,
    ) -> Result<TeamPublishInfo, CoreError> {
        let (vault, digest) = (team_arg(&vault)?, digest_arg(&digest)?);
        self.on_engine(move |engine| async move {
            let published = engine
                .sync
                .restore_version(vault, &item_ref(item), digest, current_digest)
                .await?;
            Ok(publish_info(published))
        })
        .await
    }

    // For good, and the item stays. Only the vault's Owner and Admins: `sync.vault_role_required` for anyone else.
    pub async fn clear_item_history(&self, vault: String, item: TeamLibraryItemRef) -> Result<(), CoreError> {
        let vault = team_arg(&vault)?;
        self.on_engine(move |engine| async move { engine.sync.clear_item_history(vault, &item_ref(item)).await })
            .await
    }

    // The same for every item of the vault, deleted ones too, where `can_clear_vault` says so.
    pub async fn clear_vault_history(&self, vault: String) -> Result<(), CoreError> {
        let vault = team_arg(&vault)?;
        self.on_engine(move |engine| async move { engine.sync.clear_vault_history(vault).await })
            .await
    }

    // What was deleted from the vault, from what this computer knows, so it answers offline too. `item_versions` of one
    // tells whether it can still come back. Empty where there is no history.
    pub async fn deleted_vault_items(&self, vault: String) -> Result<Vec<DeletedVaultItemInfo>, CoreError> {
        let vault = team_arg(&vault)?;
        let drivers = self.driver_names();
        self.on_engine(move |engine| async move {
            let deleted = engine.sync.deleted_items(vault).await?;
            Ok(deleted
                .into_iter()
                .map(|deleted| {
                    let item = item_ref_info(deleted.item);
                    DeletedVaultItemInfo {
                        last: deleted.fields.map(|fields| item_of(&item, fields, drivers)),
                        item,
                    }
                })
                .collect())
        })
        .await
    }
}
