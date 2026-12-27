//! One session that waits for a lock, as the Locks view lists it.

use std::cell::{Cell, RefCell};

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use tablepro_core::admin::LockWait;

use super::list_cells::{CellText, LiveRow, Look};
use super::{duration_text, query_snippet, wording};
use crate::i18n::gettext;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LockColumn {
    Id,
    BlockedBy,
    Seconds,
    Relation,
    LockType,
    Mode,
    User,
    Database,
    Query,
}

impl LockColumn {
    pub(super) const ALL: [Self; 9] = [
        Self::Id,
        Self::BlockedBy,
        Self::Seconds,
        Self::Relation,
        Self::LockType,
        Self::Mode,
        Self::User,
        Self::Database,
        Self::Query,
    ];

    pub(super) fn title(self) -> String {
        match self {
            Self::Id => gettext("ID"),
            Self::BlockedBy => gettext("Blocked By"),
            Self::Seconds => gettext("Duration"),
            Self::Relation => gettext("Table"),
            Self::LockType => gettext("Lock Type"),
            Self::Mode => gettext("Lock Mode"),
            Self::User => gettext("User"),
            Self::Database => gettext("Database"),
            Self::Query => gettext("Query"),
        }
    }

    pub(super) fn look(self) -> Look {
        match self {
            Self::Id | Self::Seconds => Look::Number,
            Self::Query => Look::Statement,
            _ => Look::Text,
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::LockRow)]
    pub struct LockRow {
        pub(super) wait: RefCell<Option<LockWait>>,
        /// Moves whenever a read says something new about the wait.
        #[property(get)]
        pub(super) revision: Cell<u32>,
        /// What a screen reader calls the row.
        #[property(get)]
        pub(super) label: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LockRow {
        const NAME: &'static str = "TableProLockRow";
        type Type = super::LockRow;
    }

    #[glib::derived_properties]
    impl ObjectImpl for LockRow {}
}

glib::wrapper! {
    pub struct LockRow(ObjectSubclass<imp::LockRow>);
}

impl Default for LockRow {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl LockRow {
    pub(super) fn wait(&self) -> Option<LockWait> {
        self.imp().wait.borrow().clone()
    }

    pub(super) fn show(&self, wait: LockWait) {
        let row = self.imp();
        if row.wait.borrow().as_ref() == Some(&wait) {
            return;
        }
        row.label.replace(wording::lock_row_name(&wait));
        row.wait.replace(Some(wait));
        row.revision.set(row.revision.get().wrapping_add(1));
        self.notify_revision();
        self.notify_label();
    }
}

impl LiveRow for LockRow {
    type Column = LockColumn;

    fn cell(&self, column: LockColumn) -> CellText {
        let wait = self.imp().wait.borrow();
        let Some(wait) = wait.as_ref() else {
            return CellText::default();
        };
        match column {
            LockColumn::Id => wait.id.to_string().into(),
            LockColumn::BlockedBy => CellText {
                text: wording::blockers(&wait.blocked_by),
                note: wait.blocked_by.contains(&0).then(wording::prepared_transaction),
            },
            LockColumn::Seconds => wait.seconds.map_or_else(String::new, duration_text).into(),
            LockColumn::Relation => wait.relation.clone().unwrap_or_default().into(),
            LockColumn::LockType => wait.lock_type.clone().unwrap_or_default().into(),
            LockColumn::Mode => wait.mode.clone().unwrap_or_default().into(),
            LockColumn::User => wait.user.clone().unwrap_or_default().into(),
            LockColumn::Database => wait.database.clone().unwrap_or_default().into(),
            LockColumn::Query => wait.query.as_deref().map_or_else(String::new, query_snippet).into(),
        }
    }

    fn connect_changed(&self, changed: impl Fn(&Self) + 'static) -> glib::SignalHandlerId {
        self.connect_revision_notify(changed)
    }
}
