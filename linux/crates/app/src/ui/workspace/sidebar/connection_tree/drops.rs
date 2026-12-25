use std::rc::Rc;

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, graphene};

use super::TreeInner;
use super::rows::bound_node;
use crate::services::library_outline::{DropSpot, LibraryItem, LibrarySection};
use crate::ui::library_drag::{Zone, ZoneKind, zone};

impl TreeInner {
    pub(super) fn dragged(&self, item: &gtk::ListItem) -> Option<(LibrarySection, LibraryItem)> {
        let (_, node) = bound_node(item)?;
        Some((LibrarySection::Tree, self.library_item(&node)?))
    }

    pub(in crate::ui::workspace::sidebar) fn drop_spot(
        &self,
        item: &gtk::ListItem,
        y: f64,
        height: f64,
    ) -> Option<(DropSpot, bool)> {
        let (row, node) = bound_node(item)?;
        let target = self.library_item(&node)?;
        let tree = LibrarySection::Tree;
        let spot = match target {
            LibraryItem::Group(id) => match zone(ZoneKind::Group, y, height) {
                Zone::Before => DropSpot::Before(tree, target),
                Zone::Into => DropSpot::Into(id),
                Zone::After => DropSpot::After(tree, target),
            },
            LibraryItem::Connection(_) => match zone(ZoneKind::Connection, y, height) {
                Zone::Before => DropSpot::Before(tree, target),
                Zone::Into | Zone::After => DropSpot::After(tree, target),
            },
        };
        Some((spot, row.is_expanded()))
    }
}

// A row's own target refuses what it cannot take, so the list takes a drop only under the rows.
pub(super) fn take_drops_under_the_rows(inner: &Rc<TreeInner>) {
    let list_view = &inner.tree.list_view;
    let (view, list) = (list_view.downgrade(), inner.saved.clone());
    crate::ui::library_drag::drop_target(
        list_view,
        move |y, _| {
            let view = view.upgrade()?;
            below_rows(&view, y).then_some((DropSpot::End(LibrarySection::Tree), false))
        },
        move || list.outline(),
    );
}

pub(super) fn offer_a_group_under_the_rows(inner: &Rc<TreeInner>) {
    let gesture = gtk::GestureClick::new();
    gesture.set_button(gdk::BUTTON_SECONDARY);
    let tree = Rc::downgrade(inner);
    gesture.connect_pressed(move |gesture, _, x, y| {
        let Some(tree) = tree.upgrade() else {
            return;
        };
        let list_view = &tree.tree.list_view;
        if !below_rows(list_view, y) {
            return;
        }
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let at = list_view.compute_point(&tree.root, &graphene::Point::new(x as f32, y as f32));
        tree.popup_library_menu(at.map(|point| gdk::Rectangle::new(point.x() as i32, point.y() as i32, 1, 1)));
    });
    inner.tree.list_view.add_controller(gesture);
}

fn below_rows(list_view: &gtk::ListView, y: f64) -> bool {
    let mut bottom = 0.0_f32;
    let mut child = list_view.first_child();
    while let Some(widget) = child {
        if widget.is_visible()
            && let Some(bounds) = widget.compute_bounds(list_view)
        {
            bottom = bottom.max(bounds.y() + bounds.height());
        }
        child = widget.next_sibling();
    }
    y >= f64::from(bottom)
}
