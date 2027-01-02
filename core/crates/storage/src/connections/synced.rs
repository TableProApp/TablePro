use uuid::Uuid;

use super::{
    ConnectionList, ConnectionStore, ConnectionsDocument, CredentialProfile, DeviceOnly, SavedConnection, SshProfile,
};
use crate::error::StorageError;
use crate::store_identity::StoreIdentity;
use crate::{ConnectionGroup, ConnectionProject, ConnectionTag};

// One record a sync pull settled (core ADR 0054, Adapters). Values go in as given, places and links included, since a
// pull can bring a connection before its group, tag or profile, and its siblings' places with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryChange {
    Connection {
        connection: Box<SavedConnection>,
        favorite: bool,
    },
    // Leaves the list with no word that another device deleted it, as when the account changes: what this device keeps
    // for it stays.
    ConnectionGone(Uuid),
    // Another device deleted it, so its secrets and what the app keeps for it go too.
    ConnectionDeleted(Uuid),
    Group(ConnectionGroup),
    GroupGone(Uuid),
    Tag(ConnectionTag),
    TagGone(Uuid),
    Project(ConnectionProject),
    // Its connections and groups keep the id, which no project holds then, so they read as in no project (core ADR
    // 0067, Repair), as a deleted group's connections keep theirs.
    ProjectGone(Uuid),
    SshProfile(SshProfile),
    SshProfileGone(Uuid),
    CredentialProfile(CredentialProfile),
    CredentialProfileGone(Uuid),
}

// The library as sync reads it: the list, with the ids of each profile kind this build cannot read.
#[derive(Debug, Clone)]
pub struct SyncedLibrary {
    pub list: ConnectionList,
    pub unreadable_ssh_profiles: Vec<Uuid>,
    pub unreadable_credential_profiles: Vec<Uuid>,
}

impl ConnectionStore {
    pub fn synced_library_blocking(&self) -> Result<SyncedLibrary, StorageError> {
        let mut state = self.lock();
        let document = self.ensure_loaded(&mut state)?;
        Ok(SyncedLibrary {
            list: document.list(),
            unreadable_ssh_profiles: document.ssh_profiles.held_ids(),
            unreadable_credential_profiles: document.credential_profiles.held_ids(),
        })
    }

    // The changes `settle` makes of the list as it is under the write lock, in one write, so what it keeps of the
    // stored records is what the write replaces. A connection the list holds keeps what this device alone holds,
    // except what sync itself settles. Returns the file's identity after the write.
    pub fn apply_synced_blocking(
        &self,
        settle: impl FnOnce(&ConnectionList) -> Vec<LibraryChange>,
    ) -> Result<Option<StoreIdentity>, StorageError> {
        let mut state = self.lock_to_write();
        let before = self.ensure_current(&mut state)?;
        let mut document = before.clone();
        for change in settle(&before.list()) {
            document.apply_synced(change);
        }
        document.keep_place_of_unsynced(&before);
        document.tidy();
        if document != before {
            self.keep_deleted_profiles(&before, &document);
            self.commit(&mut state, document)?;
        }
        match &*state {
            super::StoreState::Ready(document, _) => Ok(document.store),
            super::StoreState::Unloaded | super::StoreState::Unavailable(..) => Ok(None),
        }
    }
}

impl ConnectionsDocument {
    fn apply_synced(&mut self, change: LibraryChange) {
        match change {
            LibraryChange::Connection { connection, favorite } => self.put_synced(*connection, favorite),
            LibraryChange::ConnectionGone(id) => {
                self.connections.remove_id(id);
                self.favorites.retain(|held| *held != id);
            }
            LibraryChange::ConnectionDeleted(id) => self.delete_elsewhere(id),
            LibraryChange::Group(group) => put_by_id(&mut self.groups, group, |group| group.id),
            LibraryChange::GroupGone(id) => self.groups.retain(|group| group.id != id),
            LibraryChange::Tag(tag) => put_by_id(&mut self.tags, tag, |tag| tag.id),
            LibraryChange::TagGone(id) => self.tags.retain(|tag| tag.id != id),
            LibraryChange::Project(project) => put_by_id(&mut self.projects, project, |project| project.id),
            LibraryChange::ProjectGone(id) => self.projects.retain(|project| project.id != id),
            LibraryChange::SshProfile(profile) => {
                self.ssh_profiles.release(profile.id);
                put_by_id(&mut self.ssh_profiles, profile, |profile| profile.id);
            }
            LibraryChange::SshProfileGone(id) => {
                self.ssh_profiles.remove_id(id);
            }
            LibraryChange::CredentialProfile(profile) => {
                self.credential_profiles.release(profile.id);
                put_by_id(&mut self.credential_profiles, profile, |profile| profile.id);
            }
            LibraryChange::CredentialProfileGone(id) => {
                self.credential_profiles.remove_id(id);
            }
        }
    }

    fn put_synced(&mut self, mut connection: SavedConnection, favorite: bool) {
        let id = connection.id;
        if let Some(stored) = self.connections.iter().find(|saved| saved.id == id) {
            connection.device = DeviceOnly {
                tls_mode_unsettled: connection.device.tls_mode_unsettled,
                ssh_profile_unlinked: connection.device.ssh_profile_unlinked,
                recorded_database: connection.device.recorded_database.take(),
                recorded_server: connection.device.recorded_server.take(),
                recorded_type: connection.device.recorded_type.take(),
                ..stored.device.clone()
            };
            connection.last_opened_at = stored.last_opened_at;
        }
        self.connections.release(id);
        match self.connections.iter_mut().find(|saved| saved.id == id) {
            Some(slot) => *slot = connection,
            None => self.connections.push(connection),
        }
        let listed = self.favorites.contains(&id);
        if favorite && !listed {
            self.favorites.push(id);
        } else if !favorite && listed {
            self.favorites.retain(|held| *held != id);
        }
    }
}

fn put_by_id<T>(list: &mut Vec<T>, entry: T, id: impl Fn(&T) -> Uuid) {
    let key = id(&entry);
    match list.iter_mut().find(|held| id(held) == key) {
        Some(slot) => *slot = entry,
        None => list.push(entry),
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_types,
    reason = "JSON in a test is written with json!; its key order means nothing to the store"
)]
mod tests {
    use chrono::Utc;
    use serde_json::json;
    use tablepro_core::{AiPolicy, ExternalAccess, NetworkOptions, SafeModeLevel, TlsConfig};

    use super::*;
    use crate::connections::ConnectionDetails;
    use crate::{ConnectionColor, ConnectionGroupName, ConnectionTagName, StoragePaths};

    fn store(dir: &std::path::Path) -> ConnectionStore {
        ConnectionStore::new(&StoragePaths::under(dir, "tablepro", "app.tablepro.TablePro"))
    }

    fn saved(id: u128, name: &str) -> SavedConnection {
        SavedConnection {
            id: Uuid::from_u128(id),
            name: name.to_owned(),
            driver_id: "PostgreSQL".to_owned(),
            host: "db".to_owned(),
            port: 5432,
            database: String::new(),
            username: String::new(),
            tls: TlsConfig::disabled(),
            safe_mode: SafeModeLevel::Silent,
            external_access: ExternalAccess::default(),
            ai_policy: AiPolicy::default(),
            query_timeout_secs: None,
            auth_mode: Default::default(),
            ssh: None,
            last_opened_at: None,
            color: None,
            group_id: None,
            project_id: None,
            order: 0,
            tags: Vec::new(),
            icon: None,
            options: NetworkOptions::default(),
            details: ConnectionDetails::default(),
            device: DeviceOnly::default(),
            unknown: Default::default(),
        }
    }

    #[test]
    fn a_pulled_connection_keeps_this_device_s_own_fields_and_its_place_and_links_as_given() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        let mut local = saved(1, "prod");
        local.device.local_only = true;
        local.device.tls_mode_unsettled = true;
        local.last_opened_at = Some(Utc::now());
        store.upsert_blocking(local.clone()).unwrap();
        let missing_group = Uuid::from_u128(77);
        let mut pulled = saved(1, "prod 2");
        pulled.group_id = Some(missing_group);
        pulled.order = 9;
        pulled.tags = vec![Uuid::from_u128(88)];

        let identity = store
            .apply_synced_blocking(|_| {
                vec![LibraryChange::Connection {
                    connection: Box::new(pulled),
                    favorite: true,
                }]
            })
            .unwrap();
        let list = store.list_blocking().unwrap();

        let held = &list.connections[0];
        assert_eq!(held.name, "prod 2");
        assert_eq!(held.group_id, Some(missing_group));
        assert_eq!(held.order, 9);
        assert_eq!(held.tags, vec![Uuid::from_u128(88)]);
        assert!(held.device.local_only);
        assert!(!held.device.tls_mode_unsettled);
        assert_eq!(held.last_opened_at, local.last_opened_at);
        assert!(list.is_favorite(local.id));
        assert_eq!(identity, list.store);
    }

    #[test]
    fn one_write_puts_and_removes_every_kind_and_a_removal_takes_the_favourite_mark() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        store.upsert_blocking(saved(1, "a")).unwrap();
        store.upsert_blocking(saved(2, "b")).unwrap();
        store.add_favorites_blocking(&[Uuid::from_u128(2)], None).unwrap();
        let group = ConnectionGroup::new(ConnectionGroupName::new("Work").unwrap(), None);
        let tag = ConnectionTag::new(ConnectionTagName::new("prod").unwrap(), ConnectionColor::Red);
        let profile: SshProfile = serde_json::from_value(json!({
            "id": Uuid::from_u128(5), "name": "bastion", "host": "edge", "auth": {"kind": "agent"},
        }))
        .unwrap();

        store
            .apply_synced_blocking(|_| {
                vec![
                    LibraryChange::ConnectionGone(Uuid::from_u128(2)),
                    LibraryChange::Group(group.clone()),
                    LibraryChange::Tag(tag.clone()),
                    LibraryChange::SshProfile(profile.clone()),
                ]
            })
            .unwrap();
        let list = store.list_blocking().unwrap();
        assert_eq!(list.connections.len(), 1);
        assert!(list.favorites.is_empty());
        assert_eq!(list.groups.as_ref(), std::slice::from_ref(&group));
        assert_eq!(list.tags.as_ref(), std::slice::from_ref(&tag));
        assert_eq!(list.ssh_profiles.as_ref(), std::slice::from_ref(&profile));

        store
            .apply_synced_blocking(|_| {
                vec![
                    LibraryChange::GroupGone(group.id),
                    LibraryChange::TagGone(tag.id),
                    LibraryChange::SshProfileGone(profile.id),
                ]
            })
            .unwrap();
        let list = store.list_blocking().unwrap();
        assert!(list.groups.is_empty() && list.tags.is_empty() && list.ssh_profiles.is_empty());
    }

    // The device that deleted the group moved its members to the top in the group's project and sent them. A Local only
    // member never went: the pull leaves it there too, while a synced one waits for its own record.
    #[test]
    fn a_pulled_group_deletion_keeps_a_member_no_record_carries_in_the_group_s_project() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        let project = ConnectionProject::new(crate::ConnectionProjectName::new("Shop").unwrap());
        let mut group = ConnectionGroup::new(ConnectionGroupName::new("Work").unwrap(), None);
        group.project_id = Some(project.id);
        let mut top = saved(1, "top");
        top.order = 4;
        let mut scratch = saved(2, "scratch");
        scratch.group_id = Some(group.id);
        scratch.device.local_only = true;
        let mut sample = saved(3, "sample");
        sample.group_id = Some(group.id);
        sample.device.is_sample = true;
        let mut shared = saved(4, "shared");
        shared.group_id = Some(group.id);
        store
            .apply_synced_blocking(|_| {
                vec![
                    LibraryChange::Project(project.clone()),
                    LibraryChange::Group(group.clone()),
                ]
                .into_iter()
                .chain(
                    [top, scratch, sample, shared].map(|connection| LibraryChange::Connection {
                        connection: Box::new(connection),
                        favorite: false,
                    }),
                )
                .collect()
            })
            .unwrap();

        store
            .apply_synced_blocking(|_| vec![LibraryChange::GroupGone(group.id)])
            .unwrap();
        let list = store.list_blocking().unwrap();
        let held = |id: u128| {
            list.connections
                .iter()
                .find(|saved| saved.id == Uuid::from_u128(id))
                .unwrap()
        };

        for id in [2, 3] {
            assert_eq!(held(id).group_id, None);
            assert_eq!(list.effective_project(held(id)), Some(project.id));
            assert!(held(id).order > held(1).order);
        }
        assert_ne!(held(2).order, held(3).order);
        assert_eq!(held(4).group_id, Some(group.id));
        assert_eq!(list.effective_project(held(4)), None);
    }

    // The deleting device deleted the subtree, and its subgroup's deletion comes in a later write than its parent's.
    #[test]
    fn a_member_of_a_subgroup_keeps_the_project_when_the_parent_s_deletion_comes_first() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        let project = ConnectionProject::new(crate::ConnectionProjectName::new("Shop").unwrap());
        let mut parent = ConnectionGroup::new(ConnectionGroupName::new("Work").unwrap(), None);
        parent.project_id = Some(project.id);
        let child = ConnectionGroup::new(ConnectionGroupName::new("Replicas").unwrap(), Some(parent.id));
        let mut scratch = saved(2, "scratch");
        scratch.group_id = Some(child.id);
        scratch.device.local_only = true;
        store
            .apply_synced_blocking(|_| {
                vec![
                    LibraryChange::Project(project.clone()),
                    LibraryChange::Group(parent.clone()),
                    LibraryChange::Group(child.clone()),
                    LibraryChange::Connection {
                        connection: Box::new(scratch),
                        favorite: false,
                    },
                ]
            })
            .unwrap();

        store
            .apply_synced_blocking(|_| vec![LibraryChange::GroupGone(parent.id)])
            .unwrap();
        store
            .apply_synced_blocking(|_| vec![LibraryChange::GroupGone(child.id)])
            .unwrap();
        let list = store.list_blocking().unwrap();

        let held = &list.connections[0];
        assert_eq!(held.group_id, None);
        assert_eq!(list.effective_project(held), Some(project.id));
    }

    #[test]
    fn a_readable_copy_takes_the_place_of_one_this_build_could_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        let mut held = serde_json::to_value(saved(3, "future")).unwrap();
        held["safe_mode"] = json!("someday");
        std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
        std::fs::write(
            store.path(),
            serde_json::to_vec(&json!({"version": 1, "connections": [held]})).unwrap(),
        )
        .unwrap();
        assert_eq!(store.list_blocking().unwrap().unreadable.as_ref(), [Uuid::from_u128(3)]);

        store
            .apply_synced_blocking(|_| {
                vec![LibraryChange::Connection {
                    connection: Box::new(saved(3, "future")),
                    favorite: false,
                }]
            })
            .unwrap();

        let list = store.list_blocking().unwrap();
        assert!(list.unreadable.is_empty());
        assert_eq!(list.connections.len(), 1);
    }

    #[test]
    fn a_write_that_changes_nothing_leaves_the_file_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path());
        store.upsert_blocking(saved(1, "a")).unwrap();
        let before = store.identity_blocking().unwrap();
        let held = store.list_blocking().unwrap().connections[0].clone();

        let after = store
            .apply_synced_blocking(|_| {
                vec![LibraryChange::Connection {
                    connection: Box::new(held),
                    favorite: false,
                }]
            })
            .unwrap();

        assert_eq!(after, before);
    }
}
