use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use super::driver_names::EngineNames;
use super::list::ConnectionList;
use super::profiles::{CredentialProfile, SshProfile};
use super::saved_connection::SavedConnection;
use super::secret_owner::SecretOwner;
use crate::document_problem::DocumentProblem;
use crate::journal::{JournalEntry, RecordKind, RecordRef};
use crate::lenient::{Identified, Lenient};
use crate::store_identity::StoreIdentity;
use crate::{ConnectionGroup, ConnectionProject, ConnectionTag, ConnectionTagName};

/// The saved-connection list as it sits on disk. A connection or a profile this build cannot read
/// is held and written back, so a value a newer build wrote leaves the rest of the list usable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct ConnectionsDocument {
    pub(super) connections: Lenient<SavedConnection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) groups: Vec<ConnectionGroup>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) tags: Vec<ConnectionTag>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) favorites: Vec<Uuid>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) projects: Vec<ConnectionProject>,
    #[serde(default, skip_serializing_if = "is_empty_list")]
    pub(super) ssh_profiles: Lenient<SshProfile>,
    #[serde(default, skip_serializing_if = "is_empty_list")]
    pub(super) credential_profiles: Lenient<CredentialProfile>,
    // Records a library write took out whose secrets have not gone yet. A build that does not know the list leaves it
    // out of its next write, which can leave those secrets behind but loses nothing else.
    #[serde(default, skip_serializing_if = "is_empty_list")]
    pub(super) secrets_to_delete: Lenient<SecretOwner>,
    // Connections another device deleted, until the app let go of what it keeps for them (`deleted_elsewhere`). Lost
    // the same way as the list above.
    #[serde(default, skip_serializing_if = "is_empty_list")]
    pub(super) deleted_elsewhere: Lenient<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) store: Option<StoreIdentity>,
    // Linux 0.2.0 turns file access on for each DuckDB connection without a choice in a list that lacks this mark, so
    // every list written here carries it (core ADR 0146, Upgrades).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) file_access_kept: bool,
    // The app's, never the file's.
    #[serde(skip)]
    pub(super) names: EngineNames,
}

fn is_empty_list<T>(list: &Lenient<T>) -> bool {
    list.is_empty() && list.held_count() == 0
}

impl ConnectionsDocument {
    // Values stay as stored, so a pull that brings a connection before its group or tag loses neither link.
    pub(super) fn tidy(&mut self) {
        let mut seen = HashSet::with_capacity(self.tags.len());
        self.tags.retain(|tag| seen.insert(tag.id));
        for connection in self.connections.iter_mut() {
            let mut named = HashSet::with_capacity(connection.tags.len());
            connection.tags.retain(|id| named.insert(*id));
            connection.open_mac_file();
            connection.settle_recorded_server(self.names);
        }
        self.tidy_library();
    }

    // A document as a file holds it: what its records name is read, never written over by the rest of the entry.
    pub(super) fn open_recorded(&mut self, names: EngineNames) {
        self.names = names;
        for connection in self.connections.iter_mut() {
            connection.open_recorded_server(self.names);
        }
        self.tidy();
    }

    pub(super) fn as_recorded(&self) -> Self {
        let mut document = self.clone();
        for connection in document.connections.iter_mut() {
            connection.name_recorded_database();
            connection.name_recorded_server();
        }
        document
    }

    pub(super) fn list(&self) -> ConnectionList {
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
    pub(super) fn connection_ids(&self) -> HashSet<Uuid> {
        self.connections
            .iter()
            .map(|saved| saved.id)
            .chain(self.connections.held_ids())
            .collect()
    }

    // Each kind whose records differ between the two, with the records written and deleted.
    pub(super) fn changes(&self, before: &Self) -> Vec<JournalEntry> {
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
    pub(super) fn exported(&self) -> Self {
        let mut connections = self.connections.without_held();
        for connection in connections.iter_mut() {
            connection.name_recorded_database();
            connection.name_recorded_server();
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
    pub(super) fn imported(self) -> Self {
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

// No file is an empty list, not a problem: a first run has none.
pub(super) fn decode(
    path: &Path,
    bytes: Option<&[u8]>,
    names: EngineNames,
) -> Result<ConnectionsDocument, DocumentProblem> {
    let Some(bytes) = bytes.filter(|bytes| !bytes.iter().all(u8::is_ascii_whitespace)) else {
        return Ok(ConnectionsDocument {
            names,
            ..ConnectionsDocument::default()
        });
    };
    let mut document = crate::document::decode_document::<ConnectionsDocument>(path, bytes)?;
    document.open_recorded(names);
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
