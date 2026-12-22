use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use uuid::Uuid;

use super::profiles::{CredentialProfile, SshProfile};
use super::saved_connection::SavedConnection;
use crate::document_problem::DocumentProblem;
use crate::store_identity::StoreIdentity;
use crate::{ConnectionGroup, ConnectionProject, ConnectionTag, GroupTree};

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
