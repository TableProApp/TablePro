//! The columns and row names both lists share. A cell follows its row, so
//! a refresh changes the text where it is.

use std::cell::RefCell;

use gtk4::{self as gtk, glib, prelude::*};

use crate::ui::handler_guard::HandlerGuard;

/// What a cell says. The tooltip repeats the text, which the column can
/// cut short, with the note under it.
#[derive(Default)]
pub(super) struct CellText {
    pub(super) text: String,
    pub(super) note: Option<String>,
}

impl From<String> for CellText {
    fn from(text: String) -> Self {
        Self { text, note: None }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    Text,
    Number,
    /// Cut to one line, with no tooltip: the pane under the list has it whole.
    Statement,
}

/// A list's object, with a `label` property that names its row.
pub(super) trait LiveRow: IsA<glib::Object> {
    type Column: Copy + 'static;

    fn cell(&self, column: Self::Column) -> CellText;

    fn look(&self, _column: Self::Column) -> Option<Look> {
        None
    }

    fn connect_changed(&self, changed: impl Fn(&Self) + 'static) -> glib::SignalHandlerId;
}

/// The view's rows, named for screen readers: the cells say only a value
/// each.
pub(super) fn row_names<R: LiveRow>() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let Some(row) = object.downcast_ref::<gtk::ColumnViewRow>() else {
            return;
        };
        let named: RefCell<Option<glib::Binding>> = RefCell::default();
        row.connect_item_notify(move |row| {
            let binding = row.item().and_downcast::<R>().map(|item| {
                item.bind_property("label", row, "accessible-label")
                    .sync_create()
                    .build()
            });
            if let Some(before) = named.replace(binding) {
                before.unbind();
            }
        });
    });
    factory
}

pub(super) fn build_column<R: LiveRow>(column: R::Column, title: &str, look: Look) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, object| {
        if let Some(cell) = object.downcast_ref::<gtk::ColumnViewCell>() {
            set_up_cell::<R>(cell, column, look);
        }
    });
    gtk::ColumnViewColumn::builder()
        .title(title)
        .factory(&factory)
        .resizable(true)
        .expand(look == Look::Statement)
        .build()
}

fn apply_look(label: &gtk::Label, look: Look) {
    match look {
        Look::Text => {
            label.set_xalign(0.0);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.remove_css_class("numeric");
            label.remove_css_class("monospace");
        }
        Look::Number => {
            label.set_xalign(1.0);
            // Part of a number reads as another number.
            label.set_ellipsize(gtk::pango::EllipsizeMode::None);
            label.add_css_class("numeric");
            label.remove_css_class("monospace");
        }
        Look::Statement => {
            label.set_xalign(0.0);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            label.remove_css_class("numeric");
            label.add_css_class("monospace");
        }
    }
}

fn set_up_cell<R: LiveRow>(cell: &gtk::ColumnViewCell, column: R::Column, look: Look) {
    let label = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .single_line_mode(true)
        .build();
    apply_look(&label, look);
    cell.set_child(Some(&label));
    let label = label.downgrade();
    // The handler on the row the cell shows, dropped with it.
    let following: RefCell<Option<HandlerGuard>> = RefCell::default();
    cell.connect_item_notify(move |cell| {
        let row = cell.item().and_downcast::<R>();
        following.replace(row.as_ref().map(|row| {
            let label = label.clone();
            let handler = row.connect_changed(move |row| show_cell(&label, row, column, look));
            HandlerGuard::new(row, handler)
        }));
        if let Some(row) = &row {
            show_cell(&label, row, column, look);
        }
    });
}

fn show_cell<R: LiveRow>(label: &glib::WeakRef<gtk::Label>, row: &R, column: R::Column, look: Look) {
    let Some(label) = label.upgrade() else {
        return;
    };
    let CellText { text, note } = row.cell(column);
    let look = row.look(column).unwrap_or(look);
    apply_look(&label, look);
    if label.label() == text {
        return;
    }
    let whole = match note {
        Some(note) => Some(format!("{text}\n{note}")),
        None => (look != Look::Statement && !text.is_empty()).then(|| text.clone()),
    };
    label.set_tooltip_text(whole.as_deref());
    label.set_label(&text);
}
