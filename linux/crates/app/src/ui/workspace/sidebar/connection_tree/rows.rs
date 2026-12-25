use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use tablepro_session::SessionKey;

use super::super::tree_node::{NodeKind, TreeNode};
use super::super::tree_row::TreeRow;

pub(super) fn bound_node(item: &gtk::ListItem) -> Option<(gtk::TreeListRow, TreeNode)> {
    let row = item.item().and_downcast::<gtk::TreeListRow>()?;
    let node = row.item().and_downcast::<TreeNode>()?;
    Some((row, node))
}

/// The session a row belongs to: its own, or that of the database or
/// connection it is under.
pub(super) fn owning_key(row: &gtk::TreeListRow) -> Option<SessionKey> {
    let mut current = Some(row.clone());
    while let Some(row) = current {
        if let Some(node) = row.item().and_downcast::<TreeNode>()
            && matches!(node.kind(), NodeKind::Database | NodeKind::Connection)
        {
            return node.key();
        }
        current = row.parent();
    }
    None
}

/// The row of `list_view` the keyboard focus is in or on: its expander or
/// its eject button in the tree, the row itself in the search's list.
pub(super) fn focused_row(list_view: &gtk::ListView) -> Option<TreeRow> {
    // The other list's row has a position too, which means nothing here.
    let mut widget = list_view.root()?.focus().filter(|focus| focus.is_ancestor(list_view));
    while let Some(current) = widget {
        if let Some(row) = row_in(&current) {
            return Some(row);
        }
        widget = current.parent().filter(|parent| parent != list_view);
    }
    None
}

/// The row `widget` is, or holds: an expander's child, or a list item's
/// in either list.
pub(super) fn row_in(widget: &gtk::Widget) -> Option<TreeRow> {
    if let Some(row) = widget.downcast_ref::<TreeRow>() {
        return Some(row.clone());
    }
    if let Some(expander) = widget.downcast_ref::<gtk::TreeExpander>() {
        return expander.child().and_downcast();
    }
    let child = widget.first_child()?;
    match child.downcast::<TreeRow>() {
        Ok(row) => Some(row),
        Err(child) => child.downcast::<gtk::TreeExpander>().ok()?.child().and_downcast(),
    }
}

/// The row at `position`, when it is bound.
pub(super) fn bound_row(list_view: &gtk::ListView, position: u32) -> Option<TreeRow> {
    let mut child = list_view.first_child();
    while let Some(widget) = child {
        if let Some(row) = row_in(&widget).filter(|row| row.position() == Some(position)) {
            return Some(row);
        }
        child = widget.next_sibling();
    }
    None
}

pub(super) fn bounds_in(widget: &impl IsA<gtk::Widget>, target: &impl IsA<gtk::Widget>) -> Option<gdk::Rectangle> {
    widget.compute_bounds(target).map(|bounds| {
        gdk::Rectangle::new(
            bounds.x() as i32,
            bounds.y() as i32,
            bounds.width() as i32,
            bounds.height() as i32,
        )
    })
}

pub(super) fn top_rows(tree: &gtk::TreeListModel) -> Vec<gtk::TreeListRow> {
    let count = tree.model().n_items();
    (0..count).filter_map(|position| tree.child_row(position)).collect()
}

// A schema's rows below its groups are objects, which may be many thousands.
pub(super) fn rows_holding_nodes(row: &gtk::TreeListRow, node: &TreeNode) -> Vec<gtk::TreeListRow> {
    match node.kind() {
        NodeKind::Schema => {
            let groups = node.groups().map_or(0, |groups| groups.n_items());
            (0..groups).filter_map(|position| row.child_row(position)).collect()
        }
        NodeKind::ObjectGroup | NodeKind::Placeholder => Vec::new(),
        NodeKind::Group | NodeKind::Connection | NodeKind::Database => child_rows(row),
    }
}

fn child_rows(row: &gtk::TreeListRow) -> Vec<gtk::TreeListRow> {
    let count = row.children().map_or(0, |children| children.n_items());
    (0..count).filter_map(|position| row.child_row(position)).collect()
}

/// The row of `node` among the children of the open row `parent`.
pub(super) fn child_row(parent: &gtk::TreeListRow, node: &TreeNode) -> Option<gtk::TreeListRow> {
    let position = index_in(&parent.children()?, node)?;
    parent.child_row(position)
}

pub(super) fn expand(row: &gtk::TreeListRow) {
    if !row.is_expanded() {
        row.set_expanded(true);
    }
}

/// The rows of a schema made in one turn of the main loop before it opens.
const ROWS_PER_TURN: u32 = 2_000;

/// Open the `schema`'s `row` once its tables' rows are made, a batch per
/// turn of the main loop: GtkTreeListModel asks for every row of a schema
/// it opens, and 50,000 made in one turn stall the window.
pub(super) fn open_when_made(row: &gtk::TreeListRow, schema: &TreeNode) {
    let Some(rows) = schema.rows().filter(|rows| !rows.make_rows(ROWS_PER_TURN)) else {
        expand(row);
        return;
    };
    let row = row.downgrade();
    glib::idle_add_local(move || {
        let Some(row) = row.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if !rows.make_rows(ROWS_PER_TURN) {
            return glib::ControlFlow::Continue;
        }
        expand(&row);
        glib::ControlFlow::Break
    });
}

/// Where `object` is in `model`: the roots, a group's connections or a
/// connection's schemas, never a schema's tables.
pub(super) fn index_in(model: &impl IsA<gio::ListModel>, object: &impl IsA<glib::Object>) -> Option<u32> {
    let object = object.upcast_ref::<glib::Object>();
    (0..model.n_items()).find(|&at| model.item(at).as_ref() == Some(object))
}
