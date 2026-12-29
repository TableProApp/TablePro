//! One session as the list shows it, and the columns and rows that follow
//! it: a refresh writes into the rows it finds again, so the focus, the
//! selection and the cells stay where they are.

use std::cell::{Cell, RefCell};

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use tablepro_core::admin::{ProcessColumn, ServerProcess};

use super::list_cells::{CellText, LiveRow, Look, build_column};
use super::{cell_text, column_title, is_numeric_column, wording};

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
}

impl LiveRow for ProcessRow {
    type Column = ProcessColumn;

    fn cell(&self, column: ProcessColumn) -> CellText {
        let process = self.imp().process.borrow();
        process
            .as_ref()
            .map_or_else(String::new, |process| cell_text(process, column))
            .into()
    }

    fn look(&self, column: ProcessColumn) -> Option<Look> {
        if column != ProcessColumn::Id {
            return None;
        }
        let process = self.imp().process.borrow();
        let is_number = process
            .as_ref()
            .is_some_and(|process| process.id.parse::<i64>().is_ok());
        Some(if is_number { Look::Number } else { Look::Text })
    }

    fn connect_changed(&self, changed: impl Fn(&Self) + 'static) -> glib::SignalHandlerId {
        self.connect_revision_notify(changed)
    }
}

pub(super) fn process_column(column: ProcessColumn) -> gtk::ColumnViewColumn {
    let look = match column {
        ProcessColumn::Query => Look::Statement,
        _ if is_numeric_column(column) => Look::Number,
        _ => Look::Text,
    };
    let built = build_column::<ProcessRow>(column, &column_title(column), look);
    // The header asks for an order, and `ProcessesState::set_order` sorts, with the id breaking ties.
    built.set_sorter(Some(&gtk::CustomSorter::new(|_, _| gtk::Ordering::Equal)));
    built
}
