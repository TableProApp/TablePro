use std::cell::RefCell;
use std::rc::Rc;

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;

// GTK keeps the expanded state on the expander's arrow, not on the expander a screen reader reads.
pub(crate) fn follow_expansion(expander: &gtk::TreeExpander) {
    let watched: Rc<RefCell<Option<(gtk::TreeListRow, glib::SignalHandlerId)>>> = Rc::default();
    expander.connect_list_row_notify({
        let watched = watched.clone();
        move |expander| {
            if let Some((row, watch)) = watched.take() {
                row.disconnect(watch);
            }
            let Some(row) = expander.list_row().filter(|row| row.is_expandable()) else {
                expander.update_state(&[gtk::accessible::State::Expanded(None)]);
                return;
            };
            expander.update_state(&[gtk::accessible::State::Expanded(Some(row.is_expanded()))]);
            let weak = expander.downgrade();
            let watch = row.connect_expanded_notify(move |row| {
                if let Some(expander) = weak.upgrade() {
                    expander.update_state(&[gtk::accessible::State::Expanded(Some(row.is_expanded()))]);
                }
            });
            watched.replace(Some((row, watch)));
        }
    });
    expander.connect_destroy(move |_| {
        if let Some((row, watch)) = watched.take() {
            row.disconnect(watch);
        }
    });
}
