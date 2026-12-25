use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use tablepro_core::meta::TableRef;
use tablepro_session::SessionKey;

use super::super::tree_node::TreeNode;
use super::rows::{child_row, expand, focused_row, index_in, owning_key};
use super::{Pane, TreeInner, Which};

impl TreeInner {
    /// Open the row of a connection that joined, and its group's.
    pub(super) fn reveal(&self, node: &TreeNode) {
        if let Some(row) = self.connection_row(node, true) {
            expand(&row);
        }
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
        if let Some(row) = self.connection_row(node, false) {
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

    /// The tree row for `key`: its nested database row when nested under a
    /// connection, else its connection row.
    pub(super) fn session_row(&self, key: &SessionKey, open: bool) -> Option<gtk::TreeListRow> {
        if self.uses_nested_databases(key) {
            let (id, db_node) = match key {
                SessionKey::Saved(id) => (*id, self.active_database_node(*id)?),
                SessionKey::SavedIn { id, database } => (*id, self.database_node(*id, database)?),
                SessionKey::File(_) => return None,
            };
            let root_node = self.nodes.borrow().get(&SessionKey::Saved(id)).cloned()?;
            let conn_row = self.connection_row(&root_node, open)?;
            if open {
                expand(&conn_row);
            }
            return child_row(&conn_row, &db_node);
        }
        let node = self.nodes.borrow().get(key).cloned()?;
        self.connection_row(&node, open)
    }

    /// Where the tree shows `table`, or the session's row when it does
    /// not, and whether that is the row asked for.
    fn tree_position(&self, key: &SessionKey, table: Option<&TableRef>, reveal: bool) -> Option<(u32, bool)> {
        let row = self.session_row(key, reveal)?;
        let found = table.and_then(|table| self.table_row(key, &row, table, reveal));
        Some(match &found {
            Some(row) => (row.position(), true),
            None => (row.position(), table.is_none()),
        })
    }

    /// Where the search's list shows `table`, or the session's connection
    /// when it names it and the table is not found.
    fn found_position(&self, key: &SessionKey, table: Option<&TableRef>) -> Option<(u32, bool)> {
        let view = self.view_of(key);
        let located = table.zip(view).and_then(|(table, view)| view.locate_found(table));
        if let Some((schema, offset)) = located {
            let found = schema.found()?.upcast::<glib::Object>();
            return Some((self.section_start(&found)? + offset, true));
        }
        let lookup = match key {
            SessionKey::SavedIn { id, .. } if self.uses_nested_databases(key) => SessionKey::Saved(*id),
            other => other.clone(),
        };
        let node = self.nodes.borrow().get(&lookup).cloned()?;
        let at = index_in(&self.named, &node)?;
        Some((self.section_start(self.named.upcast_ref())? + at, table.is_none()))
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
