use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::Utc;
use tokio::sync::watch;
use uuid::Uuid;

use crate::document_problem::{DocumentProblem, DocumentProblemKind};
use crate::error::StorageError;
use crate::journal::{ChangeJournal, JournalEntry, JournalSlot, RecordKind, RecordRef};
use crate::store_identity::StoreIdentity;
use crate::{ConnectionTag, ConnectionTagName};

mod additions;
mod cloud;
mod connect_timeout;
mod deleted_elsewhere;
mod details;
mod document;
mod driver_names;
pub mod field_trust;
mod file_access;
mod file_edit;
mod handover;
mod import_file;
mod library;
mod libsql;
mod list;
mod mac_fields;
mod mac_tls;
mod mssql;
mod oracle;
mod placement;
mod profiles;
mod projects;
mod recorded_server;
mod saved_connection;
mod secret_owner;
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
use document::{ConnectionsDocument, decode};
pub use driver_names::{DRIVER_TYPES, EngineNames, core_driver, wire_type};
pub use file_access::{ALLOW_FILE_ACCESS_FIELD, FILE_ACCESS_PATH_FIELD, offers_file_access};
pub use file_edit::FileEdit;
pub use handover::{HandedProfile, ProfileHandoverPlan, PulledProfileDeletion};
use import_file::unclaimed_name;
pub use import_file::{ImportChange, ImportEntry, ImportPreview, ImportReport};
pub use library::{LibraryRead, LibraryWrite, Rebuilt};
pub use list::{ConnectionList, ConnectionListSnapshot, ConnectionListState};
pub use mac_tls::{MAC_TLS, MacTls};
pub use mssql::login_mode_of;
pub use profiles::{CredentialPassword, CredentialProfile, SshProfile};
pub use projects::ProjectMembership;
pub use recorded_server::{NamedServer, RecordedServer};
pub use saved_connection::SavedConnection;
pub use secret_owner::{SecretOwner, SecretOwnerKind};
pub use ssh::{
    RemoteFileAccess, SavedSshAuth, SavedSshConfig, SshJumpAuth, SshJumpHost, SshRemoteFile, SshTotp, SshTotpAlgorithm,
    SshTotpMode,
};
pub use synced::{LibraryChange, SyncedLibrary};
use write_guard::WriteGuard;
pub use written::CommittedWrite;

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
    names: EngineNames,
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
        Self::naming(paths, EngineNames::Core)
    }

    pub fn naming(paths: &crate::StoragePaths, names: EngineNames) -> Self {
        let (snapshot, _) = watch::channel(ConnectionListSnapshot {
            revision: 0,
            state: ConnectionListState::Loading,
        });
        Self {
            inner: Arc::new(StoreInner {
                path: paths.connections_file(),
                names,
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

    // For a host that wrote or removed secrets of these connections, which the file does not hold: a sealed secret goes
    // up with its connection's change (core ADR 0159).
    pub fn secrets_changed(&self, ids: impl IntoIterator<Item = Uuid>) {
        let written = JournalEntry::new(RecordKind::Connection).wrote(ids.into_iter().map(RecordRef::Id));
        if !written.is_empty() {
            self.inner.journal.notify(&[written]);
        }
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
        if let Some(stored) = stored {
            connection.name_tls_for_the_mac(stored, self.inner.names);
        }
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
        changed.name_tls_for_the_mac(&before, self.inner.names);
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

    /// The ids of the connections the file holds now, the ones this build
    /// cannot read included. A file that cannot be read, is missing or is
    /// blank is an error, so nobody takes a connection for gone.
    pub(crate) fn ids_on_disk_blocking(&self) -> Result<HashSet<Uuid>, StorageError> {
        let path = self.inner.path.as_path();
        let bytes = std::fs::read(path).map_err(|source| StorageError::Io {
            path: path.to_owned(),
            source,
        })?;
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Err(StorageError::Io {
                path: path.to_owned(),
                source: std::io::ErrorKind::UnexpectedEof.into(),
            });
        }
        let document = decode(path, Some(&bytes), self.inner.names).map_err(StorageError::DocumentUnavailable)?;
        Ok(document.connection_ids())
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
                    let decoded = decode(path, found.as_deref(), self.inner.names);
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

#[cfg(test)]
mod tests {
    use std::sync::Arc as StdArc;

    use tablepro_core::credentials::SecretKind;
    use tablepro_core::{AuthMode, TlsConfig};
    use tempfile::TempDir;

    use super::*;

    pub(super) fn saved(name: &str) -> SavedConnection {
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

    pub(super) fn store(root: &TempDir) -> ConnectionStore {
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

    pub(super) fn tag_name(name: &str) -> ConnectionTagName {
        ConnectionTagName::new(name).expect("a tag name")
    }

    pub(super) fn tag(name: &str, color: crate::ConnectionColor) -> ConnectionTag {
        ConnectionTag::new(tag_name(name), color)
    }

    pub(super) fn tagged(name: &str, tags: &[&ConnectionTag]) -> SavedConnection {
        SavedConnection {
            tags: tags.iter().map(|tag| tag.id).collect(),
            ..saved(name)
        }
    }

    pub(super) fn document(connections: Vec<SavedConnection>, tags: Vec<ConnectionTag>) -> Vec<u8> {
        crate::document::encode_document(&ConnectionsDocument {
            connections: connections.into(),
            tags,
            ..ConnectionsDocument::default()
        })
        .expect("encode")
    }

    pub(super) fn tag_names(store: &ConnectionStore, connection: &SavedConnection) -> Vec<String> {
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
}
