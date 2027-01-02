use std::path::PathBuf;
use std::sync::Arc;

use secrecy::SecretString;
use tablepro_core::credentials::{SecretKind, SecretVault};
use tablepro_core::{DriverError, SafeModeLevel};
use tablepro_session::runtime::Tasks;
use tablepro_storage::{
    ConnectionColor, ConnectionGroup, ConnectionGroupName, ConnectionList, ConnectionProject, ConnectionProjectName,
    ConnectionStore, ConnectionTag, ConnectionTagName, SavedConnection, SshJumpHost, StorageError, shown_name,
};
use uuid::Uuid;

use crate::drivers::AuthModeTag;
use crate::error::CoreError;
use crate::export::write_whole_file;
use crate::host::SecretDeleter;
use crate::runtime::on_runtime;

mod convert;
mod form;
mod secrets;
mod ssh;

pub(crate) use form::{apply, blank, library_icon, refuse_moved_file, stored_tls, tls_config};
pub(crate) use secrets::{deleting, keep_proved_secrets};
pub(crate) use ssh::{saved_ssh, ssh_settings, stored_ssh};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TlsModeTag {
    Disable,
    Prefer,
    Require,
    VerifyCa,
    VerifyFull,
    Strict,
}

// The macOS levels, weakest first; an app that offers fewer shows the one `safe_mode_enforced` gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SafeModeTag {
    Silent,
    Alert,
    AlertFull,
    SafeMode,
    SafeModeFull,
    ReadOnly,
}

// The level a session runs for one stored: rounded up, never down, to Silent, Alert or Read-Only.
#[uniffi::export]
pub fn safe_mode_enforced(level: SafeModeTag) -> SafeModeTag {
    SafeModeLevel::from(level).enforced().into()
}

// What the AI assistant may send from the connection (core AiPolicy).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AiPolicyTag {
    Ask,
    Allow,
    Never,
    // The app's own default decides; an app without one asks.
    AppDefault,
}

// What MCP clients and the tablepro command may do with the connection (core ExternalAccess).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ExternalAccessTag {
    Blocked,
    ReadOnly,
    ReadWrite,
}

// How an Oracle connection names its database, what it signs in as and how it is encrypted without TLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct OracleLoginRecord {
    // The database is a SID, not a service name.
    pub names_sid: bool,
    pub role: OracleRoleTag,
    pub encryption: OracleEncryptionTag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum OracleRoleTag {
    Normal,
    SysDba,
    SysOper,
}

// Oracle's own network encryption, in the levels SQLNET.ENCRYPTION_CLIENT has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum OracleEncryptionTag {
    Accepted,
    Requested,
    Required,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TlsSettings {
    pub mode: TlsModeTag,
    pub ca_file: Option<String>,
    pub client_certificate: Option<String>,
    pub client_key: Option<String>,
    pub server_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SshAuthTag {
    Agent,
    PrivateKey { path: Option<String>, has_passphrase: bool },
    Password,
    KeyboardInteractive,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SshSettings {
    pub host: String,
    pub port: Option<u16>,
    pub username: Option<String>,
    pub jump_hosts: Vec<SshJumpHostRecord>,
    pub auth: SshAuthTag,
    // Always set on a record read back. Off keeps the settings. A save that leaves it out turns the tunnel on.
    #[uniffi(default = None)]
    pub enabled: Option<bool>,
    // Always set on a record read back; a save that leaves it out keeps the stored ones.
    #[uniffi(default = None)]
    pub options: Option<SshOptionsRecord>,
}

// A hop typed as text has no id, auth or key; a save keeps those of a stored hop that goes to the same place.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SshJumpHostRecord {
    pub id: Option<String>,
    pub host: String,
    pub port: Option<u16>,
    pub username: Option<String>,
    // None tries what OpenSSH's own configuration says.
    pub auth: Option<SshJumpAuthTag>,
    pub key_path: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SshJumpAuthTag {
    Agent,
    PrivateKey,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SshOptionsRecord {
    // A key file kept while auth is not a key; a key auth carries its own path.
    pub kept_key_path: Option<String>,
    // None is the agent SSH_AUTH_SOCK names.
    pub agent_socket: Option<String>,
    pub totp: SshTotpRecord,
    // A database file on the SSH host, as typed; None forwards a port.
    pub remote_file_path: Option<String>,
    pub remote_file_access: RemoteFileAccessTag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SshTotpRecord {
    pub mode: SshTotpModeTag,
    pub algorithm: SshTotpAlgorithmTag,
    pub digits: u32,
    pub period: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SshTotpModeTag {
    Off,
    AutoGenerate,
    PromptAtConnect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SshTotpAlgorithmTag {
    Sha1,
    Sha256,
    Sha512,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RemoteFileAccessTag {
    ReadOnlyCopy,
    OnServer,
}

// The icon a group or a connection shows in place of its default one. Only the Apple apps draw a symbol.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum LibraryIconRecord {
    // One of the ids ConnectionIcon names.
    Named { id: String },
    // An SF Symbol name.
    Symbol { name: String },
}

// A saved connection as the form edits it. Fields the form does not show keep their stored values on save.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ConnectionRecord {
    // Empty for a connection not saved yet.
    pub id: String,
    pub name: String,
    pub driver_id: String,
    pub host: String,
    pub port: u16,
    // The database name, or for a file engine the file's path.
    pub database: String,
    pub username: String,
    // How it signs in. In a library's contents only what the entry itself stores, since the details of a SQL Server
    // connection can name another mode; library_connection_form reads both.
    pub auth_mode: AuthModeTag,
    pub tls: TlsSettings,
    pub ssh: Option<SshSettings>,
    pub safe_mode: SafeModeTag,
    pub query_timeout_secs: Option<u32>,
    pub color: Option<String>,
    pub group_id: Option<String>,
    pub last_opened_ms: Option<i64>,
    // A save keeps the stored tags, which change through tag_connections; a library write stores these.
    pub tags: Vec<String>,
    // Always set on a record read back; None on a save keeps the stored policy, Ask for a new connection.
    #[uniffi(default = None)]
    pub ai_policy: Option<AiPolicyTag>,
    // Always set on a record read back; None on a save keeps the stored level, Read Only for a new connection.
    #[uniffi(default = None)]
    pub external_access: Option<ExternalAccessTag>,
    // Read back, the project it shows in: its top-level group's when grouped. On a save it places a connection
    // with no group, and None keeps the stored one.
    #[uniffi(default = None)]
    pub project_id: Option<String>,
    // None on a save keeps the stored icon.
    #[uniffi(default = None)]
    pub icon: Option<LibraryIconRecord>,
    // The place among its group's connections. A save keeps the stored place; a library write stores this one.
    #[uniffi(default = 0)]
    pub order: u32,
    // Kept on this device and off every sync. None on a save keeps the stored flag, off for a new connection; read back
    // as None, so a record saved again never undoes a change made since, and `LibrarySnapshot::local_only` lists them.
    #[uniffi(default = None)]
    pub local_only: Option<bool>,
    // How long the whole connect may take, 1 to 600 seconds; None for the core's own bounds. A save writes it as given.
    #[uniffi(default = None)]
    pub connect_timeout_secs: Option<u32>,
    // Whether SQL on the connection may reach files outside its database. None on a record read back where the engine
    // has no such choice, and on a save to keep the stored one, off for a new connection.
    #[uniffi(default = None)]
    pub allows_file_access: Option<bool>,
    // The file an edit was filled with: a save still on it keeps the one the connection opens by then. None on a read.
    #[uniffi(default = None)]
    pub edited_from: Option<String>,
    // Set on a record read back for Oracle alone, except in a library's contents, whose details carry it. None on a
    // save keeps the stored one.
    #[uniffi(default = None)]
    pub oracle: Option<OracleLoginRecord>,
    // The engine the record names when it opens with another engine's driver, such as "MariaDB" on "mysql". None on a
    // save keeps the stored one while the driver stays the same.
    #[uniffi(default = None)]
    pub recorded_type: Option<String>,
}

// Each secret as the form holds it: None keeps what is stored, an empty string is stored as one.
#[derive(Clone, Default, uniffi::Record)]
pub struct ConnectionSecrets {
    pub database_password: Option<SecretString>,
    pub ssh_password: Option<SecretString>,
    pub ssh_passphrase: Option<SecretString>,
}

impl ConnectionSecrets {
    pub(crate) fn into_typed(self) -> Vec<(SecretKind, SecretString)> {
        [
            (SecretKind::DatabasePassword, self.database_password),
            (SecretKind::SshPassword, self.ssh_password),
            (SecretKind::SshPassphrase, self.ssh_passphrase),
        ]
        .into_iter()
        .filter_map(|(kind, secret)| secret.map(|secret| (kind, secret)))
        .collect()
    }
}

impl std::fmt::Debug for ConnectionSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionSecrets")
            .field("database_password", &self.database_password.as_ref().map(|_| Redacted))
            .field("ssh_password", &self.ssh_password.as_ref().map(|_| Redacted))
            .field("ssh_passphrase", &self.ssh_passphrase.as_ref().map(|_| Redacted))
            .finish()
    }
}

// Stands in for a secret in Debug output, so a log line or a panic message never carries one.
pub(crate) struct Redacted;

impl std::fmt::Debug for Redacted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GroupRecord {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub order: u32,
    pub color: Option<String>,
    // The project it shows in, which its top-level group names.
    pub project_id: Option<String>,
    #[uniffi(default = None)]
    pub icon: Option<LibraryIconRecord>,
}

// All connections is no project and has no record (core ADR 0067).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProjectRecord {
    pub id: String,
    pub name: String,
    pub order: u32,
    pub color: Option<String>,
    #[uniffi(default = None)]
    pub icon: Option<LibraryIconRecord>,
}

// A label several connections share; they name it by id, so a rename or a new colour reaches all of them.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TagRecord {
    pub id: String,
    pub name: String,
    // None for a tag with no colour.
    pub color: Option<String>,
    // One of the tags macOS starts every library with.
    #[uniffi(default = false)]
    pub is_preset: bool,
}

// Every list is in the library's own order: connections and groups by position, tags as they were made.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LibrarySnapshot {
    pub connections: Vec<ConnectionRecord>,
    pub groups: Vec<GroupRecord>,
    pub favorites: Vec<String>,
    pub recent: Vec<String>,
    pub tags: Vec<TagRecord>,
    // Every project in its order, whatever the scope.
    pub projects: Vec<ProjectRecord>,
    // The project the lists are narrowed to; None for all connections, also when the id asked for names no project.
    pub scope: Option<String>,
    // The listed connections kept on this device, off every sync.
    pub local_only: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportSummary {
    pub added: u32,
    pub updated: u32,
    // The saved connections the file wrote, added or updated, once each in file order (core 0057).
    pub connection_ids: Vec<String>,
}

const RECENT_LIMIT: usize = 8;

// Held by every write that can change or drop a connection, and by a connect keeping the secret it logged in with.
pub(crate) type LibraryWrites = Arc<tokio::sync::Mutex<()>>;

#[derive(uniffi::Object)]
pub struct ConnectionLibrary {
    store: ConnectionStore,
    secrets: Arc<dyn SecretVault>,
    deleter: Arc<dyn SecretDeleter>,
    tasks: Tasks,
    writes: LibraryWrites,
}

impl ConnectionLibrary {
    pub(crate) fn new(
        store: ConnectionStore,
        secrets: Arc<dyn SecretVault>,
        deleter: Arc<dyn SecretDeleter>,
        tasks: Tasks,
        writes: LibraryWrites,
    ) -> Self {
        Self {
            store,
            secrets,
            deleter,
            tasks,
            writes,
        }
    }

    pub(crate) async fn hold_writes(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.writes.lock().await
    }

    // A read that fails now still gives the record, with the project it stores.
    async fn shown(&self, saved: SavedConnection) -> ConnectionRecord {
        let entry = saved.clone();
        match self.blocking(move |store| Ok(shown_project(store, &entry))).await {
            Ok(project) => ConnectionRecord::shown(&saved, project),
            Err(_) => ConnectionRecord::from(&saved),
        }
    }

    pub(crate) async fn blocking<T, F>(&self, work: F) -> Result<T, CoreError>
    where
        T: Send + 'static,
        F: FnOnce(&ConnectionStore) -> Result<T, CoreError> + Send + 'static,
    {
        let store = self.store.clone();
        let tasks = self.tasks.clone();
        on_runtime(&self.tasks, async move {
            tasks
                .spawn_blocking_task(move || work(&store))
                .await
                .map_err(|failure| CoreError::failed("ffi.panicked", failure.to_string()))?
        })
        .await
    }
}

#[uniffi::export]
impl ConnectionLibrary {
    // The whole library, which a reader by id uses whatever project the app shows.
    pub async fn snapshot(&self) -> Result<LibrarySnapshot, CoreError> {
        self.blocking(|store| Ok(snapshot_of(&store.list_blocking()?, None)))
            .await
    }

    // What one project shows: its connections, groups, favourites and its own recent ones. None, and an id no
    // project holds, give the whole library.
    pub async fn snapshot_in(&self, project_id: Option<String>) -> Result<LibrarySnapshot, CoreError> {
        let project = optional_id(project_id.as_deref())?;
        self.blocking(move |store| Ok(snapshot_of(&store.list_blocking()?, project)))
            .await
    }

    // Creates the connection when its id is empty or unknown, and stores the secrets the form holds.
    pub async fn save(
        &self,
        record: ConnectionRecord,
        secrets: ConnectionSecrets,
    ) -> Result<ConnectionRecord, CoreError> {
        let name = shown_name(&record.name);
        if name.is_empty() {
            return Err(CoreError::failed("library.name_required", "a connection needs a name"));
        }
        let group_id = optional_id(record.group_id.as_deref())?;
        let project_id = optional_id(record.project_id.as_deref())?;
        let id = match record.id.trim() {
            "" => None,
            id => Some(parse_id(id)?),
        };
        let tls = tls_config(&record.tls)?;
        let icon = record.icon.as_ref().map(library_icon).transpose()?;
        let typed = secrets.into_typed();
        let kinds = typed.iter().map(|(kind, _)| *kind).collect();
        let _held = self.hold_writes().await;
        // Read before anything is written, for a refused secret to put back.
        let mut previous = match id {
            Some(id) => self.held_values(id, kinds).await?,
            None => Vec::new(),
        };
        let dropped = match id {
            Some(id) => self.drop_password_of_other_kind(id, &record).await?,
            None => None,
        };
        let written = self
            .blocking(move |store| {
                // A snapshot files a connection whose group has not arrived at the top; saving that keeps its group.
                let list = store.list_blocking()?;
                let group_id = match id.and_then(|id| list.connections.iter().find(|saved| saved.id == id)) {
                    Some(stored) if list.group_of(stored) == group_id => stored.group_id,
                    _ => group_id,
                };
                if let Some(id) = id {
                    let mut before = None;
                    let updated = store.try_update_blocking(id, |saved| {
                        before = Some(saved.clone());
                        apply(&record, &tls, icon.clone(), name.clone(), group_id, saved)?;
                        if project_id.is_some() {
                            saved.project_id = project_id;
                        }
                        Ok(())
                    })?;
                    if let Some(updated) = updated {
                        let shown = shown_project(store, &updated);
                        return Ok((updated, before, shown));
                    }
                }
                // An entry this build cannot read keeps its id, and with it the secrets filed under it.
                let unreadable = store.list_blocking()?.unreadable;
                let fresh = id.filter(|id| !unreadable.contains(id));
                let mut created = blank(fresh.unwrap_or_else(Uuid::new_v4));
                apply(&record, &tls, icon, name, group_id, &mut created)?;
                created.project_id = project_id;
                store.upsert_blocking(created.clone())?;
                let listed = store
                    .list_blocking()?
                    .connections
                    .iter()
                    .find(|saved| saved.id == created.id)
                    .cloned()
                    .unwrap_or(created);
                let shown = shown_project(store, &listed);
                Ok((listed, None, shown))
            })
            .await;
        let (saved, before, shown) = match written {
            Ok(written) => written,
            Err(error) => {
                if let Some((entry, password)) = dropped {
                    self.return_password(entry, password).await;
                }
                return Err(error);
            }
        };
        if let Some((error, mut tried)) = self.store_secrets(&saved, typed).await? {
            if let Some((_, password)) = dropped {
                let kind = SecretKind::DatabasePassword;
                previous.retain(|(held, _)| *held != kind);
                previous.push((kind, Some(password)));
                tried.push(kind);
            }
            match before {
                Some(before) => self.put_back(before, previous, tried).await,
                // Every kind before the refused one went in.
                None => self.take_back(saved.id, tried.len() > 1).await,
            }
            return Err(error);
        }
        Ok(ConnectionRecord::shown(&saved, shown))
    }

    // Secrets go first, so a refused store leaves the connection listed to delete again, never a secret no entry names.
    pub async fn delete(&self, id: String) -> Result<(), CoreError> {
        let id = parse_id(&id)?;
        let _held = self.hold_writes().await;
        self.delete_secrets(vec![id]).await?;
        self.blocking(move |store| {
            store.remove_blocking(id)?;
            Ok(())
        })
        .await
    }

    // The app let go of what it keeps for `LibraryContents::deleted_elsewhere`. `over` is the digest it vouched for, and the
    // call fails over any other file; None from a host that tags nothing. A connection whose secrets the system's store
    // refused to delete stays listed, so the app tries again.
    pub async fn forget_deleted_elsewhere(&self, ids: Vec<String>, over: Option<String>) -> Result<(), CoreError> {
        let ids = parse_ids(&ids)?;
        let delete = self.secret_deleter();
        let _held = self.hold_writes().await;
        self.blocking(move |store| Ok(store.forget_deleted_elsewhere_blocking(&ids, over.as_deref(), delete)?))
            .await
    }

    pub async fn set_favorite(&self, id: String, favorite: bool) -> Result<(), CoreError> {
        let id = parse_id(&id)?;
        self.blocking(move |store| {
            if favorite {
                store.add_favorites_blocking(&[id], None)?;
            } else {
                store.remove_favorites_blocking(&[id])?;
            }
            Ok(())
        })
        .await
    }

    // Favourites already listed move, which is how a drag reorders them; the end when before is none.
    pub async fn add_favorites(&self, ids: Vec<String>, before: Option<String>) -> Result<(), CoreError> {
        let ids = parse_ids(&ids)?;
        let before = optional_id(before.as_deref())?;
        self.blocking(move |store| Ok(store.add_favorites_blocking(&ids, before)?))
            .await
    }

    pub async fn remove_favorites(&self, ids: Vec<String>) -> Result<(), CoreError> {
        let ids = parse_ids(&ids)?;
        self.blocking(move |store| Ok(store.remove_favorites_blocking(&ids)?))
            .await
    }

    pub async fn rename_connection(&self, id: String, name: String) -> Result<(), CoreError> {
        let id = parse_id(&id)?;
        let name = shown_name(&name);
        if name.is_empty() {
            return Err(CoreError::failed("library.name_required", "a connection needs a name"));
        }
        self.blocking(
            move |store| match store.update_blocking(id, |saved| saved.name = name)? {
                Some(_) => Ok(()),
                None => Err(StorageError::ConnectionNotFound { id }.into()),
            },
        )
        .await
    }

    pub async fn create_tag(&self, name: String, color: String) -> Result<TagRecord, CoreError> {
        let name = tag_name(&name)?;
        let color = tag_color(&color)?;
        self.blocking(move |store| Ok(TagRecord::from(&store.create_tag_blocking(name, color)?)))
            .await
    }

    // None leaves the tag with no colour, as macOS can hold one.
    pub async fn update_tag(&self, id: String, name: String, color: Option<String>) -> Result<(), CoreError> {
        let id = parse_id(&id)?;
        let name = tag_name(&name)?;
        let color = color.as_deref().map(tag_color).transpose()?;
        self.blocking(move |store| {
            let is_preset = store.tags_blocking()?.iter().any(|tag| tag.id == id && tag.is_preset);
            Ok(store.update_tag_blocking(ConnectionTag {
                id,
                name,
                color,
                is_preset,
            })?)
        })
        .await
    }

    // Takes the tag off every connection too.
    pub async fn delete_tag(&self, id: String) -> Result<(), CoreError> {
        let id = parse_id(&id)?;
        self.blocking(move |store| {
            store.delete_tag_blocking(id)?;
            Ok(())
        })
        .await
    }

    pub async fn tag_connections(&self, ids: Vec<String>, tag_id: String, tagged: bool) -> Result<(), CoreError> {
        let ids = parse_ids(&ids)?;
        let tag = parse_id(&tag_id)?;
        self.blocking(move |store| {
            if !store.tags_blocking()?.iter().any(|known| known.id == tag) {
                return Err(CoreError::failed("library.tag_not_found", format!("no tag {tag}")));
            }
            for id in ids {
                let changed = store.update_blocking(id, |saved| {
                    saved.tags.retain(|held| *held != tag);
                    if tagged {
                        saved.tags.push(tag);
                    }
                })?;
                if changed.is_none() {
                    return Err(StorageError::ConnectionNotFound { id }.into());
                }
            }
            Ok(())
        })
        .await
    }

    // Behind the writes' hold: a save whose secret is refused puts its connection back, flag and all.
    pub async fn set_local_only(&self, ids: Vec<String>, local_only: bool) -> Result<(), CoreError> {
        let ids = parse_ids(&ids)?;
        let _held = self.hold_writes().await;
        self.blocking(move |store| {
            for id in ids {
                if store
                    .update_blocking(id, |saved| saved.device.local_only = local_only)?
                    .is_none()
                {
                    return Err(StorageError::ConnectionNotFound { id }.into());
                }
            }
            Ok(())
        })
        .await
    }

    // Writes the choice alone, so an edit saved at the same moment keeps its other fields. None once the connection
    // opens another file than the one the person allowed.
    pub async fn allow_file_access(&self, id: String, file: String) -> Result<Option<ConnectionRecord>, CoreError> {
        let id = parse_id(&id)?;
        let _held = self.hold_writes().await;
        let saved = self
            .blocking(move |store| Ok(store.allow_file_access_blocking(id, &file)?))
            .await?;
        match saved {
            Some(saved) => Ok(Some(self.shown(saved).await)),
            None => Ok(None),
        }
    }

    // A top-level group is made in `project_id`; a subgroup follows its top-level group, whatever is passed.
    pub async fn create_group(
        &self,
        name: String,
        parent_id: Option<String>,
        project_id: Option<String>,
    ) -> Result<GroupRecord, CoreError> {
        let name = group_name(&name)?;
        let parent = optional_id(parent_id.as_deref())?;
        let project_id = optional_id(project_id.as_deref())?.filter(|_| parent.is_none());
        self.blocking(move |store| {
            let group = store.create_group_blocking(ConnectionGroup {
                project_id,
                ..ConnectionGroup::new(name, parent)
            })?;
            let membership = store.list_blocking()?.membership();
            Ok(GroupRecord::shown(&group, &membership))
        })
        .await
    }

    // Last in the list; a name another project holds in any case is refused with storage.project_name_taken.
    pub async fn create_project(&self, name: String, color: Option<String>) -> Result<ProjectRecord, CoreError> {
        let name = project_name(&name)?;
        let color = optional_color(color)?;
        self.blocking(move |store| {
            let project = ConnectionProject {
                color,
                ..ConnectionProject::new(name)
            };
            Ok(ProjectRecord::from(&store.create_project_blocking(project)?))
        })
        .await
    }

    pub async fn rename_project(&self, id: String, name: String) -> Result<(), CoreError> {
        let id = parse_id(&id)?;
        let name = project_name(&name)?;
        self.blocking(move |store| Ok(store.rename_project_blocking(id, name)?))
            .await
    }

    // None takes the colour off.
    pub async fn set_project_color(&self, id: String, color: Option<String>) -> Result<(), CoreError> {
        let id = parse_id(&id)?;
        let color = optional_color(color)?;
        self.blocking(move |store| Ok(store.set_project_color_blocking(id, color)?))
            .await
    }

    // Its groups and connections stay, in no project.
    pub async fn delete_project(&self, id: String) -> Result<(), CoreError> {
        let id = parse_id(&id)?;
        self.blocking(move |store| {
            store.delete_project_blocking(id)?;
            Ok(())
        })
        .await
    }

    // Before the project named, or at the end.
    pub async fn move_projects(&self, ids: Vec<String>, before: Option<String>) -> Result<(), CoreError> {
        let ids = parse_ids(&ids)?;
        let before = optional_id(before.as_deref())?;
        self.blocking(move |store| Ok(store.move_projects_blocking(&ids, before)?))
            .await
    }

    // Connections with no group, into the project or out of every one. A grouped one refuses the whole move with
    // storage.connection_grouped: its top-level group moves instead.
    pub async fn move_to_project(&self, ids: Vec<String>, project_id: Option<String>) -> Result<(), CoreError> {
        let ids = parse_ids(&ids)?;
        let project = optional_id(project_id.as_deref())?;
        self.blocking(move |store| Ok(store.move_connections_to_project_blocking(&ids, project)?))
            .await
    }

    // Top-level groups with everything in them; a subgroup refuses with storage.group_not_top_level.
    pub async fn move_groups_to_project(&self, ids: Vec<String>, project_id: Option<String>) -> Result<(), CoreError> {
        let ids = parse_ids(&ids)?;
        let project = optional_id(project_id.as_deref())?;
        self.blocking(move |store| Ok(store.move_groups_to_project_blocking(&ids, project)?))
            .await
    }

    pub async fn rename_group(&self, id: String, name: String) -> Result<(), CoreError> {
        let id = parse_id(&id)?;
        let name = group_name(&name)?;
        self.blocking(move |store| Ok(store.rename_group_blocking(id, name)?))
            .await
    }

    // None takes the colour off; the id is one ConnectionColor names, as a tag's is.
    pub async fn set_group_color(&self, id: String, color: Option<String>) -> Result<(), CoreError> {
        let id = parse_id(&id)?;
        let color = optional_color(color)?;
        self.blocking(move |store| Ok(store.set_group_color_blocking(id, color)?))
            .await
    }

    pub async fn delete_group(&self, id: String) -> Result<(), CoreError> {
        let id = parse_id(&id)?;
        self.blocking(move |store| {
            store.delete_group_blocking(id)?;
            Ok(())
        })
        .await
    }

    // Into the group or the top level, before the connection named or at the end.
    pub async fn move_to_group(
        &self,
        ids: Vec<String>,
        group_id: Option<String>,
        before: Option<String>,
    ) -> Result<(), CoreError> {
        let ids = parse_ids(&ids)?;
        let group = optional_id(group_id.as_deref())?;
        let before = optional_id(before.as_deref())?;
        self.blocking(move |store| Ok(store.move_connections_blocking(&ids, group, before)?))
            .await
    }

    // Under the parent or at the top level, before the group named or at the end; never inside itself.
    pub async fn move_groups(
        &self,
        ids: Vec<String>,
        parent_id: Option<String>,
        before: Option<String>,
    ) -> Result<(), CoreError> {
        let ids = parse_ids(&ids)?;
        let parent = optional_id(parent_id.as_deref())?;
        let before = optional_id(before.as_deref())?;
        self.blocking(move |store| Ok(store.move_groups_blocking(&ids, parent, before)?))
            .await
    }

    // A copy under a new id right after the original in its group, with every secret the original keeps, so either
    // connects alone. It has never been opened and is no favourite.
    pub async fn duplicate(&self, id: String, name: String) -> Result<ConnectionRecord, CoreError> {
        let id = parse_id(&id)?;
        let name = shown_name(&name);
        if name.is_empty() {
            return Err(CoreError::failed("library.name_required", "a connection needs a name"));
        }
        let _held = self.hold_writes().await;
        let source = self
            .blocking(move |store| {
                store
                    .list_blocking()?
                    .connections
                    .iter()
                    .find(|saved| saved.id == id)
                    .cloned()
                    .ok_or_else(|| StorageError::ConnectionNotFound { id }.into())
            })
            .await?;
        let copy = SavedConnection {
            id: Uuid::new_v4(),
            name,
            last_opened_at: None,
            ..source.clone()
        };
        if let Err(error) = self.copy_secrets(&source, &copy).await {
            self.forget_secrets(copy.id).await;
            return Err(error);
        }
        let entry = copy.clone();
        let written = self
            .blocking(move |store| {
                let id = entry.id;
                store.insert_after_blocking(entry, source.id)?;
                // The store gives the copy its place in the group; a read that fails now leaves the copy saved.
                Ok(store
                    .list_blocking()
                    .ok()
                    .and_then(|list| list.connections.iter().find(|saved| saved.id == id).cloned()))
            })
            .await;
        let error = match written {
            Ok(stored) => return Ok(self.shown(stored.unwrap_or(copy)).await),
            Err(error) => error,
        };
        // A write can fail after the file was replaced, as when the folder's sync fails; a listed copy keeps its secrets.
        let id = copy.id;
        let listed = self
            .blocking(move |store| Ok(store.list_blocking()?.connections.iter().any(|saved| saved.id == id)))
            .await;
        match listed {
            Ok(true) => Ok(self.shown(copy).await),
            Ok(false) => {
                self.forget_secrets(copy.id).await;
                Err(error)
            }
            Err(_) => Err(error),
        }
    }

    // The saved connections, groups, tags and projects as a TablePro connections file at `path`, which appears
    // only once whole: what `project_id` shows and that project alone, or everything for None. It carries no
    // passwords: those stay in the system's store. Gives how many connections it holds.
    pub async fn export_file(&self, path: String, project_id: Option<String>) -> Result<u32, CoreError> {
        let project = optional_id(project_id.as_deref())?;
        self.blocking(move |store| {
            let (bytes, count) = store.export_scoped_blocking(project)?;
            write_whole_file(&path, &bytes)?;
            Ok(u32::try_from(count).unwrap_or(u32::MAX))
        })
        .await
    }

    // Merges a TablePro connections file; it carries no passwords. A project the file names wins; a new entry it
    // files under none lands in `project_id`.
    pub async fn import_file(&self, path: String, project_id: Option<String>) -> Result<ImportSummary, CoreError> {
        let project = optional_id(project_id.as_deref())?;
        let _held = self.hold_writes().await;
        self.blocking(move |store| {
            let path = PathBuf::from(path);
            let bytes = std::fs::read(&path).map_err(|error| {
                CoreError::failed("library.import_unreadable", format!("{}: {error}", path.display()))
            })?;
            let preview = store.preview_import_into_blocking(&path, &bytes, project)?;
            let report = store.apply_import_blocking(&preview)?;
            Ok(ImportSummary {
                added: u32::try_from(report.added).unwrap_or(u32::MAX),
                updated: u32::try_from(report.updated).unwrap_or(u32::MAX),
                connection_ids: report.connection_ids.iter().map(Uuid::to_string).collect(),
            })
        })
        .await
    }
}

impl std::fmt::Debug for ConnectionLibrary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionLibrary")
            .field("path", &self.store.path())
            .finish_non_exhaustive()
    }
}

impl From<StorageError> for CoreError {
    fn from(error: StorageError) -> Self {
        Self::failed(error.code(), error.to_string())
    }
}

pub(crate) fn secret_error(error: tablepro_core::credentials::SecretError) -> CoreError {
    CoreError::failed(error.code(), error.to_string())
}

pub(crate) fn parse_id(id: &str) -> Result<Uuid, CoreError> {
    Uuid::parse_str(id.trim()).map_err(|_| CoreError::failed("library.invalid_id", format!("{id} is not an id")))
}

pub(crate) fn parse_ids(ids: &[String]) -> Result<Vec<Uuid>, CoreError> {
    ids.iter().map(|id| parse_id(id)).collect()
}

fn tag_name(name: &str) -> Result<ConnectionTagName, CoreError> {
    ConnectionTagName::new(name).map_err(|error| CoreError::failed(error.code(), error.to_string()))
}

pub(crate) fn tag_color(color: &str) -> Result<ConnectionColor, CoreError> {
    ConnectionColor::from_id(color.trim())
        .ok_or_else(|| CoreError::failed("library.unknown_color", format!("{color} is not a colour")))
}

fn optional_color(color: Option<String>) -> Result<Option<ConnectionColor>, CoreError> {
    color
        .filter(|color| !color.trim().is_empty())
        .map(|color| tag_color(&color))
        .transpose()
}

pub(crate) fn project_name(name: &str) -> Result<ConnectionProjectName, CoreError> {
    ConnectionProjectName::new(name).map_err(|error| CoreError::failed(error.code(), error.to_string()))
}

// A list that cannot be read leaves the project the entry stores.
fn shown_project(store: &ConnectionStore, saved: &SavedConnection) -> Option<Uuid> {
    match store.list_blocking() {
        Ok(list) => list.effective_project(saved),
        Err(_) => saved.project_id,
    }
}

// Membership is read from the whole list, so a record says its project in either scope.
fn snapshot_of(whole: &ConnectionList, project: Option<Uuid>) -> LibrarySnapshot {
    let membership = whole.membership();
    let scope = whole.resolved_scope(project);
    let list = whole.scoped(scope);
    let tree = list.group_tree();
    // As the tree files them: a parent or a group the list lacks reads as the top level.
    let mut groups = Vec::new();
    for group in tree.walk() {
        groups.push(GroupRecord {
            name: group.name.shown(),
            parent_id: tree.parent(group.id).map(|id| id.to_string()),
            ..GroupRecord::shown(group, &membership)
        });
    }
    // As the list shows them: names cleaned, and a group the list lacks read as the top.
    let known: std::collections::HashSet<Uuid> = list.groups.iter().map(|group| group.id).collect();
    let listed = |saved: &SavedConnection| ConnectionRecord {
        name: shown_name(&saved.name),
        group_id: saved.group_id.filter(|id| known.contains(id)).map(|id| id.to_string()),
        ..ConnectionRecord::shown(saved, membership.of_connection(saved))
    };
    let by_group = list.connections_by_group();
    let place = |group: Option<Uuid>| by_group.get(&group).into_iter().flatten().copied();
    let mut connections: Vec<ConnectionRecord> = place(None).map(listed).collect();
    for group in tree.walk() {
        connections.extend(place(Some(group.id)).map(listed));
    }
    LibrarySnapshot {
        connections,
        groups,
        favorites: list.favorites.iter().map(Uuid::to_string).collect(),
        recent: list
            .recent(RECENT_LIMIT)
            .into_iter()
            .map(|saved| saved.id.to_string())
            .collect(),
        tags: list
            .tags
            .iter()
            .map(|tag| TagRecord {
                name: tag.name.shown(),
                ..TagRecord::from(tag)
            })
            .collect(),
        projects: whole.projects_in_order().into_iter().map(ProjectRecord::from).collect(),
        scope: scope.map(|id| id.to_string()),
        local_only: list
            .connections
            .iter()
            .filter(|saved| saved.device.local_only)
            .map(|saved| saved.id.to_string())
            .collect(),
    }
}

pub(crate) fn optional_id(id: Option<&str>) -> Result<Option<Uuid>, CoreError> {
    id.filter(|id| !id.trim().is_empty()).map(parse_id).transpose()
}

fn group_name(name: &str) -> Result<ConnectionGroupName, CoreError> {
    ConnectionGroupName::new(name).map_err(|error| CoreError::failed(error.code(), error.to_string()))
}

// The form's jump hosts as OpenSSH's -J takes them, checked as a connect would read them; the list is saved as typed.
#[uniffi::export]
pub fn check_jump_hosts(list: String) -> Result<(), CoreError> {
    tablepro_ssh::SshDestination::parse_jump_list(&list)
        .map(|_| ())
        .map_err(|problem| DriverError::from(tablepro_core::TransportError::Ssh(problem.into())).into())
}

// A typed -J list as the hops a save takes, after the check a connect makes.
#[uniffi::export]
pub fn parse_jump_hosts(list: String) -> Result<Vec<SshJumpHostRecord>, CoreError> {
    check_jump_hosts(list.clone())?;
    Ok(SshJumpHost::parse_list(&list)
        .iter()
        .map(SshJumpHostRecord::from)
        .collect())
}

// The hops as a form shows them, the way -J takes them.
#[uniffi::export]
pub fn jump_hosts_text(hops: Vec<SshJumpHostRecord>) -> String {
    hops.iter()
        .map(|hop| SshJumpHost::new(hop.host.clone(), hop.port, hop.username.clone()).destination())
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret;

    use tablepro_core::{TlsConfig, TlsMode};
    use tablepro_storage::{SavedSshAuth, SavedSshConfig, SecretOwner};

    use super::*;
    use crate::host::SecretDeletionTag;

    #[test]
    fn debug_output_says_which_secrets_are_held_but_not_what_they_are() {
        let secrets = ConnectionSecrets {
            database_password: Some(SecretString::from("hunter2")),
            ssh_password: None,
            ssh_passphrase: Some(SecretString::from("")),
        };

        assert_eq!(
            format!("{secrets:?}"),
            "ConnectionSecrets { database_password: Some([REDACTED]), ssh_password: None, \
             ssh_passphrase: Some([REDACTED]) }"
        );
        let typed = secrets.into_typed();
        assert_eq!(
            typed
                .iter()
                .map(|(kind, secret)| (*kind, secret.expose_secret()))
                .collect::<Vec<_>>(),
            [
                (SecretKind::DatabasePassword, "hunter2"),
                (SecretKind::SshPassphrase, "")
            ]
        );
    }

    struct NoDeletes;

    impl SecretDeleter for NoDeletes {
        fn delete_secrets(&self, _: SecretOwner) -> Result<SecretDeletionTag, tablepro_core::credentials::SecretError> {
            Ok(SecretDeletionTag::Deleted)
        }
    }

    fn library_over(store: ConnectionStore, runtime: &tokio::runtime::Runtime) -> ConnectionLibrary {
        ConnectionLibrary::new(
            store,
            Arc::new(tablepro_test_support::FakeSecretVault::new()),
            Arc::new(NoDeletes),
            Tasks::new(runtime.handle().clone()),
            Arc::default(),
        )
    }

    fn mac_duckdb(database: &str, mode: Option<&str>, mac_file: &str) -> SavedConnection {
        let mut saved = blank(Uuid::new_v4());
        saved.name = "sales".to_owned();
        saved.driver_id = "duckdb".to_owned();
        saved.database = database.to_owned();
        let fields = &mut saved.details.additional_fields;
        fields.insert("duckdbFilePath".to_owned(), mac_file.to_owned());
        if let Some(mode) = mode {
            fields.insert("duckdbMode".to_owned(), mode.to_owned());
        }
        saved
    }

    fn runtime_and_store() -> (tokio::runtime::Runtime, tempfile::TempDir, ConnectionStore) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let paths = tablepro_storage::StoragePaths::under(dir.path(), "tablepro", "app.tablepro.TablePro");
        let store = ConnectionStore::new(&paths);
        (runtime, dir, store)
    }

    #[test]
    fn allow_file_access_matches_effective_duckdb_file_path() {
        let (runtime, _dir, store) = runtime_and_store();
        let saved = mac_duckdb("/home/me/old.duckdb", Some("local"), "/Users/me/sales.duckdb");
        let id = saved.id.to_string();
        store.upsert_blocking(saved).unwrap();
        let library = library_over(store, &runtime);

        runtime.block_on(async move {
            let wrong = library
                .allow_file_access(id.clone(), "/home/me/old.duckdb".to_owned())
                .await
                .unwrap();
            assert_eq!(wrong, None);

            let allowed = library
                .allow_file_access(id, "/Users/me/sales.duckdb".to_owned())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(allowed.database, "/Users/me/sales.duckdb");
            assert_eq!(allowed.allows_file_access, Some(true));
        });
    }

    type Edit = fn(&mut crate::library_contents::LibraryConnectionRecord);

    // One whole-library write per edit, each over `seed` as the list holds it, and what the store holds after each.
    fn write_each(
        runtime: &tokio::runtime::Runtime,
        store: &ConnectionStore,
        seed: &SavedConnection,
        edits: &[Edit],
    ) -> Vec<(Result<(), String>, SavedConnection)> {
        let library = library_over(store.clone(), runtime);
        runtime.block_on(async {
            let mut written = Vec::new();
            for edit in edits {
                store.upsert_blocking(seed.clone()).unwrap();
                let read = library.library_contents().await.unwrap();
                let mut connections = read.connections.clone();
                edit(&mut connections[0]);
                let write = crate::library_contents::LibraryWriteRecord {
                    connections,
                    groups: Vec::new(),
                    tags: Vec::new(),
                    favorites: Vec::new(),
                    projects: Vec::new(),
                    ssh_profiles: Vec::new(),
                    credential_profiles: Vec::new(),
                    removing: Vec::new(),
                };
                let outcome = library
                    .replace_library(write, read.digest.clone())
                    .await
                    .map(drop)
                    .map_err(|error| error.code().to_owned());
                written.push((outcome, store.load_blocking().unwrap()[0].clone()));
            }
            written
        })
    }

    fn set_field(record: &mut crate::library_contents::LibraryConnectionRecord, key: &str, value: &str) {
        record
            .details
            .additional_fields
            .insert(key.to_owned(), value.to_owned());
    }

    fn remote_file_tunnel(path: &str) -> SavedSshConfig {
        let mut ssh = SavedSshConfig::new("db.example.com", SavedSshAuth::Agent);
        ssh.remote_file.path = Some(path.to_owned());
        ssh
    }

    // The Mac opens no file for a connection on a server or in MotherDuck, so its file and access stay as it left them.
    #[test]
    fn a_whole_library_write_refuses_a_file_or_access_change_to_a_connection_the_mac_opens_elsewhere() {
        let (runtime, _dir, store) = runtime_and_store();
        let seed = mac_duckdb("/home/me/old.duckdb", Some("motherduck"), "/Users/me/sales.duckdb");
        store.upsert_blocking(seed.clone()).unwrap();
        let before = store.load_blocking().unwrap()[0].clone();

        let written = write_each(
            &runtime,
            &store,
            &seed,
            &[
                |record| record.connection.database = "/home/me/other.duckdb".to_owned(),
                |record| set_field(record, "duckdbFilePath", "/Users/me/other.duckdb"),
                |record| {
                    set_field(record, tablepro_storage::ALLOW_FILE_ACCESS_FIELD, "true");
                    set_field(record, tablepro_storage::FILE_ACCESS_PATH_FIELD, "/home/me/old.duckdb");
                },
                |record| {
                    record.connection.name = "renamed".to_owned();
                    record.device.recorded_database = Some("/home/me/third.duckdb".to_owned());
                },
            ],
        );

        for (outcome, held) in &written[..3] {
            assert_eq!(*outcome, Err("storage.connection_file_moved".to_owned()));
            assert_eq!(*held, before);
        }
        let (outcome, renamed) = &written[3];
        assert_eq!(*outcome, Ok(()));
        assert_eq!(
            SavedConnection {
                name: "sales".to_owned(),
                ..renamed.clone()
            },
            before
        );
    }

    // The mode alone moves the connection back to the file the Mac named, never to the record's own `database`.
    #[test]
    fn a_whole_library_write_of_only_the_mode_opens_the_mac_s_file_again() {
        let (runtime, _dir, store) = runtime_and_store();
        let seed = mac_duckdb("/home/me/old.duckdb", Some("motherduck"), "/Users/me/sales.duckdb");

        let written = write_each(
            &runtime,
            &store,
            &seed,
            &[|record| set_field(record, "duckdbMode", "local")],
        );

        let (outcome, held) = &written[0];
        assert_eq!(*outcome, Ok(()));
        assert_eq!(
            (
                held.database.as_str(),
                held.recorded_database(),
                held.details.additional_fields.get("duckdbFilePath").map(String::as_str),
            ),
            (
                "/Users/me/sales.duckdb",
                "/home/me/old.duckdb",
                Some("/Users/me/sales.duckdb")
            )
        );
    }

    // `database` on disk is the record's own, which the Mac's file never replaces; an edit is not a way to change it.
    #[test]
    fn a_whole_library_write_keeps_the_record_s_own_database_as_stored() {
        let (runtime, _dir, store) = runtime_and_store();
        let seed = mac_duckdb("/home/me/old.duckdb", Some("local"), "/Users/me/sales.duckdb");
        store.upsert_blocking(seed.clone()).unwrap();
        let before = store.load_blocking().unwrap()[0].clone();

        let written = write_each(
            &runtime,
            &store,
            &seed,
            &[|record| record.device.recorded_database = Some("/home/me/third.duckdb".to_owned())],
        );

        let (outcome, held) = &written[0];
        assert_eq!(*outcome, Ok(()));
        assert_eq!(
            (held.database.as_str(), held.recorded_database()),
            ("/Users/me/sales.duckdb", "/home/me/old.duckdb")
        );
        assert_eq!(*held, before);
    }

    // A SQLite entry opened its `database`; DuckDB fields it kept from before name another file and its access.
    #[test]
    fn a_whole_library_write_back_to_duckdb_opens_the_file_the_entry_names() {
        let (runtime, _dir, store) = runtime_and_store();
        let mut seed = mac_duckdb("/data/old", None, "/data/old");
        seed.set_allows_file_access(true);
        seed.driver_id = "sqlite".to_owned();
        seed.database = "/data/new".to_owned();

        let written = write_each(
            &runtime,
            &store,
            &seed,
            &[|record| {
                record.connection.driver_id = "duckdb".to_owned();
            }],
        );

        let (outcome, held) = &written[0];
        assert_eq!(*outcome, Ok(()));
        assert_eq!(
            (
                held.database.as_str(),
                held.details.additional_fields.get("duckdbFilePath").map(String::as_str),
            ),
            ("/data/new", Some("/data/new"))
        );
        assert!(!held.allows_file_access(), "given for the file before");
    }

    // SQLite offers no access setting, so the DuckDB fields it kept from before refuse no tunnel to its file.
    #[test]
    fn a_whole_library_write_of_a_sqlite_entry_s_tunnel_ignores_the_duckdb_access_it_kept() {
        let (runtime, _dir, store) = runtime_and_store();
        let mut seed = mac_duckdb("/srv/old.sqlite", None, "/srv/old.sqlite");
        seed.set_allows_file_access(true);
        seed.driver_id = "sqlite".to_owned();
        let mut tunnel = remote_file_tunnel("/srv/old.sqlite");
        tunnel.enabled = false;
        seed.ssh = Some(tunnel);

        let written = write_each(
            &runtime,
            &store,
            &seed,
            &[|record| {
                if let Some(ssh) = record.connection.ssh.as_mut() {
                    ssh.enabled = Some(true);
                }
            }],
        );

        assert_eq!(written[0].0, Ok(()));
        assert!(written[0].1.opens_file_on_ssh_host());
    }

    // The access goes only to the file the connection opens, never to one on the SSH host, and a move takes it back.
    #[test]
    fn a_whole_library_write_gives_access_only_through_the_store_s_setters() {
        let (runtime, _host_dir, host_store) = runtime_and_store();
        let mut on_the_host = mac_duckdb("/srv/sales.duckdb", None, "/srv/sales.duckdb");
        on_the_host.ssh = Some(remote_file_tunnel("/srv/sales.duckdb"));
        let (_, _local_dir, local_store) = runtime_and_store();
        let mut local = mac_duckdb("/srv/sales.duckdb", None, "/srv/sales.duckdb");
        local.set_allows_file_access(true);

        let given_on_the_host = write_each(
            &runtime,
            &host_store,
            &on_the_host,
            &[|record| {
                set_field(record, tablepro_storage::ALLOW_FILE_ACCESS_FIELD, "true");
                set_field(record, tablepro_storage::FILE_ACCESS_PATH_FIELD, "/srv/sales.duckdb");
            }],
        );
        let local_writes = write_each(
            &runtime,
            &local_store,
            &local,
            &[
                |record| record.connection.database = "/srv/other.duckdb".to_owned(),
                |record| set_field(record, "duckdbFilePath", "/srv/other.duckdb"),
                |record| set_field(record, tablepro_storage::FILE_ACCESS_PATH_FIELD, "/srv/other.duckdb"),
                |record| {
                    record.connection.database = "/srv/other.duckdb".to_owned();
                    set_field(record, tablepro_storage::FILE_ACCESS_PATH_FIELD, "/srv/other.duckdb");
                },
            ],
        );

        assert_eq!(given_on_the_host[0].0, Err("storage.connection_file_moved".to_owned()));
        assert!(!given_on_the_host[0].1.allows_file_access());
        for (outcome, held) in &local_writes[..2] {
            assert_eq!(*outcome, Ok(()));
            assert_eq!(held.database, "/srv/other.duckdb");
            assert!(!held.allows_file_access(), "given for the file before");
            assert_eq!(
                held.details
                    .additional_fields
                    .get(tablepro_storage::FILE_ACCESS_PATH_FIELD),
                None
            );
        }
        assert_eq!(local_writes[2].0, Err("storage.connection_file_moved".to_owned()));
        let (outcome, moved_and_given) = &local_writes[3];
        assert_eq!(*outcome, Ok(()));
        assert_eq!(moved_and_given.database, "/srv/other.duckdb");
        assert!(moved_and_given.allows_file_access(), "given for the file it moved to");
    }

    // Access is the switch's and the question's to give for the file it opens, so a details write gives it no further.
    #[test]
    fn a_details_write_gives_access_only_for_the_file_it_opens_and_a_move_takes_it_back() {
        let (runtime, _dir, store) = runtime_and_store();
        let local = mac_duckdb("/home/me/sales.duckdb", None, "/home/me/sales.duckdb");
        let id = local.id.to_string();
        store.upsert_blocking(local).unwrap();
        let library = library_over(store.clone(), &runtime);

        runtime.block_on(async move {
            let details = library.connection_details(id.clone()).await.unwrap();
            let with = |pairs: &[(&str, &str)]| {
                let mut details = details.clone();
                for (key, value) in pairs {
                    details.additional_fields.insert((*key).to_owned(), (*value).to_owned());
                }
                details
            };
            let for_another = with(&[
                (tablepro_storage::ALLOW_FILE_ACCESS_FIELD, "true"),
                (tablepro_storage::FILE_ACCESS_PATH_FIELD, "/home/me/other.duckdb"),
            ]);
            let for_its_file = with(&[
                (tablepro_storage::ALLOW_FILE_ACCESS_FIELD, "true"),
                (tablepro_storage::FILE_ACCESS_PATH_FIELD, "/home/me/sales.duckdb"),
            ]);

            let refused = library
                .set_connection_details(id.clone(), for_another)
                .await
                .unwrap_err();
            assert_eq!(refused.code(), "storage.connection_file_moved");
            library
                .set_connection_details(id.clone(), for_its_file.clone())
                .await
                .unwrap();
            assert!(store.load_blocking().unwrap()[0].allows_file_access());

            let mut moved = for_its_file.clone();
            moved
                .additional_fields
                .insert("duckdbFilePath".to_owned(), "/home/me/other.duckdb".to_owned());
            library.set_connection_details(id.clone(), moved).await.unwrap();
            let held = store.load_blocking().unwrap()[0].clone();
            assert_eq!(held.database, "/home/me/other.duckdb");
            assert!(!held.allows_file_access());

            let mut back = library.connection_details(id.clone()).await.unwrap();
            back.additional_fields
                .insert("duckdbFilePath".to_owned(), "/home/me/sales.duckdb".to_owned());
            library.set_connection_details(id, back).await.unwrap();
            let held = store.load_blocking().unwrap()[0].clone();
            assert_eq!(held.database, "/home/me/sales.duckdb");
            assert!(
                !held.allows_file_access(),
                "the grant for the file before does not come back"
            );
        });
    }

    // The Mac opens no file for a connection on a server or in MotherDuck, and no app on the core opens one on the SSH
    // host, so a details write changes neither their file nor their access; other details still save.
    #[test]
    fn a_details_write_moves_no_file_and_gives_no_access_where_the_core_opens_none() {
        let (runtime, _dir, store) = runtime_and_store();
        let elsewhere = mac_duckdb("/home/me/old.duckdb", Some("motherduck"), "/Users/me/sales.duckdb");
        let mut on_the_host = mac_duckdb("/srv/sales.duckdb", None, "/srv/sales.duckdb");
        on_the_host.ssh = Some(remote_file_tunnel("/srv/sales.duckdb"));
        let ids = [elsewhere.id.to_string(), on_the_host.id.to_string()];
        store.upsert_blocking(elsewhere).unwrap();
        store.upsert_blocking(on_the_host).unwrap();
        let before = store.load_blocking().unwrap();
        let library = library_over(store.clone(), &runtime);

        runtime.block_on(async move {
            let mut moved = library.connection_details(ids[0].clone()).await.unwrap();
            moved
                .additional_fields
                .insert("duckdbFilePath".to_owned(), "/Users/me/other.duckdb".to_owned());
            let mut given = library.connection_details(ids[1].clone()).await.unwrap();
            given
                .additional_fields
                .insert(tablepro_storage::ALLOW_FILE_ACCESS_FIELD.to_owned(), "true".to_owned());
            given.additional_fields.insert(
                tablepro_storage::FILE_ACCESS_PATH_FIELD.to_owned(),
                "/srv/sales.duckdb".to_owned(),
            );
            let mut startup = library.connection_details(ids[0].clone()).await.unwrap();
            startup.startup_sql = Some("SET threads = 2".to_owned());

            for (id, details) in [(&ids[0], moved), (&ids[1], given)] {
                let refused = library.set_connection_details(id.clone(), details).await.unwrap_err();
                assert_eq!(refused.code(), "storage.connection_file_moved");
            }
            assert_eq!(store.load_blocking().unwrap(), before);
            library.set_connection_details(ids[0].clone(), startup).await.unwrap();
            let held = store.load_blocking().unwrap();
            let held = held.iter().find(|saved| saved.id.to_string() == ids[0]).unwrap();
            assert_eq!(held.details.startup_sql.as_deref(), Some("SET threads = 2"));
        });
    }

    // A grant kept from before MotherDuck names the Mac's file again once the mode is local, and with a tunnel to a file
    // on the SSH host it would reach that file, so a details write that changes only the mode is refused as a whole-library
    // write is.
    #[test]
    fn a_details_write_that_sets_the_mode_back_to_local_gives_no_access_on_the_ssh_host() {
        let (runtime, _dir, store) = runtime_and_store();
        let mut stored = mac_duckdb("/home/me/old.duckdb", Some("motherduck"), "/Users/me/sales.duckdb");
        let fields = &mut stored.details.additional_fields;
        fields.insert(tablepro_storage::ALLOW_FILE_ACCESS_FIELD.to_owned(), "true".to_owned());
        fields.insert(
            tablepro_storage::FILE_ACCESS_PATH_FIELD.to_owned(),
            "/Users/me/sales.duckdb".to_owned(),
        );
        stored.ssh = Some(remote_file_tunnel("/Users/me/sales.duckdb"));
        let mut local = stored.clone();
        local.id = Uuid::new_v4();
        local.ssh = None;
        let ids = [stored.id.to_string(), local.id.to_string()];
        store.upsert_blocking(stored).unwrap();
        store.upsert_blocking(local).unwrap();
        let before = store.load_blocking().unwrap();
        let library = library_over(store.clone(), &runtime);

        runtime.block_on(async move {
            let mut on_the_host = library.connection_details(ids[0].clone()).await.unwrap();
            let mut here = library.connection_details(ids[1].clone()).await.unwrap();
            for details in [&mut on_the_host, &mut here] {
                details
                    .additional_fields
                    .insert("duckdbMode".to_owned(), "local".to_owned());
            }

            let refused = library
                .set_connection_details(ids[0].clone(), on_the_host)
                .await
                .unwrap_err();
            assert_eq!(refused.code(), "storage.connection_file_moved");
            assert_eq!(store.load_blocking().unwrap(), before);
            library.set_connection_details(ids[1].clone(), here).await.unwrap();
            let held = store.load_blocking().unwrap();
            let held = held.iter().find(|saved| saved.id.to_string() == ids[1]).unwrap();
            assert_eq!(held.database, "/Users/me/sales.duckdb");
            assert!(
                held.allows_file_access(),
                "the grant was for that file, with no tunnel to the SSH host"
            );
        });
    }

    // The path names a file on the SSH host, so a form can take access away from it but never give it, also with the
    // tunnel the same save turns on.
    #[test]
    fn a_form_gives_no_file_access_to_a_file_on_the_ssh_host() {
        let mut stored = mac_duckdb("/home/me/sales.duckdb", None, "/home/me/sales.duckdb");
        stored.ssh = Some(remote_file_tunnel("/home/me/sales.duckdb"));
        let shown = ConnectionRecord {
            edited_from: Some(stored.database.clone()),
            ..ConnectionRecord::from(&stored)
        };
        let save = |stored: &SavedConnection, allowed: bool| {
            let record = ConnectionRecord {
                allows_file_access: Some(allowed),
                ..shown.clone()
            };
            let mut saved = stored.clone();
            apply(&record, &stored.tls, None, record.name.clone(), None, &mut saved).map(|()| saved)
        };
        let mut tunnel_off = stored.clone();
        if let Some(ssh) = tunnel_off.ssh.as_mut() {
            ssh.enabled = false;
        }

        let given = save(&stored, true);
        let turned_on_with_the_tunnel = save(&tunnel_off, true);
        let taken = save(&stored, false).unwrap();

        for refused in [given, turned_on_with_the_tunnel] {
            assert!(
                matches!(refused, Err(StorageError::ConnectionFileMoved { .. })),
                "{refused:?}"
            );
        }
        assert!(!taken.allows_file_access());
    }

    #[test]
    fn a_form_that_turns_tls_off_for_an_iam_connection_is_refused() {
        let mut stored = blank(Uuid::new_v4());
        stored.driver_id = "postgres".to_owned();
        stored.tls.mode = TlsMode::Require;
        stored
            .details
            .additional_fields
            .insert("awsAuth".to_owned(), "profile".to_owned());
        let shown = ConnectionRecord::from(&stored);
        let save = |mode| {
            let tls = TlsConfig {
                mode,
                ..stored.tls.clone()
            };
            apply(&shown, &tls, None, shown.name.clone(), None, &mut stored.clone())
        };

        let refused = save(TlsMode::Disable).unwrap_err();

        assert_eq!(refused.code(), "storage.iam_needs_tls");
        assert!(save(TlsMode::VerifyFull).is_ok());
    }

    // Access given for the local file does not follow it to the SSH host; access the entry already held there stays.
    #[test]
    fn a_form_that_turns_the_tunnel_to_the_file_on_the_ssh_host_on_takes_back_the_local_access() {
        let mut held = mac_duckdb("/home/me/sales.duckdb", None, "/home/me/sales.duckdb");
        held.ssh = Some(remote_file_tunnel("/home/me/sales.duckdb"));
        held.set_allows_file_access(true);
        let mut local = held.clone();
        if let Some(ssh) = local.ssh.as_mut() {
            ssh.enabled = false;
        }
        let shown = ConnectionRecord {
            edited_from: Some(held.database.clone()),
            allows_file_access: None,
            ..ConnectionRecord::from(&held)
        };
        let save = |stored: &SavedConnection| {
            let mut saved = stored.clone();
            apply(&shown, &stored.tls, None, shown.name.clone(), None, &mut saved).map(|()| saved)
        };

        let turned_on = save(&local).unwrap();
        let kept = save(&held).unwrap();

        assert!(turned_on.opens_file_on_ssh_host() && !turned_on.allows_file_access());
        assert!(kept.allows_file_access());
    }

    #[test]
    fn recorded_type_is_saved_kept_and_cleared_with_its_driver() {
        let mut stored = blank(Uuid::new_v4());
        stored.driver_id = "mysql".to_owned();
        let save = |driver_id: &str, recorded_type: Option<&str>, target: &mut SavedConnection| {
            let record = ConnectionRecord {
                driver_id: driver_id.to_owned(),
                recorded_type: recorded_type.map(str::to_owned),
                ..ConnectionRecord::from(&*target)
            };
            apply(&record, &target.tls.clone(), None, "db".to_owned(), None, target)
        };

        save("mysql", Some("MariaDB"), &mut stored).unwrap();
        assert_eq!(stored.device.recorded_type.as_deref(), Some("MariaDB"));

        // Saving the same driver with None keeps the recorded type.
        save("mysql", None, &mut stored).unwrap();
        assert_eq!(stored.device.recorded_type.as_deref(), Some("MariaDB"));

        // A mismatched recorded type is cleared.
        save("mysql", Some("ScyllaDB"), &mut stored).unwrap();
        assert_eq!(stored.device.recorded_type, None);

        // Switching the driver with None clears the old recorded type.
        save("mysql", Some("MariaDB"), &mut stored).unwrap();
        save("postgres", None, &mut stored).unwrap();
        assert_eq!(stored.device.recorded_type, None);

        // The driver's own canonical name leaves recorded_type unset.
        save("mysql", Some("MySQL"), &mut stored).unwrap();
        assert_eq!(stored.device.recorded_type, None);

        // An explicit empty string clears it.
        save("mysql", Some("MariaDB"), &mut stored).unwrap();
        save("mysql", Some(""), &mut stored).unwrap();
        assert_eq!(stored.device.recorded_type, None);
    }
}
