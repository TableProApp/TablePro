use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use tablepro_session::SessionKey;
use uuid::Uuid;

use super::super::object_key::ObjectKey;
use super::super::object_target::ObjectTarget;
use super::super::sidebar_menu::{GROUP, SchemaDrop, object_menu, schema_menu};
use super::super::sidebar_object::SidebarObject;
use super::super::tree_menu::{DatabaseRowState, InWindow, database_menu, session_section};
use super::super::tree_node::{NodeKind, TreeNode};
use super::super::tree_row::TreeRow;
use super::rows::{bound_row, bounds_in, focused_row};
use super::{TreeInner, Which};
use crate::services::library_outline::{LibraryItem, LibrarySection};

impl TreeInner {
    /// Open the menu of the row at `position` in the list `which`.
    pub(in crate::ui::workspace::sidebar) fn popup_menu(
        &self,
        which: Which,
        position: u32,
        pointing: Option<gdk::Rectangle>,
    ) {
        let Some((item, key)) = self.item_at(which, position) else {
            return;
        };
        let Some(menu) = self.menu_for(&item, key) else {
            return;
        };
        self.popover.set_menu_model(Some(&menu));
        crate::ui::context_menu::popup_at(&self.popover, pointing);
    }

    /// The Menu key and Shift+F10: the menu of the row the keyboard is
    /// on, over that row. The selection follows the tab in front, not
    /// the keyboard, so it stands in only when no row has focus.
    pub(super) fn popup_keyboard_menu(&self) {
        let which = self.shown();
        let pane = self.pane(which);
        let row = focused_row(&pane.list_view).or_else(|| bound_row(&pane.list_view, pane.selection.selected()));
        let position = row
            .as_ref()
            .and_then(TreeRow::position)
            .unwrap_or_else(|| pane.selection.selected());
        if position == gtk::INVALID_LIST_POSITION {
            return;
        }
        let pointing = row.and_then(|row| bounds_in(&row, &self.root));
        self.popup_menu(which, position, pointing);
    }

    /// The menu of a row. The popover reaches the session's table
    /// actions, and a connection's choices, through groups of its own.
    fn menu_for(&self, item: &glib::Object, key: Option<SessionKey>) -> Option<gio::Menu> {
        let view = key.and_then(|key| self.view_of(&key));
        if let Some(object) = item.downcast_ref::<SidebarObject>() {
            let view = view?;
            let target = object.target();
            let pending = match &target {
                ObjectTarget::Rows(table) => view.pending_for(table),
                ObjectTarget::Definition(_) => None,
            };
            self.popover.insert_action_group(GROUP, Some(view.actions()));
            return Some(object_menu(
                &ObjectKey(target),
                object.kind(),
                view.affordances(),
                view.holds(),
                pending,
            ));
        }
        let node = item.downcast_ref::<TreeNode>()?;
        match node.kind() {
            NodeKind::Schema => {
                let view = view?;
                self.popover.insert_action_group(GROUP, Some(view.actions()));
                let schema = node.schema_name();
                let droppable = schema.as_deref().is_some_and(|schema| view.droppable(schema));
                let offer = match schema.as_deref() {
                    Some(schema) if droppable && view.schema_waits(schema) => SchemaDrop::Waits,
                    Some(_) if droppable => SchemaDrop::Offered,
                    _ => SchemaDrop::Refused,
                };
                schema_menu(schema.as_deref(), offer, view.affordances(), view.holds())
            }
            NodeKind::Connection => self.connection_menu(node),
            NodeKind::Database => self.database_menu(node),
            NodeKind::Group => self.group_menu(node),
            NodeKind::ObjectGroup | NodeKind::Placeholder => None,
        }
    }

    fn group_menu(&self, node: &TreeNode) -> Option<gio::Menu> {
        let id = node.group_id()?;
        let outline = self.saved.outline();
        outline.group(id)?;
        let list = self.saved.clone();
        crate::ui::picker::insert_group_actions(&self.popover, self.root.upcast_ref(), id, move || list.outline());
        Some(crate::ui::picker::group_menu(id, &outline))
    }

    pub(super) fn popup_library_menu(&self, pointing: Option<gdk::Rectangle>) {
        self.popover.set_menu_model(Some(&crate::ui::picker::library_menu()));
        crate::ui::context_menu::popup_at(&self.popover, pointing);
    }

    // Only a library item moves: a group, or a saved connection's own row while the list has it.
    pub(super) fn library_item(&self, node: &TreeNode) -> Option<LibraryItem> {
        match node.kind() {
            NodeKind::Group => node.group_id().map(LibraryItem::Group),
            NodeKind::Connection => self.stored(node).map(LibraryItem::Connection),
            NodeKind::Database | NodeKind::Schema | NodeKind::ObjectGroup | NodeKind::Placeholder => None,
        }
    }

    /// The id of the saved connection `node` shows, while the list has it.
    pub(super) fn stored(&self, node: &TreeNode) -> Option<Uuid> {
        match node.key()? {
            SessionKey::Saved(id) => self.saved.get(id).map(|_| id),
            // A database's row is not the connection's: it has no editing.
            SessionKey::SavedIn { .. } | SessionKey::File(_) => None,
        }
    }

    /// The picker's menu for a saved connection, led by what the
    /// connection does in the window.
    fn connection_menu(&self, node: &TreeNode) -> Option<gio::Menu> {
        let key = node.key()?;
        let state = if node.open() {
            InWindow::Open
        } else if self.connects.borrow().contains_key(&key) {
            InWindow::Connecting
        } else {
            InWindow::Closed {
                failed: self.failures.borrow().contains_key(&key),
                stored: self.stored(node).is_some(),
            }
        };
        let (affordances, client) = self
            .branches
            .borrow()
            .get(&key)
            .map(|branch| (branch.view.affordances(), Some(Rc::clone(&branch.client))))
            .unwrap_or_default();
        let client = client.filter(|_| state == InWindow::Open).and_then(|client| client());
        let (lead, danger) = session_section(&key, state, affordances, client);
        let saved = match &key {
            SessionKey::Saved(id) => self.saved.get(*id),
            SessionKey::SavedIn { .. } | SessionKey::File(_) => None,
        };
        let Some(saved) = saved else {
            if lead.n_items() == 0 && danger.n_items() == 0 {
                return None;
            }
            let menu = gio::Menu::new();
            if lead.n_items() > 0 {
                menu.append_section(None, &lead);
            }
            if danger.n_items() > 0 {
                menu.append_section(None, &danger);
            }
            return Some(menu);
        };
        let tags = self.saved.tags();
        let section = LibrarySection::Tree;
        let list = self.saved.clone();
        crate::ui::picker::insert_choice_actions(
            &self.popover,
            self.root.upcast_ref(),
            &saved,
            section,
            move || list.outline(),
            &tags,
        );
        let extra_danger = (danger.n_items() > 0).then_some(&danger);
        Some(crate::ui::picker::connection_menu_with(
            &lead,
            extra_danger,
            saved.id,
            section,
            &self.saved.outline(),
            &tags,
        ))
    }

    fn database_menu(&self, node: &TreeNode) -> Option<gio::Menu> {
        let key = node.key()?;
        let state = if node.active_database() {
            DatabaseRowState::Active
        } else if node.open() {
            DatabaseRowState::Open
        } else if node.busy() {
            DatabaseRowState::Opening
        } else {
            DatabaseRowState::Closed
        };
        let (affordances, client) = self
            .branches
            .borrow()
            .get(&key)
            .map(|branch| (branch.view.affordances(), Some(Rc::clone(&branch.client))))
            .unwrap_or_default();
        let client = client
            .filter(|_| matches!(state, DatabaseRowState::Active | DatabaseRowState::Open))
            .and_then(|client| client());
        Some(database_menu(
            &key,
            node.database_name().as_deref(),
            state,
            affordances,
            client,
        ))
    }
}
