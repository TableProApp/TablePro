use std::rc::{Rc, Weak};

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::{gdk, graphene, pango};

use super::super::tree_row::TreeRow;
use super::rows::owning_key;
use super::{TreeInner, Which};
use crate::services::saved_connection_list::SavedConnectionList;

// The ListItem is not focusable, so the keyboard focus is on the expander, whose keys open and fold the row.
pub(super) fn tree_factory(tree: Weak<TreeInner>, saved: Rc<SavedConnectionList>) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let binding_tree = tree.clone();
    factory.connect_setup(move |_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        item.set_focusable(false);
        let expander = gtk::TreeExpander::new();
        expander.set_indent_for_icon(true);
        let row = TreeRow::new(item);
        let expanding = tree.clone();
        row.set_database_opener(move |node| {
            if let Some(tree) = expanding.upgrade() {
                tree.on_database_expanded(node);
            }
        });
        expander.set_child(Some(&row));
        expander.add_controller(click_gesture(tree.clone(), Which::Tree, item));
        let (dragging, held) = (tree.clone(), item.downgrade());
        crate::ui::library_drag::drag_source(&expander, move || dragging.upgrade()?.dragged(&held.upgrade()?));
        let (dropping, held, list) = (tree.clone(), item.downgrade(), saved.clone());
        crate::ui::library_drag::drop_target(
            &expander,
            move |y, height| dropping.upgrade()?.drop_spot(&held.upgrade()?, y, height),
            move || list.outline(),
        );
        item.set_child(Some(&expander));
    });
    factory.connect_bind(move |_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let (Some(expander), Some(row)) = (
            item.child().and_downcast::<gtk::TreeExpander>(),
            item.item().and_downcast::<gtk::TreeListRow>(),
        ) else {
            return;
        };
        expander.set_list_row(Some(&row));
        if let Some(shown) = expander.child().and_downcast::<TreeRow>() {
            if let Some(object) = row.item() {
                shown.bind(&object);
                let pending = binding_tree
                    .upgrade()
                    .and_then(|tree| tree.pending_for_item(&object, owning_key(&row)));
                shown.set_pending(pending);
            }
            shown.follow_expansion(&expander, &row);
        }
    });
    factory.connect_unbind(|_, object| {
        let Some(expander) = object
            .downcast_ref::<gtk::ListItem>()
            .and_then(|item| item.child())
            .and_downcast::<gtk::TreeExpander>()
        else {
            return;
        };
        if let Some(shown) = expander.child().and_downcast::<TreeRow>() {
            shown.unbind();
        }
        expander.set_list_row(None);
    });
    factory
}

/// The search's rows, which open nothing beneath them.
pub(super) fn found_factory(tree: Weak<TreeInner>) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let binding_tree = tree.clone();
    factory.connect_setup(move |_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let row = TreeRow::new(item);
        row.add_controller(click_gesture(tree.clone(), Which::Found, item));
        item.set_child(Some(&row));
    });
    factory.connect_bind(move |_, object| {
        let Some(item) = object.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        if let (Some(row), Some(shown)) = (item.child().and_downcast::<TreeRow>(), item.item()) {
            row.bind(&shown);
            let pending = binding_tree.upgrade().and_then(|tree| {
                let key = tree
                    .heading_at(item.position(), |heading| heading.key.clone())
                    .flatten();
                tree.pending_for_item(&shown, key)
            });
            row.set_pending(pending);
        }
    });
    factory.connect_unbind(|_, object| {
        if let Some(row) = object
            .downcast_ref::<gtk::ListItem>()
            .and_then(|item| item.child())
            .and_downcast::<TreeRow>()
        {
            row.unbind();
        }
    });
    factory
}

/// Each section of what the search finds is headed by what it is, as
/// GtkPlacesSidebar heads its sections: small, bold and dim.
pub(super) fn heading_factory(tree: Weak<TreeInner>) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let Some(header) = object.downcast_ref::<gtk::ListHeader>() else {
            return;
        };
        let title = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .margin_top(12)
            .margin_bottom(6)
            .margin_start(12)
            .margin_end(12)
            .build();
        title.add_css_class("caption-heading");
        title.add_css_class("dimmed");
        header.set_child(Some(&title));
    });
    factory.connect_bind(move |_, object| {
        let Some(header) = object.downcast_ref::<gtk::ListHeader>() else {
            return;
        };
        let (Some(tree), Some(title)) = (tree.upgrade(), header.child().and_downcast::<gtk::Label>()) else {
            return;
        };
        let heading = tree.heading_at(header.start(), |heading| heading.title.clone());
        title.set_label(heading.as_deref().unwrap_or_default());
    });
    factory
}

/// Button 0, so one gesture sees every button. It claims only what it
/// handles, which cancels the row's own click for that press.
fn click_gesture(tree: Weak<TreeInner>, which: Which, item: &gtk::ListItem) -> gtk::GestureClick {
    let gesture = gtk::GestureClick::new();
    gesture.set_button(0);
    let (pressing, item) = (tree.clone(), item.downgrade());
    gesture.connect_pressed(move |gesture, _, x, y| {
        let (Some(tree), Some(item), Some(widget)) = (pressing.upgrade(), item.upgrade(), gesture.widget()) else {
            return;
        };
        let at = widget.compute_point(&tree.root, &graphene::Point::new(x as f32, y as f32));
        let pointing = at.map(|point| gdk::Rectangle::new(point.x() as i32, point.y() as i32, 1, 1));
        if tree.pressed(
            which,
            item.position(),
            gesture.current_button(),
            gesture.current_event_state(),
            pointing,
        ) {
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
    });
    gesture.connect_released(move |gesture, _, _, _| {
        if let Some(tree) = tree.upgrade()
            && tree.released(gesture.current_button())
        {
            gesture.set_state(gtk::EventSequenceState::Claimed);
        }
    });
    gesture
}

/// The theme's icon for a connection: the one the user picked, else a
/// file's or a server's.
pub(super) fn connection_icon(icon: Option<tablepro_storage::ConnectionIcon>, file_based: bool) -> &'static str {
    match icon {
        Some(icon) => crate::ui::icons::connection_icon(icon),
        None if file_based => crate::ui::icons::TEXT_X_GENERIC,
        None => crate::ui::icons::NETWORK_SERVER,
    }
}
