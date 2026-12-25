//! The window's sidebar: the saved connections in their groups, and
//! under each connection open in the window its schemas and their
//! tables. A search shows what it finds in a flat list beside the tree,
//! a section for the connections it names and one for each schema it
//! finds tables in, so the tree's own rows stay open or folded as the
//! user left them, and clearing the search shows them as they were. The
//! flat list makes objects only for the rows on screen, which a tree
//! cannot: GtkTreeListModel reads every child of a row it opens.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use libadwaita as adw;
use tablepro_core::meta::TableRef;
use tablepro_session::SessionKey;
use uuid::Uuid;

use super::object_target::ObjectTarget;
use super::sidebar_object::SidebarObject;
use super::sidebar_view::{Holds, RowsObserverId, SidebarView};
use super::tree_menu::{SHOW_CONNECT_FAILURE, SHOW_SESSION};
use super::tree_node::{NodeKind, TreeNode};
use crate::application::{ShortcutOwner, local_shortcut_controller};
use crate::persistence::FilterSettingsStore;
use crate::services::connection_search::ConnectionSearch;
use crate::services::saved_connection_list::{SavedConnectionList, ScopeObserverId, StateObserverId};

mod databases;
mod drops;
mod factories;
mod layout;
mod menus;
mod rows;
mod selection;

use databases::DatabaseBranch;

use drops::{offer_a_group_under_the_rows, take_drops_under_the_rows};
use factories::{found_factory, heading_factory, tree_factory};
use rows::{child_row, expand, index_in, open_when_made, rows_holding_nodes, top_rows};

/// The tree's own action: the menu of the row the keyboard is on.
const TREE: &str = "tree";

const CONTEXT_MENU: &str = "context-menu";
const SHOW_SYSTEM_ACTION: &str = "show-system-databases";

const TREE_PAGE: &str = "tree";

const FOUND_PAGE: &str = "found";

const NOTHING_PAGE: &str = "nothing";

/// How an open session is doing, as its connection's row shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum SessionRowState {
    #[default]
    Ready,
    /// Reconnecting, or otherwise at work for a while.
    Busy,
    /// Lost or failing, and why.
    Trouble(String),
}

#[derive(Clone)]
pub(crate) struct ConnectionTree {
    pub(super) inner: Rc<TreeInner>,
}

/// The tree's list, or the list of what the search finds.
pub(super) struct Pane {
    pub(super) list_view: gtk::ListView,
    pub(super) selection: gtk::SingleSelection,
}

/// Which of the two lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Which {
    Tree,
    Found,
}

pub(super) struct TreeInner {
    pub(super) root: gtk::Stack,
    pub(super) tree: Pane,
    pub(super) found: Pane,
    pub(super) rows: gtk::TreeListModel,
    /// What the search finds: a section per model of `sections`.
    pub(super) results: gtk::FlattenListModel,
    /// The connections the search names, then each open session's
    /// schemas' found tables, in the tree's order.
    sections: gio::ListStore,
    /// What each of `sections` is, in its order.
    headings: RefCell<Vec<Heading>>,
    /// Every connection, in the tree's order.
    connections: gio::ListStore,
    /// The connections the search names, over `connections` only while
    /// there is a search.
    named: gtk::FilterListModel,
    matches: gtk::CustomFilter,
    pub(super) popover: gtk::PopoverMenu,
    // The top-level groups and connections in the library's order, then the connections the window holds that no saved connection names.
    roots: gio::ListStore,
    // By id, so a renamed group keeps its node and its row stays open.
    groups: RefCell<HashMap<Uuid, TreeNode>>,
    /// Every connection's node, which keeps its row whatever the list
    /// does around it.
    nodes: RefCell<HashMap<SessionKey, TreeNode>>,
    branches: RefCell<HashMap<SessionKey, Branch>>,
    /// The connects the window runs, with the names they show under.
    connects: RefCell<HashMap<SessionKey, String>>,
    /// Why each key's last connect failed, until its next one.
    failures: RefCell<HashMap<SessionKey, String>>,
    saved: Rc<SavedConnectionList>,
    saved_watch: Cell<Option<StateObserverId>>,
    scope_watch: Cell<Option<ScopeObserverId>>,
    /// The search as typed, trimmed; empty for none.
    query: RefCell<String>,
    search: RefCell<ConnectionSearch>,
    search_watch: RefCell<Option<(glib::WeakRef<gtk::SearchEntry>, glib::SignalHandlerId)>>,
    /// The table of the tab in front, or its session, which the
    /// selection follows.
    followed: RefCell<Option<Followed>>,
    /// The table a middle press went down on. A new list can bind its
    /// row to another table before the release.
    middle: RefCell<Option<(SessionKey, TableRef)>>,
    /// Persists sidebar preferences such as `show_system_databases`.
    filter_settings: RefCell<Option<FilterSettingsStore>>,
    show_system_databases: Cell<bool>,
    system_action: std::cell::OnceCell<gio::SimpleAction>,
}

/// The command-line client a session's terminal would open, read when
/// its menu opens, since Safe Mode and the module change under it.
pub(crate) type ClientName = Rc<dyn Fn() -> Option<&'static str>>;

/// An open session's part of the tree.
struct Branch {
    view: SidebarView,
    client: ClientName,
    observer: RowsObserverId,
    pending_observer: RowsObserverId,
    databases_observer: RowsObserverId,
    state: SessionRowState,
    /// The lone schema the tree opened, so a lone schema opens once, as
    /// it comes: its row says nothing the connection's does not.
    lone: Option<TreeNode>,
    /// Nested database state for an open `Saved(id)` connection whose
    /// catalog covers one database at a time.
    db_tree: Option<DatabaseBranch>,
}

/// A section of what the search finds: the session whose tables it
/// holds, none for the connections, and its heading.
struct Heading {
    model: glib::Object,
    key: Option<SessionKey>,
    title: String,
}

/// What the selection follows, and whether its row is still to be
/// opened and scrolled to: its list was not read yet, or the row's
/// parents were never opened.
#[derive(Clone)]
struct Followed {
    key: SessionKey,
    table: Option<TableRef>,
    unrevealed: bool,
}

impl ConnectionTree {
    pub(crate) fn new(saved: Rc<SavedConnectionList>) -> Self {
        let inner = Rc::new_cyclic(|tree: &Weak<TreeInner>| {
            let finding = tree.clone();
            let matches = gtk::CustomFilter::new(move |item| finding.upgrade().is_some_and(|tree| tree.finds(item)));
            let roots = gio::ListStore::new::<TreeNode>();
            let rows = tree_model(&roots);
            let connections = gio::ListStore::new::<TreeNode>();
            let named = gtk::FilterListModel::new(None::<gio::ListModel>, Some(matches.clone()));
            let sections = gio::ListStore::new::<gio::ListModel>();
            let results = gtk::FlattenListModel::new(Some(sections.clone()));
            let tree_pane = Pane::new(&rows, &crate::i18n::gettext("Connections"));
            let found_pane = Pane::new(&results, &crate::i18n::gettext("Search Results"));
            let root = pages(&tree_pane, &found_pane);
            let popover = crate::ui::context_menu::context_menu(None::<&gio::MenuModel>);
            popover.set_parent(&root);
            TreeInner {
                root,
                tree: tree_pane,
                found: found_pane,
                rows,
                results,
                headings: RefCell::new(Vec::new()),
                sections,
                connections,
                named,
                matches,
                popover,
                roots,
                groups: RefCell::new(HashMap::new()),
                nodes: RefCell::new(HashMap::new()),
                branches: RefCell::new(HashMap::new()),
                connects: RefCell::new(HashMap::new()),
                failures: RefCell::new(HashMap::new()),
                saved,
                saved_watch: Cell::new(None),
                scope_watch: Cell::new(None),
                query: RefCell::new(String::new()),
                search: RefCell::new(ConnectionSearch::default()),
                search_watch: RefCell::new(None),
                followed: RefCell::new(None),
                middle: RefCell::new(None),
                filter_settings: RefCell::new(None),
                show_system_databases: Cell::new(false),
                system_action: std::cell::OnceCell::new(),
            }
        });
        for which in [Which::Tree, Which::Found] {
            connect_pane(&inner, which);
        }
        install_actions(&inner);
        // One rebuild per list the store publishes: a write patches the
        // list a step at a time, and a step can hold a connection twice.
        let tree = Rc::downgrade(&inner);
        let watch = inner.saved.connect_state_changed(move |_| {
            if let Some(tree) = tree.upgrade() {
                tree.rebuild();
            }
        });
        inner.saved_watch.set(Some(watch));
        // A switch publishes no list, so the scope is followed apart from it.
        let tree = Rc::downgrade(&inner);
        let watch = inner.saved.connect_scope_changed(move || {
            if let Some(tree) = tree.upgrade() {
                tree.rebuild();
            }
        });
        inner.scope_watch.set(Some(watch));
        inner.rebuild();
        Self { inner }
    }

    pub(crate) fn widget(&self) -> gtk::Widget {
        self.inner.root.clone().upcast()
    }

    /// Connect persistence for sidebar preferences such as system database visibility.
    pub(crate) fn set_filter_settings(&self, filters: FilterSettingsStore) {
        let shown = filters.show_system_databases();
        self.inner.filter_settings.replace(Some(filters));
        self.inner.apply_show_system_databases(shown, false);
    }

    pub(crate) fn set_show_system_databases(&self, shown: bool) {
        self.inner.apply_show_system_databases(shown, true);
    }

    #[cfg(test)]
    pub(crate) fn show_system_databases(&self) -> bool {
        self.inner.show_system_databases.get()
    }

    /// Update a database row's opening spinner and collapse on failure.
    pub(crate) fn set_database_opening(&self, id: Uuid, database: &str, opening: bool) {
        self.inner.set_database_opening(id, database, opening);
    }

    /// Search as the user types in `entry`, and for what it holds now:
    /// the connections it finds, and the tables each open session finds.
    pub(crate) fn follow_search(&self, entry: &gtk::SearchEntry) {
        let tree = Rc::downgrade(&self.inner);
        let handler = entry.connect_search_changed(move |entry| {
            if let Some(tree) = tree.upgrade() {
                tree.apply_query(&entry.text());
            }
        });
        let previous = self.inner.search_watch.replace(Some((entry.downgrade(), handler)));
        if let Some((entry, handler)) = previous
            && let Some(entry) = entry.upgrade()
        {
            entry.disconnect(handler);
        }
        self.inner.apply_query(&entry.text());
    }

    /// The session under `key` joined the window: its row lists its
    /// schemas, and opens once, on them. `title` names a session no saved
    /// connection describes.
    pub(crate) fn add_session(&self, key: &SessionKey, title: &str, sidebar: &SidebarView, client: ClientName) {
        let inner = &self.inner;
        let tree = Rc::downgrade(inner);
        let shown = key.clone();
        let observer = sidebar.connect_rows_shown(move || {
            if let Some(tree) = tree.upgrade() {
                tree.on_rows_shown(&shown);
            }
        });
        let tree = Rc::downgrade(inner);
        let pending_observer = sidebar.connect_pending_changed(move || {
            if let Some(tree) = tree.upgrade() {
                tree.refresh_pending_rows();
            }
        });
        let tree = Rc::downgrade(inner);
        let db_owner = key.clone();
        let databases_observer = sidebar.connect_databases_changed(move || {
            if let (Some(tree), SessionKey::Saved(id)) = (tree.upgrade(), &db_owner) {
                tree.sync_database_store(*id);
                tree.rebuild();
            }
        });
        let db_tree = matches!(key, SessionKey::Saved(_))
            .then(|| sidebar.uses_database_tree().then(DatabaseBranch::new))
            .flatten();
        let replaced = inner.branches.borrow_mut().insert(
            key.clone(),
            Branch {
                view: sidebar.clone(),
                client,
                observer,
                pending_observer,
                databases_observer,
                state: SessionRowState::Ready,
                lone: None,
                db_tree,
            },
        );
        if let Some(replaced) = replaced {
            replaced.view.disconnect_rows_shown(replaced.observer);
            replaced.view.disconnect_pending_changed(replaced.pending_observer);
            replaced.view.disconnect_databases_changed(replaced.databases_observer);
        }
        if let SessionKey::SavedIn { id, database } = key
            && inner.can_nest_databases(*id)
        {
            inner.nodes.borrow_mut().remove(key);
            inner.sync_database_store(*id);
            inner.rebuild();
            inner.reveal_database(*id, database);
            inner.tell_search(key);
            inner.on_rows_shown(key);
            return;
        }
        let node = inner.node_for(key, title);
        if inner.saved_name(key).is_none() && node.title() != title {
            node.set_title(title);
        }
        node.set_children(Some(sidebar.rows()));
        inner.refresh_state(key);
        if let SessionKey::Saved(id) = key {
            inner.sync_database_store(*id);
        }
        if !inner.uses_nested_databases(key) {
            inner.reinsert(&node);
        }
        inner.rebuild();
        inner.reveal(&node);
        if let SessionKey::Saved(id) = key
            && inner.uses_nested_databases(key)
        {
            inner.reveal_active_database(*id);
        }
        inner.tell_search(key);
        inner.on_rows_shown(key);
    }

    /// The session under `key` left the window: its row lists nothing.
    pub(crate) fn remove_session(&self, key: &SessionKey) {
        let inner = &self.inner;
        let Some(branch) = inner.branches.borrow_mut().remove(key) else {
            return;
        };
        branch.view.disconnect_rows_shown(branch.observer);
        branch.view.disconnect_pending_changed(branch.pending_observer);
        branch.view.disconnect_databases_changed(branch.databases_observer);
        let followed = inner
            .followed
            .borrow()
            .as_ref()
            .is_some_and(|followed| &followed.key == key);
        if followed {
            inner.followed.replace(None);
        }
        if let SessionKey::SavedIn { id, .. } = key
            && inner.can_nest_databases(*id)
        {
            inner.sync_database_store(*id);
            inner.rebuild();
            return;
        }
        let node = inner.nodes.borrow().get(key).cloned();
        if let Some(node) = &node {
            node.set_children(None);
        }
        inner.refresh_state(key);
        if let Some(node) = &node {
            inner.reinsert(node);
        }
        inner.rebuild();
    }

    /// The connects the window runs now, each with the name its row
    /// shows when no saved connection names it.
    pub(crate) fn set_connects(&self, connects: &[(SessionKey, String)]) {
        let inner = &self.inner;
        for (key, name) in connects {
            inner.node_for(key, name);
        }
        let running: HashMap<SessionKey, String> = connects.iter().cloned().collect();
        let before = inner.connects.replace(running);
        for key in before.keys().chain(connects.iter().map(|(key, _)| key)) {
            inner.refresh_state(key);
        }
        inner.rebuild();
    }

    /// The name and the reason of the last failed connect of `key`, or
    /// `None` once another starts or the window lets it go. A key no
    /// saved connection names keeps a row of its own while it failed.
    pub(crate) fn set_failure(&self, key: &SessionKey, failure: Option<(&str, &str)>) {
        let inner = &self.inner;
        match failure {
            Some((name, reason)) => {
                inner.node_for(key, name);
                inner.failures.borrow_mut().insert(key.clone(), reason.to_owned());
            }
            None => {
                if inner.failures.borrow_mut().remove(key).is_none() {
                    return;
                }
            }
        }
        inner.refresh_state(key);
        inner.rebuild();
    }

    pub(crate) fn set_session_state(&self, key: &SessionKey, state: SessionRowState) {
        let inner = &self.inner;
        match inner.branches.borrow_mut().get_mut(key) {
            Some(branch) => branch.state = state,
            None => return,
        }
        inner.refresh_state(key);
    }

    /// Select the row of `table` under the session `key`, opening the
    /// rows above it, or the connection's row when the tab in front
    /// shows no table or the tree does not list it; with no session in
    /// front, no row. The rows open only when the tab in front changes,
    /// so a row the user folded stays folded while the tab stays. The
    /// keyboard stays in the tab.
    pub(crate) fn select(&self, key: Option<&SessionKey>, table: Option<&TableRef>) {
        let inner = &self.inner;
        let Some(key) = key else {
            inner.followed.replace(None);
            inner.unselect(&inner.tree);
            inner.unselect(&inner.found);
            return;
        };
        let same =
            inner.followed.borrow().as_ref().is_some_and(|followed| {
                &followed.key == key && followed.table.as_ref() == table && !followed.unrevealed
            });
        let shown = inner.show_selection(key, table, !same);
        // A row it could not reveal is revealed once its list lands; one
        // the user folded since stays folded.
        inner.followed.replace(Some(Followed {
            key: key.clone(),
            table: table.cloned(),
            unrevealed: !same && !shown,
        }));
    }

    #[cfg(test)]
    pub(crate) fn selected_session(&self) -> Option<SessionKey> {
        let which = self.inner.shown();
        let position = self.inner.pane(which).selection.selected();
        self.inner.item_at(which, position)?.1
    }

    pub(crate) fn shutdown(&self) {
        let inner = &self.inner;
        if let Some(watch) = inner.saved_watch.take() {
            inner.saved.disconnect_state_changed(watch);
        }
        if let Some(watch) = inner.scope_watch.take() {
            inner.saved.disconnect_scope_changed(watch);
        }
        if let Some((entry, handler)) = inner.search_watch.take()
            && let Some(entry) = entry.upgrade()
        {
            entry.disconnect(handler);
        }
        inner.popover.popdown();
        if inner.popover.parent().is_some() {
            inner.popover.unparent();
        }
        let branches: Vec<Branch> = inner.branches.take().into_values().collect();
        for branch in branches {
            branch.view.disconnect_rows_shown(branch.observer);
            branch.view.disconnect_pending_changed(branch.pending_observer);
            branch.view.disconnect_databases_changed(branch.databases_observer);
        }
        inner.followed.replace(None);
        inner.named.set_model(None::<&gio::ListModel>);
    }
}

impl Pane {
    fn new(model: &impl IsA<gio::ListModel>, label: &str) -> Self {
        let selection = gtk::SingleSelection::new(Some(model.clone()));
        selection.set_autoselect(false);
        selection.set_can_unselect(true);
        let list_view = gtk::ListView::new(Some(selection.clone()), None::<gtk::ListItemFactory>);
        list_view.add_css_class("navigation-sidebar");
        // A click opens a table or a connection, as the picker's rows
        // do; Enter and a double click reach the same activate.
        list_view.set_single_click_activate(true);
        list_view.update_property(&[gtk::accessible::Property::Label(label)]);
        Self { list_view, selection }
    }
}

impl TreeInner {
    fn pane(&self, which: Which) -> &Pane {
        match which {
            Which::Tree => &self.tree,
            Which::Found => &self.found,
        }
    }

    fn searching(&self) -> bool {
        !self.query.borrow().is_empty()
    }

    /// The list on screen.
    fn shown(&self) -> Which {
        if self.searching() { Which::Found } else { Which::Tree }
    }

    fn view_of(&self, key: &SessionKey) -> Option<SidebarView> {
        self.branches.borrow().get(key).map(|branch| branch.view.clone())
    }

    fn saved_name(&self, key: &SessionKey) -> Option<String> {
        match key {
            SessionKey::Saved(id) => self
                .saved
                .get(*id)
                .map(|saved| tablepro_storage::shown_name(&saved.name)),
            SessionKey::SavedIn { id, database } => self
                .saved
                .get(*id)
                .map(|saved| sibling_title(&tablepro_storage::shown_name(&saved.name), database)),
            SessionKey::File(_) => None,
        }
    }

    /// The open databases of the connection `id` beside its own, by name.
    fn siblings_of(&self, id: uuid::Uuid) -> Vec<(SessionKey, String)> {
        let mut siblings: Vec<(SessionKey, String)> = self
            .branches
            .borrow()
            .keys()
            .filter_map(|key| match key {
                SessionKey::SavedIn { id: of, database } if *of == id => Some((key.clone(), database.clone())),
                _ => None,
            })
            .collect();
        siblings.sort_by_cached_key(|(_, database)| (database.to_lowercase(), database.clone()));
        siblings
    }

    /// The node of the connection under `key`, made under `title` for a
    /// key the tree has not seen.
    fn node_for(&self, key: &SessionKey, title: &str) -> TreeNode {
        self.nodes
            .borrow_mut()
            .entry(key.clone())
            .or_insert_with(|| TreeNode::connection(key.clone(), title))
            .clone()
    }

    /// Whether the window holds `key` though no saved connection may
    /// name it: open, connecting, or failed to connect.
    fn holds(&self, key: &SessionKey) -> bool {
        self.branches.borrow().contains_key(key)
            || self.connects.borrow().contains_key(key)
            || self.failures.borrow().contains_key(key)
    }

    fn refresh_state(&self, key: &SessionKey) {
        if let SessionKey::SavedIn { id, database } = key
            && self.uses_nested_databases(key)
        {
            self.refresh_sibling_database_state(*id, database);
            return;
        }
        let Some(node) = self.nodes.borrow().get(key).cloned() else {
            return;
        };
        let state = self.branches.borrow().get(key).map(|branch| branch.state.clone());
        let connecting = self.connects.borrow().contains_key(key);
        let busy = connecting || state == Some(SessionRowState::Busy);
        let problem = match &state {
            Some(SessionRowState::Trouble(reason)) => reason.clone(),
            Some(_) => String::new(),
            None => self.failures.borrow().get(key).cloned().unwrap_or_default(),
        };
        node.update_state(state.is_some(), busy, &problem);
        if let SessionKey::Saved(id) = key {
            self.mirror_root_state_to_active_database(*id, busy, &problem);
        }
    }

    fn store_of(&self, node: &TreeNode) -> Option<gio::ListStore> {
        match self.group_path(node).last() {
            Some(group) => group.child_store(),
            None => Some(self.roots.clone()),
        }
    }

    /// The nodes whose rows are open in the tree, above the tables.
    fn open_rows(&self) -> HashSet<TreeNode> {
        let mut open = HashSet::new();
        let mut rows = top_rows(&self.rows);
        while let Some(row) = rows.pop() {
            if !row.is_expanded() {
                continue;
            }
            let Some(node) = row.item().and_downcast::<TreeNode>() else {
                continue;
            };
            rows.extend(rows_holding_nodes(&row, &node));
            open.insert(node);
        }
        open
    }

    /// Open again each of `open`'s rows that a move took out and put back.
    fn reopen(&self, open: &HashSet<TreeNode>) {
        if open.is_empty() {
            return;
        }
        let mut rows = top_rows(&self.rows);
        while let Some(row) = rows.pop() {
            let Some(node) = row.item().and_downcast::<TreeNode>() else {
                continue;
            };
            if !open.contains(&node) {
                continue;
            }
            expand(&row);
            rows.extend(rows_holding_nodes(&row, &node));
        }
    }

    /// A list or a search's rows landed for the session `key`.
    fn on_rows_shown(&self, key: &SessionKey) {
        self.open_lone_schema(key);
        self.sync_sections();
        self.refresh_page();
        self.reselect();
    }

    /// A lone schema, as a file or a key-value engine has, opens as it
    /// comes, while its connection's row is open. An empty one opens
    /// once it holds something, a batch of rows at a time like any other.
    fn open_lone_schema(&self, key: &SessionKey) {
        let Some(view) = self.view_of(key) else {
            return;
        };
        let schemas = view.schemas();
        let lone = (schemas.n_items() == 1)
            .then(|| schemas.item(0).and_downcast::<TreeNode>())
            .flatten()
            .filter(|schema| schema.children().is_some_and(|rows| rows.n_items() > 0));
        {
            let mut branches = self.branches.borrow_mut();
            let Some(branch) = branches.get_mut(key) else {
                return;
            };
            if branch.lone == lone {
                return;
            }
            branch.lone.clone_from(&lone);
        }
        let Some(schema) = lone else {
            return;
        };
        if let Some(parent) = self.session_row(key, false)
            && parent.is_expanded()
            && let Some(row) = child_row(&parent, &schema)
        {
            open_when_made(&row, &schema);
        }
    }

    /// Search for `text`: the connections it finds, and each session's
    /// tables. A key-value engine's server matches its keys, so it is
    /// asked only while its branch is open in the tree.
    fn apply_query(&self, text: &str) {
        let text = text.trim();
        if *self.query.borrow() == text {
            return;
        }
        let was = self.searching();
        self.query.replace(text.to_owned());
        self.search.replace(ConnectionSearch::new(text));
        match (was, self.searching()) {
            (false, true) => self.named.set_model(Some(&self.connections)),
            (true, false) => self.named.set_model(None::<&gio::ListModel>),
            (true, true) => self.matches.changed(gtk::FilterChange::Different),
            (false, false) => {}
        }
        let keys: Vec<SessionKey> = self.branches.borrow().keys().cloned().collect();
        for key in &keys {
            self.tell_search(key);
        }
        self.refresh_page();
        self.reselect();
    }

    fn tell_search(&self, key: &SessionKey) {
        let Some(view) = self.view_of(key) else {
            return;
        };
        let query = self.query.borrow().clone();
        if view.holds() == Holds::Keys && !self.follows(key) {
            view.set_query("");
        } else {
            view.set_query(&query);
        }
    }

    /// Whether the session's branch is open in the tree.
    fn follows(&self, key: &SessionKey) -> bool {
        self.session_row(key, false).is_some_and(|row| row.is_expanded())
    }

    // Its name, where it connects, its group's path or its tags, as the picker's search reads them.
    fn finds(&self, item: &glib::Object) -> bool {
        let Some(node) = item.downcast_ref::<TreeNode>() else {
            return false;
        };
        let Some(key) = node.key() else {
            return false;
        };
        let search = self.search.borrow();
        match &key {
            SessionKey::Saved(id) => match self.saved.get(*id) {
                Some(saved) => {
                    // An open connection of another project is found by its group too.
                    let group = self.saved.group_label(&saved);
                    search.matches(&saved, &saved.driver_id, group.as_deref(), &self.saved.tags())
                }
                None => search.matches_name(&node.title()),
            },
            SessionKey::SavedIn { .. } | SessionKey::File(_) => search.matches_name(&node.title()),
        }
    }

    /// Whether every session shows the rows last asked for, so an empty
    /// result is the search's answer, not one still on its way.
    fn settled(&self) -> bool {
        self.branches.borrow().values().all(|branch| branch.view.settled())
    }

    fn refresh_page(&self) {
        let page = if !self.searching() {
            TREE_PAGE
        } else if self.results.n_items() == 0 && self.settled() {
            NOTHING_PAGE
        } else {
            FOUND_PAGE
        };
        if self.root.visible_child_name().as_deref() != Some(page) {
            self.root.set_visible_child_name(page);
        }
    }

    fn connection_row(&self, node: &TreeNode, open: bool) -> Option<gtk::TreeListRow> {
        let mut parent: Option<gtk::TreeListRow> = None;
        for step in self.group_path(node).iter().chain(std::iter::once(node)) {
            let row = match &parent {
                None => self.rows.child_row(index_in(&self.roots, step)?)?,
                Some(parent) => {
                    if open {
                        expand(parent);
                    }
                    child_row(parent, step)?
                }
            };
            parent = Some(row);
        }
        parent
    }

    /// The row of `table` under the open connection's `connection` row,
    /// opening the rows above it when `open`.
    fn table_row(
        &self,
        key: &SessionKey,
        connection: &gtk::TreeListRow,
        table: &TableRef,
        open: bool,
    ) -> Option<gtk::TreeListRow> {
        let located = self.view_of(key)?.locate(table)?;
        if open {
            expand(connection);
        }
        let mut parent = child_row(connection, &located.schema)?;
        if open {
            expand(&parent);
        }
        if let Some(group) = &located.group {
            parent = child_row(&parent, group)?;
            if open {
                expand(&parent);
            }
        }
        parent.child_row(located.offset)
    }

    /// A click or Enter: a table opens, a routine shows its SQL, a closed
    /// connection connects and an open one comes to the front, and a
    /// group or schema opens or folds. Bringing a connection forward
    /// leaves its row as it is.
    fn activate(&self, which: Which, position: u32) {
        let Some((item, key)) = self.item_at(which, position) else {
            return;
        };
        if let Some(object) = item.downcast_ref::<SidebarObject>() {
            if let Some(view) = key.and_then(|key| self.view_of(&key)) {
                match object.target() {
                    ObjectTarget::Rows(table) => view.open(table),
                    ObjectTarget::Definition(object) => view.show_definition(object),
                }
            }
            return;
        }
        let Some(node) = item.downcast_ref::<TreeNode>() else {
            return;
        };
        match node.kind() {
            NodeKind::Connection => activate_connection(&self.pane(which).list_view, node, self.stored(node)),
            NodeKind::Database => {
                if node.open() {
                    if let Some(key) = node.key() {
                        let fired = self
                            .pane(which)
                            .list_view
                            .activate_action(SHOW_SESSION, Some(&crate::ui::session_target::to_variant(&key)));
                        if let Err(error) = fired {
                            tracing::warn!(%error, "a database's row reached no window");
                        }
                    }
                } else if !node.busy() {
                    if let Some(row) = self.rows.row(position).filter(|_| which == Which::Tree) {
                        row.set_expanded(true);
                    }
                    self.on_database_expanded(node);
                }
            }
            NodeKind::Group | NodeKind::Schema | NodeKind::ObjectGroup => {
                if let Some(row) = self.rows.row(position).filter(|_| which == Which::Tree) {
                    row.set_expanded(!row.is_expanded());
                }
            }
            NodeKind::Placeholder => {}
        }
    }

    /// A press on a row: the secondary button selects it and opens its
    /// menu, and Ctrl or the middle button opens a table in a new tab.
    /// True when handled, which cancels the row's own click.
    pub(super) fn pressed(
        &self,
        which: Which,
        position: u32,
        button: u32,
        modifiers: gdk::ModifierType,
        pointing: Option<gdk::Rectangle>,
    ) -> bool {
        let Some((item, key)) = self.item_at(which, position) else {
            return false;
        };
        // A definition has no tab to open beside the others.
        let table = item
            .downcast_ref::<SidebarObject>()
            .and_then(|object| object.target().into_rows());
        match button {
            gdk::BUTTON_SECONDARY => {
                self.pane(which).selection.set_selected(position);
                self.popup_menu(which, position, pointing);
                true
            }
            gdk::BUTTON_PRIMARY if modifiers.contains(gdk::ModifierType::CONTROL_MASK) => {
                let (Some(table), Some(view)) = (table, key.and_then(|key| self.view_of(&key))) else {
                    return false;
                };
                view.open_in_new_tab(table);
                true
            }
            gdk::BUTTON_MIDDLE => {
                self.middle.replace(key.zip(table));
                false
            }
            _ => false,
        }
    }

    /// A middle click opens the table it was pressed on in a new tab, as
    /// a link does, while its session still lists it.
    pub(super) fn released(&self, button: u32) -> bool {
        if button != gdk::BUTTON_MIDDLE {
            return false;
        }
        let Some((key, table)) = self.middle.take() else {
            return false;
        };
        if let Some(view) = self.view_of(&key)
            && view.lists(&table)
        {
            view.open_in_new_tab(table);
        }
        true
    }
}

impl Drop for TreeInner {
    fn drop(&mut self) {
        if self.popover.parent().is_some() {
            self.popover.unparent();
        }
    }
}

/// A closed saved connection connects, as its picker row does; an open
/// one comes to the front. One connecting waits. A row only a failed
/// connect keeps, of a file or of a connection not saved, says why.
fn activate_connection(list_view: &gtk::ListView, node: &TreeNode, stored: Option<Uuid>) {
    let Some(key) = node.key() else {
        return;
    };
    let fired = if node.open() {
        list_view.activate_action(SHOW_SESSION, Some(&crate::ui::session_target::to_variant(&key)))
    } else if node.busy() {
        return;
    } else if let Some(id) = stored {
        let (action, target) = crate::ui::picker::connect_action(id);
        list_view.activate_action(&action, Some(&target))
    } else {
        list_view.activate_action(SHOW_CONNECT_FAILURE, Some(&crate::ui::session_target::to_variant(&key)))
    };
    if let Err(error) = fired {
        tracing::warn!(%error, "a connection's row reached no window");
    }
}

/// The tree over `roots`. A closed connection lists nothing, so its row
/// has no expander: activating it connects.
fn tree_model(roots: &gio::ListStore) -> gtk::TreeListModel {
    gtk::TreeListModel::new(roots.clone(), false, false, |item| {
        let node = item.downcast_ref::<TreeNode>()?;
        match node.kind() {
            NodeKind::Connection if !node.open() => None,
            NodeKind::Placeholder => None,
            _ => node.children(),
        }
    })
}

/// The tree, what the search finds, and a page that says it found
/// nothing.
fn pages(tree: &Pane, found: &Pane) -> gtk::Stack {
    let scrolled = |list_view: &gtk::ListView| {
        gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(list_view)
            .build()
    };
    let nothing = adw::StatusPage::builder()
        .icon_name(crate::ui::icons::SYSTEM_SEARCH)
        .title(crate::i18n::gettext("No Results Found"))
        .description(crate::i18n::gettext("Try a different search."))
        .build();
    nothing.add_css_class("compact");
    let root = gtk::Stack::new();
    root.add_named(&scrolled(&tree.list_view), Some(TREE_PAGE));
    root.add_named(&scrolled(&found.list_view), Some(FOUND_PAGE));
    root.add_named(&nothing, Some(NOTHING_PAGE));
    root.set_visible_child_name(TREE_PAGE);
    root
}

fn connect_pane(inner: &Rc<TreeInner>, which: Which) {
    let pane = inner.pane(which);
    let tree = Rc::downgrade(inner);
    match which {
        Which::Tree => {
            pane.list_view
                .set_factory(Some(&tree_factory(tree, inner.saved.clone())));
            take_drops_under_the_rows(inner);
            offer_a_group_under_the_rows(inner);
        }
        Which::Found => {
            pane.list_view.set_factory(Some(&found_factory(tree.clone())));
            pane.list_view.set_header_factory(Some(&heading_factory(tree)));
        }
    }
    let tree = Rc::downgrade(inner);
    pane.list_view.connect_activate(move |_, position| {
        if let Some(tree) = tree.upgrade() {
            tree.activate(which, position);
        }
    });
    // Activation on a single click selects the row under the pointer, so
    // the selection goes back to the tab in front's row when it leaves.
    let hover = gtk::EventControllerMotion::new();
    let tree = Rc::downgrade(inner);
    hover.connect_leave(move |_| {
        if let Some(tree) = tree.upgrade() {
            tree.reselect();
        }
    });
    pane.list_view.add_controller(hover);
}

fn install_actions(inner: &Rc<TreeInner>) {
    let actions = gio::SimpleActionGroup::new();
    let menu = gio::SimpleAction::new(CONTEXT_MENU, None);
    let tree = Rc::downgrade(inner);
    menu.connect_activate(move |_, _| {
        if let Some(tree) = tree.upgrade() {
            tree.popup_keyboard_menu();
        }
    });
    actions.add_action(&menu);
    let show_system = gio::SimpleAction::new_stateful(SHOW_SYSTEM_ACTION, None, &false.to_variant());
    show_system.connect_activate(|action, _| {
        let current = action.state().and_then(|state| state.get::<bool>()).unwrap_or(false);
        action.change_state(&(!current).to_variant());
    });
    let tree = Rc::downgrade(inner);
    show_system.connect_change_state(move |_, value| {
        if let (Some(tree), Some(shown)) = (tree.upgrade(), value.and_then(|value| value.get::<bool>())) {
            tree.apply_show_system_databases(shown, true);
        }
    });
    actions.add_action(&show_system);
    let _ = inner.system_action.set(show_system);
    inner.root.insert_action_group(TREE, Some(&actions));
    inner
        .root
        .add_controller(local_shortcut_controller(ShortcutOwner::ConnectionTree));
}

/// A sibling database's row: its connection and the database, apart.
fn sibling_title(connection: &str, database: &str) -> String {
    // Translators: a connection and another of its server's databases, open beside it.
    crate::i18n::gettext_f(
        "{connection} · {database}",
        &[("connection", connection), ("database", database)],
    )
}
