//! The server's databases under a connection whose catalog describes only
//! its own: the connection's first, over its schemas, then the others,
//! each over the schemas of the session it opened, and closed ones with
//! nothing beneath them until they open ([0060]).
//!
//! [0060]: ../../../../../../../docs/decisions/0060-a-servers-databases-are-listed-under-its-connection.md

use std::collections::{BTreeSet, HashMap, HashSet};

use gtk4 as gtk;
use gtk4::gio;
use tablepro_core::meta::databases_beside;
use tablepro_session::SessionKey;
use uuid::Uuid;

use super::super::sidebar_view::SidebarView;
use super::super::tree_node::TreeNode;
use super::TreeInner;
use super::rows::index_in;
use crate::ui::store_sync;

/// The databases of an open connection, as its row lists them.
pub(super) struct DatabaseBranch {
    /// The connection's own, which keeps its row whatever name the
    /// server's list turns out to give it.
    active: TreeNode,
    others: HashMap<String, TreeNode>,
    /// The active one, then the others in their order.
    pub(super) store: gio::ListStore,
    /// The same, for the search. A row the tree makes again is taken out
    /// of `store`, which would take the keyboard off the search's row.
    searched: gio::ListStore,
    /// Those the search names, over `searched` only while there is a search.
    pub(super) named: gtk::FilterListModel,
    /// Those the window is still opening.
    opening: HashSet<String>,
}

impl DatabaseBranch {
    pub(super) fn new(id: Uuid, view: &SidebarView, matches: &gtk::CustomFilter, searching: bool) -> Self {
        let active = TreeNode::database(SessionKey::Saved(id), "");
        active.set_children(Some(view.rows()));
        active.set_open(true);
        let store = gio::ListStore::new::<TreeNode>();
        store.append(&active);
        let searched = gio::ListStore::new::<TreeNode>();
        searched.append(&active);
        Self {
            active,
            others: HashMap::new(),
            named: gtk::FilterListModel::new(searching.then(|| searched.clone()), Some(matches.clone())),
            store,
            searched,
            opening: HashSet::new(),
        }
    }
}

impl TreeInner {
    /// Whether the open connection `id` lists its server's databases.
    pub(super) fn nests_databases(&self, id: Uuid) -> bool {
        self.branches
            .borrow()
            .get(&SessionKey::Saved(id))
            .is_some_and(|branch| branch.databases.is_some())
    }

    /// The database's row of the session `key`, where its connection lists
    /// them.
    pub(super) fn database_node(&self, key: &SessionKey) -> Option<TreeNode> {
        let branches = self.branches.borrow();
        match key {
            SessionKey::Saved(_) => Some(branches.get(key)?.databases.as_ref()?.active.clone()),
            SessionKey::SavedIn { id, database } => {
                let databases = branches.get(&SessionKey::Saved(*id))?.databases.as_ref()?;
                databases.others.get(database).cloned()
            }
            SessionKey::File(_) => None,
        }
    }

    pub(super) fn is_opening(&self, key: &SessionKey) -> bool {
        let SessionKey::SavedIn { id, database } = key else {
            return false;
        };
        self.branches
            .borrow()
            .get(&SessionKey::Saved(*id))
            .and_then(|branch| branch.databases.as_ref())
            .is_some_and(|databases| databases.opening.contains(database))
    }

    pub(super) fn set_opening(&self, id: Uuid, names: Vec<String>) {
        {
            let mut branches = self.branches.borrow_mut();
            let Some(databases) = branches
                .get_mut(&SessionKey::Saved(id))
                .and_then(|branch| branch.databases.as_mut())
            else {
                return;
            };
            databases.opening = names.into_iter().collect();
        }
        self.rebuild();
    }

    /// The databases the search names under the connection of `key`.
    pub(super) fn named_databases(&self, key: &SessionKey) -> Option<gtk::FilterListModel> {
        let id = match key {
            SessionKey::Saved(id) | SessionKey::SavedIn { id, .. } => *id,
            SessionKey::File(_) => return None,
        };
        let branches = self.branches.borrow();
        let databases = branches.get(&SessionKey::Saved(id))?.databases.as_ref()?;
        Some(databases.named.clone())
    }

    /// Look through every connection's databases, or none.
    pub(super) fn search_databases(&self, searching: bool) {
        let lists: Vec<(gtk::FilterListModel, gio::ListStore)> = self
            .branches
            .borrow()
            .values()
            .filter_map(|branch| branch.databases.as_ref())
            .map(|databases| (databases.named.clone(), databases.searched.clone()))
            .collect();
        for (named, searched) in lists {
            named.set_model(searching.then_some(&searched));
        }
    }

    pub(super) fn sync_databases(&self) {
        let ids: Vec<Uuid> = self
            .branches
            .borrow()
            .iter()
            .filter(|(_, branch)| branch.databases.is_some())
            .filter_map(|(key, _)| match key {
                SessionKey::Saved(id) => Some(*id),
                SessionKey::SavedIn { .. } | SessionKey::File(_) => None,
            })
            .collect();
        for id in ids {
            self.sync_databases_of(id);
        }
    }

    // Keeps the node of every database that stays, so its row stays open or folded.
    fn sync_databases_of(&self, id: Uuid) {
        let connection = SessionKey::Saved(id);
        let Some(view) = self.view_of(&connection) else {
            return;
        };
        let sessions: HashMap<String, SidebarView> = self
            .siblings_of(id)
            .into_iter()
            .filter_map(|(key, database)| Some((database, self.view_of(&key)?)))
            .collect();
        let listed = view.databases();
        let own = listed
            .iter()
            .find(|database| database.is_default)
            .map(|database| database.name.clone())
            .or_else(|| view.own_database());
        let show_system = self.settings.show_system_databases();
        let (store, searched, active, others) = {
            let mut branches = self.branches.borrow_mut();
            let Some(databases) = branches
                .get_mut(&connection)
                .and_then(|branch| branch.databases.as_mut())
            else {
                return;
            };
            let held: BTreeSet<String> = sessions.keys().chain(&databases.opening).cloned().collect();
            let mut before = std::mem::take(&mut databases.others);
            let others: Vec<(SessionKey, TreeNode, bool)> =
                databases_beside(&listed, own.as_deref(), &held, show_system)
                    .into_iter()
                    .map(|database| {
                        let key = SessionKey::SavedIn {
                            id,
                            database: database.name.clone(),
                        };
                        let node = before
                            .remove(&database.name)
                            .unwrap_or_else(|| TreeNode::database(key.clone(), &database.name));
                        databases.others.insert(database.name, node.clone());
                        (key, node, database.is_system)
                    })
                    .collect();
            (
                databases.store.clone(),
                databases.searched.clone(),
                databases.active.clone(),
                others,
            )
        };
        // Translators: the database a connection opened, until the server says which one it is.
        let title = own.unwrap_or_else(|| crate::i18n::gettext("Default Database"));
        if active.title() != title {
            active.set_title(title);
        }
        let mut desired = Vec::with_capacity(others.len() + 1);
        desired.push(active);
        for (key, node, system) in others {
            if node.system() != system {
                node.set_system(system);
            }
            let children = sessions.get(&node.title()).map(SidebarView::rows);
            if node.children() != children {
                // Whether a row lists anything is read as the row is made, so this one is made again.
                if let Some(at) = index_in(&store, &node) {
                    store.remove(at);
                }
                node.set_children(children);
            }
            self.refresh_state(&key);
            desired.push(node);
        }
        store_sync::sync(&store, &desired);
        store_sync::sync(&searched, &desired);
    }
}
