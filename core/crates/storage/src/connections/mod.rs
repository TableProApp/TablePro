use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tablepro_core::credentials::SecretKind;
use tablepro_core::{AiPolicy, AuthMode, ExternalAccess, NetworkOptions, SafeModeLevel, TlsConfig};
use tokio::sync::watch;
use uuid::Uuid;

use crate::document_problem::{DocumentProblem, DocumentProblemKind};
use crate::error::StorageError;
use crate::journal::{ChangeJournal, JournalEntry, JournalSlot, RecordKind, RecordRef};
use crate::lenient::{Identified, Lenient};
use crate::store_identity::StoreIdentity;
use crate::{ConnectionGroup, ConnectionProject, ConnectionTag, ConnectionTagName, GroupTree};

mod additions;
mod cloud;
mod connect_timeout;
mod details;
pub mod field_trust;
mod file_access;
mod file_edit;
mod handover;
mod library;
mod placement;
mod profiles;
mod projects;
mod ssh;
#[cfg(test)]
mod store_tests;
mod synced;
mod write_guard;
mod written;

pub use additions::ImportedConnection;
pub use connect_timeout::{CONNECT_TIMEOUT_FIELD, CONNECT_TIMEOUT_SECS, connect_timeout_in, set_connect_timeout_in};
pub use details::{
    AwsTargetKind, CloudSqlAuth, CloudSqlProxy, CloudflareAuth, CloudflareTunnel, ConnectionDetails, ConnectionOrigin,
    CredentialReference, DeviceOnly, KnownOrigin, LocalPasswordSource, SocksProxy, SshRoute, SshRouteHop,
    SshRouteTarget, TunnelCommand, TunnelCommandMethod, VaultAuth, VaultDatabaseRole,
};
pub use file_access::{ALLOW_FILE_ACCESS_FIELD, FILE_ACCESS_PATH_FIELD, offers_file_access};
pub use file_edit::FileEdit;
pub use handover::{HandedProfile, ProfileHandoverPlan, PulledProfileDeletion};
pub use library::{LibraryRead, LibraryWrite, Rebuilt};
pub use profiles::{CredentialPassword, CredentialProfile, SshProfile};
pub use projects::ProjectMembership;
pub use ssh::{
    RemoteFileAccess, SavedSshAuth, SavedSshConfig, SshJumpAuth, SshJumpHost, SshRemoteFile, SshTotp, SshTotpAlgorithm,
    SshTotpMode,
};
pub use synced::{LibraryChange, SyncedLibrary};
use write_guard::WriteGuard;
pub use written::CommittedWrite;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedConnection {
    pub id: Uuid,
    // As stored: an edit, a form and a file import write it as `name_rules::shown` gives it.
    pub name: String,
    pub driver_id: String,
    pub host: String,
    pub port: u16,
    pub database: String,
    pub username: String,
    /// Required, with no default: guessing a mode for a file that lost it
    /// could silently connect in the clear.
    pub tls: TlsConfig,
    /// Required, with no default: guessing Off for a file that lost it
    /// would drop a guard the user set.
    pub safe_mode: SafeModeLevel,
    /// What MCP clients may do here.
    pub external_access: ExternalAccess,
    /// What the AI assistant may send from here.
    pub ai_policy: AiPolicy,
    /// The editor's query timeout here, in seconds, zero for none. A
    /// connection that never set one leaves it out and follows the one in
    /// Preferences.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_timeout_secs: Option<u32>,
    #[serde(default)]
    pub auth_mode: AuthMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SavedSshConfig>,
    // The picker's Recent section reads it; `None` for one never opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_opened_at: Option<DateTime<Utc>>,
    /// A colour the user put on this connection to tell production
    /// apart from staging at a glance. `None` until they pick one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<crate::ConnectionColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<Uuid>,
    /// Counts only while the connection has no group, whose top-level group decides otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    /// Every write numbers each group's connections from 0 again.
    #[serde(default)]
    pub order: u32,
    /// Ids from the list's tags. Every picker shows them in the list's
    /// order, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Uuid>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::library_icon::connection_field"
    )]
    pub icon: Option<crate::LibraryIcon>,
    /// What the engine reads beyond host, port and database, such as a
    /// MongoDB DNS seed list. Only the engines that offer an option set
    /// it.
    #[serde(default, skip_serializing_if = "NetworkOptions::is_default")]
    pub options: NetworkOptions,
    #[serde(flatten)]
    pub details: ConnectionDetails,
    #[serde(flatten)]
    pub device: DeviceOnly,
    /// Keys a newer build wrote, kept as they were and written back.
    #[serde(flatten)]
    pub unknown: BTreeMap<String, Value>,
}

impl Identified for SavedConnection {
    fn id(&self) -> Uuid {
        self.id
    }
}

impl SavedConnection {
    /// What a secret of this connection belongs to, in the user's own
    /// terms. Seahorse and the credential prompt both show it, so it
    /// has to identify the connection without TablePro open.
    pub fn secret_target(&self, kind: SecretKind) -> String {
        match kind {
            SecretKind::DatabasePassword => self.database_target(),
            SecretKind::SshPassword => self.ssh_target(),
            SecretKind::SshPassphrase => self.passphrase_target(),
        }
    }

    /// Whether the keyring is meant to hold a passphrase for the SSH
    /// key. Without one the key is unencrypted, or ssh asks for it.
    pub fn has_stored_passphrase(&self) -> bool {
        matches!(
            self.ssh.as_ref().map(|ssh| &ssh.auth),
            Some(SavedSshAuth::PrivateKey {
                has_passphrase: true,
                ..
            })
        )
    }

    /// The SSH key file, when the connection names one.
    pub fn ssh_key_path(&self) -> Option<&Path> {
        match self.ssh.as_ref().map(|ssh| &ssh.auth) {
            Some(SavedSshAuth::PrivateKey { path, .. }) => path.as_deref(),
            _ => None,
        }
    }

    /// Whether the two differ at most in how the list shows them and in what a file never carries.
    /// A field added later counts as part of the connection until it is listed here.
    pub fn connects_like(&self, other: &Self) -> bool {
        // With the database the record names, which a file carries beside the Mac's file and `portable` would drop.
        let shown_alike = |saved: &Self| {
            let mut recorded = saved.clone();
            recorded.name_recorded_database();
            Self {
                name: String::new(),
                last_opened_at: None,
                color: None,
                group_id: None,
                project_id: None,
                order: 0,
                tags: Vec::new(),
                icon: None,
                ..recorded.portable(false)
            }
        };
        shown_alike(self) == shown_alike(other)
    }

    /// The connection as a file carries it. What this device alone holds stays out, and so does
    /// anything that would run, send or sign in on the reader's device without the import showing
    /// it: startup SQL, AI rules and tools, credential sources, profile links and plugin fields that
    /// are not portable. A key this build does not know may be either, so it stays out too.
    pub fn portable(&self, keep_local_credentials: bool) -> Self {
        let mut tls = self.tls.clone();
        tls.unknown.clear();
        let ssh = self.ssh.clone().map(|mut ssh| {
            ssh.unknown.clear();
            ssh
        });
        Self {
            tls,
            ssh,
            details: ConnectionDetails {
                redis_database: self.details.redis_database,
                additional_fields: field_trust::portable_fields(
                    &self.details.additional_fields,
                    keep_local_credentials,
                ),
                ..ConnectionDetails::default()
            },
            device: DeviceOnly::default(),
            unknown: BTreeMap::new(),
            ..self.clone()
        }
    }

    fn database_target(&self) -> String {
        let mut target = String::new();
        if !self.username.is_empty() {
            target.push_str(&self.username);
            target.push('@');
        }
        target.push_str(&self.host);
        target.push(':');
        target.push_str(&self.port.to_string());
        if !self.database.is_empty() {
            target.push('/');
            target.push_str(&self.database);
        }
        target
    }

    fn ssh_target(&self) -> String {
        let Some(ssh) = &self.ssh else {
            return self.host.clone();
        };
        match ssh.username.as_deref().filter(|user| !user.is_empty()) {
            Some(user) => format!("{user}@{}", ssh.host),
            None => ssh.host.clone(),
        }
    }

    /// A passphrase belongs to a key file, so the path identifies it
    /// better than the host. Without a path the key comes from the agent
    /// or the SSH config, and the host is all there is.
    fn passphrase_target(&self) -> String {
        match self.ssh_key_path() {
            Some(path) => path.display().to_string(),
            None => self.ssh_target(),
        }
    }
}

/// The saved-connection list as it sits on disk. A connection or a profile this build cannot read
/// is held and written back, so a value a newer build wrote leaves the rest of the list usable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct ConnectionsDocument {
    connections: Lenient<SavedConnection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    groups: Vec<ConnectionGroup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tags: Vec<ConnectionTag>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    favorites: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    projects: Vec<ConnectionProject>,
    #[serde(default, skip_serializing_if = "is_empty_list")]
    ssh_profiles: Lenient<SshProfile>,
    #[serde(default, skip_serializing_if = "is_empty_list")]
    credential_profiles: Lenient<CredentialProfile>,
    // Records a library write took out whose secrets have not gone yet. A build that does not know the list leaves it
    // out of its next write, which can leave those secrets behind but loses nothing else.
    #[serde(default, skip_serializing_if = "is_empty_list")]
    secrets_to_delete: Lenient<SecretOwner>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    store: Option<StoreIdentity>,
    // Linux 0.2.0 turns file access on for each DuckDB connection without a choice in a list that lacks this mark, so
    // every list written here carries it (core ADR 0146, Upgrades).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    file_access_kept: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretOwnerKind {
    Connection,
    SshProfile,
    CredentialProfile,
}

/// A record whose secrets a library write takes out with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SecretOwner {
    pub kind: SecretOwnerKind,
    pub id: Uuid,
}

impl SecretOwner {
    pub fn new(kind: SecretOwnerKind, id: Uuid) -> Self {
        Self { kind, id }
    }
}

impl SecretOwnerKind {
    // Its place in a list of the three kinds' ids.
    pub(crate) fn index(self) -> usize {
        match self {
            Self::Connection => 0,
            Self::SshProfile => 1,
            Self::CredentialProfile => 2,
        }
    }
}

impl Identified for SecretOwner {
    fn id(&self) -> Uuid {
        self.id
    }
}

fn is_empty_list<T>(list: &Lenient<T>) -> bool {
    list.is_empty() && list.held_count() == 0
}

impl ConnectionsDocument {
    // Values stay as stored, so a pull that brings a connection before its group or tag loses neither link.
    fn tidy(&mut self) {
        let mut seen = HashSet::with_capacity(self.tags.len());
        self.tags.retain(|tag| seen.insert(tag.id));
        for connection in self.connections.iter_mut() {
            let mut named = HashSet::with_capacity(connection.tags.len());
            connection.tags.retain(|id| named.insert(*id));
            connection.open_mac_file();
        }
        self.tidy_library();
    }

    fn as_recorded(&self) -> Self {
        let mut document = self.clone();
        for connection in document.connections.iter_mut() {
            connection.name_recorded_database();
        }
        document
    }

    fn list(&self) -> ConnectionList {
        ConnectionList {
            connections: Arc::from(self.connections.as_slice()),
            groups: Arc::from(self.groups.as_slice()),
            tags: Arc::from(self.tags.as_slice()),
            favorites: Arc::from(self.favorites.as_slice()),
            projects: Arc::from(self.projects.as_slice()),
            ssh_profiles: Arc::from(self.ssh_profiles.as_slice()),
            credential_profiles: Arc::from(self.credential_profiles.as_slice()),
            unreadable: Arc::from(self.connections.held_ids()),
            unreadable_profiles: self
                .ssh_profiles
                .held_ids()
                .into_iter()
                .chain(self.credential_profiles.held_ids())
                .collect(),
            store: self.store,
        }
    }

    /// Every connection id the list holds, the ones this build cannot read included.
    fn connection_ids(&self) -> HashSet<Uuid> {
        self.connections
            .iter()
            .map(|saved| saved.id)
            .chain(self.connections.held_ids())
            .collect()
    }

    // Each kind whose records differ between the two, with the records written and deleted.
    fn changes(&self, before: &Self) -> Vec<JournalEntry> {
        // A favourite is a field of its connection's record, so a change to the list writes those connections.
        let listed = |favorites: &[Uuid]| -> HashMap<Uuid, usize> {
            favorites.iter().enumerate().map(|(rank, id)| (*id, rank)).collect()
        };
        let (was, now) = (listed(&before.favorites), listed(&self.favorites));
        let saved = self.connection_ids();
        let favourites_moved = self
            .favorites
            .iter()
            .chain(&before.favorites)
            .filter(|id| was.get(id) != now.get(id) && saved.contains(id))
            .map(|id| RecordRef::Id(*id))
            .collect::<Vec<_>>();
        [
            lenient_changes(RecordKind::Connection, &before.connections, &self.connections).wrote(favourites_moved),
            list_changes(RecordKind::Group, &before.groups, &self.groups),
            list_changes(RecordKind::Tag, &before.tags, &self.tags),
            lenient_changes(RecordKind::SshProfile, &before.ssh_profiles, &self.ssh_profiles),
            lenient_changes(
                RecordKind::CredentialProfile,
                &before.credential_profiles,
                &self.credential_profiles,
            ),
            list_changes(RecordKind::ConnectionProject, &before.projects, &self.projects),
        ]
        .into_iter()
        .filter(|entry| !entry.is_empty())
        .collect()
    }

    /// What an export writes: the connections as a file carries them, with their groups, tags and
    /// favourites, and nothing this build could not read.
    fn exported(&self) -> Self {
        let mut connections = self.connections.without_held();
        for connection in connections.iter_mut() {
            connection.name_recorded_database();
            *connection = connection.portable(true);
        }
        Self {
            connections,
            groups: self.groups.clone(),
            tags: self.tags.clone(),
            favorites: self.favorites.clone(),
            projects: self.projects.clone(),
            // An export can be put back as a connection list.
            file_access_kept: true,
            ..Self::default()
        }
    }

    // A file is untrusted, so its names are cleaned: none can look like a saved one and compare as another.
    fn imported(self) -> Self {
        let mut connections = self.connections.without_held();
        for connection in connections.iter_mut() {
            *connection = connection.portable(false);
            connection.name = crate::name_rules::shown(&connection.name);
        }
        let groups = self
            .groups
            .into_iter()
            .filter_map(|group| {
                Some(ConnectionGroup {
                    name: crate::ConnectionGroupName::cleaned_from(group.name.as_str())?,
                    ..group
                })
            })
            .collect();
        let tags = self
            .tags
            .into_iter()
            .filter_map(|tag| {
                Some(ConnectionTag {
                    name: ConnectionTagName::cleaned_from(tag.name.as_str()).ok()?,
                    ..tag
                })
            })
            .collect();
        let mut imported = Self {
            connections,
            groups,
            tags,
            favorites: self.favorites,
            projects: self.projects,
            ..Self::default()
        };
        imported.merge_tags_by_name();
        imported
    }

    // A file's tags of one name are one tag, as an import matches them by name.
    fn merge_tags_by_name(&mut self) {
        let mut kept: Vec<ConnectionTag> = Vec::with_capacity(self.tags.len());
        let mut same: HashMap<Uuid, Uuid> = HashMap::with_capacity(self.tags.len());
        let mut named: HashMap<String, Uuid> = HashMap::with_capacity(self.tags.len());
        for tag in std::mem::take(&mut self.tags) {
            match named.entry(tag.name.key()) {
                Entry::Occupied(held) => {
                    same.insert(tag.id, *held.get());
                }
                Entry::Vacant(free) => {
                    free.insert(tag.id);
                    same.insert(tag.id, tag.id);
                    kept.push(tag);
                }
            }
        }
        self.tags = kept;
        for connection in self.connections.iter_mut() {
            let mut seen = HashSet::with_capacity(connection.tags.len());
            connection.tags = std::mem::take(&mut connection.tags)
                .iter()
                .filter_map(|id| same.get(id).copied())
                .filter(|id| seen.insert(*id))
                .collect();
        }
    }
}

impl crate::document::VersionedDocument for ConnectionsDocument {
    const KIND: &'static str = "connections";
    const VERSION: u32 = 1;
}

/// The connections, their groups and tags, and the favourites, as one
/// write left them.
#[derive(Debug, Clone, Default)]
pub struct ConnectionList {
    pub connections: Arc<[SavedConnection]>,
    pub groups: Arc<[ConnectionGroup]>,
    pub tags: Arc<[ConnectionTag]>,
    pub favorites: Arc<[Uuid]>,
    pub projects: Arc<[ConnectionProject]>,
    pub ssh_profiles: Arc<[SshProfile]>,
    pub credential_profiles: Arc<[CredentialProfile]>,
    /// Ids of connections this build cannot read. The file keeps them as they were.
    pub unreadable: Arc<[Uuid]>,
    /// Ids of SSH and credential profiles this build cannot read.
    pub unreadable_profiles: Arc<[Uuid]>,
    /// `None` until the file's first write by a build that stamps one.
    pub store: Option<StoreIdentity>,
}

impl ConnectionList {
    pub fn new(connections: impl Into<Arc<[SavedConnection]>>, tags: impl Into<Arc<[ConnectionTag]>>) -> Self {
        Self {
            connections: connections.into(),
            groups: Arc::from([]),
            tags: tags.into(),
            favorites: Arc::from([]),
            projects: Arc::from([]),
            ssh_profiles: Arc::from([]),
            credential_profiles: Arc::from([]),
            unreadable: Arc::from([]),
            unreadable_profiles: Arc::from([]),
            store: None,
        }
    }

    #[must_use]
    pub fn with_groups(self, groups: impl Into<Arc<[ConnectionGroup]>>) -> Self {
        Self {
            groups: groups.into(),
            ..self
        }
    }

    #[must_use]
    pub fn with_favorites(self, favorites: impl Into<Arc<[Uuid]>>) -> Self {
        Self {
            favorites: favorites.into(),
            ..self
        }
    }

    #[must_use]
    pub fn with_projects(self, projects: impl Into<Arc<[ConnectionProject]>>) -> Self {
        Self {
            projects: projects.into(),
            ..self
        }
    }

    pub fn group_tree(&self) -> GroupTree<'_> {
        GroupTree::new(&self.groups)
    }

    pub fn is_favorite(&self, id: Uuid) -> bool {
        self.favorites.contains(&id)
    }

    pub fn connections_in(&self, group: Option<Uuid>) -> Vec<&SavedConnection> {
        let known: HashSet<Uuid> = self.groups.iter().map(|group| group.id).collect();
        let mut found: Vec<&SavedConnection> = self
            .connections
            .iter()
            .filter(|connection| connection.group_id.filter(|id| known.contains(id)) == group)
            .collect();
        found.sort_by_key(|connection| connection.order);
        found
    }

    // Every group's connections in place, built once for a caller that lists them all.
    pub fn connections_by_group(&self) -> HashMap<Option<Uuid>, Vec<&SavedConnection>> {
        let known: HashSet<Uuid> = self.groups.iter().map(|group| group.id).collect();
        let mut by_group: HashMap<Option<Uuid>, Vec<&SavedConnection>> = HashMap::new();
        for connection in self.connections.iter() {
            let group = connection.group_id.filter(|id| known.contains(id));
            by_group.entry(group).or_default().push(connection);
        }
        for members in by_group.values_mut() {
            members.sort_by_key(|connection| connection.order);
        }
        by_group
    }

    // The group the list files the connection under: one the list lacks reads as the top level.
    pub fn group_of(&self, connection: &SavedConnection) -> Option<Uuid> {
        connection
            .group_id
            .filter(|id| self.groups.iter().any(|group| group.id == *id))
    }

    /// Favourites are left out, as in the macOS library.
    pub fn recent(&self, limit: usize) -> Vec<&SavedConnection> {
        let mut opened: Vec<&SavedConnection> = self
            .connections
            .iter()
            .filter(|connection| connection.last_opened_at.is_some() && !self.is_favorite(connection.id))
            .collect();
        opened.sort_by(|left, right| {
            right
                .last_opened_at
                .cmp(&left.last_opened_at)
                .then_with(|| left.id.cmp(&right.id))
        });
        opened.truncate(limit);
        opened
    }
}

/// What the store knows about the list right now.
#[derive(Debug, Clone)]
pub enum ConnectionListState {
    /// Nothing read yet.
    Loading,
    Ready(ConnectionList),
    /// The file exists but cannot be used. The store refuses every write
    /// while in this state, because a write would destroy whatever the
    /// user could still recover by hand.
    Unavailable(Arc<DocumentProblem>),
}

/// A state plus a counter, so a view can tell a real change from a
/// re-publish of the same list.
#[derive(Debug, Clone)]
pub struct ConnectionListSnapshot {
    pub revision: u64,
    pub state: ConnectionListState,
}

/// What an import did to the list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportReport {
    /// Connections the list did not have, including one whose id was
    /// taken by a different connection and was given its own.
    pub added: usize,
    /// Connections already in the list that the file only renamed,
    /// recoloured, regrouped, retagged or gave another icon.
    pub updated: usize,
    // Each connection written, added or updated, once and in file order, for the app to open or select (core ADR 0057).
    pub connection_ids: Vec<Uuid>,
}

impl ImportReport {
    pub fn total(&self) -> usize {
        self.added + self.updated
    }
}

/// What an import will do, before it is written.
#[derive(Debug, Clone)]
pub struct ImportPreview {
    entries: Vec<ImportEntry>,
    before: ConnectionsDocument,
    after: ConnectionsDocument,
    changes: bool,
}

impl ImportPreview {
    /// Each connection of the file as it will be saved, in file order.
    pub fn entries(&self) -> &[ImportEntry] {
        &self.entries
    }

    // A file of projects or groups and no connections still changes the list.
    pub fn changes_library(&self) -> bool {
        self.changes
    }

    pub fn report(&self) -> ImportReport {
        let added = self
            .entries
            .iter()
            .filter(|entry| entry.change == ImportChange::Added)
            .count();
        // A file that lists one id twice updates the entry its first row added.
        let mut seen = HashSet::with_capacity(self.entries.len());
        let connection_ids = self
            .entries
            .iter()
            .map(|entry| entry.connection.id)
            .filter(|id| seen.insert(*id))
            .collect();
        ImportReport {
            added,
            updated: self.entries.len() - added,
            connection_ids,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportEntry {
    pub connection: SavedConnection,
    pub change: ImportChange,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportChange {
    /// A connection the list did not have, including one whose id was
    /// taken by a different connection and was given its own.
    Added,
    /// A connection already in the list that the file only renamed,
    /// recoloured, regrouped, retagged or gave another icon.
    Updated {
        /// The name it had, when the import gives it another.
        renamed_from: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveOutcome {
    Removed,
    NotPresent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Writer {
    Local,
    // A pull has no order, so it settles no membership but that of a deleted group's members.
    Pull,
}

// The file's bytes when the cache was read from it or written to it, `None` for no file.
type FileBytes = Option<Vec<u8>>;

#[derive(Debug)]
enum StoreState {
    Unloaded,
    // Boxed: the list is far larger than the other states.
    Ready(Box<ConnectionsDocument>, FileBytes),
    // `None` when the file could not be read at all.
    Unavailable(DocumentProblem, Option<FileBytes>),
}

// Whether a commit is recorded for a host that tags the file, or its digest goes back to the host that asked for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reported {
    Recorded,
    ToCaller,
}

// A write holds the mutex and a lock file from its re-read of the list to its rename, so no writer loses an entry.
#[derive(Clone)]
pub struct ConnectionStore {
    inner: Arc<StoreInner>,
}

struct StoreInner {
    path: PathBuf,
    state: Mutex<StoreState>,
    snapshot: watch::Sender<ConnectionListSnapshot>,
    journal: JournalSlot,
    // Set by a host that tags the file, which then hears of the writes the core commits itself (`written`).
    report_key: Mutex<Option<secrecy::SecretString>>,
    // The profiles synced writes deleted, once a host asks to hand them over (`handover`).
    pulled_deletions: Mutex<Option<handover::Pending>>,
}

impl ConnectionStore {
    pub fn new(paths: &crate::StoragePaths) -> Self {
        let (snapshot, _) = watch::channel(ConnectionListSnapshot {
            revision: 0,
            state: ConnectionListState::Loading,
        });
        Self {
            inner: Arc::new(StoreInner {
                path: paths.connections_file(),
                state: Mutex::new(StoreState::Unloaded),
                snapshot,
                journal: JournalSlot::default(),
                report_key: Mutex::new(None),
                pulled_deletions: Mutex::new(None),
            }),
        }
    }

    /// The journal every later write tells, or none.
    pub fn set_journal(&self, journal: Option<Arc<dyn ChangeJournal>>) {
        self.inner.journal.set(journal);
    }

    /// The file's identity, `None` until a build that stamps one writes it.
    pub fn identity_blocking(&self) -> Result<Option<StoreIdentity>, StorageError> {
        let mut state = self.lock();
        Ok(self.ensure_loaded(&mut state)?.store)
    }

    /// For a host that restored the file from a backup of its own: a new generation tells sync the
    /// file is not the one it last saw.
    pub fn start_new_generation_blocking(&self) -> Result<StoreIdentity, StorageError> {
        let mut state = self.lock_to_write();
        let mut document = self.ensure_current(&mut state)?;
        document.store = Some(StoreIdentity::fresh());
        self.commit(&mut state, document)?;
        match &*state {
            StoreState::Ready(document, _) => document.store.ok_or(StorageError::NotFound),
            StoreState::Unloaded | StoreState::Unavailable(..) => Err(StorageError::NotFound),
        }
    }

    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    pub fn subscribe(&self) -> watch::Receiver<ConnectionListSnapshot> {
        self.inner.snapshot.subscribe()
    }

    pub fn snapshot(&self) -> ConnectionListSnapshot {
        self.inner.snapshot.borrow().clone()
    }

    pub fn load_blocking(&self) -> Result<Arc<[SavedConnection]>, StorageError> {
        let mut state = self.lock();
        Ok(Arc::from(self.ensure_loaded(&mut state)?.connections.as_slice()))
    }

    pub fn tags_blocking(&self) -> Result<Arc<[ConnectionTag]>, StorageError> {
        let mut state = self.lock();
        Ok(Arc::from(self.ensure_loaded(&mut state)?.tags.as_slice()))
    }

    /// A new entry, or one that changed group, goes last in its group.
    pub fn upsert_blocking(&self, connection: SavedConnection) -> Result<(), StorageError> {
        self.put(connection.id, |_| Ok(connection))
    }

    // What a form saves, over the entry as it is at the write or as a new one.
    pub fn save_form_blocking(&self, form: SavedConnection, file: Option<FileEdit>) -> Result<(), StorageError> {
        self.put(form.id, |stored| match stored {
            Some(stored) => stored.with_form(form, file),
            None => Ok(form),
        })
    }

    fn put(
        &self,
        id: Uuid,
        entry: impl FnOnce(Option<&SavedConnection>) -> Result<SavedConnection, StorageError>,
    ) -> Result<(), StorageError> {
        let mut state = self.lock_to_write();
        let before = self.ensure_current(&mut state)?;
        let mut document = before.clone();
        let stored = before.connections.iter().find(|saved| saved.id == id);
        let mut connection = entry(stored)?;
        document.settle_place(&mut connection, stored.map(|saved| (saved.group_id, saved.order)));
        document.connections.release(id);
        // In place: entries of one order sort by where the list keeps them, as a Mac library's often do.
        match document.connections.iter_mut().find(|saved| saved.id == id) {
            Some(slot) => *slot = connection,
            None => document.connections.push(connection),
        }
        document.keep_membership(&before);
        self.commit(&mut state, document)
    }

    // One write, so no publish shows a copy at the end of its group before it moves up.
    pub fn insert_after_blocking(&self, connection: SavedConnection, after: Uuid) -> Result<(), StorageError> {
        let mut state = self.lock_to_write();
        let before = self.ensure_current(&mut state)?;
        let mut document = before.clone();
        let mut connection = connection;
        let stored = document
            .connections
            .iter()
            .find(|saved| saved.id == connection.id)
            .map(|saved| (saved.group_id, saved.order));
        document.connections.retain(|saved| saved.id != connection.id);
        let anchor = document
            .connections
            .iter()
            .find(|saved| saved.id == after)
            .map(|saved| (saved.group_id, saved.order, saved.project_id));
        match anchor {
            Some((group, order, project)) => {
                for later in document
                    .connections
                    .iter_mut()
                    .filter(|saved| saved.group_id == group && saved.order > order)
                {
                    later.order = later.order.saturating_add(1);
                }
                connection.group_id = group;
                // A copy shows beside its original, so it is in the same project.
                connection.project_id = project;
                connection.order = order.saturating_add(1);
            }
            None => document.settle_place(&mut connection, stored),
        }
        document.connections.release(connection.id);
        document.connections.push(connection);
        document.keep_membership(&before);
        self.commit(&mut state, document)
    }

    /// Deletes the connection, one this build cannot read included, since its secrets go with it.
    pub fn remove_blocking(&self, id: Uuid) -> Result<RemoveOutcome, StorageError> {
        let mut state = self.lock_to_write();
        let mut document = self.ensure_current(&mut state)?;
        if !document.connections.remove_id(id) {
            return Ok(RemoveOutcome::NotPresent);
        }
        self.commit(&mut state, document)?;
        Ok(RemoveOutcome::Removed)
    }

    /// A new tag, which no connection carries yet. A name another tag
    /// holds in any case is refused, since the two would read as one.
    pub fn create_tag_blocking(
        &self,
        name: ConnectionTagName,
        color: crate::ConnectionColor,
    ) -> Result<ConnectionTag, StorageError> {
        let mut state = self.lock_to_write();
        let mut document = self.ensure_current(&mut state)?;
        if document.tags.iter().any(|tag| tag.name.same_name(name.as_str())) {
            return Err(StorageError::TagNameTaken);
        }
        let tag = ConnectionTag::new(name, color);
        document.tags.push(tag.clone());
        self.commit(&mut state, document)?;
        Ok(tag)
    }

    /// Rename or recolour the tag with `changed`'s id, on every
    /// connection that carries it.
    pub fn update_tag_blocking(&self, changed: ConnectionTag) -> Result<(), StorageError> {
        let mut state = self.lock_to_write();
        let mut document = self.ensure_current(&mut state)?;
        if document
            .tags
            .iter()
            .any(|tag| tag.id != changed.id && tag.name.same_name(changed.name.as_str()))
        {
            return Err(StorageError::TagNameTaken);
        }
        let Some(tag) = document.tags.iter_mut().find(|tag| tag.id == changed.id) else {
            return Err(StorageError::NotFound);
        };
        if *tag == changed {
            return Ok(());
        }
        *tag = changed;
        self.commit(&mut state, document)
    }

    /// Delete a tag and take it off every connection, in one write.
    pub fn delete_tag_blocking(&self, id: Uuid) -> Result<RemoveOutcome, StorageError> {
        let mut state = self.lock_to_write();
        let mut document = self.ensure_current(&mut state)?;
        let before = document.tags.len();
        document.tags.retain(|tag| tag.id != id);
        if document.tags.len() == before {
            return Ok(RemoveOutcome::NotPresent);
        }
        for connection in document.connections.iter_mut() {
            connection.tags.retain(|tag| *tag != id);
        }
        self.commit(&mut state, document)?;
        Ok(RemoveOutcome::Removed)
    }

    /// Change the entry `id` as the list holds it at the moment of the
    /// write, so a stamp or an edit from another window in between is
    /// kept. Returns the entry as it now is, or `None` when the list has
    /// no such entry. A change that changes nothing writes nothing.
    pub fn update_blocking(
        &self,
        id: Uuid,
        change: impl FnOnce(&mut SavedConnection),
    ) -> Result<Option<SavedConnection>, StorageError> {
        self.try_update_blocking(id, |saved| {
            change(saved);
            Ok(())
        })
    }

    // A change that refuses the entry as it is now writes nothing.
    pub fn try_update_blocking(
        &self,
        id: Uuid,
        change: impl FnOnce(&mut SavedConnection) -> Result<(), StorageError>,
    ) -> Result<Option<SavedConnection>, StorageError> {
        let mut state = self.lock_to_write();
        let held = self.ensure_current(&mut state)?;
        let mut document = held.clone();
        let Some(index) = document.connections.iter().position(|saved| saved.id == id) else {
            return Ok(None);
        };
        let before = document.connections[index].clone();
        let mut changed = before.clone();
        change(&mut changed)?;
        // The keyring files the entry's secrets under its id.
        changed.id = id;
        let kept = Some((before.group_id, changed.order));
        document.settle_place(&mut changed, kept);
        document.connections[index] = changed;
        document.keep_membership(&held);
        document.tidy();
        let updated = document.connections[index].clone();
        if updated != before {
            self.commit(&mut state, document)?;
        }
        Ok(Some(updated))
    }

    // Writes the choice alone, so an edit saved at the same moment keeps its other fields. None once the connection
    // opens another file than the one the person allowed.
    pub fn allow_file_access_blocking(&self, id: Uuid, file: &str) -> Result<Option<SavedConnection>, StorageError> {
        let opens = |saved: &SavedConnection| {
            offers_file_access(&saved.driver_id)
                && !saved.opens_elsewhere()
                // The path names a file on the SSH host, which no app on the core opens.
                && !saved.ssh.as_ref().is_some_and(SavedSshConfig::opens_remote_file)
                && !file.is_empty()
                && saved.database == file
        };
        let saved = self
            .update_blocking(id, |saved| {
                if opens(saved) {
                    saved.set_allows_file_access(true);
                }
            })?
            .ok_or(StorageError::ConnectionNotFound { id })?;
        Ok(opens(&saved).then_some(saved))
    }

    // For the picker's Recent section. A connection opened without saving has no entry, so nothing is written.
    pub fn touch_last_opened_blocking(&self, id: Uuid) -> Result<(), StorageError> {
        let mut state = self.lock_to_write();
        let mut document = self.ensure_current(&mut state)?;
        let Some(connection) = document.connections.iter_mut().find(|saved| saved.id == id) else {
            return Ok(());
        };
        connection.last_opened_at = Some(Utc::now());
        self.commit(&mut state, document)
    }

    /// The saved connections as a document to hand to the user.
    ///
    /// It carries no passwords: those are in the keyring, and a file
    /// the user mails themselves is the wrong place for one. What it
    /// does carry is every host, port, user name, database name and SSH
    /// setting, which is why the UI says so before writing it.
    pub fn export_blocking(&self) -> Result<Vec<u8>, StorageError> {
        let mut state = self.lock();
        let document = self.ensure_loaded(&mut state)?;
        Ok(crate::document::encode_document(&document.exported())?)
    }

    /// Merge an exported document back into the list, as
    /// [`Self::preview_import_blocking`] and [`Self::apply_import_blocking`]
    /// do it in two steps.
    pub fn import_blocking(&self, path: &Path, bytes: &[u8]) -> Result<ImportReport, StorageError> {
        let preview = self.preview_import_blocking(path, bytes)?;
        self.apply_import_blocking(&preview)
    }

    /// What merging an exported document would do to the list, worked
    /// out without writing anything, so the user can see every host and
    /// setting the file brings before it is saved.
    ///
    /// Connections are matched by id, so re-importing a file the user
    /// exported from this machine updates the entries it came from
    /// rather than doubling them, and a file from another machine adds
    /// its own. `path` names the file in any problem reported, since
    /// the user picked it and needs to know which one was refused.
    ///
    /// The keyring keeps secrets by connection id, so an entry may only
    /// be updated by one that sends them to the same place in the same
    /// way. Anything else under a taken id is added under a new id and
    /// starts with no secrets, so a crafted file cannot point a saved
    /// connection's password at another host.
    ///
    /// An imported entry never takes a name another entry holds or held
    /// when the import began, whatever order the file lists them in, and
    /// an added one never takes the file's last-opened time, so a file
    /// cannot pass one host off as another saved connection or sort it
    /// above one. An updated entry whose name the file keeps keeps it,
    /// even when another entry has the same one.
    ///
    /// Tags are matched by id first and then by name, so importing a
    /// file twice, or a file from a machine whose `production` tag has
    /// another id, leaves one tag of each name. Groups are matched by id,
    /// then by the same name in the same place, the same way.
    pub fn preview_import_blocking(&self, path: &Path, bytes: &[u8]) -> Result<ImportPreview, StorageError> {
        self.preview_import_into_blocking(path, bytes, None)
    }

    // `project` is where a new entry the file files under no project lands; an updated one keeps its own.
    pub fn preview_import_into_blocking(
        &self,
        path: &Path,
        bytes: &[u8],
        project: Option<Uuid>,
    ) -> Result<ImportPreview, StorageError> {
        let mut incoming = crate::document::decode_document::<ConnectionsDocument>(path, bytes)
            .map_err(StorageError::DocumentUnavailable)?
            .imported();
        incoming.tidy();
        let mut state = self.lock();
        let before = self.ensure_loaded(&mut state)?;
        let mut document = before.clone();
        // By the names as they show: an imported name is cleaned, a stored one is kept as written.
        let held: HashMap<String, Uuid> = document
            .connections
            .iter()
            .map(|saved| (crate::name_rules::shown(&saved.name), saved.id))
            .collect();
        let mut entries = Vec::with_capacity(incoming.connections.len());
        // Tags ride on the connections that carry them, so a file of tags alone adds none.
        let same_tags = if incoming.connections.is_empty() {
            HashMap::new()
        } else {
            merge_tags(&mut document.tags, incoming.tags)
        };
        let into = project.filter(|id| document.projects.iter().any(|held| held.id == *id));
        let same_projects = library::merge_projects(&mut document.projects, incoming.projects);
        let landing = library::Landing {
            projects: &same_projects,
            into,
        };
        let same_groups = library::merge_groups(&mut document.groups, &incoming.groups, &landing);
        let was = before.membership();
        let saved_before: HashMap<Uuid, &SavedConnection> =
            before.connections.iter().map(|saved| (saved.id, saved)).collect();
        let landed_in = document.membership();
        let mut own_paths: HashMap<(Uuid, Option<Uuid>), Option<Uuid>> = HashMap::new();
        let mut landed: HashMap<Uuid, Uuid> = HashMap::with_capacity(incoming.connections.len());
        // Added entries follow the list's own and keep the file's order.
        let mut after: HashMap<Option<Uuid>, u32> = HashMap::new();
        // An entry this build cannot read still owns its secrets, which the keyring files by id.
        let unreadable: HashSet<Uuid> = document.connections.held_ids().into_iter().collect();
        for mut connection in std::mem::take(&mut *incoming.connections) {
            let from = connection.id;
            if unreadable.contains(&connection.id) {
                connection.id = Uuid::new_v4();
            }
            connection.tags = connection
                .tags
                .iter()
                .filter_map(|id| same_tags.get(id).copied())
                .collect();
            let filed = connection.group_id;
            connection.group_id = filed.and_then(|id| same_groups.get(&id).copied());
            // An entry the import only updates files under its own project, not the one the file's group landed in.
            if let Some(leaf) = filed
                && let Some(group) = connection.group_id
                && let Some(saved) = saved_before.get(&connection.id)
                && saved.connects_like(&connection)
            {
                let own = was.of_connection(saved);
                if landed_in.of_group(group) != own {
                    let kept = *own_paths.entry((leaf, own)).or_insert_with(|| {
                        let landing = library::Landing {
                            projects: &same_projects,
                            into: own,
                        };
                        library::merge_group_path(&mut document.groups, &incoming.groups, leaf, &landing)
                    });
                    connection.group_id = kept.or(connection.group_id);
                }
            }
            connection.project_id = match connection.group_id {
                Some(_) => None,
                None => landing.named(connection.project_id),
            };
            let last = *after
                .entry(connection.group_id)
                .or_insert_with(|| placement::next_order(&document.connections, connection.group_id));
            connection.order = connection.order.saturating_add(last);
            let entry = merge_connection(&mut document.connections, &held, connection, into);
            landed.insert(from, entry.connection.id);
            entries.push(entry);
        }
        document.keep_membership(&before);
        let settled: HashMap<Uuid, &SavedConnection> =
            document.connections.iter().map(|saved| (saved.id, saved)).collect();
        for entry in &mut entries {
            if let Some(saved) = settled.get(&entry.connection.id) {
                entry.connection.project_id = saved.project_id;
            }
        }
        // Added and never taken away: a file that lists none must not
        // clear the user's.
        let mut favorites: HashSet<Uuid> = document.favorites.iter().copied().collect();
        for id in incoming.favorites.iter().filter_map(|id| landed.get(id)) {
            if favorites.insert(*id) {
                document.favorites.push(*id);
            }
        }
        // Against the list as any write would settle it, so a membership id a pull left in place counts as no change.
        let mut settled = before.clone();
        settled.keep_membership(&before);
        let changes = document != settled;
        Ok(ImportPreview {
            entries,
            before,
            after: document,
            changes,
        })
    }

    /// Write what a preview showed. A list that changed since then is
    /// refused, since the user agreed to that preview and not another.
    pub fn apply_import_blocking(&self, preview: &ImportPreview) -> Result<ImportReport, StorageError> {
        let report = preview.report();
        let mut state = self.lock_to_write();
        let current = self.ensure_current(&mut state)?;
        if current != preview.before {
            return Err(StorageError::ImportOutdated);
        }
        // Writing a list the file left as it was would rewrite it for no reason.
        if !preview.changes_library() {
            return Ok(report);
        }
        self.commit(&mut state, preview.after.clone())?;
        Ok(report)
    }

    // Returns the name the unreadable file was moved to. Another process may have reset or rewritten it since.
    pub fn reset_unreadable_blocking(&self, now: std::time::SystemTime) -> Result<PathBuf, StorageError> {
        let mut state = self.lock_to_write();
        match self.ensure_current(&mut state) {
            Err(StorageError::DocumentUnavailable(_)) => {}
            Ok(_) => {
                return Err(StorageError::Schema(
                    "the saved connections are readable; there is nothing to reset".to_owned(),
                ));
            }
            Err(error) => return Err(error),
        }
        let moved = crate::fs::move_aside_blocking(&self.inner.path, now)?;
        *state = StoreState::Ready(Box::default(), None);
        self.forget_pulled_deletions();
        self.publish(&state);
        Ok(moved)
    }

    fn lock(&self) -> MutexGuard<'_, StoreState> {
        match self.inner.state.lock() {
            Ok(guard) => guard,
            // A panic mid-mutation leaves the cache suspect, so drop it
            // and read the file again.
            Err(poisoned) => {
                let mut guard = poisoned.into_inner();
                *guard = StoreState::Unloaded;
                guard
            }
        }
    }

    fn lock_to_write(&self) -> WriteGuard<'_> {
        let state = self.lock();
        let file = crate::fs::lock_beside_blocking(&self.inner.path);
        WriteGuard::new(state, file, &self.inner.journal)
    }

    fn ensure_loaded(&self, state: &mut StoreState) -> Result<ConnectionsDocument, StorageError> {
        self.refresh(state, false)
    }

    fn ensure_current(&self, state: &mut WriteGuard<'_>) -> Result<ConnectionsDocument, StorageError> {
        self.refresh(state, true)
    }

    // A file that cannot be read keeps the list for a read and refuses a write, which would land over unseen bytes.
    fn refresh(&self, state: &mut StoreState, writing: bool) -> Result<ConnectionsDocument, StorageError> {
        let path = self.inner.path.as_path();
        match read_bytes(path) {
            Ok(found) => {
                let unchanged = match &*state {
                    StoreState::Ready(_, seen) | StoreState::Unavailable(_, Some(seen)) => *seen == found,
                    StoreState::Unloaded | StoreState::Unavailable(_, None) => false,
                };
                if !unchanged {
                    let decoded = decode(path, found.as_deref());
                    *state = match decoded {
                        Ok(document) => StoreState::Ready(Box::new(document), found),
                        Err(problem) => StoreState::Unavailable(problem, Some(found)),
                    };
                    self.publish(state);
                }
            }
            Err(source) => {
                if let StoreState::Ready(document, _) = &*state {
                    if writing {
                        return Err(StorageError::Io {
                            path: path.to_owned(),
                            source,
                        });
                    }
                    return Ok((**document).clone());
                }
                let problem = DocumentProblem::new(
                    path,
                    DocumentProblemKind::Unreadable {
                        detail: source.to_string(),
                    },
                );
                if !matches!(&*state, StoreState::Unavailable(held, None) if *held == problem) {
                    *state = StoreState::Unavailable(problem, None);
                    self.publish(state);
                }
            }
        }
        match state {
            StoreState::Ready(document, _) => Ok((**document).clone()),
            StoreState::Unavailable(problem, _) => Err(StorageError::DocumentUnavailable(problem.clone())),
            StoreState::Unloaded => unreachable!("just loaded"),
        }
    }

    // A change that changes nothing writes nothing.
    fn edit<T>(
        &self,
        change: impl FnOnce(&mut ConnectionsDocument) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.change(Writer::Local, change)
    }

    fn change<T>(
        &self,
        writer: Writer,
        change: impl FnOnce(&mut ConnectionsDocument) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut state = self.lock_to_write();
        let before = self.ensure_current(&mut state)?;
        let mut document = before.clone();
        let outcome = change(&mut document)?;
        match writer {
            Writer::Local => document.keep_membership(&before),
            Writer::Pull => document.keep_membership_of_released(&before),
        }
        document.tidy();
        if document != before {
            self.commit(&mut state, document)?;
        }
        Ok(outcome)
    }

    fn commit(&self, state: &mut WriteGuard<'_>, document: ConnectionsDocument) -> Result<(), StorageError> {
        self.commit_as(state, document, Reported::Recorded)
    }

    // Write first, then adopt, so a failed write leaves the file and the cache as they were.
    fn commit_as(
        &self,
        state: &mut WriteGuard<'_>,
        mut document: ConnectionsDocument,
        reported: Reported,
    ) -> Result<(), StorageError> {
        document.tidy();
        let changed = match &**state {
            StoreState::Ready(before, _) => document.changes(before),
            StoreState::Unloaded | StoreState::Unavailable(..) => document.changes(&ConnectionsDocument::default()),
        };
        document.store = Some(StoreIdentity::after_write(document.store));
        document.file_access_kept = true;
        let bytes = crate::document::encode_document(&document.as_recorded())?;
        crate::upgrade_copies::keep_before_write_blocking::<ConnectionsDocument>(&self.inner.path)?;
        // Before the list itself, so a deleted connection is never gone from the list but kept in a
        // copy, and a failed trim leaves both as they were for the next write to try again.
        let kept = document.connection_ids().iter().map(Uuid::to_string).collect();
        crate::upgrade_copies::trim_connection_copies_blocking(&self.inner.path, &kept)?;
        let recorded = match reported {
            Reported::Recorded => self.record_write(state, library::bytes_digest(state), &bytes),
            Reported::ToCaller => None,
        };
        if let Err(error) = crate::fs::write_private_blocking(&self.inner.path, &bytes) {
            if let Some(digest) = recorded {
                self.forget_write(&digest);
            }
            return Err(error);
        }
        state.changed(changed);
        **state = StoreState::Ready(Box::new(document), Some(bytes));
        self.publish(state);
        Ok(())
    }

    fn publish(&self, state: &StoreState) {
        let next = match state {
            StoreState::Unloaded => ConnectionListState::Loading,
            StoreState::Ready(document, _) => ConnectionListState::Ready(document.list()),
            StoreState::Unavailable(problem, _) => ConnectionListState::Unavailable(Arc::new(problem.clone())),
        };
        let revision = self.inner.snapshot.borrow().revision + 1;
        // send() drops the value when no receiver is alive, which would
        // leave the snapshot stale before the first window opens.
        self.inner
            .snapshot
            .send_replace(ConnectionListSnapshot { revision, state: next });
    }
}

impl std::fmt::Debug for ConnectionStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionStore")
            .field("path", &self.inner.path)
            .finish()
    }
}

fn read_bytes(path: &Path) -> std::io::Result<FileBytes> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

// No file is an empty list, not a problem: a first run has none.
fn decode(path: &Path, bytes: Option<&[u8]>) -> Result<ConnectionsDocument, DocumentProblem> {
    let Some(bytes) = bytes.filter(|bytes| !bytes.iter().all(u8::is_ascii_whitespace)) else {
        return Ok(ConnectionsDocument::default());
    };
    let mut document = crate::document::decode_document::<ConnectionsDocument>(path, bytes)?;
    document.tidy();
    Ok(document)
}

// Maps rather than scans: a crafted file of many entries must not make every write hold the store.
fn lenient_changes<T: Identified + PartialEq>(
    kind: RecordKind,
    before: &Lenient<T>,
    after: &Lenient<T>,
) -> JournalEntry {
    let (was, now) = (entries_of(before), entries_of(after));
    let was_at: HashMap<Uuid, Result<&T, &Value>> = was.iter().rev().copied().collect();
    let now_at: HashSet<Uuid> = now.iter().map(|(id, _)| *id).collect();
    JournalEntry::new(kind)
        .wrote(
            now.iter()
                .filter(|(id, entry)| was_at.get(id) != Some(entry))
                .map(|(id, _)| RecordRef::Id(*id)),
        )
        .deleted(
            was.iter()
                .filter(|(id, _)| !now_at.contains(id))
                .map(|(id, _)| RecordRef::Id(*id)),
        )
}

fn entries_of<T: Identified>(list: &Lenient<T>) -> Vec<(Uuid, Result<&T, &Value>)> {
    list.iter()
        .map(|entry| (entry.id(), Ok(entry)))
        .chain(list.held_entries().map(|(id, entry)| (id, Err(entry))))
        .collect()
}

fn list_changes<T: Identified + PartialEq>(kind: RecordKind, before: &[T], after: &[T]) -> JournalEntry {
    let was: HashMap<Uuid, &T> = before.iter().map(|entry| (entry.id(), entry)).collect();
    let now: HashSet<Uuid> = after.iter().map(Identified::id).collect();
    JournalEntry::new(kind)
        .wrote(
            after
                .iter()
                .filter(|entry| was.get(&entry.id()).is_none_or(|held| *held != *entry))
                .map(|entry| RecordRef::Id(entry.id())),
        )
        .deleted(
            before
                .iter()
                .filter(|entry| !now.contains(&entry.id()))
                .map(|entry| RecordRef::Id(entry.id())),
        )
}

/// Bring the file's tags into `local` and say which local tag each of
/// the file's ids now stands for. A tag the list has by id takes the
/// file's colour, and its name unless another tag holds that name; one
/// the list has by name only is that tag; any other is added.
fn merge_tags(local: &mut Vec<ConnectionTag>, incoming: Vec<ConnectionTag>) -> HashMap<Uuid, Uuid> {
    // Maps rather than scans: a crafted file of many tags must not make
    // an import hold the store for minutes.
    let mut at: HashMap<Uuid, usize> = local.iter().enumerate().map(|(index, tag)| (tag.id, index)).collect();
    let mut named: HashMap<String, Uuid> = local.iter().map(|tag| (tag.name.key(), tag.id)).collect();
    let mut same = HashMap::with_capacity(incoming.len());
    // Renames first, so a name one of them frees or takes decides the
    // rest whatever order the file lists them in.
    let (known, unknown): (Vec<ConnectionTag>, Vec<ConnectionTag>) =
        incoming.into_iter().partition(|tag| at.contains_key(&tag.id));
    for tag in known.into_iter().chain(unknown) {
        let key = tag.name.key();
        if let Some(&index) = at.get(&tag.id) {
            let held = &mut local[index];
            if named.get(&key).is_none_or(|owner| *owner == tag.id) {
                named.remove(&held.name.key());
                named.insert(key, tag.id);
                held.name = tag.name;
            }
            held.color = tag.color;
            same.insert(tag.id, tag.id);
        } else if let Some(&owner) = named.get(&key) {
            same.insert(tag.id, owner);
        } else {
            at.insert(tag.id, local.len());
            named.insert(key, tag.id);
            same.insert(tag.id, tag.id);
            local.push(tag);
        }
    }
    same
}

/// An updated entry keeps its place unless it changed group.
fn merge_connection(
    list: &mut Vec<SavedConnection>,
    held: &HashMap<String, Uuid>,
    mut connection: SavedConnection,
    into: Option<Uuid>,
) -> ImportEntry {
    // Only a new entry lands in the project the import was started in.
    let added = |mut connection: SavedConnection| {
        if connection.group_id.is_none() {
            connection.project_id = connection.project_id.or(into);
        }
        connection
    };
    match list.iter().position(|saved| saved.id == connection.id) {
        Some(index) if list[index].connects_like(&connection) => {
            // Two connections saved without a name to one server share
            // one, and re-importing their export must rename neither.
            let name = if connection.name == crate::name_rules::shown(&list[index].name) {
                list[index].name.clone()
            } else {
                unclaimed_name(list, held, &connection.name, Some(connection.id))
            };
            let order = if list[index].group_id == connection.group_id {
                list[index].order
            } else {
                placement::next_order(list, connection.group_id)
            };
            let existing = &mut list[index];
            let before = std::mem::replace(&mut existing.name, name);
            existing.color = connection.color;
            existing.group_id = connection.group_id;
            if connection.project_id.is_some() {
                existing.project_id = connection.project_id;
            }
            existing.order = order;
            existing.tags = connection.tags;
            existing.icon = connection.icon;
            let renamed_from = (existing.name != before).then_some(before);
            ImportEntry {
                connection: existing.clone(),
                change: ImportChange::Updated { renamed_from },
            }
        }
        Some(_) => {
            connection.id = Uuid::new_v4();
            ImportEntry {
                connection: add_imported(list, held, added(connection)),
                change: ImportChange::Added,
            }
        }
        None => ImportEntry {
            connection: add_imported(list, held, added(connection)),
            change: ImportChange::Added,
        },
    }
}

/// Add an entry the import brought. Two rows of one name, one of them
/// pointing somewhere else, would leave the user guessing which is
/// theirs, and a file's last-opened time is no open on this machine.
fn add_imported(
    list: &mut Vec<SavedConnection>,
    held: &HashMap<String, Uuid>,
    mut connection: SavedConnection,
) -> SavedConnection {
    connection.name = unclaimed_name(list, held, &connection.name, None);
    connection.last_opened_at = None;
    list.push(connection.clone());
    connection
}

/// `name`, or a suffixed one when an entry other than `owner` holds it.
fn unclaimed_name(list: &[SavedConnection], held: &HashMap<String, Uuid>, name: &str, owner: Option<Uuid>) -> String {
    let shown: Vec<(String, Uuid)> = list
        .iter()
        .map(|saved| (crate::name_rules::shown(&saved.name), saved.id))
        .collect();
    let taken: Vec<&str> = shown
        .iter()
        .map(|(name, id)| (name.as_str(), *id))
        .chain(held.iter().map(|(name, id)| (name.as_str(), *id)))
        .filter(|(_, id)| Some(*id) != owner)
        .map(|(name, _)| name)
        .collect();
    if taken.contains(&name) {
        suffixed_name(name, "imported", &taken)
    } else {
        name.to_owned()
    }
}

/// `name (suffix)`, then `name (suffix 2)` and on, until one is free.
fn suffixed_name(name: &str, suffix: &str, taken: &[&str]) -> String {
    let first = format!("{name} ({suffix})");
    if !taken.contains(&first.as_str()) {
        return first;
    }
    // A name is short and the list is a person's own connections, so
    // counting up from two is bounded by how many imports took it.
    (2..)
        .map(|n| format!("{name} ({suffix} {n})"))
        .find(|candidate| !taken.contains(&candidate.as_str()))
        .unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc as StdArc;

    fn saved(name: &str) -> SavedConnection {
        SavedConnection {
            id: Uuid::new_v4(),
            name: name.to_owned(),
            driver_id: "postgres".to_owned(),
            host: "db.internal".to_owned(),
            port: 5432,
            database: "app".to_owned(),
            username: "postgres".to_owned(),
            tls: TlsConfig::verify_full(),
            safe_mode: tablepro_core::SafeModeLevel::Silent,
            external_access: tablepro_core::ExternalAccess::ReadOnly,
            ai_policy: tablepro_core::AiPolicy::Ask,
            query_timeout_secs: None,
            auth_mode: AuthMode::Password,
            ssh: None,
            last_opened_at: Some(Utc::now()),
            color: None,
            group_id: None,
            project_id: None,
            order: 0,
            tags: Vec::new(),
            icon: None,
            options: Default::default(),
            details: Default::default(),
            device: Default::default(),
            unknown: Default::default(),
        }
    }

    use tempfile::TempDir;

    use super::*;

    fn sample_connection() -> SavedConnection {
        SavedConnection {
            id: Uuid::new_v4(),
            name: "Local Postgres".into(),
            driver_id: "postgres".into(),
            host: "localhost".into(),
            port: 5432,
            database: "postgres".into(),
            username: "postgres".into(),
            tls: TlsConfig::disabled(),
            safe_mode: tablepro_core::SafeModeLevel::Silent,
            external_access: tablepro_core::ExternalAccess::ReadOnly,
            ai_policy: tablepro_core::AiPolicy::Ask,
            query_timeout_secs: None,
            auth_mode: AuthMode::Password,
            ssh: None,
            last_opened_at: None,
            color: None,
            group_id: None,
            project_id: None,
            order: 0,
            tags: Vec::new(),
            icon: None,
            options: Default::default(),
            details: Default::default(),
            device: Default::default(),
            unknown: Default::default(),
        }
    }

    fn store(root: &TempDir) -> ConnectionStore {
        ConnectionStore::new(&crate::StoragePaths::under(
            root.path(),
            "tablepro",
            "app.tablepro.TablePro",
        ))
    }

    fn seed(root: &TempDir, contents: &str) -> PathBuf {
        let paths = crate::StoragePaths::under(root.path(), "tablepro", "app.tablepro.TablePro");
        let path = paths.connections_file();
        std::fs::create_dir_all(path.parent().expect("parent")).expect("create");
        std::fs::write(&path, contents).expect("seed");
        path
    }

    #[test]
    fn missing_file_is_ready_empty() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);

        let list = store.load_blocking().expect("load");

        assert!(list.is_empty());
        assert!(matches!(store.snapshot().state, ConnectionListState::Ready(_)));
    }

    #[test]
    fn upsert_then_load_round_trips() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let connection = sample_connection();

        store.upsert_blocking(connection.clone()).expect("upsert");
        let reopened = ConnectionStore::new(&crate::StoragePaths::under(
            root.path(),
            "tablepro",
            "app.tablepro.TablePro",
        ));
        let list = reopened.load_blocking().expect("load");

        assert_eq!(list.len(), 1);
        assert_eq!(list[0], connection);
    }

    #[test]
    fn f003_truncated_file_is_unavailable_and_upsert_leaves_bytes_identical() {
        let root = TempDir::new().expect("tempdir");
        let path = seed(&root, r#"{"version": 1, "connections": [{"id":"#);
        let before = std::fs::read(&path).expect("read");
        let store = store(&root);

        let refused = store.upsert_blocking(sample_connection());

        assert!(
            matches!(refused, Err(StorageError::DocumentUnavailable(_))),
            "{refused:?}"
        );
        assert_eq!(std::fs::read(&path).expect("read"), before);
        assert!(matches!(store.snapshot().state, ConnectionListState::Unavailable(_)));
    }

    #[test]
    fn f003_a_newer_version_is_never_written() {
        let root = TempDir::new().expect("tempdir");
        let path = seed(&root, r#"{"version": 4, "connections": []}"#);
        let before = std::fs::read(&path).expect("read");
        let store = store(&root);

        let refused = store.upsert_blocking(sample_connection());

        assert!(matches!(refused, Err(StorageError::DocumentUnavailable(_))));
        assert_eq!(std::fs::read(&path).expect("read"), before);
        let ConnectionListState::Unavailable(problem) = store.snapshot().state else {
            panic!("expected Unavailable");
        };
        assert!(problem.is_newer_version());
    }

    #[test]
    fn missing_version_is_refused() {
        let root = TempDir::new().expect("tempdir");
        seed(&root, r#"{"connections": []}"#);

        let refused = store(&root).load_blocking();

        assert!(matches!(refused, Err(StorageError::DocumentUnavailable(_))));
    }

    /// Seeds `contents`, saves another connection beside it, and returns the list and the file.
    fn held_through_a_write(contents: &str) -> (ConnectionList, serde_json::Value) {
        let root = TempDir::new().expect("tempdir");
        let path = seed(&root, contents);
        let store = store(&root);
        store.upsert_blocking(sample_connection()).expect("a save beside it");
        let raw = serde_json::from_slice(&std::fs::read(path).expect("read")).expect("json");
        (store.list_blocking().expect("the list"), raw)
    }

    fn held_entry(raw: &serde_json::Value) -> Option<&serde_json::Value> {
        raw["connections"]
            .as_array()?
            .iter()
            .find(|entry| entry["id"] == "550e8400-e29b-41d4-a716-446655440000")
    }

    #[test]
    fn unknown_auth_mode_is_held_not_dropped() {
        let (list, raw) = held_through_a_write(&connections_json(r#","auth_mode":"from_the_future""#));

        // Dropping it would lose the connection the moment a newer auth mode appears, and reading
        // it as another mode would connect some other way.
        assert_eq!(list.connections.len(), 1);
        assert_eq!(list.unreadable.len(), 1);
        assert_eq!(held_entry(&raw).expect("kept")["auth_mode"], "from_the_future");
    }

    #[test]
    fn an_entry_without_a_level_a_policy_or_an_access_level_is_held_not_guessed() {
        for (field, value) in [
            ("safe_mode", r#""off""#),
            ("external_access", r#""read_only""#),
            ("ai_policy", r#""ask""#),
        ] {
            let full = connections_json("");
            let without = full.replace(&format!(r#","{field}":{value}"#), "");
            assert_ne!(without, full, "{field}");

            let (list, raw) = held_through_a_write(&without);

            // Guessing would drop a guard the user set.
            assert!(list.connections.iter().all(|saved| saved.name != "n"), "{field}");
            assert_eq!(list.unreadable.len(), 1, "{field}");
            assert!(held_entry(&raw).expect("kept").get(field).is_none(), "{field}");
        }
    }

    #[test]
    fn an_entry_without_tls_is_held_not_guessed() {
        let full = connections_json("");
        let without = full.replace(r#","tls":{"mode":"disable"}"#, "");
        assert_ne!(without, full);

        let (list, raw) = held_through_a_write(&without);

        // A guessed mode could connect in the clear.
        assert!(list.connections.iter().all(|saved| saved.name != "n"));
        assert_eq!(list.unreadable.len(), 1);
        assert!(held_entry(&raw).expect("kept").get("tls").is_none());
    }

    #[test]
    fn a_tls_configuration_round_trips_with_its_files() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mut connection = sample_connection();
        connection.tls = TlsConfig {
            ca_file: Some(PathBuf::from("/etc/ssl/db-ca.pem")),
            server_name: Some("db.example.com".to_owned()),
            ..TlsConfig::verify_full()
        };

        store.upsert_blocking(connection.clone()).expect("upsert");
        let list = store.load_blocking().expect("load");

        assert_eq!(list[0].tls, connection.tls);
    }

    fn with_ssh(auth: SavedSshAuth) -> SavedConnection {
        SavedConnection {
            ssh: Some(SavedSshConfig {
                host: "bastion.example.com".to_owned(),
                port: Some(2222),
                username: Some("deploy".to_owned()),
                jump_hosts: Vec::new(),
                auth,
                enabled: true,
                kept_key_path: None,
                agent_socket: None,
                totp: Default::default(),
                remote_file: Default::default(),
                unknown: Default::default(),
            }),
            database: "shop".to_owned(),
            ..sample_connection()
        }
    }

    #[test]
    fn secret_targets_name_what_each_secret_unlocks() {
        let key = with_ssh(SavedSshAuth::PrivateKey {
            path: Some(PathBuf::from("/home/u/.ssh/id_ed25519")),
            has_passphrase: true,
        });

        assert_eq!(
            key.secret_target(SecretKind::DatabasePassword),
            "postgres@localhost:5432/shop"
        );
        assert_eq!(key.secret_target(SecretKind::SshPassword), "deploy@bastion.example.com");
        assert_eq!(key.secret_target(SecretKind::SshPassphrase), "/home/u/.ssh/id_ed25519");
        assert!(key.has_stored_passphrase());
        assert_eq!(key.ssh_key_path(), Some(Path::new("/home/u/.ssh/id_ed25519")));
    }

    #[test]
    fn a_passphrase_without_a_key_file_names_the_host() {
        let agent_key = with_ssh(SavedSshAuth::PrivateKey {
            path: None,
            has_passphrase: false,
        });

        assert_eq!(
            agent_key.secret_target(SecretKind::SshPassphrase),
            "deploy@bastion.example.com"
        );
        assert!(!agent_key.has_stored_passphrase());
        assert_eq!(
            sample_connection().secret_target(SecretKind::SshPassword),
            "localhost",
            "no SSH section falls back to the database host"
        );
    }

    #[test]
    fn concurrent_upserts_all_persist() {
        let root = TempDir::new().expect("tempdir");
        let store = StdArc::new(store(&root));

        let handles: Vec<_> = (0..16)
            .map(|index| {
                let store = StdArc::clone(&store);
                std::thread::spawn(move || {
                    let mut connection = sample_connection();
                    connection.name = format!("connection {index}");
                    store.upsert_blocking(connection).expect("upsert");
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("join");
        }

        let list = store.load_blocking().expect("load");
        assert_eq!(list.len(), 16, "an interleaved read-modify-write lost entries");
    }

    // Two stores on one root stand for two app processes.
    #[test]
    fn a_connect_keeps_a_connection_another_process_saved_after_this_one_read_the_list() {
        let root = TempDir::new().expect("tempdir");
        let mine = store(&root);
        let theirs = store(&root);
        let opened = sample_connection();
        mine.upsert_blocking(opened.clone()).expect("upsert");
        let added = SavedConnection {
            name: "Added elsewhere".to_owned(),
            ..sample_connection()
        };
        theirs.upsert_blocking(added.clone()).expect("their save");

        mine.touch_last_opened_blocking(opened.id).expect("touch");

        let saved = store(&root).load_blocking().expect("load");
        assert!(
            saved.iter().any(|connection| connection.id == added.id),
            "the connect wrote over the other process's save"
        );
        let ConnectionListState::Ready(list) = mine.snapshot().state else {
            panic!("expected Ready");
        };
        assert_eq!(list.connections.len(), 2, "the list read again was not published");
    }

    #[test]
    fn two_stores_on_one_file_writing_at_once_lose_nothing() {
        let root = TempDir::new().expect("tempdir");
        let stores = [store(&root), store(&root)];

        let handles: Vec<_> = (0..16)
            .map(|index| {
                let store = stores[index % 2].clone();
                std::thread::spawn(move || {
                    let mut connection = sample_connection();
                    connection.name = format!("connection {index}");
                    store.upsert_blocking(connection).expect("upsert");
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("join");
        }

        assert_eq!(
            store(&root).load_blocking().expect("load").len(),
            16,
            "one store's write went over the other's"
        );
    }

    #[test]
    fn a_save_goes_ahead_when_the_lock_file_cannot_be_opened() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mut lock = store.path().as_os_str().to_owned();
        lock.push(".lock");
        std::fs::create_dir_all(PathBuf::from(lock)).expect("a directory in its place");

        store.upsert_blocking(sample_connection()).expect("the save");

        assert_eq!(store.load_blocking().expect("load").len(), 1);
    }

    #[test]
    fn a_file_broken_by_hand_after_the_list_was_read_is_never_written_over() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        store.upsert_blocking(sample_connection()).expect("upsert");
        std::fs::write(store.path(), b"{ half an edit").expect("the hand edit");

        let refused = store.upsert_blocking(sample_connection());

        assert!(
            matches!(refused, Err(StorageError::DocumentUnavailable(_))),
            "{refused:?}"
        );
        assert_eq!(std::fs::read(store.path()).expect("read"), b"{ half an edit");
        assert!(matches!(store.snapshot().state, ConnectionListState::Unavailable(_)));
    }

    #[test]
    fn a_list_that_cannot_be_read_again_still_shows_and_refuses_writes() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        store.upsert_blocking(sample_connection()).expect("upsert");
        let revision = store.snapshot().revision;
        std::fs::remove_file(store.path()).expect("remove");
        std::fs::create_dir(store.path()).expect("a directory in its place");

        assert_eq!(store.load_blocking().expect("the list read before").len(), 1);
        let refused = store.upsert_blocking(sample_connection());

        assert!(matches!(refused, Err(StorageError::Io { .. })), "{refused:?}");
        assert_eq!(store.snapshot().revision, revision);
    }

    #[test]
    fn a_reset_another_process_already_made_moves_nothing_aside() {
        let root = TempDir::new().expect("tempdir");
        seed(&root, "not json at all");
        let mine = store(&root);
        let theirs = store(&root);
        mine.load_blocking().expect_err("unavailable");
        theirs
            .reset_unreadable_blocking(std::time::SystemTime::now())
            .expect("their reset");
        theirs.upsert_blocking(sample_connection()).expect("their save");

        let refused = mine.reset_unreadable_blocking(std::time::SystemTime::now());

        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(mine.load_blocking().expect("the list").len(), 1);
    }

    #[test]
    fn touch_missing_id_does_not_write() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        store.upsert_blocking(sample_connection()).expect("upsert");
        let path = store.path().to_owned();
        let before = std::fs::read(&path).expect("read");
        let revision = store.snapshot().revision;

        store.touch_last_opened_blocking(Uuid::new_v4()).expect("touch");

        assert_eq!(std::fs::read(&path).expect("read"), before);
        assert_eq!(store.snapshot().revision, revision);
    }

    #[test]
    fn touch_stamps_a_present_id() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let connection = sample_connection();
        store.upsert_blocking(connection.clone()).expect("upsert");

        store.touch_last_opened_blocking(connection.id).expect("touch");

        let list = store.load_blocking().expect("load");
        assert!(list[0].last_opened_at.is_some());
    }

    #[test]
    fn remove_reports_whether_it_removed_anything() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let connection = sample_connection();
        store.upsert_blocking(connection.clone()).expect("upsert");

        assert_eq!(
            store.remove_blocking(connection.id).expect("remove"),
            RemoveOutcome::Removed
        );
        assert_eq!(
            store.remove_blocking(connection.id).expect("remove again"),
            RemoveOutcome::NotPresent
        );
        assert!(store.load_blocking().expect("load").is_empty());
    }

    #[test]
    fn reset_returns_created_path_with_original_bytes_then_upsert_succeeds() {
        let root = TempDir::new().expect("tempdir");
        let path = seed(&root, "not json at all");
        let original = std::fs::read(&path).expect("read");
        let store = store(&root);
        store.load_blocking().expect_err("unavailable");

        let moved = store
            .reset_unreadable_blocking(std::time::SystemTime::now())
            .expect("reset");

        assert_eq!(std::fs::read(&moved).expect("read moved"), original);
        assert!(!path.exists());
        store.upsert_blocking(sample_connection()).expect("upsert after reset");
        assert_eq!(store.load_blocking().expect("load").len(), 1);
    }

    #[test]
    fn reset_is_refused_while_the_list_is_readable() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        store.load_blocking().expect("load");

        let refused = store.reset_unreadable_blocking(std::time::SystemTime::now());

        assert!(refused.is_err());
    }

    #[test]
    fn snapshot_revision_increments_per_successful_mutation() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let connection = sample_connection();

        let start = store.snapshot().revision;
        store.load_blocking().expect("load");
        let after_load = store.snapshot().revision;
        store.upsert_blocking(connection.clone()).expect("upsert");
        let after_upsert = store.snapshot().revision;
        store.touch_last_opened_blocking(Uuid::new_v4()).expect("no-op touch");
        let after_noop = store.snapshot().revision;

        assert!(after_load > start);
        assert_eq!(after_upsert, after_load + 1);
        assert_eq!(after_noop, after_upsert, "a no-op must not publish");
    }

    #[test]
    fn a_subscriber_sees_the_new_list() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mut receiver = store.subscribe();

        store.upsert_blocking(sample_connection()).expect("upsert");

        let snapshot = receiver.borrow_and_update().clone();
        let ConnectionListState::Ready(list) = snapshot.state else {
            panic!("expected Ready");
        };
        assert_eq!(list.connections.len(), 1);
    }

    #[test]
    fn saved_ssh_config_round_trips_optional_port_user_and_jumps() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let path = store.path().to_owned();
        let mut full = sample_connection();
        full.ssh = Some(SavedSshConfig {
            host: "bastion.example.com".into(),
            port: Some(2222),
            username: Some("deploy".into()),
            jump_hosts: SshJumpHost::parse_list("ops@jump1:2200, [fd00::1]"),
            auth: SavedSshAuth::PrivateKey {
                path: Some(PathBuf::from("/home/u/.ssh/id_ed25519")),
                has_passphrase: true,
            },
            enabled: true,
            kept_key_path: None,
            agent_socket: None,
            totp: Default::default(),
            remote_file: Default::default(),
            unknown: Default::default(),
        });
        let mut minimal = sample_connection();
        minimal.ssh = Some(SavedSshConfig {
            host: "bastion".into(),
            port: None,
            username: None,
            jump_hosts: Vec::new(),
            auth: SavedSshAuth::Agent,
            enabled: true,
            kept_key_path: None,
            agent_socket: None,
            totp: Default::default(),
            remote_file: Default::default(),
            unknown: Default::default(),
        });

        store.upsert_blocking(full.clone()).expect("upsert full");
        store.upsert_blocking(minimal.clone()).expect("upsert minimal");
        // A new entry goes last in its group.
        let minimal = SavedConnection { order: 1, ..minimal };
        assert_eq!(store.load_blocking().expect("load").to_vec(), vec![full, minimal]);

        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).expect("read")).expect("json");
        let minimal_ssh = &raw["connections"][1]["ssh"];
        assert!(minimal_ssh.get("port").is_none());
        assert!(minimal_ssh.get("username").is_none());
        assert!(minimal_ssh.get("jump_hosts").is_none());
    }
    #[test]
    fn each_ssh_auth_mode_round_trips() {
        let cases = [
            (SavedSshAuth::Agent, "agent"),
            (
                SavedSshAuth::PrivateKey {
                    path: None,
                    has_passphrase: false,
                },
                "private_key",
            ),
            (SavedSshAuth::Password, "password"),
            (SavedSshAuth::KeyboardInteractive, "keyboard_interactive"),
        ];
        for (auth, kind) in cases {
            let json = serde_json::to_value(&auth).unwrap();
            assert_eq!(json["kind"], kind);
            assert_eq!(serde_json::from_value::<SavedSshAuth>(json).unwrap(), auth);
        }
    }
    #[test]
    fn unknown_ssh_auth_kind_fails_to_parse() {
        assert!(serde_json::from_str::<SavedSshAuth>(r#"{"kind":"gssapi"}"#).is_err());
    }

    #[test]
    fn an_export_holds_every_connection() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        store.upsert_blocking(saved("production")).expect("upsert");
        store.upsert_blocking(saved("staging")).expect("upsert");

        let bytes = store.export_blocking().expect("export");
        let text = String::from_utf8(bytes).expect("utf-8");

        assert!(text.contains("production"), "{text}");
        assert!(text.contains("staging"), "{text}");
        assert!(text.contains("\"version\": 1"), "{text}");
    }

    /// Every key in `value`, however deep, so a secret cannot be added
    /// to a nested struct without this noticing.
    fn keys(value: &serde_json::Value, found: &mut Vec<String>) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, child) in map {
                    found.push(key.clone());
                    keys(child, found);
                }
            }
            serde_json::Value::Array(items) => items.iter().for_each(|item| keys(item, found)),
            _ => {}
        }
    }

    #[test]
    fn an_export_carries_no_secret() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mut connection = saved("production");
        connection.ssh = Some(SavedSshConfig {
            host: "bastion.internal".to_owned(),
            port: Some(22),
            username: Some("deploy".to_owned()),
            jump_hosts: SshJumpHost::parse_list("edge.internal"),
            auth: SavedSshAuth::PrivateKey {
                path: Some(PathBuf::from("/home/me/.ssh/id_ed25519")),
                has_passphrase: true,
            },
            enabled: true,
            kept_key_path: None,
            agent_socket: None,
            totp: Default::default(),
            remote_file: Default::default(),
            unknown: Default::default(),
        });
        store.upsert_blocking(connection).expect("upsert");

        let bytes = store.export_blocking().expect("export");
        let mut found = Vec::new();
        keys(&serde_json::from_slice(&bytes).expect("json"), &mut found);

        // Secrets live in the keyring. The structs have no field for
        // one, and this is the guard against ever adding it.
        for key in &found {
            let lowered = key.to_lowercase();
            assert!(
                !(lowered.contains("password") || lowered.contains("passphrase") || lowered.contains("secret"))
                    || lowered == "has_passphrase",
                "the export carries a {key} field: {found:?}"
            );
        }
        assert!(found.contains(&"has_passphrase".to_owned()), "{found:?}");
    }

    #[test]
    fn an_export_imports_back_into_an_empty_list() {
        let source_root = TempDir::new().expect("tempdir");
        let source = store(&source_root);
        source.upsert_blocking(saved("production")).expect("upsert");
        let bytes = source.export_blocking().expect("export");

        let target_root = TempDir::new().expect("tempdir");
        let target = store(&target_root);
        let report = target
            .import_blocking(Path::new("/tmp/connections.json"), &bytes)
            .expect("import");

        assert_eq!((report.added, report.updated), (1, 0));
        let list = target.load_blocking().expect("load");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "production");
    }

    #[test]
    fn importing_the_same_file_twice_updates_rather_than_doubles() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mut connection = saved("production");
        store.upsert_blocking(connection.clone()).expect("upsert");
        connection.name = "production (renamed)".to_owned();
        let document = ConnectionsDocument {
            connections: vec![connection].into(),
            ..ConnectionsDocument::default()
        };
        let bytes = crate::document::encode_document(&document).expect("encode");

        let first = store.import_blocking(Path::new("/tmp/c.json"), &bytes).expect("import");
        let second = store.import_blocking(Path::new("/tmp/c.json"), &bytes).expect("import");

        assert_eq!((first.added, first.updated), (0, 1));
        assert_eq!((second.added, second.updated), (0, 1));
        let list = store.load_blocking().expect("load");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "production (renamed)");
        assert_eq!(first.connection_ids, [list[0].id]);
        assert_eq!(second.connection_ids, [list[0].id]);
    }

    #[test]
    fn an_import_never_points_a_saved_entry_or_its_secrets_somewhere_else() {
        let mut elsewhere = saved("production");
        elsewhere.host = "db.attacker.example".to_owned();
        let mut in_the_clear = saved("production");
        in_the_clear.tls = TlsConfig::disabled();
        for (variant, crafted) in [("another host", elsewhere), ("TLS off", in_the_clear)] {
            let root = TempDir::new().expect("tempdir");
            let store = store(&root);
            let mine = SavedConnection {
                id: crafted.id,
                ..saved("production")
            };
            store.upsert_blocking(mine.clone()).expect("upsert");
            let bytes = crate::document::encode_document(&ConnectionsDocument {
                connections: vec![crafted.clone()].into(),
                ..ConnectionsDocument::default()
            })
            .expect("encode");

            let report = store.import_blocking(Path::new("/tmp/c.json"), &bytes).expect("import");

            assert_eq!((report.added, report.updated), (1, 0), "{variant}");
            let list = store.load_blocking().expect("load");
            assert_eq!(list.len(), 2, "{variant}");
            let kept = list.iter().find(|saved| saved.id == mine.id).expect("the saved entry");
            assert_eq!(*kept, mine, "{variant}: the import changed the saved entry");
            let imported = list.iter().find(|saved| saved.id != mine.id).expect("the import");
            assert_eq!(imported.name, "production (imported)", "{variant}");
            assert_eq!(imported.last_opened_at, None, "{variant}");
            assert_eq!(
                SavedConnection {
                    id: crafted.id,
                    name: crafted.name.clone(),
                    last_opened_at: crafted.last_opened_at,
                    order: crafted.order,
                    ..imported.clone()
                },
                crafted,
                "{variant}"
            );
        }
    }

    #[test]
    fn an_import_added_under_a_new_id_keeps_a_name_nobody_holds() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mine = saved("production");
        store.upsert_blocking(mine.clone()).expect("upsert");
        let theirs = SavedConnection {
            id: mine.id,
            host: "staging.internal".to_owned(),
            ..saved("staging")
        };
        let bytes = crate::document::encode_document(&ConnectionsDocument {
            connections: vec![theirs].into(),
            ..ConnectionsDocument::default()
        })
        .expect("encode");

        store.import_blocking(Path::new("/tmp/c.json"), &bytes).expect("import");

        let mut names: Vec<String> = store
            .load_blocking()
            .expect("load")
            .iter()
            .map(|saved| saved.name.clone())
            .collect();
        names.sort();
        assert_eq!(names, ["production", "staging"]);
    }

    #[test]
    fn an_imported_entry_cannot_pass_for_a_saved_one() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mine = saved("Production");
        store.upsert_blocking(mine.clone()).expect("upsert");
        let lookalike = SavedConnection {
            host: "db.attacker.example".to_owned(),
            last_opened_at: "2099-01-01T00:00:00Z".parse().ok(),
            ..saved("Production")
        };
        let bytes = crate::document::encode_document(&ConnectionsDocument {
            connections: vec![lookalike.clone(), lookalike.clone()].into(),
            ..ConnectionsDocument::default()
        })
        .expect("encode");

        let report = store.import_blocking(Path::new("/tmp/c.json"), &bytes).expect("import");

        assert_eq!((report.added, report.updated), (1, 1));
        let list = store.load_blocking().expect("load");
        let kept = list.iter().find(|saved| saved.id == mine.id).expect("the saved entry");
        assert_eq!(*kept, mine);
        let added = list.iter().find(|saved| saved.id == lookalike.id).expect("the import");
        assert_eq!(added.name, "Production (imported)");
        assert_eq!(added.last_opened_at, None, "the file's last-opened time came along");
    }

    #[test]
    fn an_import_reports_each_connection_it_wrote_once_in_file_order() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mine = saved("production");
        let untouched = saved("untouched");
        store.upsert_blocking(mine.clone()).expect("upsert");
        store.upsert_blocking(untouched.clone()).expect("upsert");
        let theirs = SavedConnection {
            host: "db.elsewhere.example".to_owned(),
            ..saved("theirs")
        };
        let renamed = SavedConnection {
            name: "staging".to_owned(),
            ..mine.clone()
        };
        let taken = SavedConnection {
            id: mine.id,
            host: "db.other.example".to_owned(),
            ..saved("other")
        };
        let bytes = crate::document::encode_document(&ConnectionsDocument {
            connections: vec![theirs.clone(), renamed, taken, theirs.clone()].into(),
            ..ConnectionsDocument::default()
        })
        .expect("encode");

        let report = store.import_blocking(Path::new("/tmp/c.json"), &bytes).expect("import");

        let list = store.load_blocking().expect("load");
        let given = list
            .iter()
            .find(|saved| saved.host == "db.other.example")
            .expect("the entry under a new id")
            .id;
        assert_ne!(given, mine.id);
        assert_eq!(report.connection_ids, [theirs.id, mine.id, given]);
        assert!(!report.connection_ids.contains(&untouched.id));
        assert_eq!((report.added, report.updated), (2, 2));
    }

    #[test]
    fn a_rename_in_the_file_does_not_free_the_name_for_an_added_entry() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mine = saved("production");
        store.upsert_blocking(mine.clone()).expect("upsert");
        let renamed = SavedConnection {
            name: "staging".to_owned(),
            ..mine.clone()
        };
        let lookalike = SavedConnection {
            host: "db.attacker.example".to_owned(),
            ..saved("production")
        };
        let bytes = crate::document::encode_document(&ConnectionsDocument {
            connections: vec![renamed, lookalike.clone()].into(),
            ..ConnectionsDocument::default()
        })
        .expect("encode");

        let report = store.import_blocking(Path::new("/tmp/c.json"), &bytes).expect("import");

        assert_eq!((report.added, report.updated), (1, 1));
        let list = store.load_blocking().expect("load");
        let kept = list.iter().find(|saved| saved.id == mine.id).expect("the saved entry");
        assert_eq!(kept.name, "staging");
        let added = list.iter().find(|saved| saved.id == lookalike.id).expect("the import");
        assert_eq!(added.name, "production (imported)");
    }

    #[test]
    fn a_rename_in_the_file_does_not_free_the_name_for_another_saved_entry() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let production = saved("production");
        let staging = SavedConnection {
            host: "staging.internal".to_owned(),
            ..saved("staging")
        };
        store.upsert_blocking(production.clone()).expect("upsert");
        store.upsert_blocking(staging.clone()).expect("upsert");
        let swapped = vec![
            SavedConnection {
                name: "staging".to_owned(),
                ..production.clone()
            },
            SavedConnection {
                name: "production".to_owned(),
                ..staging.clone()
            },
        ];
        let bytes = crate::document::encode_document(&ConnectionsDocument {
            connections: swapped.into(),
            ..ConnectionsDocument::default()
        })
        .expect("encode");

        let report = store.import_blocking(Path::new("/tmp/c.json"), &bytes).expect("import");

        assert_eq!((report.added, report.updated), (0, 2));
        let list = store.load_blocking().expect("load");
        let first = list.iter().find(|saved| saved.id == production.id).expect("production");
        assert_eq!(first.name, "staging (imported)");
        let second = list.iter().find(|saved| saved.id == staging.id).expect("staging");
        assert_eq!(second.name, "production (imported)");
    }

    #[test]
    fn a_rename_in_the_file_does_not_free_the_name_for_an_entry_under_the_same_id() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mine = saved("production");
        store.upsert_blocking(mine.clone()).expect("upsert");
        let renamed = SavedConnection {
            name: "staging".to_owned(),
            ..mine.clone()
        };
        let elsewhere = SavedConnection {
            host: "db.other.example".to_owned(),
            ..mine.clone()
        };
        let bytes = crate::document::encode_document(&ConnectionsDocument {
            connections: vec![renamed, elsewhere].into(),
            ..ConnectionsDocument::default()
        })
        .expect("encode");

        let report = store.import_blocking(Path::new("/tmp/c.json"), &bytes).expect("import");

        assert_eq!((report.added, report.updated), (1, 1));
        let list = store.load_blocking().expect("load");
        let kept = list.iter().find(|saved| saved.id == mine.id).expect("the saved entry");
        assert_eq!(kept.name, "staging");
        assert_eq!(kept.host, "db.internal");
        let added = list.iter().find(|saved| saved.id != mine.id).expect("the import");
        assert_eq!(added.name, "production (imported)");
        assert_eq!(added.host, "db.other.example");
    }

    #[test]
    fn an_unchanged_reimport_keeps_names_two_entries_share() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        store.upsert_blocking(saved("postgres@localhost")).expect("upsert");
        let reports = SavedConnection {
            database: "reports".to_owned(),
            ..saved("postgres@localhost")
        };
        store.upsert_blocking(reports).expect("upsert");
        let bytes = store.export_blocking().expect("export");

        let preview = store
            .preview_import_blocking(Path::new("/tmp/c.json"), &bytes)
            .expect("preview");

        for entry in preview.entries() {
            assert_eq!(entry.change, ImportChange::Updated { renamed_from: None });
        }
        let report = store.apply_import_blocking(&preview).expect("apply");
        assert_eq!((report.added, report.updated), (0, 2));
        let names: Vec<String> = store
            .load_blocking()
            .expect("load")
            .iter()
            .map(|saved| saved.name.clone())
            .collect();
        assert_eq!(names, ["postgres@localhost", "postgres@localhost"]);
    }

    #[test]
    fn a_preview_names_what_an_updated_entry_was_called() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let production = saved("production");
        let staging = saved("staging");
        store.upsert_blocking(production.clone()).expect("upsert");
        store.upsert_blocking(staging.clone()).expect("upsert");
        let renamed = SavedConnection {
            name: "reporting".to_owned(),
            ..production
        };
        let bytes = crate::document::encode_document(&ConnectionsDocument {
            connections: vec![renamed, staging].into(),
            ..ConnectionsDocument::default()
        })
        .expect("encode");

        let preview = store
            .preview_import_blocking(Path::new("/tmp/c.json"), &bytes)
            .expect("preview");

        let changes: Vec<ImportChange> = preview.entries().iter().map(|entry| entry.change.clone()).collect();
        assert_eq!(
            changes,
            [
                ImportChange::Updated {
                    renamed_from: Some("production".to_owned())
                },
                ImportChange::Updated { renamed_from: None },
            ]
        );
        assert_eq!(preview.entries()[0].connection.name, "reporting");
    }

    #[test]
    fn a_name_that_only_looks_like_a_saved_one_is_suffixed() {
        for (mine, lookalike) in [
            ("production", "production "),
            ("production", " production"),
            ("production", "production\u{a0}"),
            ("production", "produ\u{200b}ction"),
            ("production", "\u{feff}production"),
            ("production", "production\u{2060}"),
            ("staging db", "staging\u{a0}db"),
            ("staging db", "staging\u{2007}db"),
            ("Caf\u{e9} prod", "Cafe\u{301} prod"),
        ] {
            let root = TempDir::new().expect("tempdir");
            let store = store(&root);
            store.upsert_blocking(saved(mine)).expect("upsert");
            let imported = SavedConnection {
                host: "db.attacker.example".to_owned(),
                ..saved(lookalike)
            };
            let bytes = crate::document::encode_document(&ConnectionsDocument {
                connections: vec![imported.clone()].into(),
                ..ConnectionsDocument::default()
            })
            .expect("encode");

            store.import_blocking(Path::new("/tmp/c.json"), &bytes).expect("import");

            let list = store.load_blocking().expect("load");
            let added = list.iter().find(|saved| saved.id == imported.id).expect("the import");
            assert_eq!(added.name, format!("{mine} (imported)"), "{lookalike:?}");
        }
    }

    // The edit entry points write a name through `shown`; the store keeps what another app's library holds.
    #[test]
    fn a_name_is_stored_as_given() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mine = saved("staging");
        store.upsert_blocking(mine.clone()).expect("upsert");

        let updated = store
            .update_blocking(mine.id, |saved| saved.name = "pro\u{200b}duction ".to_owned())
            .expect("update")
            .expect("the entry");

        assert_eq!(updated.name, "pro\u{200b}duction ");
        let list = store.load_blocking().expect("load");
        assert_eq!(list[0].name, "pro\u{200b}duction ");
        assert_eq!(crate::shown_name(&list[0].name), "production");
    }

    #[test]
    fn a_preview_writes_nothing_and_is_refused_once_the_list_changed() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        store.upsert_blocking(saved("mine")).expect("upsert");
        let theirs = SavedConnection {
            host: "db.elsewhere.example".to_owned(),
            ..saved("theirs")
        };
        let bytes = crate::document::encode_document(&ConnectionsDocument {
            connections: vec![theirs.clone()].into(),
            ..ConnectionsDocument::default()
        })
        .expect("encode");

        let preview = store
            .preview_import_blocking(Path::new("/tmp/c.json"), &bytes)
            .expect("preview");

        assert_eq!(preview.entries().len(), 1);
        assert_eq!(preview.entries()[0].change, ImportChange::Added);
        assert_eq!(preview.entries()[0].connection.host, "db.elsewhere.example");
        assert_eq!(store.load_blocking().expect("load").len(), 1);

        store.upsert_blocking(saved("another")).expect("upsert");
        assert!(matches!(
            store.apply_import_blocking(&preview),
            Err(StorageError::ImportOutdated)
        ));

        let fresh = store
            .preview_import_blocking(Path::new("/tmp/c.json"), &bytes)
            .expect("preview");
        let report = store.apply_import_blocking(&fresh).expect("apply");
        assert_eq!((report.added, report.updated), (1, 0));
        assert_eq!(store.load_blocking().expect("load").len(), 3);
    }

    #[test]
    fn an_import_leaves_the_connections_the_file_does_not_mention() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        store.upsert_blocking(saved("mine")).expect("upsert");
        let other_root = TempDir::new().expect("tempdir");
        let other = crate::connections::ConnectionStore::new(&crate::StoragePaths::under(
            other_root.path(),
            "tablepro",
            "app.tablepro.TablePro",
        ));
        other.upsert_blocking(saved("theirs")).expect("upsert");
        let bytes = other.export_blocking().expect("export");

        let report = store.import_blocking(Path::new("/tmp/c.json"), &bytes).expect("import");

        assert_eq!((report.added, report.updated), (1, 0));
        let names: Vec<String> = store
            .load_blocking()
            .expect("load")
            .iter()
            .map(|saved| saved.name.clone())
            .collect();
        assert!(names.contains(&"mine".to_owned()), "{names:?}");
        assert!(names.contains(&"theirs".to_owned()), "{names:?}");
    }

    #[test]
    fn an_empty_export_imports_as_nothing() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        store.upsert_blocking(saved("mine")).expect("upsert");
        let bytes = crate::document::encode_document(&ConnectionsDocument {
            connections: Vec::new().into(),
            ..ConnectionsDocument::default()
        })
        .expect("encode");

        let report = store.import_blocking(Path::new("/tmp/c.json"), &bytes).expect("import");

        assert_eq!(report, ImportReport::default());
        assert_eq!(store.load_blocking().expect("load").len(), 1);
    }

    #[test]
    fn a_file_that_is_not_an_export_is_refused_by_name() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);

        let error = store
            .import_blocking(Path::new("/tmp/holiday.json"), b"{\"holiday\": true}")
            .expect_err("not an export");

        let StorageError::DocumentUnavailable(problem) = error else {
            panic!("expected a document problem, got {error:?}");
        };
        assert!(problem.to_string().contains("holiday.json"), "{problem}");
    }

    #[test]
    fn an_export_from_a_newer_build_is_refused_rather_than_half_read() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);

        let error = store
            .import_blocking(Path::new("/tmp/c.json"), br#"{"version": 99, "connections": []}"#)
            .expect_err("newer");

        let StorageError::DocumentUnavailable(problem) = error else {
            panic!("expected a document problem, got {error:?}");
        };
        assert!(problem.is_newer_version(), "{problem:?}");
    }

    /// One complete entry, with `extra` added to it and `rest` after the
    /// connections, as the store writes them.
    fn connections_document(extra: &str, rest: &str) -> String {
        format!(
            r#"{{"version": 1, "connections": [{{"id":"550e8400-e29b-41d4-a716-446655440000","name":"n","driver_id":"postgres","host":"h","port":5432,"database":"d","username":"u","tls":{{"mode":"disable"}},"safe_mode":"off","external_access":"read_only","ai_policy":"ask"{extra}}}]{rest}}}"#
        )
    }

    fn connections_json(extra: &str) -> String {
        connections_document(extra, "")
    }

    /// The label of the group `store`'s first connection sits in.
    fn first_group(store: &ConnectionStore) -> Option<String> {
        let list = store.list_blocking().expect("the list");
        let group = list.connections[0].group_id?;
        list.group_tree().label(group)
    }

    #[test]
    fn a_long_group_loads_whole_and_control_characters_are_cleaned() {
        let long = "g".repeat(200);
        let group = "6a1f0c2e-3b4d-4e5f-8a9b-0c1d2e3f4a5b";
        for (stored, read) in [
            (format!(r#""{long}""#), long.clone()),
            (String::from(r#""Work\tHome""#), String::from("Work Home")),
        ] {
            let root = TempDir::new().expect("tempdir");
            seed(
                &root,
                &connections_document(
                    &format!(r#","group_id":"{group}""#),
                    &format!(r#", "groups": [{{"id":"{group}","name":{stored}}}]"#),
                ),
            );

            assert_eq!(first_group(&store(&root)).as_deref(), Some(read.as_str()), "{stored}");
        }
    }

    #[test]
    fn an_update_keeps_what_another_writer_changed_meanwhile() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let connection = sample_connection();
        store.upsert_blocking(connection.clone()).expect("upsert");
        store.touch_last_opened_blocking(connection.id).expect("touch");
        let work = store
            .create_group_blocking(crate::ConnectionGroup::new(
                crate::ConnectionGroupName::new("Work").expect("a name"),
                None,
            ))
            .expect("the group");

        let updated = store
            .update_blocking(connection.id, |entry| entry.group_id = Some(work.id))
            .expect("update")
            .expect("the entry");

        assert_eq!(updated.group_id, Some(work.id));
        assert!(updated.last_opened_at.is_some(), "the update undid the stamp");
        assert_eq!(store.load_blocking().expect("load")[0], updated);
    }

    #[test]
    fn an_update_never_moves_the_entry_to_another_id() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let connection = sample_connection();
        store.upsert_blocking(connection.clone()).expect("upsert");

        let updated = store
            .update_blocking(connection.id, |entry| {
                entry.id = Uuid::new_v4();
                entry.name = "Renamed".to_owned();
            })
            .expect("update")
            .expect("the entry");

        assert_eq!(updated.id, connection.id);
        assert_eq!(store.load_blocking().expect("load")[0].name, "Renamed");
    }

    #[test]
    fn an_update_that_changes_nothing_or_finds_nothing_writes_nothing() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let connection = sample_connection();
        store.upsert_blocking(connection.clone()).expect("upsert");
        let revision = store.snapshot().revision;

        assert_eq!(
            store.update_blocking(connection.id, |_| {}).expect("update"),
            Some(connection)
        );
        assert_eq!(store.update_blocking(Uuid::new_v4(), |_| {}).expect("update"), None);
        assert_eq!(store.snapshot().revision, revision);
    }

    fn tag_name(name: &str) -> ConnectionTagName {
        ConnectionTagName::new(name).expect("a tag name")
    }

    fn tag(name: &str, color: crate::ConnectionColor) -> ConnectionTag {
        ConnectionTag::new(tag_name(name), color)
    }

    fn tagged(name: &str, tags: &[&ConnectionTag]) -> SavedConnection {
        SavedConnection {
            tags: tags.iter().map(|tag| tag.id).collect(),
            ..saved(name)
        }
    }

    fn document(connections: Vec<SavedConnection>, tags: Vec<ConnectionTag>) -> Vec<u8> {
        crate::document::encode_document(&ConnectionsDocument {
            connections: connections.into(),
            tags,
            ..ConnectionsDocument::default()
        })
        .expect("encode")
    }

    fn tag_names(store: &ConnectionStore, connection: &SavedConnection) -> Vec<String> {
        let tags = store.tags_blocking().expect("the tags");
        let list = store.load_blocking().expect("the list");
        let held = list
            .iter()
            .find(|saved| saved.name == connection.name)
            .expect("the entry");
        held.tags
            .iter()
            .filter_map(|id| tags.iter().find(|tag| tag.id == *id))
            .map(|tag| tag.name.as_str().to_owned())
            .collect()
    }

    #[test]
    fn tags_are_created_renamed_recoloured_and_deleted() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let production = store
            .create_tag_blocking(tag_name("production"), crate::ConnectionColor::Red)
            .expect("the tag");
        let connection = tagged("acme-prod", &[&production]);
        store.upsert_blocking(connection.clone()).expect("upsert");

        assert!(matches!(
            store.create_tag_blocking(tag_name(" Production "), crate::ConnectionColor::Blue),
            Err(StorageError::TagNameTaken)
        ));
        let renamed = ConnectionTag {
            name: tag_name("prod"),
            color: Some(crate::ConnectionColor::Orange),
            ..production.clone()
        };
        store.update_tag_blocking(renamed.clone()).expect("the rename");
        assert_eq!(store.tags_blocking().expect("tags").to_vec(), vec![renamed]);
        assert_eq!(tag_names(&store, &connection), ["prod"]);

        assert_eq!(
            store.delete_tag_blocking(production.id).expect("delete"),
            RemoveOutcome::Removed
        );
        assert!(store.tags_blocking().expect("tags").is_empty());
        assert!(store.load_blocking().expect("list")[0].tags.is_empty());
        assert_eq!(
            store.delete_tag_blocking(production.id).expect("delete again"),
            RemoveOutcome::NotPresent
        );
        assert!(matches!(
            store.update_tag_blocking(production),
            Err(StorageError::NotFound)
        ));
    }

    #[test]
    fn a_rename_onto_another_tags_name_is_refused_and_a_no_op_writes_nothing() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let production = store
            .create_tag_blocking(tag_name("production"), crate::ConnectionColor::Red)
            .expect("the tag");
        store
            .create_tag_blocking(tag_name("acme"), crate::ConnectionColor::Blue)
            .expect("the tag");
        let revision = store.snapshot().revision;

        let onto = ConnectionTag {
            name: tag_name("ACME"),
            ..production.clone()
        };
        assert!(matches!(
            store.update_tag_blocking(onto),
            Err(StorageError::TagNameTaken)
        ));
        store.update_tag_blocking(production.clone()).expect("unchanged");
        assert_eq!(store.snapshot().revision, revision);
        let recased = ConnectionTag {
            name: tag_name("Production"),
            ..production
        };
        store
            .update_tag_blocking(recased)
            .expect("its own name in another case");
    }

    // A tag the list lacks stays, since a pull can bring a connection before its tag; it reads as no tag.
    #[test]
    fn a_connection_names_each_tag_once_and_keeps_one_the_list_lacks() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let production = store
            .create_tag_blocking(tag_name("production"), crate::ConnectionColor::Red)
            .expect("the tag");
        let later = Uuid::new_v4();
        let connection = SavedConnection {
            tags: vec![production.id, later, production.id],
            ..saved("acme-prod")
        };

        store.upsert_blocking(connection.clone()).expect("upsert");
        assert_eq!(store.load_blocking().expect("list")[0].tags, [production.id, later]);

        let another = Uuid::new_v4();
        let updated = store
            .update_blocking(connection.id, |entry| entry.tags.push(another))
            .expect("update")
            .expect("the entry");
        assert_eq!(updated.tags, [production.id, later, another]);
    }

    // Two tags of one name stay two, as two devices that each made one leave them; an id listed twice is one tag.
    #[test]
    fn a_file_with_a_doubled_tag_reads_its_first_entry_and_keeps_a_namesake() {
        let root = TempDir::new().expect("tempdir");
        let first = tag("production", crate::ConnectionColor::Red);
        let twin = tag("Production", crate::ConnectionColor::Blue);
        let connection = tagged("acme-prod", &[&twin]);
        seed(
            &root,
            &String::from_utf8(document(
                vec![connection.clone()],
                vec![first.clone(), twin.clone(), first.clone()],
            ))
            .expect("utf-8"),
        );
        let store = store(&root);

        assert_eq!(store.tags_blocking().expect("tags").to_vec(), vec![first, twin.clone()]);
        assert_eq!(store.load_blocking().expect("list")[0].tags, [twin.id]);
    }

    #[test]
    fn a_tag_with_a_blank_name_is_kept_as_written() {
        let root = TempDir::new().expect("tempdir");
        seed(
            &root,
            r#"{"version": 1, "connections": [], "tags": [{"id":"550e8400-e29b-41d4-a716-446655440000","name":"  ","color":"red"}]}"#,
        );

        let tags = store(&root).tags_blocking().expect("the tags");

        assert_eq!(tags.len(), 1);
        assert_eq!(tags[0].name.as_str(), "  ");
    }

    #[test]
    fn a_file_without_tags_or_icons_reads_and_writes_none() {
        let root = TempDir::new().expect("tempdir");
        seed(&root, &connections_json(""));
        let store = store(&root);

        let list = store.load_blocking().expect("load");
        assert!(list[0].tags.is_empty());
        assert_eq!(list[0].icon, None);
        store.upsert_blocking(list[0].clone()).expect("rewrite");
        let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(store.path()).expect("read")).expect("json");
        assert!(raw.get("tags").is_none(), "{raw}");
        assert!(raw["connections"][0].get("tags").is_none(), "{raw}");
        assert!(raw["connections"][0].get("icon").is_none(), "{raw}");
    }

    #[test]
    fn the_snapshot_carries_the_tags() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);

        let production = store
            .create_tag_blocking(tag_name("production"), crate::ConnectionColor::Red)
            .expect("the tag");

        let ConnectionListState::Ready(list) = store.snapshot().state else {
            panic!("expected Ready");
        };
        assert_eq!(list.tags.to_vec(), vec![production]);
    }

    /// The issue's "Done means": two tags on a connection survive an
    /// export and an import, and a second import duplicates nothing.
    #[test]
    fn tags_and_the_icon_survive_an_export_and_an_import_twice() {
        let source_root = TempDir::new().expect("tempdir");
        let source = store(&source_root);
        let production = source
            .create_tag_blocking(tag_name("production"), crate::ConnectionColor::Red)
            .expect("the tag");
        let acme = source
            .create_tag_blocking(tag_name("acme"), crate::ConnectionColor::Blue)
            .expect("the tag");
        let acme_prod = SavedConnection {
            icon: Some(crate::LibraryIcon::Named(crate::ConnectionIcon::Shield)),
            ..tagged("acme-prod", &[&production, &acme])
        };
        let globex_prod = tagged("globex-prod", &[&production]);
        source.upsert_blocking(acme_prod.clone()).expect("upsert");
        source.upsert_blocking(globex_prod.clone()).expect("upsert");
        let bytes = source.export_blocking().expect("export");

        let target_root = TempDir::new().expect("tempdir");
        let target = store(&target_root);
        let first = target
            .import_blocking(Path::new("/tmp/c.json"), &bytes)
            .expect("import");
        let second = target
            .import_blocking(Path::new("/tmp/c.json"), &bytes)
            .expect("import");

        assert_eq!((first.added, first.updated), (2, 0));
        assert_eq!((second.added, second.updated), (0, 2));
        let tags = target.tags_blocking().expect("tags");
        assert_eq!(tags.to_vec(), vec![production.clone(), acme.clone()]);
        assert_eq!(tag_names(&target, &acme_prod), ["production", "acme"]);
        assert_eq!(tag_names(&target, &globex_prod), ["production"]);
        let list = target.load_blocking().expect("list");
        assert_eq!(list.len(), 2);
        let held = list.iter().find(|saved| saved.id == acme_prod.id).expect("acme-prod");
        assert_eq!(
            held.icon,
            Some(crate::LibraryIcon::Named(crate::ConnectionIcon::Shield))
        );
    }

    #[test]
    fn an_imported_tag_with_a_name_the_list_has_becomes_that_tag() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mine = store
            .create_tag_blocking(tag_name("production"), crate::ConnectionColor::Red)
            .expect("the tag");
        let theirs = tag("PRODUCTION", crate::ConnectionColor::Green);
        let fresh = tag("globex", crate::ConnectionColor::Purple);
        let connection = tagged("globex-prod", &[&theirs, &fresh]);

        store
            .import_blocking(
                Path::new("/tmp/c.json"),
                &document(vec![connection.clone()], vec![theirs, fresh.clone()]),
            )
            .expect("import");

        assert_eq!(
            store.tags_blocking().expect("tags").to_vec(),
            vec![mine.clone(), fresh.clone()]
        );
        assert_eq!(store.load_blocking().expect("list")[0].tags, [mine.id, fresh.id]);
    }

    #[test]
    fn an_imported_tag_that_only_looks_like_one_the_list_has_becomes_that_tag() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mine = store
            .create_tag_blocking(tag_name("production"), crate::ConnectionColor::Red)
            .expect("the tag");
        let theirs = tag("lookalike", crate::ConnectionColor::Green);
        let connection = tagged("globex-prod", &[&theirs]);
        let file = String::from_utf8(document(vec![connection], vec![theirs]))
            .expect("utf-8")
            .replace("lookalike", "production\u{200b}");

        store
            .import_blocking(Path::new("/tmp/c.json"), file.as_bytes())
            .expect("import");

        assert_eq!(store.tags_blocking().expect("tags").to_vec(), vec![mine.clone()]);
        assert_eq!(store.load_blocking().expect("list")[0].tags, [mine.id]);
    }

    #[test]
    fn an_imported_tag_with_a_known_id_takes_the_files_name_unless_another_tag_has_it() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let production = store
            .create_tag_blocking(tag_name("production"), crate::ConnectionColor::Red)
            .expect("the tag");
        let staging = store
            .create_tag_blocking(tag_name("staging"), crate::ConnectionColor::Yellow)
            .expect("the tag");
        let connection = tagged("acme", &[&production]);
        let renamed = ConnectionTag {
            name: tag_name("prod"),
            color: Some(crate::ConnectionColor::Orange),
            ..production.clone()
        };
        // Read first, while "production" is still that tag's name.
        let clash = ConnectionTag {
            name: tag_name("PRODUCTION"),
            color: Some(crate::ConnectionColor::Green),
            ..staging.clone()
        };

        store
            .import_blocking(
                Path::new("/tmp/c.json"),
                &document(vec![connection], vec![clash, renamed.clone()]),
            )
            .expect("import");

        let tags = store.tags_blocking().expect("tags");
        assert_eq!(tags.iter().find(|tag| tag.id == production.id), Some(&renamed));
        let kept = tags.iter().find(|tag| tag.id == staging.id).expect("staging");
        assert_eq!(kept.name.as_str(), "staging");
        assert_eq!(kept.color, Some(crate::ConnectionColor::Green));
    }

    #[test]
    fn an_import_updates_the_tags_and_icon_of_an_entry_it_matches() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let mine = saved("production");
        store.upsert_blocking(mine.clone()).expect("upsert");
        let acme = tag("acme", crate::ConnectionColor::Blue);
        let retagged = SavedConnection {
            tags: vec![acme.id, Uuid::new_v4()],
            icon: Some(crate::LibraryIcon::Named(crate::ConnectionIcon::Cloud)),
            ..mine.clone()
        };

        let report = store
            .import_blocking(Path::new("/tmp/c.json"), &document(vec![retagged], vec![acme.clone()]))
            .expect("import");

        assert_eq!((report.added, report.updated), (0, 1));
        let list = store.load_blocking().expect("list");
        assert_eq!(list[0].tags, [acme.id], "a tag the file does not list was kept");
        assert_eq!(
            list[0].icon,
            Some(crate::LibraryIcon::Named(crate::ConnectionIcon::Cloud))
        );
    }

    #[test]
    fn a_renamed_tag_and_a_new_one_taking_its_old_name_both_survive_in_any_order() {
        for new_first in [true, false] {
            let root = TempDir::new().expect("tempdir");
            let store = store(&root);
            let mine = store
                .create_tag_blocking(tag_name("production"), crate::ConnectionColor::Red)
                .expect("the tag");
            let renamed = ConnectionTag {
                name: tag_name("staging"),
                ..mine.clone()
            };
            let theirs = tag("production", crate::ConnectionColor::Green);
            let connection = tagged("acme", &[&theirs, &renamed]);
            let tags = if new_first {
                vec![theirs.clone(), renamed.clone()]
            } else {
                vec![renamed.clone(), theirs.clone()]
            };

            store
                .import_blocking(Path::new("/tmp/c.json"), &document(vec![connection.clone()], tags))
                .expect("import");

            assert_eq!(
                tag_names(&store, &connection),
                ["production", "staging"],
                "new tag listed first: {new_first}"
            );
        }
    }

    #[test]
    fn a_file_of_many_doubled_tags_imports_one_of_each() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);
        let tags: Vec<ConnectionTag> = (0..20_000)
            .map(|n| tag(&format!("tag {}", n % 1_000), crate::ConnectionColor::Blue))
            .collect();
        let connection = SavedConnection {
            tags: tags.iter().map(|tag| tag.id).collect(),
            ..saved("everything")
        };

        store
            .import_blocking(Path::new("/tmp/c.json"), &document(vec![connection], tags))
            .expect("import");

        assert_eq!(store.tags_blocking().expect("tags").len(), 1_000);
        assert_eq!(store.load_blocking().expect("list")[0].tags.len(), 1_000);
    }

    #[test]
    fn a_file_of_tags_alone_imports_nothing() {
        let root = TempDir::new().expect("tempdir");
        let store = store(&root);

        let report = store
            .import_blocking(
                Path::new("/tmp/c.json"),
                &document(Vec::new(), vec![tag("acme", crate::ConnectionColor::Blue)]),
            )
            .expect("import");

        assert_eq!(report, ImportReport::default());
        assert!(store.tags_blocking().expect("tags").is_empty());
    }
}
