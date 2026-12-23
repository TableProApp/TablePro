//! The connect dialog. It checks what the user typed and hands the
//! window a `ConnectSubmission`; the window connects and saves. The
//! Test button is the one place it connects, and it disconnects again.

mod appearance;
mod connect_dialog_mode;
mod connect_form;
mod connect_submission;
mod database_file_row;
mod form_errors;
mod form_field;
mod imp;
mod pem_validation;
mod row_problem;
#[cfg(test)]
mod tests;
mod tls_section;

use std::rc::Rc;
use std::sync::Arc;

use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;
use secrecy::SecretString;
use tablepro_core::connection_url::ConnectionUrl;
use tablepro_core::credentials::CredentialInteraction;
use tablepro_core::{
    AuthMode, ConfigError, DataModel, DatabaseDriver, DriverCapabilities, DriverError, DriverRegistry, ExternalAccess,
    FileOpenMode, LocalSocket, NetworkOption, NetworkOptions, QueryTimeout, SafeModeLevel, TlsConfig, TlsMode,
    TransportClass, WorkspaceSettings, is_local_socket_host,
};
use tablepro_session::runtime::{ProcessHold, Tasks};
use tablepro_session::{
    ConnectError, ConnectRequest, ConnectionMetadata, Connector, CredentialSource, PendingSave, RequestTarget,
};
use tablepro_storage::{ConnectionTag, CredentialDemand, SavedConnection};
use uuid::Uuid;

pub use self::connect_dialog_mode::ConnectDialogMode;
pub use self::connect_form::{ConnectForm, driver_shows_server_name};
use self::connect_form::{TlsFormState, ValidatedForm};
pub use self::connect_submission::ConnectSubmission;
pub(crate) use self::database_file_row::{DatabaseFiles, database_file_dialog};
pub use self::form_errors::FormErrors;
pub use self::form_field::FormField;
use self::pem_validation::{PemState, PemValidation};
pub use self::row_problem::show_problem;
pub(crate) use self::tls_section::mode_label as tls_mode_label;
use crate::services::saved_connection_editor::SavedConnectionEditor;
use crate::services::secret_changes::SecretChanges;
use crate::services::session_context::CredentialSourceFactory;
use crate::ui::error_text::TlsRemedy;
use crate::ui::ssh_inputs::SshEnvironment;

glib::wrapper! {
    pub struct ConnectDialog(ObjectSubclass<imp::ConnectDialog>)
        @extends adw::Dialog, gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget, gtk4::ShortcutManager;
}

/// What the dialog is opened with. It reads no storage itself: the
/// saved list and the remembered driver come from the window.
pub struct ConnectDialogInit {
    pub drivers: Arc<DriverRegistry>,
    /// Used by Test only; Connect hands the request to the window.
    pub connector: Arc<dyn Connector>,
    pub interaction: CredentialInteraction,
    pub tasks: Tasks,
    pub saved_connections: Arc<[SavedConnection]>,
    // The active project, which a new connection lands in; an edit keeps its own.
    pub new_project: Option<Uuid>,
    /// The tags the Appearance group offers.
    pub tags: Arc<[ConnectionTag]>,
    /// The groups the Appearance group offers, as `(id, label)`.
    pub groups: Arc<[(Uuid, String)]>,
    pub remembered_driver: String,
    /// Whether a provider answers the AI assistant, which is when its
    /// policy row is shown.
    pub ai_assistant: bool,
    pub ssh_environment: SshEnvironment,
    /// What a Create opens on after a connect from it failed.
    pub prefill: Option<ConnectPrefill>,
    pub mode: ConnectDialogMode,
    /// Writes an Edit's Save, secrets first.
    pub editor: SavedConnectionEditor,
    /// Where an Edit's Test reads the secrets it keeps.
    pub credentials: Rc<dyn CredentialSourceFactory>,
    /// Keeps the process alive while an Edit's Save is written.
    pub hold: Rc<dyn ProcessHold>,
}

/// A connection to show again, after a connect from this dialog failed.
#[derive(Debug, Clone)]
pub struct ConnectPrefill {
    pub connection: SavedConnection,
    /// The password typed last time, held in memory only.
    pub password: Option<SecretString>,
}

pub(crate) struct DialogServices {
    connector: Arc<dyn Connector>,
    interaction: CredentialInteraction,
    tasks: Tasks,
    saved_connections: Arc<[SavedConnection]>,
    new_project: Option<Uuid>,
    editor: SavedConnectionEditor,
    credentials: Rc<dyn CredentialSourceFactory>,
    hold: Rc<dyn ProcessHold>,
}

/// A form that passed every check, with the driver it is for.
struct CheckedForm {
    entry: DriverEntry,
    form: ConnectForm,
    valid: ValidatedForm,
}

#[derive(Clone)]
pub(crate) struct DriverEntry {
    id: String,
    display_name: String,
    driver: Arc<dyn DatabaseDriver>,
}

impl DriverEntry {
    fn capabilities(&self) -> &'static DriverCapabilities {
        self.driver.capabilities()
    }
}

impl ConnectDialog {
    pub fn new(init: ConnectDialogInit) -> Self {
        let dialog: Self = glib::Object::new();
        let imp = dialog.imp();
        let mut drivers: Vec<DriverEntry> = init
            .drivers
            .iter()
            .map(|driver| DriverEntry {
                id: driver.id().to_owned(),
                display_name: driver.display_name().to_owned(),
                driver: driver.clone(),
            })
            .collect();
        drivers.sort_by(|a, b| a.display_name.cmp(&b.display_name));
        let names: Vec<&str> = drivers.iter().map(|entry| entry.display_name.as_str()).collect();
        imp.driver_names.splice(0, imp.driver_names.n_items(), &names);
        let levels: Vec<String> = SafeModeLevel::ENFORCED
            .into_iter()
            .map(crate::ui::safe_mode::label)
            .collect();
        let levels: Vec<&str> = levels.iter().map(String::as_str).collect();
        imp.safe_mode_names.splice(0, imp.safe_mode_names.n_items(), &levels);
        crate::ui::combo_value::show_whole_value(&imp.safe_mode_row);
        let access: Vec<String> = ExternalAccess::ALL
            .into_iter()
            .map(crate::ui::external_access::label)
            .collect();
        let access: Vec<&str> = access.iter().map(String::as_str).collect();
        imp.external_access_names
            .splice(0, imp.external_access_names.n_items(), &access);
        crate::ui::combo_value::show_whole_value(&imp.external_access_row);
        let policies: Vec<String> = crate::ui::ai_policy::OFFERED
            .into_iter()
            .map(crate::ui::ai_policy::label)
            .collect();
        let policies: Vec<&str> = policies.iter().map(String::as_str).collect();
        imp.ai_policy_names.splice(0, imp.ai_policy_names.n_items(), &policies);
        crate::ui::combo_value::show_whole_value(&imp.ai_policy_row);
        imp.ai_policy_row.set_visible(init.ai_assistant);
        imp.file_row.set_tasks(init.tasks.clone());
        let _ = imp.services.set(DialogServices {
            connector: init.connector,
            interaction: init.interaction,
            tasks: init.tasks,
            saved_connections: init.saved_connections,
            new_project: init.new_project,
            editor: init.editor,
            credentials: init.credentials,
            hold: init.hold,
        });
        imp.ssh_section.apply_environment(&init.ssh_environment);
        let tags = init.tags;
        let groups = init.groups;

        // An Edit opens on what is saved; a Create reopened after a
        // failed connect opens on what was typed.
        let prefill = match &init.mode {
            ConnectDialogMode::Edit(saved) => Some(ConnectPrefill {
                connection: (**saved).clone(),
                password: None,
            }),
            ConnectDialogMode::Create => init.prefill,
        };
        let has_prefill = prefill.is_some();
        let wanted = prefill.as_ref().map_or(init.remembered_driver.as_str(), |prefill| {
            prefill.connection.driver_id.as_str()
        });
        let index = driver_index(&drivers, wanted);
        imp.prefill_id
            .set(prefill.as_ref().map(|prefill| prefill.connection.id));
        imp.drivers.replace(drivers);
        dialog.populate_engine_page();
        imp.updating.set(true);
        imp.driver_row.set_selected(index as u32);
        imp.updating.set(false);
        dialog.show_mode(&init.mode, has_prefill);
        imp.mode.replace(init.mode);

        let form = match (prefill, dialog.entry_at(index)) {
            (Some(prefill), Some(entry)) => {
                let mut form = ConnectForm::from_saved(&prefill.connection, entry.capabilities());
                if let Some(password) = prefill.password {
                    form.password = password;
                }
                form
            }
            (None, Some(entry)) => ConnectForm::new(&entry.id, entry.capabilities()),
            (_, None) => ConnectForm::new("", &NO_DRIVER),
        };
        dialog.show_driver(index, &form);
        dialog.show_appearance(&tags, &groups, form.icon, form.color, form.group_id, &form.tags);
        dialog.connect_handlers();
        dialog.recheck_files();
        dialog.refresh();
        dialog
    }

    pub fn connect_submitted<F: Fn(&Self, ConnectSubmission) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "submitted",
            false,
            glib::closure_local!(move |dialog: &Self, submission: ConnectSubmission| {
                f(dialog, submission);
            }),
        )
    }

    /// An Edit's Save wrote the connection with id `id`.
    pub fn connect_saved<F: Fn(&Self, Uuid) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_closure(
            "saved",
            false,
            glib::closure_local!(move |dialog: &Self, id: String| match Uuid::parse_str(&id) {
                Ok(id) => f(dialog, id),
                Err(error) => tracing::warn!(%error, "the connect dialog saved an id it cannot read"),
            }),
        )
    }

    /// The saved connection an Edit changes, as it was opened.
    pub fn editing(&self) -> Option<SavedConnection> {
        self.imp().mode.borrow().editing().cloned()
    }

    fn stored(&self, id: Uuid) -> Option<SavedConnection> {
        self.services().and_then(|services| services.editor.stored(id))
    }

    /// An Edit saves where a Create connects, skips the engine picker,
    /// and says the password rows may stay empty. A reopened Create
    /// skips straight to the form while keeping the engine picker behind Back.
    fn show_mode(&self, mode: &ConnectDialogMode, has_prefill: bool) {
        let imp = self.imp();
        if mode.editing().is_some() {
            // A URL describes a new connection, as on macOS and Windows.
            imp.url_group.set_visible(false);
            imp.connect_button.set_label(&crate::i18n::gettext("_Save"));
            imp.auth_group.set_description(Some(&crate::i18n::gettext(
                "Leave password fields empty to keep the saved passwords.",
            )));
            imp.navigation.replace_with_tags(&["main"]);
        } else if has_prefill {
            imp.navigation.replace_with_tags(&["engine", "main"]);
        }
    }

    fn visible_page_tag(&self) -> Option<String> {
        self.imp()
            .navigation
            .visible_page()
            .and_then(|page| page.tag())
            .map(|tag| tag.to_string())
    }

    fn show_main_page(&self) {
        if self.visible_page_tag().as_deref() == Some("main") {
            return;
        }
        let imp = self.imp();
        if self.editing().is_some() {
            imp.navigation.replace_with_tags(&["main"]);
        } else {
            imp.navigation.replace_with_tags(&["engine", "main"]);
        }
    }

    fn show_subpage(&self, tag: &str) {
        if self.visible_page_tag().as_deref() == Some(tag) {
            return;
        }
        self.show_main_page();
        self.imp().navigation.push_by_tag(tag);
    }

    fn populate_engine_page(&self) {
        let imp = self.imp();
        let drivers = imp.drivers.borrow();
        let (mut sql_count, mut file_count, mut other_count) = (0usize, 0usize, 0usize);
        let mut engine_rows = Vec::with_capacity(drivers.len());
        for (index, entry) in drivers.iter().enumerate() {
            let caps = entry.capabilities();
            let (group, icon_name, subtitle) = if caps.is_file_based() {
                file_count += 1;
                (
                    &imp.file_engines_group,
                    crate::ui::icons::TEXT_X_GENERIC,
                    crate::i18n::gettext("Local database file"),
                )
            } else if matches!(caps.data_model, DataModel::Document | DataModel::KeyValue) {
                other_count += 1;
                (
                    &imp.other_engines_group,
                    crate::ui::icons::NETWORK_SERVER,
                    network_engine_subtitle(caps),
                )
            } else {
                sql_count += 1;
                (
                    &imp.sql_engines_group,
                    crate::ui::icons::NETWORK_SERVER,
                    network_engine_subtitle(caps),
                )
            };
            let leading = gtk4::Image::builder()
                .icon_name(icon_name)
                .accessible_role(gtk4::AccessibleRole::Presentation)
                .build();
            let chevron = gtk4::Image::builder()
                .icon_name(crate::ui::icons::GO_NEXT)
                .valign(gtk4::Align::Center)
                .accessible_role(gtk4::AccessibleRole::Presentation)
                .build();
            let row = adw::ActionRow::builder()
                .title(&entry.display_name)
                .subtitle(&subtitle)
                .use_markup(false)
                .activatable(true)
                .build();
            row.add_prefix(&leading);
            row.add_suffix(&chevron);
            let is_file = caps.is_file_based();
            let weak = self.downgrade();
            row.connect_activated(move |_| {
                if let Some(dialog) = weak.upgrade() {
                    let imp = dialog.imp();
                    if imp.driver_row.selected() != index as u32 {
                        imp.driver_row.set_selected(index as u32);
                    } else {
                        dialog.clear_test_error();
                    }
                    dialog.show_main_page();
                    if is_file {
                        imp.file_row.grab_focus();
                    } else {
                        imp.host_row.grab_focus();
                    }
                }
            });
            group.add(&row);
            engine_rows.push((entry.id.clone(), row));
        }
        imp.sql_engines_group.set_visible(sql_count > 0);
        imp.file_engines_group.set_visible(file_count > 0);
        imp.other_engines_group.set_visible(other_count > 0);
        imp.engine_rows.replace(engine_rows);
    }

    fn update_nav_summaries(&self) {
        let imp = self.imp();
        let entry = self.current_entry();
        let caps = entry.as_ref().map_or(&NO_DRIVER, DriverEntry::capabilities);
        let form = self.form();

        let network_summary = if self.socket_host() {
            if self.current_socket().is_some_and(|socket| socket.takes_tls()) {
                format!(
                    "{} · {}",
                    tls_mode_label(form.tls.mode),
                    crate::i18n::gettext("Unix socket")
                )
            } else {
                crate::i18n::gettext("Unix socket")
            }
        } else {
            let mut parts = Vec::new();
            if caps.tls.is_some() {
                parts.push(tls_mode_label(form.tls.mode));
            }
            if imp.ssh_section.is_enabled() {
                parts.push(crate::i18n::gettext("SSH tunnel"));
            }
            parts.join(" · ")
        };
        imp.network_nav_row.set_subtitle(&network_summary);

        let mut safety_parts = vec![crate::ui::safe_mode::label(form.safe_mode)];
        if caps.is_file_based()
            && entry
                .as_ref()
                .is_some_and(|entry| tablepro_storage::offers_file_access(&entry.id))
            && form.allows_file_access
        {
            safety_parts.push(crate::i18n::gettext("File access allowed"));
        }
        imp.safety_nav_row.set_subtitle(&safety_parts.join(" · "));

        let advanced_summary = match form.query_timeout_secs {
            None => crate::i18n::gettext("Follows Preferences"),
            Some(0) => crate::i18n::gettext("No query timeout"),
            Some(seconds) => crate::i18n::gettext_f("{seconds} s query timeout", &[("seconds", &seconds.to_string())]),
        };
        imp.advanced_nav_row.set_subtitle(&advanced_summary);
    }

    /// Show a row and put the focus in it, for an error that names the
    /// setting that fixes it.
    pub fn reveal_field(&self, field: FormField) {
        let imp = self.imp();
        if field.is_tls() {
            self.show_subpage("network");
            imp.tls_section.reveal(field);
        } else if field.is_ssh() {
            self.show_subpage("network");
            imp.ssh_section.reveal(field);
        } else {
            self.show_main_page();
            let row: gtk4::Widget = match field {
                FormField::Port => imp.port_row.get().upcast(),
                FormField::Database => imp.database_row.get().upcast(),
                FormField::File => imp.file_row.get().upcast(),
                FormField::AuthMode => imp.auth_mode_row.get().upcast(),
                FormField::Username => imp.username_row.get().upcast(),
                FormField::DnsSeedList => imp.seed_list_row.get().upcast(),
                FormField::MoreHosts => imp.more_hosts_row.get().upcast(),
                FormField::AuthDatabase => imp.auth_database_row.get().upcast(),
                FormField::AiPolicy => imp.ai_policy_row.get().upcast(),
                _ => imp.host_row.get().upcast(),
            };
            row.grab_focus();
        }
    }

    fn services(&self) -> Option<&DialogServices> {
        self.imp().services.get()
    }

    fn entry_at(&self, index: usize) -> Option<DriverEntry> {
        self.imp().drivers.borrow().get(index).cloned()
    }

    fn current_entry(&self) -> Option<DriverEntry> {
        self.entry_at(self.imp().driver_row.selected() as usize)
    }

    fn connect_seed_list_row(&self) {
        let weak = self.downgrade();
        self.imp().seed_list_row.connect_active_notify(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.clear_test_error();
                dialog.show_seed_list_rows();
                dialog.follow_tls_default();
                dialog.refresh();
            }
        });
    }

    fn connect_port_row(&self) {
        let weak = self.downgrade();
        self.imp().port_row.connect_value_notify(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.clear_test_error();
                dialog.imp().port_edited.set(true);
                dialog.follow_tls_default();
                dialog.refresh();
            }
        });
    }

    fn connect_text_rows(&self) {
        let imp = self.imp();
        let weak = self.downgrade();
        imp.name_row.connect_changed(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.refresh();
            }
        });
        let entries: [&adw::EntryRow; 5] = [
            &imp.database_row,
            &imp.username_row,
            &imp.auth_database_row,
            &imp.more_hosts_row,
            &imp.replica_set_row,
        ];
        for row in entries {
            let weak = self.downgrade();
            row.connect_changed(move |_| {
                if let Some(dialog) = weak.upgrade()
                    && !dialog.imp().updating.get()
                {
                    dialog.clear_test_error();
                    dialog.refresh();
                }
            });
        }
    }

    fn connect_url_row(&self) {
        let imp = self.imp();
        let weak = self.downgrade();
        imp.url_row.connect_apply(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.apply_url();
            }
        });
        imp.url_row.connect_changed(|row| show_problem(row, None));
    }

    fn connect_socket_rows(&self) {
        let imp = self.imp();
        let weak = self.downgrade();
        imp.socket_row.connect_active_notify(move |row| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.clear_test_error();
                dialog.flip_socket(row.is_active());
            }
        });
        let weak = self.downgrade();
        imp.host_row.connect_changed(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.clear_test_error();
                // Typing a path in, or a host over one, changes the transport as the switch does.
                let socket = dialog.socket_host();
                if dialog.imp().shown_socket.get().is_some() != socket {
                    dialog.swap_tls(socket);
                }
                dialog.show_socket_rows();
                // A socket takes no certificate files, so their check no longer stands.
                dialog.recheck_files();
                dialog.refresh();
            }
        });
    }

    /// Fill the form from the URL in the URL row, then clear the row so
    /// a password in it stays only in the Password row.
    fn apply_url(&self) {
        let imp = self.imp();
        let text = imp.url_row.text();
        if text.trim().is_empty() {
            return;
        }
        match self.fill_from_url(&text) {
            Ok(()) => {
                imp.url_row.set_text("");
                show_problem(&*imp.url_row, None);
            }
            Err(message) => {
                show_problem(&*imp.url_row, Some(message.as_str()));
                self.show_toast(&message);
            }
        }
    }

    // The link's text never reaches the URL row, so its password stays in the Password row alone.
    pub fn fill_from_link(&self, url: ConnectionUrl) {
        if let Err(message) = self.fill_from_parsed(url) {
            self.show_toast(&message);
        }
    }

    fn fill_from_url(&self, text: &str) -> Result<(), String> {
        let url = tablepro_core::connection_url::parse(text)
            .map_err(|error| crate::ui::error_text::connection_url_message(&error))?;
        self.fill_from_parsed(url)
    }

    fn fill_from_parsed(&self, url: ConnectionUrl) -> Result<(), String> {
        let index = self
            .imp()
            .drivers
            .borrow()
            .iter()
            .position(|entry| entry.id == url.driver_id)
            .ok_or_else(|| crate::i18n::gettext("No driver in this build opens that kind of URL."))?;
        let entry = self
            .entry_at(index)
            .ok_or_else(|| crate::i18n::gettext("No driver selected"))?;
        // No host is the client's default socket, found on this computer; a path the URL names is kept.
        let default_socket = url.host.is_empty();
        let unread = url.unread.join(", ");
        let mut form = ConnectForm::from_url(url, entry.capabilities(), &self.form())
            .map_err(|error| crate::ui::error_text::config_message(&error))?;
        // libpq and the mysql client log in to a socket as the desktop user when no user is named.
        if form.username.is_empty() && is_local_socket_host(&form.host) {
            form.username = glib::user_name().to_string_lossy().into_owned();
        }
        let imp = self.imp();
        imp.other_host.replace(String::new());
        // A look still out for an earlier default must not land on what the URL names.
        imp.socket_lookups.set(imp.socket_lookups.get().wrapping_add(1));
        imp.updating.set(true);
        imp.driver_row.set_selected(index as u32);
        imp.updating.set(false);
        self.show_driver(index, &form);
        if default_socket && self.socket_host() {
            self.look_up_default_socket();
        }
        self.clear_test_error();
        if self.visible_page_tag().as_deref() == Some("engine") {
            self.show_main_page();
        }
        self.recheck_files();
        self.refresh();
        if !unread.is_empty() {
            self.show_toast(&crate::i18n::gettext_f(
                "Not used from the URL: {parameters}",
                &[("parameters", &unread)],
            ));
        }
        Ok(())
    }

    /// Turn the Unix Socket switch: the Host row trades its text with
    /// what it held the other way, or starts on the engine's usual place.
    fn flip_socket(&self, on: bool) {
        let imp = self.imp();
        let Some(socket) = self.current_socket() else {
            return;
        };
        let current = imp.host_row.text().to_string();
        let kept = imp.other_host.replace(current);
        // Only a path the dialog picked itself is replaced by one found listening.
        let picked = on && !is_local_socket_host(kept.trim());
        let next = match (on, is_local_socket_host(kept.trim())) {
            (true, true) | (false, false) => kept,
            (true, false) => socket
                .defaults()
                .first()
                .map(|path| (*path).to_owned())
                .unwrap_or_default(),
            (false, true) => String::new(),
        };
        imp.updating.set(true);
        imp.host_row.set_text(&next);
        imp.updating.set(false);
        if picked {
            self.look_up_default_socket();
        }
        self.swap_tls(on);
        self.show_socket_rows();
        self.clear_test_error();
        self.recheck_files();
        self.refresh();
    }

    /// What the Security rows held over the network comes back with it. A
    /// socket starts with TLS off, which MySQL turns into TLS when the
    /// server offers it; a connection opened on one starts the network on
    /// the default.
    fn swap_tls(&self, socket: bool) {
        let imp = self.imp();
        let entry = self.current_entry();
        let tls = entry.as_ref().and_then(|entry| entry.capabilities().tls.as_ref());
        let next = match socket {
            true => {
                imp.network_tls.replace(Some(imp.tls_section.form_state()));
                TlsFormState::new(TlsMode::Disable)
            }
            false => imp.network_tls.take().unwrap_or_else(|| {
                let form = self.form();
                let mode = entry.as_ref().map_or(TlsMode::Disable, |entry| {
                    entry.capabilities().new_connection_tls(form.port, &form.options)
                });
                TlsFormState::new(mode)
            }),
        };
        imp.tls_section.apply(tls, TransportClass::DirectTcp, &next);
    }

    /// Put the first place a server listens in the Host row, unless the
    /// user changed the row meanwhile. The look stats the disk, so it
    /// runs on the blocking pool.
    fn look_up_default_socket(&self) {
        let (Some(socket), Some(services)) = (self.current_socket(), self.services()) else {
            return;
        };
        let imp = self.imp();
        let lookup = imp.socket_lookups.get().wrapping_add(1);
        imp.socket_lookups.set(lookup);
        let shown = imp.host_row.text().to_string();
        let port = imp.port_row.value() as u16;
        let found = services.tasks.spawn_blocking_task(move || socket.find_default(port));
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            let Ok(Some(found)) = found.await else {
                return;
            };
            let Some(dialog) = weak.upgrade() else {
                return;
            };
            let imp = dialog.imp();
            let moved_on = imp.host_row.text() != shown || imp.port_row.value() as u16 != port;
            if imp.socket_lookups.get() != lookup || moved_on {
                return;
            }
            imp.host_row.set_text(&found.display().to_string());
        });
    }

    fn connect_handlers(&self) {
        let imp = self.imp();
        self.connect_navigation_and_error_handlers();
        let weak = self.downgrade();
        imp.driver_row.connect_selected_notify(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.switch_driver();
            }
        });
        self.connect_port_row();
        self.connect_option_handlers();
        self.connect_seed_list_row();
        self.connect_url_row();
        self.connect_socket_rows();
        self.connect_text_rows();
        let weak = self.downgrade();
        imp.password_row.connect_changed(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.clear_test_error();
                dialog.refresh();
            }
        });
        let weak = self.downgrade();
        imp.file_row.connect_changed(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.clear_test_error();
                dialog.follow_file();
                dialog.refresh();
            }
        });
        let weak = self.downgrade();
        imp.tls_section.connect_changed(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.clear_test_error();
                dialog.recheck_files();
                dialog.refresh();
            }
        });
        let weak = self.downgrade();
        imp.ssh_section.connect_changed(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.clear_test_error();
                dialog.imp().tls_section.set_route(dialog.route());
                dialog.recheck_files();
                dialog.refresh();
            }
        });
        let weak = self.downgrade();
        imp.connect_button.connect_clicked(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.submit();
            }
        });
        let weak = self.downgrade();
        imp.test_button.connect_clicked(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.toggle_test();
            }
        });
    }

    fn connect_navigation_and_error_handlers(&self) {
        let imp = self.imp();
        let weak = self.downgrade();
        imp.engine_url_row.connect_activated(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.show_main_page();
                dialog.imp().url_row.grab_focus();
            }
        });
        for (row, tag) in [
            (&imp.network_nav_row, "network"),
            (&imp.safety_nav_row, "safety"),
            (&imp.advanced_nav_row, "advanced"),
        ] {
            let weak = self.downgrade();
            row.connect_activated(move |_| {
                if let Some(dialog) = weak.upgrade() {
                    dialog.show_subpage(tag);
                }
            });
        }
        let weak = self.downgrade();
        imp.group_row.connect_selected_notify(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.imp().missing_group.set(None);
            }
        });
        let weak = self.downgrade();
        imp.test_error_details_button.connect_toggled(move |button| {
            if let Some(dialog) = weak.upgrade() {
                dialog
                    .imp()
                    .test_error_details_revealer
                    .set_reveal_child(button.is_active());
            }
        });
        let weak = self.downgrade();
        imp.test_error_remedy_button.connect_clicked(move |_| {
            if let Some(dialog) = weak.upgrade()
                && let Some(remedy) = dialog.imp().test_error_remedy.get()
            {
                dialog.reveal_field(remedy_field(remedy));
            }
        });
    }

    fn connect_option_handlers(&self) {
        let imp = self.imp();
        let weak = self.downgrade();
        imp.safe_mode_row.connect_selected_notify(move |_| {
            if let Some(dialog) = weak.upgrade() {
                if !dialog.imp().updating.get() {
                    dialog.clear_test_error();
                }
                dialog.show_safe_mode_subtitle();
                dialog.update_nav_summaries();
            }
        });
        let weak = self.downgrade();
        imp.external_access_row.connect_selected_notify(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.show_external_access_subtitle();
            }
        });
        let weak = self.downgrade();
        imp.ai_policy_row.connect_selected_notify(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.show_ai_policy_subtitle();
            }
        });
        let weak = self.downgrade();
        imp.query_timeout_row.connect_enable_expansion_notify(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.clear_test_error();
                dialog.update_nav_summaries();
            }
        });
        let weak = self.downgrade();
        imp.query_timeout_seconds_row.connect_value_notify(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.clear_test_error();
                dialog.update_nav_summaries();
            }
        });
        let weak = self.downgrade();
        imp.auth_mode_row.connect_selected_notify(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.clear_test_error();
                dialog.show_auth_rows();
                dialog.refresh();
            }
        });
        let weak = self.downgrade();
        imp.binding_row.connect_active_notify(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.clear_test_error();
            }
        });
        let weak = self.downgrade();
        imp.file_access_row.connect_active_notify(move |_| {
            if let Some(dialog) = weak.upgrade()
                && !dialog.imp().updating.get()
            {
                dialog.clear_test_error();
                dialog.update_nav_summaries();
            }
        });
    }

    /// The form as the rows hold it now.
    pub fn form(&self) -> ConnectForm {
        let imp = self.imp();
        let entry = self.current_entry();
        let caps = entry.as_ref().map_or(&NO_DRIVER, DriverEntry::capabilities);
        let auth = imp
            .auth_modes
            .borrow()
            .get(imp.auth_mode_row.selected() as usize)
            .copied()
            .unwrap_or_default();
        ConnectForm {
            name: imp.name_row.text().to_string(),
            driver_id: entry.map(|entry| entry.id).unwrap_or_default(),
            host: imp.host_row.text().to_string(),
            port: imp.port_row.value() as u16,
            port_edited: imp.port_edited.get(),
            database: imp.database_row.text().to_string(),
            auth,
            username: imp.username_row.text().to_string(),
            password: SecretString::from(imp.password_row.text().to_string()),
            remember_password: imp.remember_row.is_active(),
            tls: imp.tls_section.form_state(),
            safe_mode: SafeModeLevel::ENFORCED
                .get(imp.safe_mode_row.selected() as usize)
                .copied()
                .unwrap_or_default(),
            external_access: ExternalAccess::ALL
                .get(imp.external_access_row.selected() as usize)
                .copied()
                .unwrap_or_default(),
            ai_policy: crate::ui::ai_policy::OFFERED
                .get(imp.ai_policy_row.selected() as usize)
                .copied()
                .unwrap_or_default(),
            query_timeout_secs: imp
                .query_timeout_row
                .enables_expansion()
                .then(|| imp.query_timeout_seconds_row.value() as u32),
            // A socket is on this computer, so the hidden SSH section is not sent.
            ssh: (!caps.is_file_based() && !self.socket_host())
                .then(|| imp.ssh_section.form_state())
                .flatten(),
            file: imp.file_row.endpoint(),
            allows_file_access: imp.file_access_row.is_active(),
            tags: self.picked_tags(),
            color: self.picked_color(),
            group_id: self.picked_group(),
            icon: self.picked_icon(),
            options: NetworkOptions {
                dns_seed_list: imp.seed_list_row.is_active(),
                auth_database: Some(imp.auth_database_row.text().to_string()).filter(|name| !name.trim().is_empty()),
                replica_set: Some(imp.replica_set_row.text().to_string()).filter(|name| !name.trim().is_empty()),
                more_hosts: imp
                    .more_hosts_row
                    .text()
                    .split(',')
                    .map(str::trim)
                    .filter(|host| !host.is_empty())
                    .map(str::to_owned)
                    .collect(),
                channel_binding: imp.binding_row.is_active(),
            },
        }
    }

    fn shows_server_name(&self) -> bool {
        let entry = self.current_entry();
        driver_shows_server_name(entry.as_ref().map(DriverEntry::capabilities), self.route())
    }

    fn route(&self) -> TransportClass {
        if self.socket_host() {
            TransportClass::LocalSocket
        } else if self.imp().ssh_section.is_enabled() {
            TransportClass::SshForward
        } else {
            TransportClass::DirectTcp
        }
    }

    // The Host row holds a socket's path for an engine that reads one, as libpq takes a folder there.
    fn socket_host(&self) -> bool {
        self.current_socket().is_some() && is_local_socket_host(self.imp().host_row.text().trim())
    }

    fn socket_without_tls(&self) -> bool {
        self.socket_host() && !self.current_socket().is_some_and(|socket| socket.takes_tls())
    }

    fn current_socket(&self) -> Option<LocalSocket> {
        let entry = self.current_entry()?;
        entry.capabilities().local_socket()
    }

    fn switch_driver(&self) {
        let imp = self.imp();
        let index = imp.driver_row.selected() as usize;
        let Some(entry) = self.entry_at(index) else {
            return;
        };
        let mut form = self.form();
        let socket_before = imp.shown_socket.get();
        let socket_after = entry.capabilities().local_socket();
        form.switch_driver(&entry.id, entry.capabilities());
        // A folder is not a socket file, and an engine without sockets takes a host name.
        let moved = socket_before.is_some() && socket_before != socket_after;
        if moved {
            form.host = match socket_after {
                Some(socket) => socket
                    .defaults()
                    .first()
                    .map(|path| (*path).to_owned())
                    .unwrap_or_default(),
                None => imp.other_host.take(),
            };
            // The engine takes a network host, so the TLS it had over the network comes back too.
            if socket_after.is_none() {
                let caps = entry.capabilities();
                form.tls = imp
                    .network_tls
                    .take()
                    .unwrap_or_else(|| TlsFormState::new(caps.new_connection_tls(form.port, &form.options)));
                form.follow_tls_default(caps);
            }
        }
        self.show_driver(index, &form);
        if moved && socket_after.is_some() {
            self.look_up_default_socket();
        }
        self.clear_test_error();
        self.recheck_files();
        self.refresh();
    }

    /// Show the rows `index`'s driver uses, filled from `form`.
    fn show_driver(&self, index: usize, form: &ConnectForm) {
        let imp = self.imp();
        let Some(entry) = self.entry_at(index) else {
            return;
        };
        let caps = entry.capabilities();
        let file_based = caps.is_file_based();
        imp.updating.set(true);
        if imp.name_row.text() != form.name {
            imp.name_row.set_text(&form.name);
        }
        imp.host_row.set_text(&form.host);
        imp.port_row.set_value(f64::from(form.port));
        imp.port_edited.set(form.port_edited);
        imp.database_row.set_text(&form.database);
        imp.username_row.set_text(&form.username);
        imp.seed_list_row.set_active(form.options.dns_seed_list);
        imp.replica_set_row
            .set_text(form.options.replica_set.as_deref().unwrap_or_default());
        imp.more_hosts_row.set_text(&form.options.more_hosts.join(", "));
        imp.binding_row.set_active(form.options.channel_binding);
        imp.file_access_row.set_active(form.allows_file_access);
        imp.auth_database_row
            .set_text(form.options.auth_database.as_deref().unwrap_or_default());
        if imp.password_row.text() != secrecy::ExposeSecret::expose_secret(&form.password) {
            imp.password_row
                .set_text(secrecy::ExposeSecret::expose_secret(&form.password));
        }
        let level = SafeModeLevel::ENFORCED
            .iter()
            .position(|level| *level == form.safe_mode)
            .unwrap_or_default();
        imp.safe_mode_row.set_selected(level as u32);
        let access = ExternalAccess::ALL
            .iter()
            .position(|access| *access == form.external_access)
            .unwrap_or_default();
        imp.external_access_row.set_selected(access as u32);
        let policy = crate::ui::ai_policy::OFFERED
            .iter()
            .position(|policy| *policy == form.ai_policy)
            .unwrap_or_default();
        imp.ai_policy_row.set_selected(policy as u32);
        imp.query_timeout_row
            .set_enable_expansion(form.query_timeout_secs.is_some());
        if let Some(seconds) = form.query_timeout_secs {
            imp.query_timeout_seconds_row.set_value(f64::from(seconds));
        }
        if form.file.is_some() || imp.file_row.endpoint().is_some() {
            imp.file_row.set_endpoint(form.file.clone());
        }
        self.follow_file();
        if let Some(ssh) = &form.ssh {
            imp.ssh_section.set_state(Some(ssh));
        }

        let modes: Vec<AuthMode> = caps.auth_modes.to_vec();
        let labels: Vec<String> = modes.iter().map(|mode| auth_mode_label(*mode)).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        imp.auth_mode_names.splice(0, imp.auth_mode_names.n_items(), &labels);
        let selected = modes.iter().position(|mode| *mode == form.auth).unwrap_or(0);
        imp.auth_mode_row.set_selected(selected as u32);
        imp.auth_modes.replace(modes);
        imp.updating.set(false);

        imp.host_row.set_visible(!file_based);
        imp.port_row.set_visible(!file_based);
        imp.database_row.set_visible(!file_based);
        imp.database_row
            .set_title(&match (caps.is_key_value(), caps.database_required) {
                (true, _) => crate::i18n::gettext("Database number (optional)"),
                (false, true) => crate::i18n::gettext("Database"),
                (false, false) => crate::i18n::gettext("Database (optional)"),
            });
        imp.username_row.set_title(&if caps.username_required {
            crate::i18n::gettext("Username")
        } else {
            crate::i18n::gettext("Username (optional)")
        });
        imp.seed_list_row
            .set_visible(!file_based && caps.offers(NetworkOption::DnsSeedList));
        imp.file_row.set_visible(file_based);
        imp.file_access_row
            .set_visible(file_based && tablepro_storage::offers_file_access(&entry.id));
        imp.file_row.set_files(DatabaseFiles::of(entry.driver.as_ref()));
        imp.auth_group.set_visible(!file_based && !caps.auth_modes.is_empty());
        imp.ssh_section.set_visible(!file_based);
        let tls = if file_based { None } else { caps.tls.as_ref() };
        imp.tls_section.apply(tls, self.route(), &form.tls);
        self.show_safe_mode_subtitle();
        self.show_external_access_subtitle();
        self.show_ai_policy_subtitle();
        self.show_auth_rows();
        self.show_seed_list_rows();
        self.show_socket_rows();
        self.show_driver_title(&entry.display_name);
    }

    fn show_driver_title(&self, display_name: &str) {
        let imp = self.imp();
        let title = if imp.mode.borrow().editing().is_some() {
            crate::i18n::gettext("Edit Connection")
        } else {
            crate::i18n::gettext_f("Connect to {name}", &[("name", display_name)])
        };
        self.set_title(&title);
        imp.main_page.set_title(&title);
        self.update_nav_summaries();
    }

    fn show_safe_mode_subtitle(&self) {
        let entry = self.current_entry();
        let caps = entry.as_ref().map_or(&NO_DRIVER, DriverEntry::capabilities);
        let engine = entry.as_ref().map_or_else(
            || crate::i18n::gettext("this database"),
            |entry| entry.display_name.clone(),
        );
        self.imp()
            .safe_mode_row
            .set_subtitle(&crate::ui::safe_mode::subtitle(self.form().safe_mode, caps, &engine));
    }

    fn show_external_access_subtitle(&self) {
        self.imp()
            .external_access_row
            .set_subtitle(&crate::ui::external_access::subtitle(self.form().external_access));
    }

    fn show_ai_policy_subtitle(&self) {
        self.imp()
            .ai_policy_row
            .set_subtitle(&crate::ui::ai_policy::subtitle(self.form().ai_policy));
    }

    fn show_auth_rows(&self) {
        let imp = self.imp();
        imp.auth_mode_row.set_visible(imp.auth_modes.borrow().len() > 1);
        let password = self.form().auth == AuthMode::Password;
        imp.username_row.set_visible(password);
        imp.password_row.set_visible(password);
        imp.remember_row.set_visible(password);
        let entry = self.current_entry();
        let caps = entry.as_ref().map_or(&NO_DRIVER, DriverEntry::capabilities);
        imp.auth_database_row
            .set_visible(password && caps.offers(NetworkOption::AuthDatabase));
        imp.binding_row
            .set_visible(password && caps.offers(NetworkOption::ChannelBinding));
    }

    /// A seed list's SRV records give the ports, so the port row goes
    /// while the list is on.
    fn show_seed_list_rows(&self) {
        let imp = self.imp();
        let entry = self.current_entry();
        let caps = entry.as_ref().map_or(&NO_DRIVER, DriverEntry::capabilities);
        let seed_list = imp.seed_list_row.is_visible() && imp.seed_list_row.is_active();
        // A socket file is the whole address; a folder takes the port to name the file in it.
        let socket_file = self.socket_host() && self.current_socket().is_some_and(|socket| !socket.reads_port());
        imp.port_row
            .set_visible(!caps.is_file_based() && !seed_list && !socket_file);
        let host_list = !caps.is_file_based() && caps.offers(NetworkOption::HostList);
        imp.replica_set_row.set_visible(host_list);
        imp.more_hosts_row.set_visible(host_list && !seed_list);
    }

    /// The Unix Socket switch follows the Host row: a path there is a
    /// socket. A socket takes no tunnel and no TLS.
    fn show_socket_rows(&self) {
        let imp = self.imp();
        let entry = self.current_entry();
        let caps = entry.as_ref().map_or(&NO_DRIVER, DriverEntry::capabilities);
        let socket = self.current_socket();
        let on = self.socket_host();
        imp.shown_socket.set(socket.filter(|_| on));
        imp.socket_row.set_visible(!caps.is_file_based() && socket.is_some());
        if imp.socket_row.is_active() != on {
            imp.updating.set(true);
            imp.socket_row.set_active(on);
            imp.updating.set(false);
        }
        imp.host_row.set_title(&match socket.filter(|_| on) {
            Some(LocalSocket::Folder { .. }) => crate::i18n::gettext("Socket folder"),
            Some(LocalSocket::File { .. }) => crate::i18n::gettext("Socket file"),
            None => crate::i18n::gettext("Host"),
        });
        imp.ssh_section.set_visible(!caps.is_file_based() && !on);
        if on && !socket.is_some_and(|socket| socket.takes_tls()) {
            imp.tls_section.set_visible(false);
        } else if !caps.is_file_based() && caps.tls.is_some() && !imp.tls_section.is_visible() {
            imp.tls_section
                .apply(caps.tls.as_ref(), self.route(), &imp.tls_section.form_state());
        }
        imp.tls_section.set_route(self.route());
        let network_shown = !caps.is_file_based() && !self.socket_without_tls();
        imp.network_nav_row.set_visible(network_shown);
        if !network_shown && self.visible_page_tag().as_deref() == Some("network") {
            imp.navigation.pop_to_tag("main");
        }
        self.show_seed_list_rows();
    }

    /// A seed list or a port that serves only TLS starts TLS on, so the
    /// mode moves with them until the user picks one.
    fn follow_tls_default(&self) {
        let Some(entry) = self.current_entry() else {
            return;
        };
        let caps = entry.capabilities();
        let mut form = self.form();
        let before = form.tls.mode;
        form.follow_tls_default(caps);
        if form.tls.mode != before {
            self.imp().tls_section.apply(caps.tls.as_ref(), self.route(), &form.tls);
            self.recheck_files();
        }
    }

    /// The TLS settings the request would carry, for the file check.
    fn tls_config(&self) -> TlsConfig {
        let Some(entry) = self.current_entry() else {
            return TlsConfig::disabled();
        };
        match entry.capabilities().tls.as_ref() {
            Some(caps) if !entry.capabilities().is_file_based() && !self.socket_without_tls() => {
                self.imp().tls_section.form_state().config(caps, self.route())
            }
            _ => TlsConfig::disabled(),
        }
    }

    /// Read the chosen certificate files on the blocking pool. Connect
    /// waits for the answer, and only the newest check counts.
    fn recheck_files(&self) {
        let imp = self.imp();
        let config = self.tls_config();
        if imp.pem_checked.borrow().as_ref() == Some(&config) {
            return;
        }
        imp.pem_checked.replace(Some(config.clone()));
        if !PemValidation::needs_check(&config) {
            imp.pem.clear();
            return;
        }
        let Some(services) = self.services() else {
            return;
        };
        let ticket = imp.pem.begin();
        let fallback_path = config
            .ca_file
            .clone()
            .or_else(|| {
                config
                    .client_identity
                    .as_ref()
                    .map(|identity| identity.certificate.clone())
            })
            .unwrap_or_default();
        let check = services
            .tasks
            .spawn_blocking_task(move || tablepro_net::tls::check_pem_files(&config));
        let weak = self.downgrade();
        glib::spawn_future_local(async move {
            let result = check.await.unwrap_or_else(|failure| {
                tracing::warn!(%failure, "the certificate check did not finish");
                Err(ConfigError::CaFile {
                    path: fallback_path,
                    problem: tablepro_core::CertificateFileProblem::Unreadable {
                        kind: std::io::ErrorKind::Other,
                    },
                })
            });
            if let Some(dialog) = weak.upgrade()
                && dialog.imp().pem.finish(ticket, result)
            {
                dialog.refresh();
            }
        });
    }

    /// Paint the rows, and allow Connect only on a form that would work.
    /// Access is given to one file: there is none to give before a file is chosen, and another file starts without.
    fn follow_file(&self) {
        let imp = self.imp();
        let file = imp.file_row.endpoint().map(|endpoint| endpoint.path().to_path_buf());
        imp.file_access_row.set_sensitive(file.is_some());
        // By the bytes, as the save compares them: `Path` equality reads `/srv/./a.duckdb` as `/srv/a.duckdb`.
        let bytes = |path: Option<&std::path::Path>| path.map(std::path::Path::as_os_str).map(ToOwned::to_owned);
        let is_another = bytes(imp.access_file.borrow().as_deref()) != bytes(file.as_deref());
        imp.access_file.replace(file);
        if is_another && !imp.updating.get() {
            imp.file_access_row.set_active(false);
        }
    }

    fn refresh(&self) {
        let imp = self.imp();
        if imp.updating.get() {
            return;
        }
        let Some(entry) = self.current_entry() else {
            imp.connect_button.set_sensitive(false);
            imp.test_button.set_sensitive(false);
            return;
        };
        let errors = self.form().validate(entry.capabilities()).err().unwrap_or_default();
        let shown = |field| errors.shown_on(field).map(|problem| problem.message.as_str());
        show_problem(&*imp.host_row, shown(FormField::Host));
        show_problem(&*imp.port_row, shown(FormField::Port));
        show_problem(&*imp.database_row, shown(FormField::Database));
        show_problem(&*imp.file_row, shown(FormField::File));
        show_problem(&*imp.auth_mode_row, shown(FormField::AuthMode));
        show_problem(&*imp.username_row, shown(FormField::Username));
        show_problem(&*imp.seed_list_row, shown(FormField::DnsSeedList));
        show_problem(&*imp.more_hosts_row, shown(FormField::MoreHosts));
        show_problem(&*imp.auth_database_row, shown(FormField::AuthDatabase));
        let pem = imp.pem.state();
        let file_problem = match &pem {
            PemState::Invalid(error) => Some(error),
            PemState::Valid | PemState::Pending => None,
        };
        imp.tls_section.show_problems(&errors, file_problem);
        imp.ssh_section.show_problems(&errors);

        let blocker = match (&pem, errors.message()) {
            _ if imp.creating_tag.get() => Some(creating_tag_text()),
            (_, Some(message)) => Some(message.to_owned()),
            (PemState::Invalid(error), None) => Some(crate::ui::error_text::config_message(error)),
            (PemState::Pending, None) => Some(crate::i18n::gettext("Checking the certificate files…")),
            (PemState::Valid, None) => None,
        };
        imp.connect_button.set_sensitive(blocker.is_none() && !imp.saving.get());
        imp.connect_button.set_tooltip_text(blocker.as_deref());
        imp.test_button.set_sensitive(blocker.is_none() || imp.testing.get());
        self.update_nav_summaries();
    }

    /// The form, checked, or the reason it cannot be used yet.
    fn checked_form(&self) -> Result<CheckedForm, String> {
        // A tag made from the dialog is ticked once it exists; a save
        // before then would leave it off.
        if self.imp().creating_tag.get() {
            return Err(creating_tag_text());
        }
        let entry = self
            .current_entry()
            .ok_or_else(|| crate::i18n::gettext("No driver selected"))?;
        let form = self.form();
        let valid = form
            .validate(entry.capabilities())
            .map_err(|errors| errors.message().unwrap_or_default().to_owned())?;
        match self.imp().pem.state() {
            PemState::Valid => {}
            PemState::Pending => return Err(crate::i18n::gettext("Checking the certificate files…")),
            PemState::Invalid(error) => return Err(crate::ui::error_text::config_message(&error)),
        }
        Ok(CheckedForm { entry, form, valid })
    }

    /// Everything a Connect or a Test sends, or the reason there is
    /// nothing to send yet.
    fn build_submission(&self) -> Result<ConnectSubmission, String> {
        let CheckedForm { entry, form, valid } = self.checked_form()?;
        let caps = entry.capabilities();
        let saved_connections = self
            .services()
            .map(|services| services.saved_connections.clone())
            .unwrap_or_else(|| Arc::from(Vec::new()));
        // Only the entry the dialog was reopened on is written over. One
        // that merely reaches the same database may differ in its name
        // or its read-only switch, and New Connection must not undo them.
        let reopened = self.imp().prefill_id.get();
        let existing = saved_connections
            .iter()
            .find(|saved| Some(saved.id) == reopened && saved.driver_id == entry.id);
        let id = existing.map_or_else(Uuid::new_v4, |saved| saved.id);
        let mut connection = form.submitted_connection(caps, &valid, id, existing);
        if existing.is_none() {
            connection.project_id = self.services().and_then(|services| services.new_project);
        }
        let stored = existing.and_then(|existing| self.stored(existing.id));
        let request = connect_request(&entry, &form, &valid, &connection, existing, stored.as_ref())?;
        let pending_save = PendingSave {
            secrets: form.secrets_to_store(&valid, &connection),
            forget: form.secrets_to_forget(&valid),
            file: form.file_edit(&valid, existing),
            connection,
            is_new: existing.is_none(),
        };
        Ok(ConnectSubmission { request, pending_save })
    }

    /// The saved connection an Edit's form describes, under its own id,
    /// and what saving it does to each secret.
    fn edited(&self, original: &SavedConnection, checked: &CheckedForm) -> (SavedConnection, SecretChanges) {
        let CheckedForm { entry, form, valid } = checked;
        let original_caps = self
            .imp()
            .drivers
            .borrow()
            .iter()
            .find(|candidate| candidate.id == original.driver_id)
            .map_or(&NO_DRIVER, DriverEntry::capabilities);
        let changes = form.secret_changes(original, original_caps, valid);
        let mut connection = form.saved_connection(entry.capabilities(), valid, original.id, Some(original));
        changes.settle_passphrase(&mut connection, original);
        (connection, changes)
    }

    /// Hand the window what to connect to, and close. The window shows
    /// the connect and saves the entry once it works. An Edit saves
    /// instead, and closes once the save lands.
    fn submit(&self) {
        if let Some(original) = self.editing() {
            self.save_edit(&original);
            return;
        }
        match self.build_submission() {
            Ok(submission) => {
                self.stop_test();
                self.emit_by_name::<()>("submitted", &[&submission]);
                self.close();
            }
            Err(message) => self.show_toast(&message),
        }
    }

    /// Write an Edit, secrets first, and close once it lands. A failure
    /// keeps the dialog open with what the user typed, to try again.
    fn save_edit(&self, original: &SavedConnection) {
        let imp = self.imp();
        if imp.saving.get() {
            return;
        }
        let checked = match self.checked_form() {
            Ok(checked) => checked,
            Err(message) => {
                self.show_toast(&message);
                return;
            }
        };
        let Some(services) = self.services() else {
            return;
        };
        let (connection, changes) = self.edited(original, &checked);
        let file = checked.form.file_edit(&checked.valid, Some(original));
        self.stop_test();
        imp.saving.set(true);
        self.refresh();
        let editor = services.editor.clone();
        let hold = services.hold.acquire();
        let weak = self.downgrade();
        crate::runtime::spawn_and_deliver(
            &services.tasks,
            async move { editor.update(connection, file, changes).await },
            move |outcome| {
                drop(hold);
                let Some(dialog) = weak.upgrade() else {
                    return;
                };
                dialog.imp().saving.set(false);
                dialog.refresh();
                match outcome {
                    Ok(Ok(saved)) => {
                        dialog.emit_by_name::<()>("saved", &[&saved.id.to_string()]);
                        if !dialog.imp().has_closed.get() {
                            dialog.close();
                        }
                    }
                    Ok(Err(error)) => {
                        tracing::warn!(%error, "could not save the edited connection");
                        dialog.show_toast(&crate::ui::error_text::saved_connection_error_message(&error));
                    }
                    Err(failure) => dialog.show_toast(&crate::ui::error_text::task_failure_message(&failure)),
                }
            },
        );
    }

    /// What a Test connects with: the request, and for an Edit, where
    /// the secrets its empty rows keep are read from.
    fn test_request(&self) -> Result<(ConnectRequest, Option<Arc<dyn CredentialSource>>), String> {
        let Some(original) = self.editing() else {
            return self.build_submission().map(|submission| (submission.request, None));
        };
        let checked = self.checked_form()?;
        let (connection, _) = self.edited(&original, &checked);
        let stored = self.stored(original.id);
        let request = connect_request(
            &checked.entry,
            &checked.form,
            &checked.valid,
            &connection,
            Some(&original),
            stored.as_ref(),
        )?;
        let typed = checked.form.typed_secrets(&checked.valid);
        let kept = self
            .services()
            .map(|services| services.credentials.for_connection(Some(&connection), &typed));
        Ok((request, kept))
    }

    fn toggle_test(&self) {
        if self.imp().testing.get() {
            self.stop_test();
            return;
        }
        self.clear_test_error();
        let (request, kept) = match self.test_request() {
            Ok(test) => test,
            Err(message) => {
                self.show_test_failure(&message, None, None);
                return;
            }
        };
        let Some(services) = self.services() else {
            return;
        };
        let imp = self.imp();
        let ticket = imp.tests.begin();
        let generation = ticket.generation();
        imp.testing.set(true);
        imp.test_button.set_label(&crate::i18n::gettext("St_op"));
        imp.test_button
            .set_tooltip_text(Some(&crate::i18n::gettext("Stop the Test")));
        self.refresh();

        // A test entry is never saved, so it gets an id of its own.
        let mut request = request;
        request.metadata.id = Uuid::new_v4();
        // A test of a new file makes it, so Connect then opens that file rather than refusing it.
        let made = match &request.target {
            RequestTarget::File(file) if file.mode() != FileOpenMode::OpenExisting => Some(file.clone()),
            _ => None,
        };
        let connector = services.connector.clone();
        let interaction = services.interaction.clone();
        let cancel = ticket.cancel().clone();
        // Closing happens in the same task, so a connect that finishes
        // after the user stopped waiting is still closed.
        let work = async move {
            let request = match kept {
                Some(source) => {
                    let refreshing = source.refresh(request, interaction.clone(), CredentialDemand::default());
                    cancel
                        .run_until_cancelled(refreshing)
                        .await
                        .ok_or(ConnectError::Cancelled)??
                        .request
                }
                None => request,
            };
            let pending = connector.establish(request, interaction, cancel).await?;
            let report = pending.discard().await;
            tracing::debug!(?report, "closed the test connection");
            Ok::<(), ConnectError>(())
        };
        let weak = self.downgrade();
        crate::runtime::spawn_and_deliver(&services.tasks, work, move |outcome| {
            let Some(dialog) = weak.upgrade() else {
                return;
            };
            let imp = dialog.imp();
            if !imp.testing.get() || !imp.tests.accepts(generation) {
                return;
            }
            dialog.stop_test();
            match outcome {
                Ok(Ok(())) => {
                    if let Some(made) = made
                        && let Some(file) = imp.file_row.endpoint()
                        && (file.path(), file.mode()) == (made.path(), made.mode())
                    {
                        imp.file_row.set_endpoint(Some(file.for_reopen()));
                    }
                    dialog.clear_test_error();
                    dialog.show_toast(&crate::i18n::gettext("Connection works"));
                }
                Ok(Err(ConnectError::Cancelled)) => {}
                Ok(Err(error)) => {
                    let message = crate::ui::error_text::connect_error_message(&error);
                    let detail = test_error_detail(&error, &message);
                    let remedy = crate::ui::error_text::connect_remedy(&error, dialog.shows_server_name());
                    dialog.show_test_failure(&message, detail.as_deref(), remedy);
                }
                Err(failure) => {
                    let message = crate::ui::error_text::task_failure_message(&failure);
                    dialog.show_test_failure(&message, None, None);
                }
            }
        });
    }

    fn stop_test(&self) {
        let imp = self.imp();
        imp.tests.cancel();
        if !imp.testing.replace(false) {
            return;
        }
        imp.test_button.set_label(&crate::i18n::gettext("_Test"));
        imp.test_button
            .set_tooltip_text(Some(&crate::i18n::gettext("Connect Once to Check the Settings")));
        self.refresh();
    }

    fn show_test_failure(&self, message: &str, detail: Option<&str>, remedy: Option<TlsRemedy>) {
        let imp = self.imp();
        imp.test_error_row.set_subtitle(message);
        let full = match detail {
            Some(detail) if !detail.trim().is_empty() && !message.contains(detail.trim()) => {
                format!("{message}\n\n{detail}")
            }
            _ => message.to_owned(),
        };
        imp.test_error_details_label.set_label(&full);
        imp.test_error_details_button.set_active(false);
        imp.test_error_details_revealer.set_reveal_child(false);
        imp.test_error_remedy.set(remedy);
        match remedy {
            Some(remedy) => {
                imp.test_error_remedy_button.set_label(&remedy.label());
                imp.test_error_remedy_button.set_visible(true);
            }
            None => imp.test_error_remedy_button.set_visible(false),
        }
        imp.test_error_group.set_visible(true);
        crate::ui::a11y::announce(
            &*imp.test_error_row,
            message,
            gtk4::AccessibleAnnouncementPriority::Medium,
        );
    }

    fn clear_test_error(&self) {
        let imp = self.imp();
        if !imp.test_error_group.is_visible() {
            return;
        }
        imp.test_error_group.set_visible(false);
        imp.test_error_row.set_subtitle("");
        imp.test_error_details_label.set_label("");
        imp.test_error_details_button.set_active(false);
        imp.test_error_details_revealer.set_reveal_child(false);
        imp.test_error_remedy_button.set_visible(false);
        imp.test_error_remedy.set(None);
    }

    fn show_toast(&self, message: &str) {
        let toast = crate::ui::plain_toast(message);
        #[cfg(test)]
        self.imp().toasts.borrow_mut().push(message.to_owned());
        self.imp().toast_overlay.add_toast(toast);
    }
}

/// What a connect to `connection`, as the form describes it, sends.
/// The form was filled from `filled_from`; `stored` is that entry as
/// the list holds it now.
fn connect_request(
    entry: &DriverEntry,
    form: &ConnectForm,
    valid: &ValidatedForm,
    connection: &SavedConnection,
    filled_from: Option<&SavedConnection>,
    stored: Option<&SavedConnection>,
) -> Result<ConnectRequest, String> {
    let file = form.file_edit(valid, filled_from);
    let refused = |error| {
        crate::ui::error_text::saved_connection_error_message(
            &crate::services::saved_connection_error::SavedConnectionError::Storage(error),
        )
    };
    // The entry a save would write, so a test refuses what the save refuses and answers for the file and the tunnel
    // the save keeps, also after a sync since the form was filled changed them or the engine.
    let saved = match stored {
        Some(stored) => stored.with_form(connection.clone(), file.clone()).map_err(refused)?,
        None => connection.clone(),
    };
    // A form left on its file tests that one, while a save keeps the file a sync moved the entry to since.
    if file.as_ref().is_some_and(|edit| saved.database != edit.file) {
        return Err(refused(tablepro_storage::StorageError::ConnectionFileMoved {
            id: saved.id,
        }));
    }
    // As a saved connect refuses them: the local path of the same name would open another database, with its access.
    if saved.opens_file_on_ssh_host() {
        return Err(crate::ui::error_text::config_message(&ConfigError::RemoteFileOverSsh));
    }
    if saved.opens_elsewhere() {
        return Err(crate::ui::error_text::config_message(&ConfigError::DuckDbNotAFile));
    }
    // Access a sync took away since the form was filled stays off, as the save keeps it.
    let target = match &valid.target {
        RequestTarget::File(endpoint) if endpoint.allows_file_access() && !saved.allows_file_access() => {
            RequestTarget::File(endpoint.clone().allowing_file_access(false))
        }
        target => target.clone(),
    };
    Ok(ConnectRequest {
        connect_timeout: connection.connect_timeout(),
        metadata: ConnectionMetadata {
            id: connection.id,
            name: connection.name.clone(),
            driver_id: entry.id.clone(),
        },
        driver: entry.driver.clone(),
        target,
        workspace_settings: WorkspaceSettings::workspace(form.safe_mode.blocks_writes())
            .with_editor_timeout(QueryTimeout::from_seconds(form.query_timeout_secs)),
        safe_mode: form.safe_mode,
    })
}

/// The row that fixes a TLS failure.
pub fn remedy_field(remedy: TlsRemedy) -> FormField {
    match remedy {
        TlsRemedy::ChooseCaCertificate => FormField::CaFile,
        TlsRemedy::SetServerName => FormField::ServerName,
        TlsRemedy::ChangeEncryption => FormField::Encryption,
    }
}

/// Capabilities for a registry with no drivers at all, so the form
/// still has something to read.
static NO_DRIVER: DriverCapabilities = DriverCapabilities {
    data_model: tablepro_core::DataModel::Relational,
    endpoint: tablepro_core::EndpointKind::File(tablepro_core::FileFormat {
        signature: tablepro_core::FileSignature { offset: 0, bytes: &[] },
        suffixes: &[],
        mime_types: &[],
        empty_file_is_database: false,
    }),
    auth_modes: &[],
    username_required: true,
    tls: None,
    read_only: tablepro_core::ReadOnlyEnforcement::LoginPrivileges,
    dml_writes: tablepro_core::WriteAtomicity::Transactional,
    ddl_writes: tablepro_core::WriteAtomicity::Transactional,
    script_execution: tablepro_core::ScriptExecution::SingleStatement,
    commit_resolution: tablepro_core::CommitResolutionSupport::Unavailable,
    row_count_estimate: tablepro_core::EstimateQuality::Unavailable,
    object_kinds: &[],
    database_required: false,
    network_options: &[],
    statement_stop: tablepro_core::StatementStop::Server,
};

fn creating_tag_text() -> String {
    crate::i18n::gettext("Creating the tag…")
}

fn network_engine_subtitle(caps: &DriverCapabilities) -> String {
    match caps.default_port() {
        Some(port) => crate::i18n::gettext_f("Default port {port}", &[("port", &port.to_string())]),
        None => crate::i18n::gettext("Network server"),
    }
}

fn test_error_detail(error: &ConnectError, message: &str) -> Option<String> {
    match error {
        ConnectError::Driver(DriverError::Tls { detail, .. })
            if !detail.trim().is_empty() && !message.contains(detail.trim()) =>
        {
            Some(detail.trim().to_owned())
        }
        _ => None,
    }
}

fn auth_mode_label(mode: AuthMode) -> String {
    match mode {
        AuthMode::Password => crate::i18n::gettext("Password"),
        AuthMode::Kerberos => crate::i18n::gettext("Windows (Kerberos)"),
    }
}

/// Where the remembered driver sits in the sorted list, falling back to
/// PostgreSQL and then to whatever is first, so an uninstalled driver
/// id in the settings never opens an empty dialog.
fn driver_index(drivers: &[DriverEntry], remembered: &str) -> usize {
    drivers
        .iter()
        .position(|entry| entry.id == remembered)
        .or_else(|| drivers.iter().position(|entry| entry.id == "postgres"))
        .unwrap_or(0)
}
