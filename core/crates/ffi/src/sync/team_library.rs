// Team Library over the engine (`tablepro_sync::api::TeamLibraryControl`): the open account's teams and items, the
// publish plan, unsent edits, their discard, the verified delete and the import of what 0.88 left unsent. A team is its
// scope name (`team_...`), the id `ProfileInfo.teams` carries; fields are JSON text; a connection, folder or query id
// from the app is its UUID in either case.

use std::sync::Arc;

use secrecy::SecretString;
use serde_json::Value;
use tablepro_core::DriverRegistry;
use tablepro_records::Kind;
use tablepro_records::envelope::{SecretKind, destination};
use tablepro_storage::{SavedConnection, TeamLibraryKind, TeamLibraryOwner};
use tablepro_sync::SyncError;
use tablepro_sync::adapters::library::{DriverNames, LocalUse};
use tablepro_sync::api::ids::ScopeName;
use tablepro_sync::api::scopes::Role;
use tablepro_sync::api::team_library::{
    FacadeBase, ImportedEdit, TeamFolder, TeamId, TeamItem, TeamItemRef, TeamLibraryControl, TeamLibraryImport,
    TeamLibraryTeam, TeamPublish, TeamQuery, TeamScopeStatus, TeamSecret, TeamSecrets, UnsentState, UnsentTeamEdit,
};
use tablepro_sync_host::team_library::{HostError, item_connection, team_library_owner};
use uuid::Uuid;

use super::keys::TeamRoleTag;
use super::service::SyncService;
use super::team_encryption::{TeamAccessTag, TeamEncryptionTag};
use crate::core_handle::Core;
use crate::error::CoreError;
use crate::library::TlsModeTag;
use crate::library_contents::{LibraryConnectionRecord, stored_connection};
use crate::runtime::on_runtime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum TeamLibraryKindTag {
    Connection,
    Folder,
    Query,
}

// The id the team stores, byte for byte; the core matches it without case.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct TeamLibraryItemRef {
    pub kind: TeamLibraryKindTag,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamLibraryItemInfo {
    pub kind: TeamLibraryKindTag,
    pub id: String,
    pub fields_json: String,
    // A connection item read as a library connection (the Mac's bundle, `ExportableConnection`), in this platform's
    // driver names; None for a folder or a query, and for a copy whose id is not a UUID.
    #[uniffi(default = None)]
    pub connection: Option<LibraryConnectionRecord>,
    // Who last changed it, as the server names them to this account, and when in milliseconds since the Unix epoch;
    // None until a pull names anyone.
    #[uniffi(default = None)]
    pub updated_by: Option<String>,
    #[uniffi(default = None)]
    pub updated_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamLibraryTeamInfo {
    pub team_id: String,
    // The profile's name for the team, kept for an offline launch; None until the core has read one.
    pub name: Option<String>,
    // None until the first scopes body this run.
    pub role: Option<TeamRoleTag>,
    pub can_write: bool,
    pub items: Vec<TeamLibraryItemInfo>,
    // False while the team's password sync is off, so a publish carries no password.
    #[uniffi(default = true)]
    pub syncs_passwords: bool,
    // None before the first scopes body this run, but `Sealed` for a team this device knows as encrypted.
    #[uniffi(default = None)]
    pub encryption: Option<TeamEncryptionTag>,
    // None before the first scopes body this run, which never reads as `Ready`: the app keeps showing what it had.
    #[uniffi(default = None)]
    pub access: Option<TeamAccessTag>,
    // Items no key opens after a team key restart, for `remove_unreadable_team_items`.
    #[uniffi(default = 0)]
    pub unreadable_items: u32,
    // While `Sealing` or `Sealed`, for every role: items this computer lacks, or shows an older copy of, until the owner's
    // computer has encrypted them.
    #[uniffi(default = 0)]
    pub waiting_items: u32,
    // The team this is a vault of, None for a team's first vault. Known after an offline launch too, as `vault_name`.
    #[uniffi(default = None)]
    pub vault_of: Option<String>,
    // What the vault itself is called, first one included. None from a server without vaults.
    #[uniffi(default = None)]
    pub vault_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamFolderArg {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub sort_order: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamQueryArg {
    pub id: String,
    pub name: String,
    pub query: String,
    pub keyword: Option<String>,
    pub folder_id: Option<String>,
    pub connection_id: Option<String>,
    pub sort_order: i64,
}

// After the pass the publish starts. `edits` 0: the team already held everything as it would be sent, but for
// `left_out`. `conflicts` wait for Keep Mine or Keep Theirs (`SyncService::conflicts`); `unsent` stay on this device,
// with the pass's error.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamPublishInfo {
    pub edits: u32,
    pub conflicts: u32,
    pub unsent: u32,
    pub problem: Option<String>,
    // Why the connections went up without their secrets: `sync.team_library.passwords_off`, `.not_confirmed`,
    // `.rotation_due` or `.passwords_role`. None when every secret went up, or there was none.
    #[uniffi(default = None)]
    pub secrets_left_out: Option<String>,
    // What a publish of everything did not send: an item whose move is not over, which `query_moves` lists, and one a move
    // put in this team, also once that move is over and `query_moves` no longer lists it. An edit of the team's copy goes
    // up through `save_team_queries`.
    #[uniffi(default = [])]
    pub left_out: Vec<TeamLibraryItemRef>,
}

// One secret of a team connection: `kind` is core ADR 0056's name for it (`password`, `ssh_password`,
// `ssh_key_passphrase`, `ssh_totp_secret`, `ssl_key_passphrase`).
#[derive(Clone, uniffi::Record)]
pub struct TeamSecretArg {
    pub kind: String,
    pub value: SecretString,
}

// A secret an edit of a team copy changes, by the same names: a value sets it, None clears it.
#[derive(Clone, uniffi::Record)]
pub struct TeamSecretChangeArg {
    pub kind: String,
    pub value: Option<SecretString>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum UnsentTeamEditTag {
    Pending,
    Conflict,
    // Listed with the server's code until it is discarded or a later publish of the item is taken.
    Refused { code: String },
    // An imported edit waiting for the team's first pull.
    Waiting,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UnsentTeamEditInfo {
    pub team_id: String,
    pub item: TeamLibraryItemRef,
    pub name: Option<String>,
    pub deletion: bool,
    pub state: UnsentTeamEditTag,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamScopeStatusInfo {
    pub team_id: String,
    pub last_synced_ms: Option<i64>,
    // Past grace or after a lapse: pulls go on and edits wait.
    pub pull_only: bool,
    pub write_forbidden: bool,
    pub problem: Option<String>,
}

// One team of the library 0.88 kept: its unsent edits, and the items it published or turned down.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamLibraryImportArg {
    pub team_id: String,
    pub edits: Vec<TeamImportedEditArg>,
    pub published: Vec<TeamLibraryItemRef>,
    pub declined: Vec<TeamDeclinedArg>,
}

// `base_version` is the facade's version the edit was made against, None for a create. `fields_json` None deletes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamImportedEditArg {
    pub item: TeamLibraryItemRef,
    pub base_version: Option<u64>,
    pub base_fields_json: Option<String>,
    pub fields_json: Option<String>,
    pub moved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamDeclinedArg {
    pub item: TeamLibraryItemRef,
    pub fields_json: String,
}

// A Team Library owner as the account names it: `ServerInfo.api_origin` and `AccountStatusInfo.account_id`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct TeamLibraryOwnerArg {
    pub api_origin: String,
    pub account_id: String,
}

// The owner as the app names it; the core reads either spelling of the account.
fn owner(arg: TeamLibraryOwnerArg) -> TeamLibraryOwner {
    TeamLibraryOwner {
        origin: arg.api_origin,
        account_id: arg.account_id,
    }
}

impl From<HostError> for CoreError {
    fn from(error: HostError) -> Self {
        match error {
            HostError::Sync(error) => error.into(),
            HostError::Task(detail) => Self::failed("ffi.panicked", detail),
        }
    }
}

fn malformed(what: &'static str) -> CoreError {
    tablepro_sync_host::team_library::malformed(what).into()
}

pub(super) fn team(team_id: &str) -> Result<TeamId, CoreError> {
    match ScopeName::parse(team_id) {
        Ok(ScopeName::Team(team)) => Ok(team),
        _ => Err(malformed("team id")),
    }
}

fn team_id(team: TeamId) -> String {
    ScopeName::Team(team).wire()
}

fn entity(id: &str, what: &'static str) -> Result<Uuid, CoreError> {
    Uuid::parse_str(id).map_err(|_| malformed(what))
}

fn entity_of(id: Option<&str>, what: &'static str) -> Result<Option<Uuid>, CoreError> {
    id.filter(|id| !id.is_empty()).map(|id| entity(id, what)).transpose()
}

fn object(json: &str, what: &'static str) -> Result<Value, CoreError> {
    match serde_json::from_str::<Value>(json) {
        Ok(value @ Value::Object(_)) => Ok(value),
        _ => Err(malformed(what)),
    }
}

fn kind(tag: TeamLibraryKindTag) -> TeamLibraryKind {
    match tag {
        TeamLibraryKindTag::Connection => TeamLibraryKind::Connection,
        TeamLibraryKindTag::Folder => TeamLibraryKind::Folder,
        TeamLibraryKindTag::Query => TeamLibraryKind::Query,
    }
}

pub(super) fn kind_tag(kind: TeamLibraryKind) -> TeamLibraryKindTag {
    match kind {
        TeamLibraryKind::Connection => TeamLibraryKindTag::Connection,
        TeamLibraryKind::Folder => TeamLibraryKindTag::Folder,
        TeamLibraryKind::Query => TeamLibraryKindTag::Query,
    }
}

fn role_tag(role: Role) -> TeamRoleTag {
    match role {
        Role::Owner => TeamRoleTag::Owner,
        Role::Admin => TeamRoleTag::Admin,
        Role::Editor => TeamRoleTag::Editor,
        Role::Member => TeamRoleTag::Member,
    }
}

pub(super) fn item_ref(item: TeamLibraryItemRef) -> TeamItemRef {
    TeamItemRef {
        kind: kind(item.kind),
        id: item.id,
    }
}

pub(super) fn item_ref_info(item: TeamItemRef) -> TeamLibraryItemRef {
    TeamLibraryItemRef {
        kind: kind_tag(item.kind),
        id: item.id,
    }
}

pub(super) fn item_info(item: TeamItem, names: DriverNames) -> TeamLibraryItemInfo {
    let connection = item_connection(&item, names).map(|saved| LibraryConnectionRecord::from(&saved));
    TeamLibraryItemInfo {
        kind: kind_tag(item.item.kind),
        id: item.item.id,
        fields_json: item.item.fields.to_string(),
        connection,
        updated_by: item.updated_by,
        updated_at_ms: item.updated_at_ms,
    }
}

fn team_info(team: TeamLibraryTeam, names: DriverNames) -> TeamLibraryTeamInfo {
    TeamLibraryTeamInfo {
        team_id: team_id(team.team),
        name: team.name,
        role: team.role.map(role_tag),
        can_write: team.writable,
        syncs_passwords: team.syncs_passwords,
        encryption: team.encryption.map(TeamEncryptionTag::from),
        access: team.access.map(TeamAccessTag::from),
        unreadable_items: team.unreadable_items,
        waiting_items: team.waiting_items,
        vault_of: team.vault_of.map(team_id),
        vault_name: team.vault_name,
        items: team.items.into_iter().map(|item| item_info(item, names)).collect(),
    }
}

pub(super) fn publish_info(publish: TeamPublish) -> TeamPublishInfo {
    TeamPublishInfo {
        edits: publish.edits,
        conflicts: publish.conflicts,
        unsent: publish.unsent,
        problem: publish.problem,
        secrets_left_out: publish.secrets_left_out.map(|reason| reason.code().to_owned()),
        left_out: publish.left_out.into_iter().map(item_ref_info).collect(),
    }
}

fn unsent_info(edit: UnsentTeamEdit) -> UnsentTeamEditInfo {
    UnsentTeamEditInfo {
        team_id: team_id(edit.team),
        item: item_ref_info(edit.item),
        name: edit.name,
        deletion: edit.deletion,
        state: match edit.state {
            UnsentState::Pending => UnsentTeamEditTag::Pending,
            UnsentState::Conflict => UnsentTeamEditTag::Conflict,
            UnsentState::Refused { code } => UnsentTeamEditTag::Refused { code },
            UnsentState::Waiting => UnsentTeamEditTag::Waiting,
        },
    }
}

fn status_info(status: TeamScopeStatus) -> TeamScopeStatusInfo {
    TeamScopeStatusInfo {
        team_id: team_id(status.team),
        last_synced_ms: status.last_synced_ms,
        pull_only: status.pull_only,
        write_forbidden: status.write_forbidden,
        problem: status.problem,
    }
}

// A use of this device that a row from another origin would make (`shared_row_local_uses`), which the app asks about
// once per destination before the first connect.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LocalUseInfo {
    SshAgent { host: String, port: u16 },
    SshKeyFile { host: String, port: u16, path: String },
    SshDefaultKeys { host: String, port: u16 },
    SshProfile { id: String },
    // A database file or a server's socket on this device.
    File { path: String },
}

impl From<LocalUse> for LocalUseInfo {
    fn from(used: LocalUse) -> Self {
        match used {
            LocalUse::SshAgent { host, port } => Self::SshAgent { host, port },
            LocalUse::SshKeyFile { host, port, path } => Self::SshKeyFile {
                host,
                port,
                path: path.to_string_lossy().into_owned(),
            },
            LocalUse::SshDefaultKeys { host, port } => Self::SshDefaultKeys { host, port },
            LocalUse::SshProfile { id } => Self::SshProfile { id: id.to_string() },
            LocalUse::File { path } => Self::File { path },
        }
    }
}

#[uniffi::export]
impl Core {
    // What `record`, a Team Library or shared folder row, would use of this device when it connects. `file_based` is
    // whether its engine opens the database as a file here, for an app whose engines this core does not hold; None asks
    // this core's drivers.
    pub fn shared_row_local_uses(
        &self,
        record: LibraryConnectionRecord,
        file_based: Option<bool>,
    ) -> Result<Vec<LocalUseInfo>, CoreError> {
        local_uses(record, file_based, &self.registry())
    }
}

// Where a team's copy signs in, as its secrets are sealed for it (core ADR 0056, Destinations), from the copy's fields
// as `TeamLibraryItemInfo.fields_json` gives them: two copies that answer the same text send a team secret to the same
// place, and an approval of this device's credentials is kept per destination.
#[uniffi::export]
pub fn team_copy_destination(fields_json: String) -> Result<String, CoreError> {
    let fields = object(&fields_json, "connection fields")?;
    Ok(destination(Kind::LibraryConnection, &SecretKind::Password, &fields).to_string())
}

// The server a connection made from a team's copy opens here and how it signs in, as this core reads the copy's driver
// fields (core ADR 0168). It can differ from the copy's own `host`, `port`, `sslConfig.mode` and `username`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TeamCopyServerInfo {
    pub host: String,
    pub port: u16,
    pub tls_mode: TlsModeTag,
    // Empty when it signs in with no user name, which an API key and a server without a login do.
    pub username: String,
    // The host is looked up for the servers' names, so `port` is not used.
    pub dns_seed_list: bool,
    pub more_hosts: Vec<String>,
    pub auth_database: Option<String>,
    pub replica_set: Option<String>,
    // The code of the error a connect ends with, where this app lacks the login the copy asks for.
    pub refused_sign_in: Option<String>,
}

// From the copy's fields as `TeamLibraryItemInfo.fields_json` gives them, or as an approval would leave them.
#[uniffi::export]
pub fn team_copy_server(fields_json: String) -> Result<TeamCopyServerInfo, CoreError> {
    let fields = object(&fields_json, "connection fields")?;
    let opened = tablepro_sync::adapters::library::team_connection(Uuid::nil(), &fields, DriverNames::Core);
    let refused = opened.refused_sign_in().or_else(|| opened.refused_without_password());
    Ok(TeamCopyServerInfo {
        host: opened.host,
        port: opened.port,
        tls_mode: opened.tls.mode.into(),
        username: opened.username,
        dns_seed_list: opened.options.dns_seed_list,
        more_hosts: opened.options.more_hosts,
        auth_database: opened.options.auth_database,
        replica_set: opened.options.replica_set,
        refused_sign_in: refused.map(|error| error.code().to_owned()),
    })
}

// Whether a connection made from a team's copy uses the member `pointer` names, a JSON Pointer as
// `FieldApprovalInfo.field` gives it, with the JSON text `value`. A list's members are asked for by the list's pointer,
// any index and their name.
#[uniffi::export]
pub fn team_copy_reads(pointer: String, value: String) -> bool {
    serde_json::from_str(&value).is_ok_and(|value| tablepro_sync::adapters::library::team_copy_reads(&pointer, &value))
}

fn local_uses(
    record: LibraryConnectionRecord,
    file_based: Option<bool>,
    registry: &DriverRegistry,
) -> Result<Vec<LocalUseInfo>, CoreError> {
    let saved = saved(record)?;
    Ok(
        tablepro_sync_host::team_library::local_uses(&saved, file_based, registry)
            .into_iter()
            .map(LocalUseInfo::from)
            .collect(),
    )
}

// The connection as the library holds it, whose id the app gives as a UUID in either case.
fn saved(record: LibraryConnectionRecord) -> Result<SavedConnection, CoreError> {
    let id = entity(&record.connection.id, "connection id")?;
    stored_connection(id, record, None)
}

// An empty value is no secret, so it clears as None does.
fn team_secret_edit(changes: Vec<TeamSecretChangeArg>) -> Result<TeamSecrets, CoreError> {
    Ok(tablepro_sync_host::team_library::team_secret_edit(
        changes.into_iter().map(|change| (change.kind, change.value)),
    )?)
}

fn team_secret_arg(secret: TeamSecret) -> TeamSecretArg {
    TeamSecretArg {
        kind: secret.kind.to_string(),
        value: secret.value,
    }
}

pub(super) fn folder(arg: TeamFolderArg) -> Result<TeamFolder, CoreError> {
    Ok(TeamFolder {
        id: entity(&arg.id, "folder id")?,
        name: arg.name,
        parent: entity_of(arg.parent_id.as_deref(), "folder id")?,
        sort_order: arg.sort_order,
    })
}

pub(super) fn query(arg: TeamQueryArg) -> Result<TeamQuery, CoreError> {
    Ok(TeamQuery {
        id: entity(&arg.id, "query id")?,
        name: arg.name,
        query: arg.query,
        keyword: arg.keyword,
        folder: entity_of(arg.folder_id.as_deref(), "folder id")?,
        connection: entity_of(arg.connection_id.as_deref(), "connection id")?,
        sort_order: arg.sort_order,
    })
}

fn imported_edit(arg: TeamImportedEditArg) -> Result<ImportedEdit, CoreError> {
    let base = match (arg.base_version, arg.base_fields_json) {
        (Some(version), fields) => Some(FacadeBase {
            version,
            fields: fields.map(|fields| object(&fields, "imported base")).transpose()?,
        }),
        (None, Some(_)) => return Err(malformed("imported base")),
        (None, None) => None,
    };
    Ok(ImportedEdit {
        item: item_ref(arg.item),
        base,
        fields: arg
            .fields_json
            .map(|fields| object(&fields, "imported edit"))
            .transpose()?,
        moved: arg.moved,
    })
}

fn import(arg: TeamLibraryImportArg) -> Result<TeamLibraryImport, CoreError> {
    Ok(TeamLibraryImport {
        team: team(&arg.team_id)?,
        edits: arg.edits.into_iter().map(imported_edit).collect::<Result<_, _>>()?,
        published: arg.published.into_iter().map(item_ref).collect(),
        declined: arg
            .declined
            .into_iter()
            .map(|declined| Ok((item_ref(declined.item), object(&declined.fields_json, "declined copy")?)))
            .collect::<Result<_, CoreError>>()?,
    })
}

impl SyncService {
    // On the engine of the owner the app means (`SyncHost::on_team_library`).
    pub(super) async fn on_team_library<T, F>(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        work: impl FnOnce(Arc<dyn TeamLibraryControl>) -> F + Send + 'static,
    ) -> Result<T, CoreError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, SyncError>> + Send + 'static,
    {
        self.run(self.host.on_team_library(owner(expected_owner), work)).await
    }
}

// Every Team Library call names the owner the app means, as `team_library_owner` gave it, and is refused with
// `sync.team_library.other_owner` on another one's engine.
#[uniffi::export]
impl SyncService {
    // The owner this service's TablePro Sync sign-in binds Team Library to, for the app to pass back to each call; None
    // without one.
    pub fn team_library_owner(&self) -> Option<TeamLibraryOwnerArg> {
        let owner = self.host.team_library_owner()?;
        Some(TeamLibraryOwnerArg {
            api_origin: owner.origin,
            account_id: owner.account_id,
        })
    }

    // Names come from the profile in the background, so this never waits on the network; the listener says when
    // they changed.
    pub async fn team_library(
        &self,
        expected_owner: TeamLibraryOwnerArg,
    ) -> Result<Vec<TeamLibraryTeamInfo>, CoreError> {
        let names = self.host.driver_names();
        let teams = self.run(self.host.team_library(owner(expected_owner))).await?;
        Ok(teams.into_iter().map(|team| team_info(team, names)).collect())
    }

    // The connections `TeamLibraryPublishPlan.connections` names, as the library holds them; the core builds each one's
    // bundle and decides what goes up.
    pub async fn publish_team_connections(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
        connections: Vec<LibraryConnectionRecord>,
    ) -> Result<TeamPublishInfo, CoreError> {
        let team = team(&team_id)?;
        let connections = connections.into_iter().map(saved).collect::<Result<Vec<_>, _>>()?;
        let connections = self.run(self.host.team_connections(&connections)).await?;
        let publish = self
            .on_team_library(expected_owner, move |control| async move {
                control.publish_team_connections(team, connections).await
            })
            .await?;
        Ok(publish_info(publish))
    }

    // Every saved query and folder this device holds: what it published before and no longer holds is removed.
    pub async fn publish_team_saved_queries(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
        folders: Vec<TeamFolderArg>,
        queries: Vec<TeamQueryArg>,
    ) -> Result<TeamPublishInfo, CoreError> {
        let team = team(&team_id)?;
        let folders = folders.into_iter().map(folder).collect::<Result<Vec<_>, _>>()?;
        let queries = queries.into_iter().map(query).collect::<Result<Vec<_>, _>>()?;
        let publish = self
            .on_team_library(expected_owner, move |control| async move {
                control.publish_team_saved_queries(team, folders, queries).await
            })
            .await?;
        Ok(publish_info(publish))
    }

    pub async fn remove_team_items(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
        items: Vec<TeamLibraryItemRef>,
    ) -> Result<TeamPublishInfo, CoreError> {
        let team = team(&team_id)?;
        let items = items.into_iter().map(item_ref).collect();
        let publish = self
            .on_team_library(expected_owner, move |control| async move {
                control.remove_team_items(team, items).await
            })
            .await?;
        Ok(publish_info(publish))
    }

    // What a sign-out or a switch lists before it asks push, discard or cancel.
    pub async fn unsent_team_edits(
        &self,
        expected_owner: TeamLibraryOwnerArg,
    ) -> Result<Vec<UnsentTeamEditInfo>, CoreError> {
        let edits = self
            .on_team_library(expected_owner, move |control| async move {
                control.unsent_team_edits().await
            })
            .await?;
        Ok(edits.into_iter().map(unsent_info).collect())
    }

    // None discards every team's, refused and imported edits included.
    pub async fn discard_team_edits(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: Option<String>,
    ) -> Result<(), CoreError> {
        let team = team_id.as_deref().map(team).transpose()?;
        self.on_team_library(expected_owner, move |control| async move {
            control.discard_team_edits(team).await
        })
        .await
    }

    // Also after the sign-in ended, as Sign Out deletes once it has signed out. On failure Team Library stays off for
    // this account until a later delete succeeds.
    pub async fn delete_team_library_data(&self, expected_owner: TeamLibraryOwnerArg) -> Result<(), CoreError> {
        self.on_team_library(expected_owner, move |control| async move {
            control.delete_team_library_data().await
        })
        .await
    }

    pub async fn team_scope_status(
        &self,
        expected_owner: TeamLibraryOwnerArg,
    ) -> Result<Vec<TeamScopeStatusInfo>, CoreError> {
        let status = self
            .on_team_library(expected_owner, move |control| async move {
                control.team_scope_status().await
            })
            .await?;
        Ok(status.into_iter().map(status_info).collect())
    }

    // Once, with what the library 0.88 kept for this sign-in: kept on disk at once and pushed against the facade's
    // versions once each team is pulled, so an edit the team changed meanwhile asks Keep Mine or Keep Theirs.
    pub async fn import_team_library(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        teams: Vec<TeamLibraryImportArg>,
    ) -> Result<(), CoreError> {
        let teams = teams.into_iter().map(import).collect::<Result<Vec<_>, _>>()?;
        self.on_team_library(expected_owner, move |control| async move {
            control.import_team_library(teams).await
        })
        .await
    }
}

#[uniffi::export]
impl SyncService {
    // An editor's edit of a team copy, which this device never saves: `connection.connection.id` is the id the team
    // stores. `changes` names only the secrets the person set or cleared; every other keeps the team's envelope, sealed
    // again for a moved copy when this device opens it for where the team's copy goes now, else left as it is.
    pub async fn publish_team_connection_edit(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
        connection: LibraryConnectionRecord,
        changes: Vec<TeamSecretChangeArg>,
    ) -> Result<TeamPublishInfo, CoreError> {
        let team = team(&team_id)?;
        let connection = saved(connection)?;
        let secrets = team_secret_edit(changes)?;
        let publish = self
            .run(
                self.host
                    .publish_team_connection_edit(owner(expected_owner), team, &connection, secrets),
            )
            .await?;
        Ok(publish_info(publish))
    }

    // The secrets the team keeps for one of its connections, for a connect or the edit form: only those sealed for the
    // destination the team's copy names now. The app asks the person for any left out.
    pub async fn team_connection_secrets(
        &self,
        expected_owner: TeamLibraryOwnerArg,
        team_id: String,
        connection_id: String,
    ) -> Result<Vec<TeamSecretArg>, CoreError> {
        let team = team(&team_id)?;
        let secrets = self
            .on_team_library(expected_owner, move |control| async move {
                control.team_connection_secrets(team, connection_id).await
            })
            .await?;
        Ok(secrets.into_iter().map(team_secret_arg).collect())
    }
}

#[uniffi::export]
impl Core {
    // Every owner's Team Library data on this device but `keep`'s, as a sign-in by someone else after an involuntary
    // sign-out needs. Each owner's store file goes now, verified; the team scopes of its state file go before that
    // owner's next sync service reads them, and until then Team Library stays off for it. A query of the person's own
    // that a move took out of My Queries may come back there; a team's never does.
    pub async fn delete_other_team_library_data(&self, keep: Option<TeamLibraryOwnerArg>) -> Result<(), CoreError> {
        let keep = match keep {
            Some(owner) => {
                Some(team_library_owner(&owner.api_origin, &owner.account_id).ok_or_else(|| malformed("owner"))?)
            }
            None => None,
        };
        let paths = self
            .paths
            .clone()
            .ok_or_else(|| CoreError::failed("ffi.no_storage", "the core was started without a storage folder"))?;
        let tasks = self.tasks.clone();
        let saved = self.synced_saved_queries().await;
        on_runtime(&self.tasks, async move {
            Ok(tablepro_sync_host::team_library::delete_other_team_library_data(&tasks, paths, saved, keep).await?)
        })
        .await?;
        if let Ok(history) = self.history().await
            && let Some(plans) = &history.plan_cleanup
        {
            plans.ask();
        }
        Ok(())
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "JSON in a test is written with json!; its key order means nothing here"
)]
mod tests {
    use secrecy::ExposeSecret;
    use serde_json::{Value, json};
    use tablepro_core::TlsMode;
    use tablepro_records::envelope::SecretKind;
    use tablepro_storage::TeamLibraryItem;
    use tablepro_sync::adapters::library::team_connection;
    use tablepro_sync::api::team_encryption::{TeamAccess, TeamEncryption};
    use tablepro_sync_host::team_library::published;

    use super::*;
    use crate::library::{ConnectionRecord, OracleEncryptionTag, OracleLoginRecord, OracleRoleTag};
    use crate::library_contents::library_connection_form;
    use crate::library_details::{CloudflareAuthTag, CloudflareTunnelRecord, SocksProxyRecord};

    fn wire(n: u128) -> String {
        team_id(TeamId(Uuid::from_u128(n)))
    }

    #[test]
    fn a_team_is_its_scope_name_and_anything_else_is_refused() {
        let id = wire(0x0191_0000_0000_7000_8000_0000_0000_00AA);

        assert_eq!(
            team(&id).unwrap(),
            TeamId(Uuid::from_u128(0x0191_0000_0000_7000_8000_0000_0000_00AA))
        );
        for bad in ["personal", "history", "team_x", ""] {
            assert_eq!(team(bad).unwrap_err().code(), "sync.team_library.malformed");
        }
    }

    #[test]
    fn a_saved_query_takes_ids_in_either_case_and_an_empty_reference_names_nothing() {
        let id = Uuid::from_u128(7);
        let parsed = query(TeamQueryArg {
            id: id.hyphenated().to_string().to_uppercase(),
            name: "Revenue".to_owned(),
            query: "select 1".to_owned(),
            keyword: None,
            folder_id: Some(String::new()),
            connection_id: Some(Uuid::from_u128(8).to_string()),
            sort_order: 3,
        })
        .unwrap();

        assert_eq!(parsed.id, id);
        assert_eq!(parsed.folder, None);
        assert_eq!(parsed.connection, Some(Uuid::from_u128(8)));
    }

    fn record(id: &str) -> LibraryConnectionRecord {
        let saved = team_connection(
            Uuid::from_u128(1),
            &json!({"name": "Shop", "host": "db", "port": 5432, "database": "shop", "username": "app",
                "type": "PostgreSQL"}),
            DriverNames::Mac,
        );
        let mut record = LibraryConnectionRecord::from(&saved);
        id.clone_into(&mut record.connection.id);
        record
    }

    // A published connection goes as the bundle the Mac writes, and one whose id is not a UUID is refused.
    #[test]
    fn a_published_connection_goes_as_the_mac_s_bundle_and_a_bad_id_is_refused() {
        let id = Uuid::from_u128(1).hyphenated().to_string().to_uppercase();

        let published = published(&saved(record(&id)).unwrap(), DriverNames::Mac, &[]);
        let refused = saved(record("not a uuid"));

        assert_eq!(published.id, Uuid::from_u128(1));
        assert_eq!(published.secrets, TeamSecrets::Keep);
        assert_eq!(
            published.settings,
            json!({"name": "Shop", "host": "db", "port": 5432, "database": "shop", "username": "app",
                "type": "PostgreSQL"})
        );
        assert_eq!(refused.unwrap_err().code(), "sync.team_library.malformed");
    }

    // The Mac shares an Oracle connection with its service among the plugin's fields, and an edit here writes it there.
    #[test]
    fn a_shared_oracle_row_opens_the_mac_s_service_and_an_edit_moves_it_to_a_sid() {
        let settings = |database: &str, fields: Value| {
            json!({"name": "Orders", "host": "db", "port": 1521, "database": database, "username": "app",
                "type": "Oracle", "additionalFields": fields})
        };
        let shared = team_connection(
            Uuid::from_u128(1),
            &settings(
                "",
                json!({"oracleServiceName": "ORDERS", "oracleNetworkEncryption": "required"}),
            ),
            DriverNames::Core,
        );
        let record = LibraryConnectionRecord::from(&shared);

        let form = library_connection_form(record.clone());
        let edited = LibraryConnectionRecord {
            connection: ConnectionRecord {
                database: "ORCL".to_owned(),
                oracle: Some(OracleLoginRecord {
                    names_sid: true,
                    role: OracleRoleTag::SysDba,
                    encryption: OracleEncryptionTag::Rejected,
                }),
                ..form.clone()
            },
            ..record.clone()
        };

        assert_eq!(
            (record.connection.database.as_str(), record.connection.oracle),
            ("", None)
        );
        assert_eq!(form.database, "ORDERS");
        assert_eq!(
            form.oracle,
            Some(OracleLoginRecord {
                names_sid: false,
                role: OracleRoleTag::Normal,
                encryption: OracleEncryptionTag::Required,
            })
        );
        assert_eq!(
            published(&saved(edited).unwrap(), DriverNames::Core, &[]).settings,
            settings(
                "ORCL",
                json!({"oracleConnectionType": "sid", "oracleSID": "ORCL", "oracleServiceName": "ORDERS",
                    "oracleRole": "sysdba", "oracleNetworkEncryption": "rejected"})
            )
        );
    }

    // A shared DuckDB row names the database an iPhone opens and, beside it, the file a Mac and this app open.
    #[test]
    fn a_shared_duckdb_row_keeps_both_its_files_through_a_rename_and_moves_both_to_another() {
        let id = Uuid::from_u128(1);
        let settings = |name: &str, recorded: &str, file: &str| {
            json!({"name": name, "host": "localhost", "port": 0, "database": recorded, "username": "", "type": "DuckDB",
                "additionalFields": {"duckdbFilePath": file}})
        };
        let shared = team_connection(
            id,
            &settings("Sales", "/var/mobile/sales.duckdb", "/srv/sales.duckdb"),
            DriverNames::Core,
        );
        let edited = |change: fn(&mut crate::library::ConnectionRecord)| {
            let mut record = LibraryConnectionRecord::from(&shared);
            change(&mut record.connection);
            published(&saved(record).unwrap(), DriverNames::Core, &[]).settings
        };

        assert_eq!(shared.database, "/srv/sales.duckdb");
        assert_eq!(
            edited(|record| "Store".clone_into(&mut record.name)),
            settings("Store", "/var/mobile/sales.duckdb", "/srv/sales.duckdb")
        );
        assert_eq!(
            edited(|record| "/srv/other.duckdb".clone_into(&mut record.database)),
            settings("Sales", "/srv/other.duckdb", "/srv/other.duckdb")
        );
    }

    // The team's secrets are sealed for the server the row names, so a rename has to leave each member of it alone.
    #[test]
    fn a_shared_libsql_row_keeps_its_server_through_a_rename_and_an_edit_moves_the_url() {
        let row = |name: &str| {
            json!({"name": name, "host": "localhost", "port": 0, "database": "", "username": "", "type": "Turso",
                "additionalFields": {"databaseUrl": "libsql://shop-ada.turso.io"}})
        };
        let shared = team_connection(Uuid::from_u128(1), &row("Shop"), DriverNames::Core);
        let edited = |change: fn(&mut crate::library::ConnectionRecord)| {
            let mut record = LibraryConnectionRecord::from(&shared);
            change(&mut record.connection);
            published(&saved(record).unwrap(), DriverNames::Core, &[]).settings
        };

        let moved = edited(|record| "db.example.com".clone_into(&mut record.host));

        assert_eq!(edited(|record| "Store".clone_into(&mut record.name)), row("Store"));
        assert_eq!(
            moved["additionalFields"],
            json!({"databaseUrl": "https://db.example.com"})
        );
        assert_eq!(moved["type"], json!("Turso"));
    }

    #[test]
    fn a_tunnel_on_a_shared_plain_libsql_row_takes_its_url_from_the_team_and_gives_it_back() {
        let shared = team_connection(
            Uuid::from_u128(1),
            &json!({"name": "Shop", "host": "localhost", "port": 0, "database": "", "username": "", "type": "libSQL",
                "additionalFields": {"databaseUrl": "http://db.example.com:8080"}}),
            DriverNames::Core,
        );
        let tunnelled = team_connection(
            Uuid::from_u128(2),
            &json!({"name": "Orders", "host": "db", "port": 5432, "database": "orders", "username": "ro",
                "type": "PostgreSQL", "sshConfig": {"enabled": true, "host": "bastion", "username": "ops",
                "authMethod": "Password", "privateKeyPath": "", "agentSocketPath": ""},
                "tunnelCommand": {"method": "kubectl", "kubernetesResource": "svc/db"}}),
            DriverNames::Core,
        );
        let from = LibraryConnectionRecord::from(&tunnelled);
        let (ssh, command) = (from.connection.ssh, from.device.tunnel_command);
        assert!(ssh.is_some() && command.is_some());
        let turned_on: [&dyn Fn(&mut LibraryConnectionRecord); 4] = [
            &|record| record.connection.ssh.clone_from(&ssh),
            &|record| record.device.tunnel_command.clone_from(&command),
            &|record| {
                record.device.socks_proxy = Some(SocksProxyRecord {
                    host: "127.0.0.1".to_owned(),
                    port: 1080,
                    username: String::new(),
                });
            },
            &|record| {
                record.device.cloudflare_tunnel = Some(CloudflareTunnelRecord {
                    access_hostname: "db.example.com".to_owned(),
                    local_port: None,
                    auth_method: CloudflareAuthTag::BrowserSso,
                    expose_to_lan: false,
                    binary_path: String::new(),
                });
            },
        ];
        let settings = |saved: &SavedConnection| published(saved, DriverNames::Core, &[]).settings;

        for (kind, turn_on) in turned_on.into_iter().enumerate() {
            let mut record = LibraryConnectionRecord::from(&shared);
            turn_on(&mut record);
            let on = saved(record).unwrap();
            let mut record = LibraryConnectionRecord::from(&on);
            record.connection.ssh = None;
            record.device.tunnel_command = None;
            record.device.socks_proxy = None;
            record.device.cloudflare_tunnel = None;
            let off = saved(record).unwrap();

            assert_eq!(
                (on.host.as_str(), on.port, on.tls.mode),
                ("db.example.com", 8080, TlsMode::Disable),
                "{kind}"
            );
            assert_eq!(settings(&on)["additionalFields"].get("databaseUrl"), None, "{kind}");
            assert_eq!(
                settings(&off)["additionalFields"],
                json!({"databaseUrl": "http://db.example.com:8080"}),
                "{kind}"
            );
        }
    }

    // The app sends the record back whole, with network options it shows nowhere.
    #[test]
    fn a_shared_mongodb_row_keeps_its_fields_through_a_rename_and_an_edit_moves_its_list() {
        let row = |name: &str, hosts: &str| {
            json!({"name": name, "host": "a", "port": 27017, "database": "", "username": "app", "type": "MongoDB",
                "additionalFields": {"mongoHosts": hosts, "mongoAuthSource": "users"}})
        };
        let shared = team_connection(Uuid::from_u128(1), &row("Shop", "a:27017,b:27018"), DriverNames::Core);
        let edited = |change: fn(&mut crate::library::ConnectionRecord)| {
            let mut record = LibraryConnectionRecord::from(&shared);
            change(&mut record.connection);
            saved(record).unwrap()
        };
        let settings = |saved: &SavedConnection| published(saved, DriverNames::Core, &[]).settings;

        let renamed = edited(|record| "Store".clone_into(&mut record.name));
        let moved = edited(|record| "c".clone_into(&mut record.host));

        assert_eq!(renamed.options, shared.options);
        assert_eq!(settings(&renamed), row("Store", "a:27017,b:27018"));
        assert_eq!(
            settings(&moved)["additionalFields"]["mongoHosts"],
            json!("c:27017,b:27018")
        );
    }

    #[test]
    fn the_server_a_team_copy_opens_is_the_one_a_connect_dials() {
        let server = |kind: &str, fields: Value| {
            let copy = json!({"name": "Shop", "host": "db.example.com", "port": 9092, "database": "", "username": "app",
                "type": kind, "additionalFields": fields});
            team_copy_server(copy.to_string()).unwrap()
        };

        let mongo = server("MongoDB", json!({"mongoUseSrv": "true", "mongoAuthSource": "users"}));
        let plain = server("Kafka", json!({"kafkaSecurityProtocol": "PLAINTEXT"}));
        let scram = server(
            "Kafka",
            json!({"kafkaSecurityProtocol": "SASL_SSL", "kafkaSaslMechanism": "SCRAM-SHA-512"}),
        );

        assert_eq!(
            (mongo.dns_seed_list, mongo.tls_mode, mongo.auth_database.as_deref()),
            (true, TlsModeTag::Require, Some("users"))
        );
        assert_eq!((plain.tls_mode, plain.username.as_str()), (TlsModeTag::Disable, ""));
        assert_eq!(scram.tls_mode, TlsModeTag::VerifyFull);
        assert_eq!(scram.refused_sign_in.as_deref(), Some("config.kafka_scram_unsupported"));
        assert_eq!(
            team_copy_server("[]".to_owned()).unwrap_err().code(),
            "sync.team_library.malformed"
        );
    }

    #[test]
    fn a_shared_mariadb_row_opens_on_mysql_and_stays_mariadb_through_an_edit() {
        let row = |host: &str| {
            json!({"name": "Shop", "host": host, "port": 3306, "database": "shop", "username": "app",
                "type": "MariaDB"})
        };
        let shared = team_connection(Uuid::from_u128(1), &row("db"), DriverNames::Core);
        let mut record = LibraryConnectionRecord::from(&shared);
        "db2".clone_into(&mut record.connection.host);

        let moved = saved(record).unwrap();

        assert_eq!(
            (shared.driver_id.as_str(), moved.driver_id.as_str()),
            ("mysql", "mysql")
        );
        assert_eq!(published(&moved, DriverNames::Core, &[]).settings, row("db2"));
    }

    // The app gets the core's one list for a shared row: a key-less tunnel's agent and default keys, and a SQLite file.
    #[cfg(feature = "engines")]
    #[test]
    fn a_shared_row_s_uses_of_this_device_cross_the_boundary() {
        let registry = crate::drivers::registry();
        let tunneled = team_connection(
            Uuid::from_u128(1),
            &json!({"name": "Orders", "host": "db", "port": 5432, "database": "orders", "username": "ro",
                "type": "PostgreSQL", "sshConfig": {"enabled": true, "host": "bastion", "username": "ops",
                "authMethod": "Private Key", "privateKeyPath": "", "agentSocketPath": ""}}),
            DriverNames::Core,
        );
        let mut file = LibraryConnectionRecord::from(&team_connection(
            Uuid::from_u128(2),
            &json!({"name": "Local", "host": "", "port": 0, "database": "/data/app.sqlite", "username": "",
                "type": "SQLite"}),
            DriverNames::Core,
        ));

        assert_eq!(
            local_uses(LibraryConnectionRecord::from(&tunneled), None, &registry).unwrap(),
            [
                LocalUseInfo::SshAgent {
                    host: "bastion".to_owned(),
                    port: 22
                },
                LocalUseInfo::SshDefaultKeys {
                    host: "bastion".to_owned(),
                    port: 22
                },
            ]
        );
        let opened = [LocalUseInfo::File {
            path: "/data/app.sqlite".to_owned(),
        }];
        assert_eq!(local_uses(file.clone(), None, &registry).unwrap(), opened);
        assert_eq!(
            local_uses(file.clone(), Some(true), &DriverRegistry::new()).unwrap(),
            opened
        );
        "not a uuid".clone_into(&mut file.connection.id);
        assert!(local_uses(file, None, &registry).is_err());
    }

    // Two copies that differ only in what the secret is not sealed for share a destination.
    #[test]
    fn a_copy_s_destination_names_what_its_secrets_are_sealed_for_and_nothing_else() {
        let copy = |port: u16, name: &str, tls: &str| {
            json!({"name": name, "host": "db", "port": port, "database": "shop", "username": "app",
                "type": "PostgreSQL", "color": "red", "sslConfig": {"mode": tls}})
            .to_string()
        };

        let shown = team_copy_destination(copy(5432, "Shop", "Required")).unwrap();

        assert_eq!(team_copy_destination(copy(5432, "Renamed", "Required")).unwrap(), shown);
        assert_ne!(team_copy_destination(copy(6432, "Shop", "Required")).unwrap(), shown);
        assert_ne!(team_copy_destination(copy(5432, "Shop", "Disabled")).unwrap(), shown);
        assert_eq!(
            team_copy_destination("[]".to_owned()).unwrap_err().code(),
            "sync.team_library.malformed"
        );
    }

    #[test]
    fn a_member_no_team_copy_uses_and_text_that_is_no_json_are_not_read() {
        assert!(team_copy_reads("/host".to_owned(), "\"db\"".to_owned()));
        assert!(!team_copy_reads("/sshProfileId".to_owned(), "\"x\"".to_owned()));
        assert!(!team_copy_reads("/host".to_owned(), "db".to_owned()));
    }

    // A team's connection reads as a library connection; a folder or a query carries none.
    #[test]
    fn a_connection_item_reads_as_a_library_connection_and_a_query_as_none() {
        let fields = json!({"name": "Shop", "host": "db", "port": 5432, "database": "shop", "username": "app",
            "type": "PostgreSQL"});
        let item = |kind, id: &str| TeamItem {
            item: TeamLibraryItem {
                kind,
                id: id.to_owned(),
                fields: fields.clone(),
            },
            updated_by: None,
            updated_at_ms: None,
        };
        let id = Uuid::from_u128(1).hyphenated().to_string().to_uppercase();

        let connection = item_info(item(TeamLibraryKind::Connection, &id), DriverNames::Mac);
        let query = item_info(item(TeamLibraryKind::Query, "Q1"), DriverNames::Mac);

        let record = connection.connection.expect("a connection");
        assert_eq!(record.connection.name, "Shop");
        assert_eq!(record.connection.port, 5432);
        assert!(query.connection.is_none());
    }

    // A copy whose tunnel names an option where a host goes reads as no connection, as the Mac refuses one.
    #[test]
    fn a_copy_whose_tunnel_host_is_an_option_reads_as_no_connection() {
        let fields = json!({"name": "Shop", "host": "db", "port": 5432, "database": "shop", "username": "app",
            "type": "PostgreSQL", "sshConfig": {"enabled": true, "host": "-oProxyCommand=touch /tmp/x",
            "username": "ops", "authMethod": "SSH Agent", "privateKeyPath": "", "agentSocketPath": ""}});
        let item = TeamItem {
            item: TeamLibraryItem {
                kind: TeamLibraryKind::Connection,
                id: Uuid::from_u128(1).hyphenated().to_string(),
                fields,
            },
            updated_by: None,
            updated_at_ms: None,
        };

        assert!(item_info(item, DriverNames::Mac).connection.is_none());
    }

    #[test]
    fn an_import_keeps_each_edit_s_facade_base_and_a_base_without_a_version_is_refused() {
        let item = TeamLibraryItemRef {
            kind: TeamLibraryKindTag::Query,
            id: "Q1".to_owned(),
        };
        let edit = |base_version, base_fields_json: Option<&str>| TeamImportedEditArg {
            item: item.clone(),
            base_version,
            base_fields_json: base_fields_json.map(str::to_owned),
            fields_json: None,
            moved: false,
        };
        let arg = TeamLibraryImportArg {
            team_id: wire(5),
            edits: vec![edit(Some(4), Some(r#"{"name":"Q"}"#))],
            published: vec![item.clone()],
            declined: Vec::new(),
        };

        let imported = import(arg).unwrap();

        assert_eq!(
            imported.edits[0].base,
            Some(FacadeBase {
                version: 4,
                fields: Some(json!({"name": "Q"})),
            })
        );
        assert_eq!(imported.edits[0].fields, None);
        assert_eq!(imported.published[0].id, "Q1");
        assert!(imported_edit(edit(None, Some("{}"))).is_err());
    }

    #[test]
    fn a_team_crosses_the_boundary_with_its_role_and_items_as_json_text() {
        let info = team_info(
            TeamLibraryTeam {
                team: TeamId(Uuid::from_u128(5)),
                vault_of: None,
                vault_name: None,
                name: Some("Acme".to_owned()),
                role: Some(Role::Editor),
                writable: true,
                syncs_passwords: true,
                encryption: Some(TeamEncryption::Sealed),
                access: Some(TeamAccess::RotationDue),
                unreadable_items: 2,
                waiting_items: 3,
                items: vec![TeamItem {
                    item: TeamLibraryItem {
                        kind: TeamLibraryKind::Folder,
                        id: "F1".to_owned(),
                        fields: json!({"name": "Shared"}),
                    },
                    updated_by: Some("Ada".to_owned()),
                    updated_at_ms: Some(1_700_000_000_000),
                }],
            },
            DriverNames::Mac,
        );

        assert_eq!(info.team_id, wire(5));
        assert_eq!(info.role, Some(TeamRoleTag::Editor));
        assert_eq!(info.encryption, Some(TeamEncryptionTag::Sealed));
        assert_eq!(info.access, Some(TeamAccessTag::RotationDue));
        assert_eq!(info.unreadable_items, 2);
        assert_eq!(info.waiting_items, 3);
        assert_eq!(info.items[0].kind, TeamLibraryKindTag::Folder);
        assert_eq!(info.items[0].updated_by.as_deref(), Some("Ada"));
        assert_eq!(info.items[0].updated_at_ms, Some(1_700_000_000_000));
        assert_eq!(
            serde_json::from_str::<Value>(&info.items[0].fields_json).unwrap(),
            json!({"name": "Shared"})
        );
    }

    // An edit's secrets cross by their 0056 names; a name no team envelope holds is refused, and each goes back by name.
    #[test]
    fn an_edit_s_secret_kinds_are_the_envelope_table_s_and_anything_else_is_refused() {
        let change = |kind: &str| TeamSecretChangeArg {
            kind: kind.to_owned(),
            value: Some(SecretString::from("x".to_owned())),
        };

        let TeamSecrets::Edit { set, .. } = team_secret_edit(vec![change("ssh_key_passphrase")]).unwrap() else {
            panic!("an edit");
        };
        let back = team_secret_arg(set[0].clone());

        assert_eq!(set[0].kind, SecretKind::SshKeyPassphrase);
        assert_eq!(
            (back.kind.as_str(), back.value.expose_secret()),
            ("ssh_key_passphrase", "x")
        );
        for bad in ["ai_key.openai", "plugin.token", "token", ""] {
            assert_eq!(
                team_secret_edit(vec![change(bad)]).unwrap_err().code(),
                "sync.team_library.malformed"
            );
        }
    }

    // A field the person left alone is not named, so the team's envelope stays; only a set or a cleared one changes.
    #[test]
    fn an_edit_names_only_what_the_person_set_or_cleared() {
        let change = |kind: &str, value: Option<&str>| TeamSecretChangeArg {
            kind: kind.to_owned(),
            value: value.map(|value| SecretString::from(value.to_owned())),
        };

        let edit = team_secret_edit(vec![
            change("password", Some("typed")),
            change("ssh_password", None),
            change("ssh_totp_secret", Some("")),
        ])
        .unwrap();
        let untouched = team_secret_edit(Vec::new()).unwrap();

        assert_eq!(
            edit,
            TeamSecrets::Edit {
                set: vec![TeamSecret {
                    kind: SecretKind::Password,
                    value: SecretString::from("typed".to_owned()),
                }],
                cleared: vec![SecretKind::SshPassword, SecretKind::SshTotpSecret],
            }
        );
        assert_eq!(
            untouched,
            TeamSecrets::Edit {
                set: Vec::new(),
                cleared: Vec::new(),
            }
        );
    }

    #[test]
    fn a_publish_names_why_it_left_the_secrets_out_by_code() {
        let info = publish_info(TeamPublish {
            edits: 1,
            secrets_left_out: Some(tablepro_sync::api::team_library::SecretsLeftOut::PasswordsOff),
            ..TeamPublish::default()
        });

        assert_eq!(info.edits, 1);
        assert_eq!(
            info.secrets_left_out.as_deref(),
            Some("sync.team_library.passwords_off")
        );
        assert_eq!(publish_info(TeamPublish::default()).secrets_left_out, None);
    }
}
