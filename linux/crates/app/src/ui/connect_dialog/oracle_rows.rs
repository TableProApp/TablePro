use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita::prelude::*;
use tablepro_core::{DriverCapabilities, NetworkOption, OracleEncryption, OracleLogin, OracleRole};

use super::{ConnectDialog, DriverEntry, NO_DRIVER};
use crate::i18n::gettext;

// The names the toggles have in `connect-dialog.ui`.
const SERVICE: &str = "service";
const SID: &str = "sid";

// The Role row's choices, in the order `connect-dialog.ui` lists them.
const ROLES: [OracleRole; 3] = [OracleRole::Normal, OracleRole::SysDba, OracleRole::SysOper];

// The Network encryption row's choices, in the same order.
const ENCRYPTION: [OracleEncryption; 4] = [
    OracleEncryption::Accepted,
    OracleEncryption::Requested,
    OracleEncryption::Required,
    OracleEncryption::Rejected,
];

impl ConnectDialog {
    pub(super) fn connect_oracle_rows(&self) {
        let weak = self.downgrade();
        self.imp().oracle_type_toggle.connect_active_name_notify(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.show_database_title();
                dialog.refresh();
            }
        });
        for row in [&*self.imp().oracle_role_row, &*self.imp().oracle_encryption_row] {
            let weak = self.downgrade();
            row.connect_selected_notify(move |_| {
                if let Some(dialog) = weak.upgrade()
                    && !dialog.imp().updating.get()
                {
                    dialog.refresh();
                }
            });
        }
    }

    pub(super) fn oracle_login(&self) -> OracleLogin {
        let imp = self.imp();
        OracleLogin {
            names_sid: imp.oracle_type_toggle.active_name().as_deref() == Some(SID),
            role: ROLES
                .get(imp.oracle_role_row.selected() as usize)
                .copied()
                .unwrap_or_default(),
            encryption: ENCRYPTION
                .get(imp.oracle_encryption_row.selected() as usize)
                .copied()
                .unwrap_or_default(),
        }
    }

    pub(super) fn show_oracle_login(&self, login: OracleLogin) {
        let imp = self.imp();
        imp.oracle_type_toggle
            .set_active_name(Some(if login.names_sid { SID } else { SERVICE }));
        let role = ROLES.iter().position(|role| *role == login.role).unwrap_or_default();
        imp.oracle_role_row.set_selected(role as u32);
        let encryption = ENCRYPTION.iter().position(|level| *level == login.encryption);
        imp.oracle_encryption_row
            .set_selected(encryption.unwrap_or_default() as u32);
    }

    pub(super) fn show_oracle_rows(&self, caps: &DriverCapabilities) {
        let imp = self.imp();
        let shown = caps.offers(NetworkOption::OracleLogin);
        imp.oracle_type_row.set_visible(shown);
        imp.oracle_role_row.set_visible(shown);
        imp.oracle_encryption_row.set_visible(shown);
        self.show_database_title();
    }

    // Oracle opens a service or a SID, which takes the Database row.
    fn show_database_title(&self) {
        let entry = self.current_entry();
        let caps = entry.as_ref().map_or(&NO_DRIVER, DriverEntry::capabilities);
        let title = if caps.offers(NetworkOption::OracleLogin) {
            match self.oracle_login().names_sid {
                // Translators: how an Oracle database is named, with its System Identifier. Leave it as it is.
                true => gettext("SID"),
                false => gettext("Service name"),
            }
        } else if caps.is_key_value() {
            gettext("Database number (optional)")
        } else if caps.database_required {
            gettext("Database")
        } else {
            gettext("Database (optional)")
        };
        self.imp().database_row.set_title(&title);
    }
}
