use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::OnceLock;

use glib::subclass::Signal;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::subclass::prelude::*;
use secrecy::SecretString;
use tablepro_core::{AuthMode, TlsConfig};
use tablepro_session::ConnectAttempts;

use super::connect_dialog_mode::ConnectDialogMode;
use super::connect_submission::ConnectSubmission;
use super::database_file_row::DatabaseFileRow;
use super::login_secret::LoginSecret;
use super::pem_validation::PemValidation;
use super::tls_section::TlsSection;
use super::{DialogServices, DriverEntry};
use crate::ui::error_text::TlsRemedy;
use crate::ui::ssh_section::SshSection;

#[derive(Default, gtk4::CompositeTemplate)]
#[template(resource = "/app/tablepro/TablePro/ui/connect-dialog.ui")]
pub struct ConnectDialog {
    #[template_child]
    pub navigation: TemplateChild<adw::NavigationView>,
    #[template_child]
    pub engine_group: TemplateChild<adw::PreferencesGroup>,
    #[template_child]
    pub form_page: TemplateChild<adw::NavigationPage>,
    #[template_child]
    pub cancel_button: TemplateChild<gtk4::Button>,
    #[template_child]
    pub engine_cancel_button: TemplateChild<gtk4::Button>,
    #[template_child]
    pub connect_button: TemplateChild<gtk4::Button>,
    #[template_child]
    pub network_row: TemplateChild<adw::ActionRow>,
    #[template_child]
    pub safety_row: TemplateChild<adw::ActionRow>,
    #[template_child]
    pub advanced_row: TemplateChild<adw::ActionRow>,
    #[template_child]
    pub test_result_row: TemplateChild<adw::ActionRow>,
    #[template_child]
    pub test_fix_row: TemplateChild<adw::ButtonRow>,
    #[template_child]
    pub test_row: TemplateChild<adw::ButtonRow>,
    #[template_child]
    pub toast_overlay: TemplateChild<adw::ToastOverlay>,
    #[template_child]
    pub url_group: TemplateChild<adw::PreferencesGroup>,
    #[template_child]
    pub url_row: TemplateChild<adw::EntryRow>,
    #[template_child]
    pub name_row: TemplateChild<adw::EntryRow>,
    #[template_child]
    pub driver_row: TemplateChild<adw::ComboRow>,
    #[template_child]
    pub driver_names: TemplateChild<gtk4::StringList>,
    #[template_child]
    pub socket_row: TemplateChild<adw::SwitchRow>,
    #[template_child]
    pub host_row: TemplateChild<adw::EntryRow>,
    #[template_child]
    pub seed_list_row: TemplateChild<adw::SwitchRow>,
    #[template_child]
    pub hosts_group: TemplateChild<adw::PreferencesGroup>,
    #[template_child]
    pub more_hosts_row: TemplateChild<adw::EntryRow>,
    #[template_child]
    pub replica_set_row: TemplateChild<adw::EntryRow>,
    #[template_child]
    pub port_row: TemplateChild<adw::SpinRow>,
    #[template_child]
    pub oracle_type_row: TemplateChild<adw::ActionRow>,
    #[template_child]
    pub oracle_type_toggle: TemplateChild<adw::ToggleGroup>,
    #[template_child]
    pub database_row: TemplateChild<adw::EntryRow>,
    #[template_child]
    pub file_row: TemplateChild<DatabaseFileRow>,
    #[template_child]
    pub auth_group: TemplateChild<adw::PreferencesGroup>,
    #[template_child]
    pub auth_mode_row: TemplateChild<adw::ComboRow>,
    #[template_child]
    pub auth_mode_names: TemplateChild<gtk4::StringList>,
    #[template_child]
    pub username_row: TemplateChild<adw::EntryRow>,
    #[template_child]
    pub password_row: TemplateChild<adw::PasswordEntryRow>,
    #[template_child]
    pub oracle_role_row: TemplateChild<adw::ComboRow>,
    #[template_child]
    pub oracle_encryption_row: TemplateChild<adw::ComboRow>,
    #[template_child]
    pub auth_database_row: TemplateChild<adw::EntryRow>,
    #[template_child]
    pub remember_row: TemplateChild<adw::SwitchRow>,
    #[template_child]
    pub binding_group: TemplateChild<adw::PreferencesGroup>,
    #[template_child]
    pub binding_row: TemplateChild<adw::SwitchRow>,
    #[template_child]
    pub file_access_row: TemplateChild<adw::SwitchRow>,
    #[template_child]
    pub tls_section: TemplateChild<TlsSection>,
    #[template_child]
    pub ssh_section: TemplateChild<SshSection>,
    #[template_child]
    pub safe_mode_row: TemplateChild<adw::ComboRow>,
    #[template_child]
    pub safe_mode_names: TemplateChild<gtk4::StringList>,
    #[template_child]
    pub external_access_row: TemplateChild<adw::ComboRow>,
    #[template_child]
    pub external_access_names: TemplateChild<gtk4::StringList>,
    #[template_child]
    pub ai_policy_row: TemplateChild<adw::ComboRow>,
    #[template_child]
    pub ai_policy_names: TemplateChild<gtk4::StringList>,
    #[template_child]
    pub query_timeout_row: TemplateChild<adw::ExpanderRow>,
    #[template_child]
    pub query_timeout_seconds_row: TemplateChild<adw::SpinRow>,
    #[template_child]
    pub color_row: TemplateChild<adw::ComboRow>,
    #[template_child]
    pub group_row: TemplateChild<adw::ComboRow>,
    #[template_child]
    pub icon_row: TemplateChild<adw::ComboRow>,
    #[template_child]
    pub tags_row: TemplateChild<adw::ExpanderRow>,

    pub(super) services: OnceCell<DialogServices>,
    pub(super) drivers: RefCell<Vec<DriverEntry>>,
    pub auth_modes: RefCell<Vec<AuthMode>>,
    /// Set once the user types a port; see `ConnectForm::port_edited`.
    pub port_edited: Cell<bool>,
    // What the Host row held on the other side of the Unix Socket switch, to give back when it flips again.
    pub other_host: RefCell<String>,
    // The Security rows as they were over the network, kept while a socket hides them.
    pub network_tls: RefCell<Option<super::connect_form::TlsFormState>>,
    // Only the newest look for a default socket may fill the Host row.
    pub socket_lookups: Cell<u64>,
    // The socket naming the Host row is shown under, to move a path when the driver changes.
    pub shown_socket: Cell<Option<tablepro_core::LocalSocket>>,
    // The file the access switch is for, which another choice of file turns off.
    pub access_file: RefCell<Option<std::path::PathBuf>>,
    /// What the password row holds: a server's password, or a file's key.
    pub shown_secret: Cell<Option<LoginSecret>>,
    // What was typed in the password row as the other one of the two, to give back when the engine changes back.
    pub other_passwords: RefCell<HashMap<LoginSecret, SecretString>>,
    /// Set while the code writes rows, so its writes are not taken for
    /// the user's.
    pub updating: Cell<bool>,
    /// The entry the dialog was reopened on, which a submission updates
    /// even when the user changed the host it was found by.
    pub prefill_id: Cell<Option<uuid::Uuid>>,
    /// Create, or Edit with the saved connection as it was opened.
    pub mode: RefCell<ConnectDialogMode>,
    /// An Edit's save in flight, which keeps Save from running twice.
    pub saving: Cell<bool>,
    /// The user can close the dialog while a save runs, and the save
    /// must not close it again when it lands.
    pub has_closed: Cell<bool>,
    pub pem: PemValidation,
    /// The TLS settings the last file check read, so a keystroke in an
    /// unrelated row does not read the files again.
    pub pem_checked: RefCell<Option<TlsConfig>>,
    /// The Test run in flight. Closing the dialog or pressing Stop
    /// cancels it, and its late answer is dropped.
    pub tests: ConnectAttempts,
    pub testing: Cell<bool>,
    /// The setting that fixes the failed Test the form shows.
    pub test_remedy: Cell<Option<TlsRemedy>>,
    /// The groups the Group row offers, after its None.
    pub groups: RefCell<Vec<uuid::Uuid>>,
    /// A group the list cannot name yet, as one a sync has still to
    /// bring, kept until the user picks another.
    pub unlisted_group: Cell<Option<uuid::Uuid>>,
    /// Each tag the Tags row offers, with its check button.
    pub tag_checks: RefCell<Vec<(tablepro_storage::ConnectionTag, gtk4::CheckButton)>>,
    /// The Tags row's last row, which makes a tag.
    pub new_tag_row: RefCell<Option<adw::ButtonRow>>,
    /// A tag made from the dialog is being written.
    pub creating_tag: Cell<bool>,
    #[cfg(test)]
    pub toasts: RefCell<Vec<String>>,
}

#[glib::object_subclass]
impl ObjectSubclass for ConnectDialog {
    const NAME: &'static str = "TableProConnectDialog";
    type Type = super::ConnectDialog;
    type ParentType = adw::Dialog;

    fn class_init(klass: &mut Self::Class) {
        DatabaseFileRow::ensure_type();
        TlsSection::ensure_type();
        SshSection::ensure_type();
        klass.bind_template();
    }

    fn instance_init(object: &glib::subclass::InitializingObject<Self>) {
        object.init_template();
    }
}

impl ObjectImpl for ConnectDialog {
    fn signals() -> &'static [Signal] {
        static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
        SIGNALS.get_or_init(|| {
            vec![
                Signal::builder("submitted")
                    .param_types([ConnectSubmission::static_type()])
                    .build(),
                // An Edit's Save landed. Carries the connection's id.
                Signal::builder("saved").param_types([String::static_type()]).build(),
            ]
        })
    }
}

impl WidgetImpl for ConnectDialog {}

impl AdwDialogImpl for ConnectDialog {
    fn closed(&self) {
        self.has_closed.set(true);
        self.tests.cancel();
        self.testing.set(false);
        self.parent_closed();
    }
}
