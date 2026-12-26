use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use tablepro_core::meta::TableRef;
use tablepro_session::SessionKey;

use super::super::tree_node::{NodeKind, TreeNode};
use super::rows::{child_row, expand, focused_row, index_in, owning_key};
use super::{Pane, TreeInner, Which};

impl TreeInner {
    /// Open the row of a session that joined, and the rows above it.
    pub(super) fn reveal(&self, key: &SessionKey) {
        if let Some(row) = self.session_row(key, true) {
            expand(&row);
        }
    }

    /// The row a session's schemas are under: its database's where the
    /// connection lists those, else its connection's. `open` opens the
    /// rows above it.
    pub(super) fn session_row(&self, key: &SessionKey, open: bool) -> Option<gtk::TreeListRow> {
        let Some(database) = self.database_node(key) else {
            let node = self.nodes.borrow().get(key).cloned()?;
            return self.connection_row(&node, open);
        };
        let connection = self.connection_row(&self.connection_node(key)?, open)?;
        if open {
            expand(&connection);
        }
        child_row(&connection, &database)
    }

    /// The node of the connection a session belongs to.
    fn connection_node(&self, key: &SessionKey) -> Option<TreeNode> {
        let connection = match key {
            SessionKey::SavedIn { id, .. } if self.nests_databases(*id) => &SessionKey::Saved(*id),
            _ => key,
        };
        self.nodes.borrow().get(connection).cloned()
    }

    // Down its group path from the roots; `open` opens each group on the way.
    // A move takes the row out and puts it back, which drops the keyboard focus it held.
    pub(super) fn refocus(&self, node: &TreeNode) {
        let held = focused_row(&self.tree.list_view)
            .and_then(|row| row.position())
            .and_then(|at| self.rows.row(at))
            .and_then(|row| row.item());
        if held.as_ref() == Some(node.upcast_ref::<glib::Object>()) {
            return;
        }
        let row = match (node.kind(), node.key()) {
            (NodeKind::Database, Some(key)) => self.session_row(&key, false),
            _ => self.connection_row(node, false),
        };
        if let Some(row) = row {
            self.tree
                .list_view
                .scroll_to(row.position(), gtk::ListScrollFlags::FOCUS, None);
        }
    }

    /// Select the row of `table`, or of the session's connection, in the
    /// list on screen. `reveal` opens the rows above it and scrolls to
    /// it. True when the row selected is the one asked for.
    pub(super) fn show_selection(&self, key: &SessionKey, table: Option<&TableRef>, reveal: bool) -> bool {
        let which = self.shown();
        let pane = self.pane(which);
        let found = match which {
            Which::Tree => self.tree_position(key, table, reveal),
            Which::Found => self.found_position(key, table),
        };
        let Some((position, shown)) = found else {
            self.unselect(pane);
            return false;
        };
        if reveal {
            // Without FOCUS: the keyboard stays in the editor or the grid.
            pane.list_view.scroll_to(position, gtk::ListScrollFlags::SELECT, None);
        } else if pane.selection.selected() != position {
            pane.selection.set_selected(position);
        }
        shown
    }

    /// Where the tree shows `table`, or the session's row when it does not,
    /// and whether that is the row asked for. The connection's row stands
    /// in while it is folded over its databases.
    fn tree_position(&self, key: &SessionKey, table: Option<&TableRef>, reveal: bool) -> Option<(u32, bool)> {
        let Some(session) = self.session_row(key, reveal) else {
            let connection = self.connection_row(&self.connection_node(key)?, false)?;
            return Some((connection.position(), false));
        };
        let found = table.and_then(|table| self.table_row(key, &session, table, reveal));
        Some(match &found {
            Some(row) => (row.position(), true),
            None => (session.position(), table.is_none()),
        })
    }

    /// Where the search's list shows `table`, or the session's database or
    /// connection when it names one and the table is not found.
    fn found_position(&self, key: &SessionKey, table: Option<&TableRef>) -> Option<(u32, bool)> {
        let view = self.view_of(key);
        let located = table.zip(view).and_then(|(table, view)| view.locate_found(table));
        if let Some((schema, offset)) = located {
            let found = schema.found()?.upcast::<glib::Object>();
            return Some((self.section_start(&found)? + offset, true));
        }
        let database = self.named_databases(key).zip(self.database_node(key));
        let connection = self.connection_node(key).map(|node| (self.named.clone(), node));
        let at = database.into_iter().chain(connection).find_map(|(named, node)| {
            let at = index_in(&named, &node)?;
            Some(self.section_start(named.upcast_ref())? + at)
        })?;
        Some((at, table.is_none()))
    }

    /// What the list `which` shows at `position`, and the session whose
    /// table or schema it is.
    pub(super) fn item_at(&self, which: Which, position: u32) -> Option<(glib::Object, Option<SessionKey>)> {
        match which {
            Which::Tree => {
                let row = self.rows.row(position)?;
                Some((row.item()?, owning_key(&row)))
            }
            Which::Found => {
                let item = self.results.item(position)?;
                let key = match item.downcast_ref::<TreeNode>() {
                    Some(node) => node.key(),
                    None => self.heading_at(position, |heading| heading.key.clone()).flatten(),
                };
                Some((item, key))
            }
        }
    }

    /// Select again the row the selection follows, once rows moved or
    /// the pointer left: activation on a single click selects rows on
    /// hover.
    pub(super) fn reselect(&self) {
        let Some(followed) = self.followed.borrow().clone() else {
            self.unselect(self.pane(self.shown()));
            return;
        };
        let shown = self.show_selection(&followed.key, followed.table.as_ref(), followed.unrevealed);
        if followed.unrevealed
            && shown
            && let Some(followed) = self.followed.borrow_mut().as_mut()
        {
            followed.unrevealed = false;
        }
    }

    pub(super) fn unselect(&self, pane: &Pane) {
        if pane.selection.selected() != gtk::INVALID_LIST_POSITION {
            pane.selection.set_selected(gtk::INVALID_LIST_POSITION);
        }
    }
}
