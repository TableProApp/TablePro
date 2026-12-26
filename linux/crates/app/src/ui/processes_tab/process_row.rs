//! One session as the list shows it, and the columns and rows that follow
//! it: a refresh writes into the rows it finds again, so the focus, the
//! selection and the cells stay where they are.

use std::cell::{Cell, RefCell};

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use tablepro_core::admin::{ProcessColumn, ServerProcess};

use super::{cell_text, column_title, is_numeric_column, wording};
use crate::ui::handler_guard::HandlerGuard;

mod imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::ProcessRow)]
    pub struct ProcessRow {
        pub(super) process: RefCell<Option<ServerProcess>>,
        /// Moves whenever a list says something new about the session.
        #[property(get)]
        pub(super) revision: Cell<u32>,
        /// What a screen reader calls the row.
        #[property(get)]
        pub(super) label: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ProcessRow {
        const NAME: &'static str = "TableProProcessRow";
        type Type = super::ProcessRow;
    }

    #[glib::derived_properties]
    impl ObjectImpl for ProcessRow {}
}

glib::wrapper! {
    pub struct ProcessRow(ObjectSubclass<imp::ProcessRow>);
}

impl ProcessRow {
    pub(super) fn new(process: ServerProcess) -> Self {
        let row: Self = glib::Object::new();
        row.show(process);
        row
    }

    pub(super) fn process(&self) -> Option<ServerProcess> {
        self.imp().process.borrow().clone()
    }

    /// Take what a later list says about the same session.
    pub(super) fn show(&self, process: ServerProcess) {
        let row = self.imp();
        if row.process.borrow().as_ref() == Some(&process) {
            return;
        }
        let label = wording::row_name(&process);
        row.process.replace(Some(process));
        row.revision.set(row.revision.get().wrapping_add(1));
        self.notify_revision();
        if *row.label.borrow() != label {
            row.label.replace(label);
            self.notify_label();
        }
    }

    fn cell_text(&self, column: ProcessColumn) -> String {
        self.imp()
            .process
            .borrow()
            .as_ref()
            .map_or_else(String::new, |process| cell_text(process, column))
    }
}

/// The view's row for each session, named for screen readers: its cells
/// say only a value each.
pub(super) fn row_names() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let Some(row) = object.downcast_ref::<gtk::ColumnViewRow>() else {
            return;
        };
        let named: RefCell<Option<glib::Binding>> = RefCell::default();
        row.connect_item_notify(move |row| {
            let binding = row.item().and_downcast::<ProcessRow>().map(|process| {
                process
                    .bind_property("label", row, "accessible-label")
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

pub(super) fn build_column(column: ProcessColumn) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, object| {
        if let Some(cell) = object.downcast_ref::<gtk::ColumnViewCell>() {
            set_up_cell(cell, column);
        }
    });
    // The header asks for an order, and `ProcessesState::set_order` sorts, with the id breaking ties.
    let sorter = gtk::CustomSorter::new(|_, _| gtk::Ordering::Equal);
    gtk::ColumnViewColumn::builder()
        .title(column_title(column))
        .factory(&factory)
        .resizable(true)
        .expand(column == ProcessColumn::Query)
        .sorter(&sorter)
        .build()
}

fn set_up_cell(cell: &gtk::ColumnViewCell, column: ProcessColumn) {
    let numeric = is_numeric_column(column);
    let label = gtk::Label::builder()
        .xalign(if numeric { 1.0 } else { 0.0 })
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .single_line_mode(true)
        .build();
    if numeric {
        label.add_css_class("numeric");
    }
    if column == ProcessColumn::Query {
        label.add_css_class("monospace");
    }
    cell.set_child(Some(&label));
    let label = label.downgrade();
    // The handler on the session the cell shows, dropped with it.
    let following: RefCell<Option<HandlerGuard>> = RefCell::default();
    cell.connect_item_notify(move |cell| {
        let row = cell.item().and_downcast::<ProcessRow>();
        following.replace(row.as_ref().map(|row| {
            let label = label.clone();
            let handler = row.connect_revision_notify(move |row| show_cell(&label, row, column));
            HandlerGuard::new(row, handler)
        }));
        if let Some(row) = &row {
            show_cell(&label, row, column);
        }
    });
}

fn show_cell(label: &glib::WeakRef<gtk::Label>, row: &ProcessRow, column: ProcessColumn) {
    let Some(label) = label.upgrade() else {
        return;
    };
    let text = row.cell_text(column);
    if label.label() == text {
        return;
    }
    // The pane under the list has the statement whole.
    let whole = (column != ProcessColumn::Query && !text.is_empty()).then_some(text.as_str());
    label.set_tooltip_text(whole);
    label.set_label(&text);
}
