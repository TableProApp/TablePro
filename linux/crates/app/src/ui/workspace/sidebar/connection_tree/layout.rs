use std::collections::{HashMap, HashSet};

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gio, glib};
use tablepro_session::SessionKey;
use uuid::Uuid;

use super::super::object_target::ObjectTarget;
use super::super::sidebar_object::SidebarObject;
use super::super::tree_node::{NodeKind, TreeNode};
use super::factories::connection_icon;
use super::rows::{focused_row, index_in, row_in};
use super::{Heading, TreeInner, Which, sibling_title};
use crate::services::library_outline::{LibraryItem, LibraryOutline};
use crate::services::saved_connection_object::SavedConnectionObject;
use crate::ui::store_sync;
use crate::workspace::PendingCatalogKind;

// What a rebuild laid out from the library, in its order.
#[derive(Default)]
struct Laid {
    kept: HashSet<SessionKey>,
    groups: HashSet<Uuid>,
    stores: Vec<(TreeNode, Vec<TreeNode>)>,
    connections: Vec<TreeNode>,
}

impl TreeInner {
    // Keeps every node, so the rows that stay keep their place and a row that moves opens again as it was.
    pub(super) fn rebuild(&self) {
        self.rebuild_around(None);
    }

    /// Rebuild with `changed`, a connection whose session came or went,
    /// taken out and put back: whether a row lists anything is read as the
    /// row is made. The rows open and the keyboard's come back as they were.
    pub(super) fn rebuild_around(&self, changed: Option<&TreeNode>) {
        let open = self.open_rows();
        let focused = focused_row(&self.tree.list_view)
            .and_then(|row| row.position())
            .and_then(|at| self.rows.row(at))
            .and_then(|row| row.item().and_downcast::<TreeNode>());
        if let Some(node) = changed {
            self.reinsert(node);
        }
        self.sync_databases();
        let outline = self.saved.outline();
        let model = self.saved.model();
        let listed: Vec<SavedConnectionObject> = (0..model.n_items())
            .filter_map(|at| model.item(at).and_downcast::<SavedConnectionObject>())
            .collect();
        let file_based: HashMap<Uuid, bool> = listed
            .iter()
            .filter_map(|object| Some((object.saved()?.id, object.file_based())))
            .collect();
        let mut laid = Laid::default();
        let mut desired = self.lay_out(&outline, None, &file_based, &mut laid);
        // Only a list built by hand files a connection under a group it lacks.
        // The active project's connections only: one of another project shows while the window holds it.
        for saved in self.saved.listed().iter() {
            if !laid.kept.contains(&SessionKey::Saved(saved.id)) {
                let file = file_based.get(&saved.id).copied().unwrap_or_default();
                desired.extend(self.connection_rows(saved, file, &mut laid));
            }
        }
        // A connection of another project the window holds keeps its row, after the project's own.
        let mut outside: Vec<tablepro_storage::SavedConnection> = {
            let nodes = self.nodes.borrow();
            let mut ids: Vec<Uuid> = nodes
                .keys()
                .filter(|key| !laid.kept.contains(*key) && self.holds(key))
                .filter_map(|key| match key {
                    SessionKey::Saved(id) | SessionKey::SavedIn { id, .. } => Some(*id),
                    SessionKey::File(_) => None,
                })
                .collect();
            ids.sort_unstable();
            ids.dedup();
            ids.into_iter().filter_map(|id| self.saved.get(id)).collect()
        };
        outside.sort_by_cached_key(|saved| (saved.name.to_lowercase(), saved.id));
        for saved in &outside {
            if !laid.kept.contains(&SessionKey::Saved(saved.id)) {
                let file = file_based.get(&saved.id).copied().unwrap_or_default();
                desired.extend(self.connection_rows(saved, file, &mut laid));
            }
        }
        let held: Vec<(SessionKey, TreeNode)> = self
            .nodes
            .borrow()
            .iter()
            .filter(|(key, _)| !laid.kept.contains(*key))
            .map(|(key, node)| (key.clone(), node.clone()))
            .collect();
        let mut others: Vec<TreeNode> = Vec::new();
        for (key, node) in held {
            if self.holds(&key) {
                if node.icon_name().is_empty() {
                    let file = matches!(key, SessionKey::File(_));
                    node.update(&node.title(), connection_icon(None, file), "");
                }
                others.push(node);
            } else {
                self.nodes.borrow_mut().remove(&key);
            }
        }
        others.sort_by_cached_key(|node| (node.title().to_lowercase(), node.title()));
        let gone: Vec<TreeNode> = {
            let mut groups = self.groups.borrow_mut();
            let ids: Vec<Uuid> = groups.keys().filter(|id| !laid.groups.contains(*id)).copied().collect();
            ids.iter().filter_map(|id| groups.remove(id)).collect()
        };
        for (group, children) in &laid.stores {
            if let Some(store) = group.child_store() {
                store_sync::sync(&store, children);
            }
        }
        desired.extend(others.iter().cloned());
        store_sync::sync(&self.roots, &desired);
        let in_order: Vec<TreeNode> = laid.connections.into_iter().chain(others).collect();
        store_sync::sync(&self.connections, &in_order);
        // Out of the tree now; emptied so no stale store holds a connection the roots hold.
        for group in gone {
            if let Some(store) = group.child_store() {
                store.remove_all();
            }
        }
        self.reopen(&open);
        if let Some(node) = focused {
            self.refocus(&node);
        }
        self.recount_groups();
        if self.searching() {
            // An edit can change what the search names.
            self.matches.changed(gtk::FilterChange::Different);
        }
        self.sync_sections();
        self.refresh_page();
        self.reselect();
    }

    // Groups first, then connections, each in the library's order; a group's rows go to its own store.
    fn lay_out(
        &self,
        outline: &LibraryOutline,
        parent: Option<Uuid>,
        file_based: &HashMap<Uuid, bool>,
        laid: &mut Laid,
    ) -> Vec<TreeNode> {
        let mut rows = Vec::new();
        for item in outline.children(parent) {
            match item {
                LibraryItem::Group(id) => {
                    if !laid.groups.insert(id) {
                        continue;
                    }
                    let Some(group) = outline.group(id) else {
                        continue;
                    };
                    let node = self.group_node(id, &group.name.shown());
                    let children = self.lay_out(outline, Some(id), file_based, laid);
                    laid.stores.push((node.clone(), children));
                    rows.push(node);
                }
                LibraryItem::Connection(id) => {
                    if let Some(saved) = outline.connection(id) {
                        let file = file_based.get(&id).copied().unwrap_or_default();
                        rows.extend(self.connection_rows(saved, file, laid));
                    }
                }
            }
        }
        rows
    }

    fn group_node(&self, id: Uuid, name: &str) -> TreeNode {
        let node = self
            .groups
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| TreeNode::group(id, name))
            .clone();
        if node.title() != name {
            node.set_title(name);
        }
        node
    }

    // Its other open databases come right after it, in its group ([0030]), unless its row lists them.
    fn connection_rows(
        &self,
        saved: &tablepro_storage::SavedConnection,
        file_based: bool,
        laid: &mut Laid,
    ) -> Vec<TreeNode> {
        let key = SessionKey::Saved(saved.id);
        let color = saved.color.map_or("", crate::ui::connection_appearance::color_class);
        let name = tablepro_storage::shown_name(&saved.name);
        let node = self.node_for(&key, &name);
        node.update(
            &name,
            connection_icon(
                saved.icon.as_ref().and_then(tablepro_storage::LibraryIcon::named),
                file_based,
            ),
            color,
        );
        laid.kept.insert(key);
        let mut rows = vec![node];
        let beside = match self.nests_databases(saved.id) {
            true => Vec::new(),
            false => self.siblings_of(saved.id),
        };
        for (sibling, database) in beside {
            let title = sibling_title(&name, &database);
            let node = self.node_for(&sibling, &title);
            node.update(&title, crate::ui::icons::DRIVE_HARDDISK, color);
            laid.kept.insert(sibling);
            rows.push(node);
        }
        laid.connections.extend(rows.iter().cloned());
        rows
    }

    // A move changes the count of a group whose row stays where it is.
    fn recount_groups(&self) {
        let mut child = self.tree.list_view.first_child();
        while let Some(widget) = child {
            if let Some(row) = row_in(&widget) {
                row.recount();
            }
            child = widget.next_sibling();
        }
    }

    pub(super) fn pending_for_item(&self, item: &glib::Object, key: Option<SessionKey>) -> Option<PendingCatalogKind> {
        let view = self.view_of(&key?)?;
        if let Some(node) = item.downcast_ref::<TreeNode>() {
            let schema = node.schema_name().filter(|_| node.kind() == NodeKind::Schema)?;
            return view.schema_waits(&schema).then_some(PendingCatalogKind::Drop);
        }
        match item.downcast_ref::<SidebarObject>()?.target() {
            ObjectTarget::Rows(table) => view.pending_for(&table),
            ObjectTarget::Definition(_) => None,
        }
    }

    pub(super) fn refresh_pending_rows(&self) {
        for (which, pane) in [(Which::Tree, &self.tree), (Which::Found, &self.found)] {
            let mut child = pane.list_view.first_child();
            while let Some(widget) = child {
                if let Some(row) = row_in(&widget)
                    && let Some(position) = row.position()
                {
                    let pending = self
                        .item_at(which, position)
                        .and_then(|(item, key)| self.pending_for_item(&item, key));
                    row.set_pending(pending);
                }
                child = widget.next_sibling();
            }
        }
    }

    /// The sections of what the search finds: the connections it names,
    /// then each open one's databases it names and the schemas of its
    /// sessions, in the tree's order. A schema's section is its list of
    /// found tables, empty while there is no search, and a new list once a
    /// search changes them.
    pub(super) fn sync_sections(&self) {
        let mut headings = vec![Heading {
            model: self.named.clone().upcast(),
            key: None,
            title: crate::i18n::gettext("Connections"),
        }];
        let connections: Vec<TreeNode> = (0..self.connections.n_items())
            .filter_map(|at| self.connections.item(at).and_downcast::<TreeNode>())
            .collect();
        for connection in connections {
            let Some(key) = connection.key() else {
                continue;
            };
            let title = connection.title();
            match (&key, self.named_databases(&key)) {
                (SessionKey::Saved(id), Some(named)) => {
                    headings.push(Heading {
                        model: named.upcast(),
                        key: None,
                        // Translators: the databases the search found on a connection's server.
                        title: crate::i18n::gettext_f("Databases ({connection})", &[("connection", &title)]),
                    });
                    self.add_schema_sections(&mut headings, &key, &title);
                    for (sibling, database) in self.siblings_of(*id) {
                        self.add_schema_sections(&mut headings, &sibling, &sibling_title(&title, &database));
                    }
                }
                _ => self.add_schema_sections(&mut headings, &key, &title),
            }
        }
        let models: Vec<glib::Object> = headings.iter().map(|heading| heading.model.clone()).collect();
        self.headings.replace(headings);
        store_sync::replace(&self.sections, &models);
    }

    fn add_schema_sections(&self, headings: &mut Vec<Heading>, key: &SessionKey, connection: &str) {
        let Some(view) = self.view_of(key) else {
            return;
        };
        let schemas = view.schemas();
        for schema in (0..schemas.n_items()).filter_map(|at| schemas.item(at).and_downcast::<TreeNode>()) {
            let Some(found) = schema.found() else {
                continue;
            };
            headings.push(Heading {
                model: found.upcast(),
                key: Some(key.clone()),
                // Translators: a schema the search found tables in, and its connection.
                title: crate::i18n::gettext_f(
                    "{schema} ({connection})",
                    &[("schema", &schema.title()), ("connection", connection)],
                ),
            });
        }
    }

    /// The section of what the search finds that holds `position`.
    pub(super) fn heading_at<T>(&self, position: u32, read: impl FnOnce(&Heading) -> T) -> Option<T> {
        let model = self.results.model_for_item(position)?;
        let headings = self.headings.borrow();
        headings
            .iter()
            .find(|heading| heading.model == *model.upcast_ref::<glib::Object>())
            .map(read)
    }

    /// Where `model`'s rows start in what the search finds.
    pub(super) fn section_start(&self, model: &glib::Object) -> Option<u32> {
        let mut start = 0;
        for at in 0..self.sections.n_items() {
            let section = self.sections.item(at).and_downcast::<gio::ListModel>()?;
            if section.upcast_ref::<glib::Object>() == model {
                return Some(start);
            }
            start += section.n_items();
        }
        None
    }

    fn reinsert(&self, node: &TreeNode) {
        if let Some(store) = self.store_of(node)
            && let Some(at) = index_in(&store, node)
        {
            store.remove(at);
            store.insert(at, node);
        }
    }

    // The groups a connection's row sits in, the top one first; none for a row among the roots.
    pub(super) fn group_path(&self, node: &TreeNode) -> Vec<TreeNode> {
        let item = match (node.group_id(), node.key()) {
            (Some(group), _) => LibraryItem::Group(group),
            (None, Some(SessionKey::Saved(id) | SessionKey::SavedIn { id, .. })) => LibraryItem::Connection(id),
            (None, Some(SessionKey::File(_)) | None) => return Vec::new(),
        };
        let outline = self.saved.outline();
        let groups = self.groups.borrow();
        let mut path: Vec<TreeNode> = Vec::new();
        let mut parent = outline.parent_of(item).flatten();
        while let Some(group) = parent.and_then(|id| groups.get(&id)) {
            if path.contains(group) {
                break;
            }
            path.push(group.clone());
            parent = group
                .group_id()
                .and_then(|id| outline.parent_of(LibraryItem::Group(id)))
                .flatten();
        }
        path.reverse();
        path
    }
}
