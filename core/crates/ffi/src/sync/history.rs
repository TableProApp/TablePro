// The earlier versions of a vault's items (core ADR 0161). Nothing of them is kept on this computer, so each call needs
// the network and answers `sync.network` without it.

use tablepro_keys::encoding::{AccountId, TeamId};
use tablepro_storage::TeamLibraryItem;
use tablepro_sync::adapters::library::DriverNames;
use tablepro_sync::api::DeviceRowId;
use tablepro_sync::api::history::{HistoryAccess, ItemVersion, VersionContent};
use tablepro_sync::api::team_library::TeamItem;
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
    Available { can_restore: bool, can_clear: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ItemVersionStateTag {
    Readable,
    // The item was deleted at this point and brought back since.
    Deleted,
    // It doesn't open, or isn't where it belongs among the others.
    Unreadable,
}

// Who, which device and when are the server's word. What the version says is not.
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

fn shown(item: TeamLibraryItem, drivers: DriverNames) -> TeamLibraryItemInfo {
    item_info(
        TeamItem {
            item,
            updated_by: None,
            updated_at_ms: None,
        },
        drivers,
    )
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
    let own = item_ref(item.clone());
    ItemVersionInfo {
        version: version.version,
        written_at_ms: version.written_at_ms,
        written_by,
        device_name: version.device.as_ref().and_then(|row| naming.rows.row_name(row)),
        this_device: version.device.is_some() && version.device.as_ref() == naming.this_row,
        state,
        item: fields.map(|fields| {
            let item = TeamLibraryItem {
                kind: own.kind,
                id: own.id,
                fields,
            };
            shown(item, naming.drivers)
        }),
        digest: digest.map(hex::encode),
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
                HistoryAccess::Available { restores, clears } => ItemHistoryAccessTag::Available {
                    can_restore: restores,
                    can_clear: clears,
                },
            })
        })
        .await
    }

    // The item's earlier versions, newest first, each with what it says. The copy the vault has now isn't one of them.
    // `sync.not_found` where there is no history.
    pub async fn item_versions(
        &self,
        vault: String,
        item: TeamLibraryItemRef,
    ) -> Result<Vec<ItemVersionInfo>, CoreError> {
        let vault = team_arg(&vault)?;
        let account = self.names_account();
        let drivers = self.driver_names();
        self.on_engine(move |engine| async move {
            let versions = engine.sync.item_versions(vault, &item_ref(item.clone())).await?;
            if versions.is_empty() {
                return Ok(Vec::new());
            }
            let naming = Naming {
                vault,
                names: &engine.names(account.as_ref(), &[vault]).await,
                rows: &engine.device_rows(account.as_ref()).await,
                me: engine.keys.account(),
                this_row: engine.binding.as_ref().map(|binding| &binding.device_row),
                drivers,
            };
            Ok(versions
                .into_iter()
                .map(|version| version_info(version, &item, &naming))
                .collect())
        })
        .await
    }

    // Writes the version over the copy the vault has now, or brings a deleted item back, and answers as any edit does. No
    // `edits` means the vault already has it like this. `digest` is the version's as it was shown; `sync.changed` when the
    // server doesn't have it any more. A connection back at an old address asks for its password again.
    pub async fn restore_item_version(
        &self,
        vault: String,
        item: TeamLibraryItemRef,
        digest: String,
    ) -> Result<TeamPublishInfo, CoreError> {
        let (vault, digest) = (team_arg(&vault)?, digest_arg(&digest)?);
        self.on_engine(move |engine| async move {
            let published = engine.sync.restore_version(vault, &item_ref(item), digest).await?;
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

    // What was deleted from the vault, from what this computer knows, so it answers offline too. `item_versions` of one
    // tells whether it can still come back. Empty where there is no history.
    pub async fn deleted_vault_items(&self, vault: String) -> Result<Vec<DeletedVaultItemInfo>, CoreError> {
        let vault = team_arg(&vault)?;
        let drivers = self.driver_names();
        self.on_engine(move |engine| async move {
            let deleted = engine.sync.deleted_items(vault).await?;
            Ok(deleted
                .into_iter()
                .map(|deleted| DeletedVaultItemInfo {
                    last: deleted.fields.map(|fields| {
                        let item = TeamLibraryItem {
                            kind: deleted.item.kind,
                            id: deleted.item.id.clone(),
                            fields,
                        };
                        shown(item, drivers)
                    }),
                    item: item_ref_info(deleted.item),
                })
                .collect())
        })
        .await
    }
}
