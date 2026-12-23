//! Why the last Test failed, kept in the form with the button that opens
//! the setting to change.

use gtk4 as gtk;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita::prelude::*;

use super::{ConnectDialog, remedy_field};
use crate::ui::error_text::TlsRemedy;

impl ConnectDialog {
    pub(super) fn connect_test_rows(&self) {
        let imp = self.imp();
        let weak = self.downgrade();
        imp.test_row.connect_activated(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.toggle_test();
            }
        });
        let weak = self.downgrade();
        imp.test_fix_row.connect_activated(move |_| {
            if let Some(dialog) = weak.upgrade()
                && let Some(remedy) = dialog.imp().test_remedy.get()
            {
                dialog.reveal_field(remedy_field(remedy));
            }
        });
    }

    pub(super) fn show_test_problem(&self, message: &str, remedy: Option<TlsRemedy>) {
        let imp = self.imp();
        imp.test_remedy.set(remedy);
        imp.test_result_row.set_subtitle(message);
        imp.test_result_row.set_visible(true);
        imp.test_fix_row
            .set_title(&remedy.map(TlsRemedy::label).unwrap_or_default());
        imp.test_fix_row.set_visible(remedy.is_some());
        crate::ui::a11y::announce(
            &*imp.test_result_row,
            &format!("{}. {message}", imp.test_result_row.title()),
            gtk::AccessibleAnnouncementPriority::Medium,
        );
    }

    pub(super) fn clear_test_result(&self) {
        let imp = self.imp();
        imp.test_remedy.set(None);
        imp.test_result_row.set_visible(false);
        imp.test_fix_row.set_visible(false);
    }

    /// Drop the Test and its result: what it said is about the engine or
    /// the server the form held before.
    pub(super) fn forget_test(&self) {
        self.stop_test();
        self.clear_test_result();
    }
}
