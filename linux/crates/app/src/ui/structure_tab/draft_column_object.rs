//! A column of the draft, as the Columns page holds it.

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use tablepro_core::ddl::DraftColumn;

use super::draft_column_object_imp as imp;

glib::wrapper! {
    /// The controls that show a column follow its properties, and the
    /// tab finds the column by this object rather than by position.
    pub struct DraftColumnObject(ObjectSubclass<imp::DraftColumnObject>);
}

/// Default text the engine's parser refused. The column keeps the
/// default it had, and Save waits until the text parses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnparsedDefault {
    pub text: String,
    pub error: String,
}

impl DraftColumnObject {
    pub(crate) fn new(column: DraftColumn) -> Self {
        let object: Self = glib::Object::new();
        object.imp().column.replace(column);
        object
    }

    pub(crate) fn column(&self) -> DraftColumn {
        self.imp().column.borrow().clone()
    }

    /// Change the column, and tell the controls that show it what
    /// changed.
    pub(crate) fn update(&self, change: impl FnOnce(&mut DraftColumn)) {
        let before = self.column();
        change(&mut self.imp().column.borrow_mut());
        // The borrow has ended by now, since a control reads the column
        // back as it hears of the change.
        let after = self.column();
        if before.name != after.name {
            self.notify_name();
        }
        if before.column_type.text() != after.column_type.text() {
            self.notify_type_text();
        }
        if before.nullable != after.nullable {
            self.notify_nullable();
        }
        if before.primary_key != after.primary_key {
            self.notify_primary_key();
        }
        if before.auto_increment != after.auto_increment {
            self.notify_auto_increment();
        }
    }

    /// Put the column in the primary key or take it out. A key column
    /// takes no NULL, so a column that `holds_not_null` turns its
    /// Nullable off in the key and gets back what it had when it leaves.
    pub(crate) fn set_key(&self, key: bool, holds_not_null: bool) {
        let nullable_before_key = &self.imp().nullable_before_key;
        self.update(|draft| {
            if holds_not_null && draft.primary_key != key {
                if key {
                    nullable_before_key.set(Some(draft.nullable));
                    draft.nullable = false;
                } else {
                    draft.nullable = nullable_before_key.take().unwrap_or(draft.nullable);
                }
            }
            draft.primary_key = key;
        });
    }

    pub(crate) fn unparsed_default(&self) -> Option<UnparsedDefault> {
        self.imp().unparsed_default.borrow().clone()
    }

    pub(crate) fn set_unparsed_default(&self, unparsed: Option<UnparsedDefault>) {
        if *self.imp().unparsed_default.borrow() == unparsed {
            return;
        }
        self.imp().unparsed_default.replace(unparsed);
        self.notify_default_error();
    }

    /// Have the controls show the column again, after an edit the tab
    /// refused or a change in what the engine allows.
    pub(crate) fn restore(&self) {
        self.emit_by_name::<()>("restored", &[]);
    }

    pub(crate) fn connect_restored<F: Fn(&Self) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure("restored", false, glib::closure_local!(move |column: &Self| f(column)))
    }
}
