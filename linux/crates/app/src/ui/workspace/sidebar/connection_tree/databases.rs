//! Nested database rows under open connections whose catalog describes
//! one database at a time (PostgreSQL and SQL Server, excluding key-value
//! engines such as Redis).

use std::collections::{BTreeSet, HashMap, HashSet};

use gtk4 as gtk;
use gtk4::gio;
use gtk4::prelude::*;
use tablepro_core::meta::{DatabaseTreeEntry, SchemaInfo, order_database_tree};
use tablepro_session::SessionKey;
use uuid::Uuid;

use super::rows::{child_row, expand, index_in};
use super::{Branch, SessionRowState, TreeInner};
use crate::ui::store_sync;
use crate::ui::workspace::sidebar::sidebar_view::SidebarView;
use crate::ui::workspace::sidebar::tree_node::TreeNode;

const OPEN_DATABASE: &str = "win.open-database";

/// Nested database state owned by a root `Saved(id)` branch.
pub(super) struct DatabaseBranch {
    pub(super) store: gio::ListStore,
    pub(super) nodes: HashMap<String, TreeNode>,
    pub(super) opening: HashSet<String>,
    /// Whether the root connection row's children currently point to `store`
    /// instead of the root session's `sidebar.rows()`.
    pub(super) nested: bool,
    /// Whether the active database row has been auto-expanded once upon
    /// entering nested mode.
    pub(super) active_expanded: bool,
    /// The key currently used for the active database row in `nodes`.
    pub(super) active_name: Option<String>,
}

impl DatabaseBranch {
    pub(super) fn new() -> Self {
        Self {
            store: gio::ListStore::new::<TreeNode>(),
            nodes: HashMap::new(),
            opening: HashSet::new(),
            nested: false,
            active_expanded: false,
            active_name: None,
        }
    }
}

struct SyncPlan {
    desired: Vec<TreeNode>,
    reinserts: Vec<TreeNode>,
    active_to_expand: Option<TreeNode>,
    was_nested: bool,
}

impl TreeInner {
    /// Whether `key` belongs to a root `Saved(id)` connection currently
    /// rendering nested database rows.
    pub(super) fn uses_nested_databases(&self, key: &SessionKey) -> bool {
        let root_key = match key {
            SessionKey::Saved(id) | SessionKey::SavedIn { id, .. } => SessionKey::Saved(*id),
            SessionKey::File(_) => return false,
        };
        self.branches
            .borrow()
            .get(&root_key)
            .and_then(|branch| branch.db_tree.as_ref())
            .is_some_and(|db_tree| db_tree.nested)
    }

    pub(super) fn can_nest_databases(&self, id: Uuid) -> bool {
        self.branches
            .borrow()
            .get(&SessionKey::Saved(id))
            .is_some_and(|branch| branch.view.uses_database_tree())
    }

    pub(super) fn active_database_node(&self, id: Uuid) -> Option<TreeNode> {
        let branches = self.branches.borrow();
        let db_tree = branches.get(&SessionKey::Saved(id))?.db_tree.as_ref()?;
        let name = db_tree.active_name.as_deref()?;
        db_tree.nodes.get(name).cloned()
    }

    pub(super) fn database_node(&self, id: Uuid, database: &str) -> Option<TreeNode> {
        let branches = self.branches.borrow();
        let db_tree = branches.get(&SessionKey::Saved(id))?.db_tree.as_ref()?;
        db_tree.nodes.get(database).cloned()
    }

    /// Reconcile the nested database rows under `Saved(id)`.
    pub(super) fn sync_database_store(&self, id: Uuid) {
        let root_key = SessionKey::Saved(id);
        let Some(root_node) = self.nodes.borrow().get(&root_key).cloned() else {
            return;
        };
        let (root_view, root_state, sibling_states) = match self.snapshot_for_databases(id) {
            Some(snapshot) => snapshot,
            None => return,
        };
        let open_names: BTreeSet<String> = sibling_states.keys().cloned().collect();
        let want_nested =
            root_view.uses_database_tree() && (!root_view.databases().is_empty() || !open_names.is_empty());
        let connecting = self.connects.borrow().contains_key(&root_key);
        let show_system = self.show_system_databases.get();
        let (store, plan) = {
            let mut branches = self.branches.borrow_mut();
            let Some(branch) = branches.get_mut(&root_key) else {
                return;
            };
            let Some(db_tree) = branch.db_tree.as_mut() else {
                return;
            };
            if !want_nested {
                if !db_tree.nested {
                    return;
                }
                db_tree.nested = false;
                db_tree.active_expanded = false;
                db_tree.active_name = None;
                db_tree.nodes.clear();
                let store = db_tree.store.clone();
                drop(branches);
                // Mutate the ListStore after dropping the RefCell borrow: GTK can
                // rebind rows synchronously while handling items-changed.
                store.remove_all();
                root_node.set_children(Some(root_view.rows()));
                self.reinsert(&root_node);
                return;
            }
            let plan = build_sync_plan(
                id,
                db_tree,
                &root_view,
                (&root_state, connecting),
                &sibling_states,
                &open_names,
                show_system,
            );
            db_tree.nested = true;
            (db_tree.store.clone(), plan)
        };
        store_sync::sync(&store, &plan.desired);
        self.finish_database_sync(id, &root_node, &store, plan);
    }

    pub(super) fn sync_all_database_trees(&self) {
        let ids: Vec<Uuid> = self
            .branches
            .borrow()
            .iter()
            .filter_map(|(key, branch)| match key {
                SessionKey::Saved(id) if branch.db_tree.is_some() => Some(*id),
                _ => None,
            })
            .collect();
        for id in ids {
            self.sync_database_store(id);
        }
    }

    pub(super) fn on_database_expanded(&self, node: &TreeNode) {
        if node.kind() != super::NodeKind::Database || node.open() || node.busy() {
            return;
        }
        let (Some(id), Some(database)) = (node.parent_connection_id(), node.database_name()) else {
            return;
        };
        self.set_database_opening(id, &database, true);
        let target = crate::ui::session_target::with_database(&SessionKey::Saved(id), &database);
        if let Err(error) = self.tree.list_view.activate_action(OPEN_DATABASE, Some(&target)) {
            tracing::warn!(%error, "a database row reached no window");
            self.set_database_opening(id, &database, false);
        }
    }

    pub(super) fn set_database_opening(&self, id: Uuid, database: &str, opening: bool) {
        let root_key = SessionKey::Saved(id);
        let node = {
            let mut branches = self.branches.borrow_mut();
            let Some(db_tree) = branches.get_mut(&root_key).and_then(|branch| branch.db_tree.as_mut()) else {
                return;
            };
            if opening {
                db_tree.opening.insert(database.to_owned());
            } else {
                db_tree.opening.remove(database);
            }
            db_tree.nodes.get(database).cloned()
        };
        if let Some(node) = node {
            if opening {
                if !node.open() {
                    node.set_busy(true);
                }
            } else if !node.open() {
                node.set_busy(false);
                self.collapse_database(id, database);
            }
        }
    }

    pub(super) fn reveal_database(&self, id: Uuid, database: &str) {
        let Some(root_node) = self.nodes.borrow().get(&SessionKey::Saved(id)).cloned() else {
            return;
        };
        let Some(db_node) = self.database_node(id, database) else {
            return;
        };
        if let Some(conn_row) = self.connection_row(&root_node, true) {
            expand(&conn_row);
            if let Some(db_row) = child_row(&conn_row, &db_node) {
                expand(&db_row);
            }
        }
    }

    pub(super) fn reveal_active_database(&self, id: Uuid) {
        let Some(root_node) = self.nodes.borrow().get(&SessionKey::Saved(id)).cloned() else {
            return;
        };
        let Some(db_node) = self.active_database_node(id) else {
            return;
        };
        if let Some(conn_row) = self.connection_row(&root_node, false)
            && conn_row.is_expanded()
            && let Some(db_row) = child_row(&conn_row, &db_node)
        {
            expand(&db_row);
        }
    }

    pub(super) fn collapse_database(&self, id: Uuid, database: &str) {
        let Some(root_node) = self.nodes.borrow().get(&SessionKey::Saved(id)).cloned() else {
            return;
        };
        let Some(db_node) = self.database_node(id, database) else {
            return;
        };
        if let Some(conn_row) = self.connection_row(&root_node, false)
            && let Some(db_row) = child_row(&conn_row, &db_node)
            && db_row.is_expanded()
        {
            db_row.set_expanded(false);
        }
    }

    pub(super) fn mirror_root_state_to_active_database(&self, id: Uuid, busy: bool, problem: &str) {
        if let Some(db_node) = self.active_database_node(id) {
            db_node.update_state(true, busy, problem);
        }
    }

    pub(super) fn refresh_sibling_database_state(&self, id: Uuid, database: &str) {
        let key = SessionKey::SavedIn {
            id,
            database: database.to_owned(),
        };
        let state = self.branches.borrow().get(&key).map(|branch| branch.state.clone());
        let connecting = self.connects.borrow().contains_key(&key);
        let Some(db_node) = self.database_node(id, database) else {
            return;
        };
        let busy = connecting || state == Some(SessionRowState::Busy);
        let problem = match &state {
            Some(SessionRowState::Trouble(reason)) => reason.as_str(),
            Some(_) | None => "",
        };
        db_node.update_state(state.is_some(), busy, problem);
    }

    pub(super) fn apply_show_system_databases(&self, shown: bool, persist: bool) {
        self.show_system_databases.set(shown);
        if persist && let Some(filters) = self.filter_settings.borrow().as_ref() {
            filters.set_show_system_databases(shown);
        }
        if let Some(action) = self.system_action.get()
            && action.state().and_then(|state| state.get::<bool>()) != Some(shown)
        {
            action.set_state(&shown.to_variant());
        }
        self.sync_all_database_trees();
    }

    fn snapshot_for_databases(
        &self,
        id: Uuid,
    ) -> Option<(
        SidebarView,
        SessionRowState,
        HashMap<String, (SidebarView, SessionRowState)>,
    )> {
        let branches = self.branches.borrow();
        let root = branches.get(&SessionKey::Saved(id))?;
        let siblings = branches
            .iter()
            .filter_map(|(key, branch)| match key {
                SessionKey::SavedIn { id: of, database } if *of == id => {
                    Some((database.clone(), (branch.view.clone(), branch.state.clone())))
                }
                _ => None,
            })
            .collect();
        Some((root.view.clone(), root.state.clone(), siblings))
    }

    fn finish_database_sync(&self, id: Uuid, root_node: &TreeNode, store: &gio::ListStore, plan: SyncPlan) {
        if !plan.was_nested {
            self.nodes
                .borrow_mut()
                .retain(|key, _| !matches!(key, SessionKey::SavedIn { id: of, .. } if *of == id));
            root_node.set_children(Some(store.clone().upcast()));
            self.reinsert(root_node);
            self.reveal(root_node);
        } else {
            for node in plan.reinserts {
                if let Some(at) = index_in(store, &node) {
                    store.remove(at);
                    store.insert(at, &node);
                }
            }
        }
        if let Some(active_node) = plan.active_to_expand {
            if let Some(branch) = self.branches.borrow_mut().get_mut(&SessionKey::Saved(id))
                && let Some(db_tree) = branch.db_tree.as_mut()
            {
                db_tree.active_expanded = true;
            }
            if let Some(conn_row) = self.connection_row(root_node, false)
                && conn_row.is_expanded()
                && let Some(db_row) = child_row(&conn_row, &active_node)
            {
                expand(&db_row);
            }
        }
    }
}

fn active_name_of(view: &SidebarView, fetched: &[SchemaInfo]) -> String {
    fetched
        .iter()
        .find(|database| database.is_default)
        .map(|database| database.name.clone())
        .or_else(|| view.own_database())
        .unwrap_or_default()
}

fn combined_databases(fetched: &[SchemaInfo], active_name: &str, open_names: &BTreeSet<String>) -> Vec<SchemaInfo> {
    let mut combined = fetched.to_vec();
    if !combined
        .iter()
        .any(|db| db.is_default || (!active_name.is_empty() && db.name == active_name))
    {
        combined.push(SchemaInfo {
            name: active_name.to_owned(),
            is_default: true,
            is_system: false,
        });
    }
    for name in open_names {
        if !combined.iter().any(|db| db.name == *name) {
            combined.push(SchemaInfo {
                name: name.clone(),
                is_default: false,
                is_system: false,
            });
        }
    }
    combined
}

fn state_fields(state: &SessionRowState, connecting: bool) -> (bool, &str) {
    let busy = connecting || *state == SessionRowState::Busy;
    let problem = match state {
        SessionRowState::Trouble(reason) => reason.as_str(),
        SessionRowState::Ready | SessionRowState::Busy => "",
    };
    (busy, problem)
}

fn build_sync_plan(
    id: Uuid,
    db_tree: &mut DatabaseBranch,
    root_view: &SidebarView,
    root_status: (&SessionRowState, bool),
    siblings: &HashMap<String, (SidebarView, SessionRowState)>,
    open_names: &BTreeSet<String>,
    show_system: bool,
) -> SyncPlan {
    let fetched = root_view.databases();
    let active_name = active_name_of(root_view, &fetched);
    if db_tree.active_name.as_deref() == Some("")
        && !active_name.is_empty()
        && !db_tree.nodes.contains_key(&active_name)
        && let Some(active) = db_tree.nodes.remove("")
    {
        db_tree.nodes.insert(active_name.clone(), active);
    }
    db_tree.active_name = Some(active_name.clone());
    let combined = combined_databases(&fetched, &active_name, open_names);
    let ordered = order_database_tree(&combined, &active_name, open_names, show_system);
    let existed: HashSet<TreeNode> = (0..db_tree.store.n_items())
        .filter_map(|at| db_tree.store.item(at).and_downcast::<TreeNode>())
        .collect();
    let was_nested = db_tree.nested;
    let mut desired = Vec::with_capacity(ordered.len());
    let mut reinserts = Vec::new();
    let mut keep_keys = HashSet::with_capacity(ordered.len());
    let mut active_to_expand = None;
    for entry in ordered {
        let node = reconcile_entry(
            id,
            db_tree,
            &entry,
            root_view,
            root_status,
            siblings,
            was_nested,
            &existed,
            &mut reinserts,
        );
        if entry.is_default && !db_tree.active_expanded {
            active_to_expand = Some(node.clone());
        }
        keep_keys.insert(entry.name);
        desired.push(node);
    }
    db_tree.nodes.retain(|name, _| keep_keys.contains(name));
    SyncPlan {
        desired,
        reinserts,
        active_to_expand,
        was_nested,
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "reconciles one entry using the branch state already borrowed by build_sync_plan"
)]
fn reconcile_entry(
    id: Uuid,
    db_tree: &mut DatabaseBranch,
    entry: &DatabaseTreeEntry,
    root_view: &SidebarView,
    root_status: (&SessionRowState, bool),
    siblings: &HashMap<String, (SidebarView, SessionRowState)>,
    was_nested: bool,
    existed: &HashSet<TreeNode>,
    reinserts: &mut Vec<TreeNode>,
) -> TreeNode {
    let key = if entry.is_default {
        SessionKey::Saved(id)
    } else {
        SessionKey::SavedIn {
            id,
            database: entry.name.clone(),
        }
    };
    let title = if entry.name.is_empty() {
        crate::i18n::gettext("Default")
    } else {
        entry.name.clone()
    };
    let db_name = (!entry.name.is_empty()).then(|| entry.name.clone());
    let node = db_tree
        .nodes
        .entry(entry.name.clone())
        .or_insert_with(|| {
            TreeNode::database(
                id,
                key.clone(),
                &title,
                db_name.clone(),
                entry.is_default,
                entry.is_system,
            )
        })
        .clone();
    if node.title() != title {
        node.set_title(&title);
    }
    node.set_key(Some(key));
    node.set_database_name(db_name);
    node.update_database_flags(entry.is_default, entry.is_system);
    let was_open = node.open();
    if entry.is_default {
        let root_rows = root_view.rows();
        let needs_swap = node.children().as_ref() != Some(&root_rows);
        if needs_swap || !was_open {
            node.set_children(Some(root_rows));
            if needs_swap && was_nested && existed.contains(&node) {
                reinserts.push(node.clone());
            }
        }
        let (busy, problem) = state_fields(root_status.0, root_status.1);
        node.update_state(true, busy, problem);
    } else if let Some((sibling_view, sibling_state)) = siblings.get(&entry.name) {
        db_tree.opening.remove(&entry.name);
        if !was_open {
            node.set_children(Some(sibling_view.rows()));
            if was_nested && existed.contains(&node) {
                reinserts.push(node.clone());
            }
        }
        let (busy, problem) = state_fields(sibling_state, false);
        node.update_state(true, busy, problem);
    } else {
        if was_open {
            node.set_placeholder_children();
            if was_nested && existed.contains(&node) {
                reinserts.push(node.clone());
            }
        }
        let busy = db_tree.opening.contains(&entry.name);
        node.update_state(false, busy, "");
    }
    node
}
