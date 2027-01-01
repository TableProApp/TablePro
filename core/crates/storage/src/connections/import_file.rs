use std::collections::{HashMap, HashSet};
use std::path::Path;

use uuid::Uuid;

use super::document::ConnectionsDocument;
use super::saved_connection::SavedConnection;
use super::{ConnectionStore, library, placement};
use crate::ConnectionTag;
use crate::error::StorageError;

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

impl ConnectionStore {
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
        incoming.open_recorded(self.inner.names);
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
pub(super) fn unclaimed_name(
    list: &[SavedConnection],
    held: &HashMap<String, Uuid>,
    name: &str,
    owner: Option<Uuid>,
) -> String {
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
    use std::path::PathBuf;

    use tablepro_core::TlsConfig;
    use tempfile::TempDir;

    use super::super::ssh::{SavedSshAuth, SavedSshConfig, SshJumpHost};
    use super::super::tests::{document, saved, store, tag, tag_name, tag_names, tagged};
    use super::*;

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
