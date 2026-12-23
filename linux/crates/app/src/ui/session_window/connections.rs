//! The saved connections a window's picker lists, and the connect
//! dialog that adds to them.

use gtk4 as gtk;
use gtk4::subclass::prelude::*;
use gtk4::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;

use tablepro_core::connection_url::ConnectionUrl;
use tablepro_core::{FileEndpoint, SafeModeLevel};
use tablepro_session::connect::StoreConnectionWrites;
use tablepro_session::{ConnectSource, PendingSave, RequestTarget, SessionKey};
use tablepro_storage::{
    ConnectionColor, ConnectionGroupName, ConnectionListState, ConnectionProjectName, ConnectionTag, ConnectionTagName,
    CredentialDemand, SavedConnection, SavedSshConfig, offers_file_access,
};
use uuid::Uuid;

use super::{LibraryEdit, SessionWindow, SessionWindowInput};
use crate::runtime::{DeliverInput, InputSender};
use crate::services::connection_deletion::DeletionOptions;
use crate::services::deletion_error::DeletionError;
use crate::services::library_outline::{LibraryItem, LibraryMove};
use crate::services::saved_connection_editor::GroupChoice;
use crate::services::saved_connection_error::SavedConnectionError;
use crate::services::secret_save_report::SecretSaveOutcome;
use crate::services::setup_guide::{ImportSource, SetupEnding, handoff};
use crate::ui::connect_dialog::{ConnectDialog, ConnectDialogInit, ConnectDialogMode, ConnectPrefill, FormField};
use crate::ui::delete_connection_dialog::{self, DeleteConnectionDialog};
use crate::ui::file_read::{FileReadError, read_capped_file};
use crate::ui::ssh_inputs::SshEnvironment;
use crate::ui::workspace::WorkspaceInput;
use crate::workspace::CloseDecision;

/// The password the user typed, so editing after a failure does not
/// make them type it again. It stays in memory.
fn typed_password(target: &RequestTarget) -> Option<secrecy::SecretString> {
    match target {
        RequestTarget::Network {
            credentials: tablepro_core::Credentials::Password { password, .. },
            ..
        } => Some(password.clone()),
        _ => None,
    }
}

/// What the connect dialog reopens on after a connect from it failed:
/// the connection as it was submitted, with the password typed for it.
pub(super) fn prefill_for(source: &ConnectSource) -> Option<ConnectPrefill> {
    match source {
        ConnectSource::Intent(intent) => intent.pending_save.as_ref().map(|save| ConnectPrefill {
            connection: save.connection.clone(),
            password: typed_password(&intent.request.target),
        }),
        ConnectSource::Saved(_) | ConnectSource::File(_) => None,
    }
}

impl SessionWindow {
    /// Show the connect dialog over this window for `mode`, filled from
    /// `prefill` when a connect from it failed, with the focus on
    /// `focus`. It opens once the user's SSH keys are looked for, which
    /// reads the disk and so runs off the GTK thread.
    pub(super) fn present_connect_dialog(
        &self,
        mode: ConnectDialogMode,
        prefill: Option<ConnectPrefill>,
        focus: Option<FormField>,
    ) {
        self.present_dialog(mode, prefill, focus, None);
    }

    pub(super) fn on_connect_from_link(&self, url: Box<ConnectionUrl>) {
        self.imp().link_queued.set(false);
        self.present_dialog(ConnectDialogMode::Create, None, None, Some(url));
    }

    fn present_dialog(
        &self,
        mode: ConnectDialogMode,
        prefill: Option<ConnectPrefill>,
        focus: Option<FormField>,
        link: Option<Box<ConnectionUrl>>,
    ) {
        let Some(state) = self.state() else {
            return;
        };
        // A second request while the first waits would stack two dialogs.
        if self.imp().dialog_opening.replace(true) {
            return;
        }
        let detecting = state
            .services
            .tasks
            .spawn_blocking_task(SshEnvironment::detect_blocking);
        let window = self.downgrade();
        glib::spawn_future_local(async move {
            let environment = detecting.await.unwrap_or_else(|failure| {
                tracing::warn!(%failure, "could not look for SSH keys");
                SshEnvironment::default()
            });
            if let Some(window) = window.upgrade() {
                window.imp().dialog_opening.set(false);
                window.show_connect_dialog(mode, prefill, focus, link, environment);
            }
        });
    }

    fn show_connect_dialog(
        &self,
        mode: ConnectDialogMode,
        prefill: Option<ConnectPrefill>,
        focus: Option<FormField>,
        link: Option<Box<ConnectionUrl>>,
        ssh: SshEnvironment,
    ) {
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        if self.imp().shut_down.get() {
            return;
        }
        let context = &state.context;
        let mut groups: Vec<(Uuid, String)> = state
            .services
            .saved_connections
            .outline()
            .groups()
            .into_iter()
            .map(|(id, label, _)| (id, label))
            .collect();
        if let ConnectDialogMode::Edit(saved) = &mode
            && let Some(group_id) = saved.group_id
            && !groups.iter().any(|(id, _)| *id == group_id)
        {
            let label = state.services.saved_connections.group_label(saved).or_else(|| {
                state
                    .services
                    .saved_connections
                    .group(group_id)
                    .map(|group| group.name.shown())
            });
            if let Some(label) = label {
                groups.push((group_id, label));
            }
        }
        let dialog = ConnectDialog::new(ConnectDialogInit {
            drivers: context.drivers.clone(),
            connector: context.connector.clone(),
            interaction: context.attended(),
            tasks: state.services.tasks.clone(),
            saved_connections: state.services.saved_connections.connections(),
            new_project: state
                .services
                .saved_connections
                .active_project()
                .map(|project| project.id),
            tags: state.services.saved_connections.tags(),
            groups: std::sync::Arc::from(groups),
            remembered_driver: state.services.settings.connect_dialog_driver(),
            ai_assistant: state.services.settings.ai_provider().is_some(),
            ssh_environment: ssh,
            prefill,
            mode,
            editor: state.services.saved_connection_editor.clone(),
            credentials: context.credentials.clone(),
            hold: state.services.hold(),
        });
        let submitted = input.clone();
        dialog.connect_submitted(move |_, submission| {
            submitted.deliver(SessionWindowInput::ConnectFromDialog(Box::new(submission)));
        });
        let saved = input.clone();
        dialog.connect_saved(move |_, id| saved.deliver(SessionWindowInput::ConnectionSaved(id)));
        dialog.connect_closed(move |_| input.deliver(SessionWindowInput::DialogClosed));
        dialog.present(Some(self));
        if let Some(url) = link {
            dialog.fill_from_link(*url);
        }
        if let Some(field) = focus {
            dialog.reveal_field(field);
        }
        self.imp().dialog.replace(Some(dialog));
    }

    /// Keep the dialog's edits to a connection open in another window,
    /// for its next connect. The keyring is written first, so a secret
    /// it refuses is reported rather than lost without a word.
    pub(super) fn persist_pending_save(&self, save: PendingSave) {
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        let asked_to_keep = save.secrets.len();
        let secrets = state.context.secrets.clone();
        let writes = StoreConnectionWrites::new(
            state.services.storage.connections().clone(),
            state.services.tasks.clone(),
        );
        crate::runtime::spawn_held(&state.services.tasks, &*state.services.hold(), async move {
            match tablepro_session::persist_pending_save(&*secrets, &writes, save).await {
                Ok(report) => {
                    if let Some(outcome) = SecretSaveOutcome::of_connection(asked_to_keep, &report.secret_failures) {
                        input.deliver(SessionWindowInput::SecretSave(outcome));
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "could not save the edited connection");
                    input.deliver(SessionWindowInput::ShowToast(crate::i18n::gettext_f(
                        "The connection could not be saved. {reason}",
                        &[(
                            "reason",
                            &crate::ui::error_text::saved_connection_error_message(&SavedConnectionError::Storage(
                                error,
                            )),
                        )],
                    )));
                }
            }
        });
    }

    /// Stamp the connection's last-opened time, which every picker sorts
    /// by once the store publishes the list with it.
    pub(super) fn touch_last_opened(&self, id: Uuid) {
        let Some(state) = self.state() else {
            return;
        };
        let connections = state.services.storage.connections().clone();
        let hold = state.services.hold().acquire();
        let touching = state
            .services
            .tasks
            .spawn_blocking_task(move || connections.touch_last_opened_blocking(id));
        glib::spawn_future_local(async move {
            match touching.await {
                Ok(Err(error)) => tracing::warn!(%error, "could not stamp the last-opened time"),
                Err(error) => tracing::warn!(%error, "the last-opened task failed"),
                Ok(Ok(())) => {}
            }
            drop(hold);
        });
    }

    /// Read the connection list, once per process: the store publishes
    /// it, and every picker follows the store from then on.
    pub(super) fn on_load_connections(&self) {
        let Some(state) = self.state() else {
            return;
        };
        let store = state.services.storage.connections().clone();
        let reading = state.services.tasks.spawn_blocking_task(move || store.load_blocking());
        glib::spawn_future_local(async move {
            match reading.await {
                Ok(Ok(_)) => {}
                Ok(Err(error)) => tracing::warn!(%error, "the saved connections could not be read"),
                Err(failure) => tracing::warn!(%failure, "the connections read task failed"),
            }
        });
    }

    /// `saved` as the connection list holds it now, or `None` once it is
    /// deleted. The list every window shares is read without touching
    /// the disk; before it is first read, `saved` is all there is.
    pub(super) fn saved_as_stored(&self, saved: &SavedConnection) -> Option<SavedConnection> {
        let Some(state) = self.state() else {
            return Some(saved.clone());
        };
        match state.services.storage.connections().snapshot().state {
            ConnectionListState::Ready(list) => list.connections.iter().find(|entry| entry.id == saved.id).cloned(),
            ConnectionListState::Loading | ConnectionListState::Unavailable(_) => Some(saved.clone()),
        }
    }

    fn saved_connection(&self, id: Uuid) -> Option<SavedConnection> {
        self.state()?.services.saved_connections.get(id)
    }

    /// The name a dialog or toast calls a saved connection by.
    fn connection_name(&self, id: Uuid) -> String {
        self.saved_connection(id).map_or_else(
            || crate::i18n::gettext("this connection"),
            |saved| tablepro_storage::shown_name(&saved.name),
        )
    }

    /// Ask before deleting: the delete takes the keyring secrets with it
    /// and has no undo, so it asks whatever the preferences say.
    pub(super) fn on_delete_connection(&self, id: Uuid) {
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        let name = self.connection_name(id);
        if self.offer_open_window(id, &name) {
            return;
        }
        let asking = DeleteConnectionDialog::new(&name);
        let history = state.services.history();
        let tasks = state.services.tasks.clone();
        let counting = asking.clone();
        glib::spawn_future_local(async move {
            let Some(store) = history.ready_store().await else {
                counting.show_history_unavailable();
                return;
            };
            match tasks
                .spawn_task(async move { store.count_for_connection(id).await })
                .await
            {
                Ok(Ok(count)) => counting.show_history_count(count),
                Ok(Err(error)) => tracing::warn!(%error, "could not count the connection's query history"),
                Err(failure) => tracing::warn!(%failure, "the query history count did not finish"),
            }
        });
        asking.connect_delete(move |options| input.deliver(SessionWindowInput::ConfirmDelete(id, options)));
        asking.dialog.present(Some(self));
    }

    /// A connection open in a window, or connecting in one, is not
    /// deleted from under it: the user is offered that window instead.
    /// True when it is open.
    fn offer_open_window(&self, id: Uuid, name: &str) -> bool {
        let Some(state) = self.state() else {
            return false;
        };
        let Some(owner) = state.context.sessions.window_for(&SessionKey::Saved(id)) else {
            return false;
        };
        let dialog = delete_connection_dialog::is_open_dialog(name);
        let host = state.host.clone();
        dialog.connect_response(Some(delete_connection_dialog::SHOW), move |_, _| {
            if !host.present_session(owner, &SessionKey::Saved(id)) {
                tracing::warn!(owner, "the window holding the connection is gone");
            }
        });
        dialog.present(Some(self));
        true
    }

    /// Delete a saved connection the user confirmed, under a hold so a
    /// quit right after it does not cut it off between the keyring and
    /// the list.
    ///
    /// The delete claims the connection's key until it ends, so a
    /// connect started meanwhile from a picker that still lists it is
    /// refused rather than given an entry whose tabs are being purged.
    pub(super) fn on_confirm_delete(&self, id: Uuid, options: DeletionOptions) {
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        let name = self.connection_name(id);
        // It may have been opened since the dialog asked.
        let Ok(claim) = state.context.sessions.claim(SessionKey::Saved(id), self.id()) else {
            self.offer_open_window(id, &name);
            return;
        };
        let services = state.services.clone();
        let hold = services.hold().acquire();
        glib::spawn_future_local(async move {
            let history = services.history().ready_store().await;
            let saved = services.history().ready_saved().await;
            match services.connection_deletion(history, saved).run(id, options).await {
                Ok(report) if report.is_complete() => {}
                Ok(report) => {
                    for failure in &report.purge_failures {
                        tracing::warn!(%failure, "kept something stored for a deleted connection");
                    }
                    if let Some(summary) = report.summary(&name) {
                        input.deliver(SessionWindowInput::ShowToast(summary));
                    }
                }
                Err(DeletionError::Secrets(error)) => {
                    tracing::warn!(%error, "could not delete the connection's secrets; keeping the entry");
                    input.deliver(SessionWindowInput::SecretDeleteFailed(id, options));
                }
                Err(error) => {
                    tracing::warn!(%error, "could not delete the connection");
                    input.deliver(SessionWindowInput::ShowToast(error.summary(&name)));
                }
            }
            drop(claim);
            drop(hold);
        });
    }

    /// Open the connect dialog on the saved connection `id` to change
    /// it, as the list holds it now, with the focus on `focus`.
    pub(super) fn on_edit_saved_connection(&self, id: Uuid, focus: Option<FormField>) {
        match self.saved_connection(id) {
            Some(saved) => self.present_connect_dialog(ConnectDialogMode::Edit(Box::new(saved)), None, focus),
            None => self.show_toast(&crate::i18n::gettext("The connection was deleted.")),
        }
    }

    pub(super) fn on_edit_assistant_setting(&self, key: SessionKey) {
        // Only a saved connection has the setting.
        if let SessionKey::Saved(id) | SessionKey::SavedIn { id, .. } = key {
            self.on_edit_saved_connection(id, Some(FormField::AiPolicy));
        }
    }

    /// An edit was saved. A connect that failed here tries again with
    /// it; a session open on the connection keeps what it connected
    /// with, since an edit never moves a live session to another server.
    pub(super) fn on_connection_saved(&self, id: Uuid) {
        let key = SessionKey::Saved(id);
        if self.with_failure(&key, |_, _| ()).is_some() {
            self.on_retry_connect(&key);
            return;
        }
        let Some(state) = self.state() else {
            return;
        };
        if state.context.sessions.window_for(&key).is_some() {
            self.show_toast(&crate::i18n::gettext("Changes apply the next time you connect"));
        }
    }

    /// Copy a saved connection so a second database on the same server
    /// does not have to be typed out again, then put the focus on the
    /// copy, which sorts among the connections never opened.
    pub(super) fn on_duplicate_connection(&self, id: Uuid) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        let hold = state.services.hold().acquire();
        let window = self.downgrade();
        crate::runtime::spawn_and_deliver(
            &state.services.tasks,
            async move { editor.duplicate(id).await },
            move |outcome| {
                drop(hold);
                let Some(window) = window.upgrade() else {
                    return;
                };
                match flatten(outcome) {
                    Ok(copy) => {
                        if let Some(welcome) = window.imp().welcome.borrow().as_ref() {
                            welcome.focus_connection(copy.id);
                        }
                    }
                    Err(error) => window.show_saved_connection_error(
                        |reason| {
                            crate::i18n::gettext_f(
                                "The connection could not be duplicated. {reason}",
                                &[("reason", reason)],
                            )
                        },
                        &error,
                    ),
                }
            },
        );
    }

    pub(super) fn on_library_edit(&self, edit: LibraryEdit) {
        match edit {
            LibraryEdit::CreateGroup { parent, name, with } => self.on_create_group(parent, name, with),
            LibraryEdit::RenameGroup(id, name) => self.on_rename_group(id, name),
            LibraryEdit::DeleteGroup(id) => self.on_delete_group(id),
            LibraryEdit::Change(change) => self.on_change_library(change),
            LibraryEdit::SetFavourite(id, favourite) => self.on_set_favourite(id, favourite),
            LibraryEdit::CreateProject { name, switch } => self.on_create_project(name, switch),
            LibraryEdit::RenameProject(id, name) => self.on_rename_project(id, name),
            LibraryEdit::DeleteProject(id) => self.on_delete_project(id),
            LibraryEdit::MoveProject { id, before } => self.on_move_project(id, before),
            LibraryEdit::MoveToProject { item, project } => self.on_move_to_project(item, project),
        }
    }

    pub(super) fn on_set_connection_group(&self, id: Uuid, choice: GroupChoice) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(async move { editor.move_to_group(id, choice).await }, |reason| {
            crate::i18n::gettext_f("The group could not be saved. {reason}", &[("reason", reason)])
        });
    }

    pub(super) fn on_create_group(&self, parent: Option<Uuid>, name: ConnectionGroupName, with: Option<Uuid>) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        let list = &state.services.saved_connections;
        // A connection takes its group along, so the group is made where the connection already is.
        let project = match with {
            Some(id) => list.project_of(id),
            None => list.active_project().map(|project| project.id),
        };
        self.change_connection(
            async move { editor.create_group(parent, project, name, with).await.map(drop) },
            |reason| crate::i18n::gettext_f("The group could not be created. {reason}", &[("reason", reason)]),
        );
    }

    pub(super) fn on_rename_group(&self, id: Uuid, name: ConnectionGroupName) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(async move { editor.rename_group(id, name).await }, |reason| {
            crate::i18n::gettext_f("The group could not be renamed. {reason}", &[("reason", reason)])
        });
    }

    pub(super) fn on_delete_group(&self, id: Uuid) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(async move { editor.delete_group(id).await }, |reason| {
            crate::i18n::gettext_f("The group could not be deleted. {reason}", &[("reason", reason)])
        });
    }

    // The switch waits for the write: the setting must not name a project the list lacks.
    pub(super) fn on_create_project(&self, name: ConnectionProjectName, switch: bool) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        let hold = state.services.hold().acquire();
        let window = self.downgrade();
        crate::runtime::spawn_and_deliver(
            &state.services.tasks,
            async move { editor.create_project(name).await },
            move |outcome| {
                drop(hold);
                let Some(window) = window.upgrade() else {
                    return;
                };
                match flatten(outcome) {
                    Ok(project) if switch => window.switch_project(Some(project.id)),
                    Ok(_) => {}
                    Err(error) => window.show_saved_connection_error(
                        |reason| {
                            crate::i18n::gettext_f("The project could not be created. {reason}", &[("reason", reason)])
                        },
                        &error,
                    ),
                }
            },
        );
    }

    pub(super) fn on_rename_project(&self, id: Uuid, name: ConnectionProjectName) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(async move { editor.rename_project(id, name).await }, |reason| {
            crate::i18n::gettext_f("The project could not be renamed. {reason}", &[("reason", reason)])
        });
    }

    pub(super) fn on_delete_project(&self, id: Uuid) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(async move { editor.delete_project(id).await }, |reason| {
            crate::i18n::gettext_f("The project could not be deleted. {reason}", &[("reason", reason)])
        });
    }

    pub(super) fn on_move_project(&self, id: Uuid, before: Option<Uuid>) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(async move { editor.move_project(id, before).await }, |reason| {
            crate::i18n::gettext_f("The change could not be saved. {reason}", &[("reason", reason)])
        });
    }

    pub(super) fn on_move_to_project(&self, item: LibraryItem, project: Option<Uuid>) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(async move { editor.move_to_project(item, project).await }, |reason| {
            crate::i18n::gettext_f("The project could not be changed. {reason}", &[("reason", reason)])
        });
    }

    pub(super) fn show_active_project(&self) {
        let (Some(state), Some(picker)) = (self.state(), self.imp().picker.get()) else {
            return;
        };
        let active = state.services.saved_connections.active_project();
        picker.show_project(active.as_ref().map(|project| project.name.as_str()));
        super::window_actions::show_project(self.upcast_ref(), active.map(|project| project.id));
    }

    // Every window follows the setting, so the write is all a switch is.
    pub(super) fn switch_project(&self, project: Option<Uuid>) {
        let Some(state) = self.state() else {
            return;
        };
        if let Err(error) = state.services.settings.set_active_project(project) {
            tracing::warn!(%error, "the active project was not saved");
            self.show_toast(&crate::i18n::gettext("The project could not be switched."));
        }
    }

    pub(super) fn on_new_project(&self) {
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        let taken = state
            .services
            .saved_connections
            .projects()
            .into_iter()
            .map(|project| project.name)
            .collect();
        let parent = self.clone().upcast::<gtk::Widget>();
        glib::spawn_future_local(async move {
            if let Some(name) = crate::ui::projects::ask_new_project(&parent, taken).await {
                input.deliver(SessionWindowInput::Library(LibraryEdit::CreateProject {
                    name,
                    switch: true,
                }));
            }
        });
    }

    // One Manage Projects per window: a second ask brings the open one back.
    pub(super) fn on_manage_projects(&self) {
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        if let Some(open) = self.imp().manage_projects.borrow().as_ref() {
            open.dialog.present(Some(self));
            return;
        }
        let manage = crate::ui::projects::ManageProjectsDialog::new(state.services.saved_connections.clone(), input);
        let window = self.downgrade();
        manage.dialog.connect_closed(move |_| {
            if let Some(window) = window.upgrade() {
                window.imp().manage_projects.take();
            }
        });
        manage.dialog.present(Some(self));
        self.imp().manage_projects.replace(Some(manage));
    }

    pub(super) fn on_change_library(&self, change: LibraryMove) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(async move { editor.change_library(change).await }, |reason| {
            crate::i18n::gettext_f("The change could not be saved. {reason}", &[("reason", reason)])
        });
    }

    pub(super) fn on_set_favourite(&self, id: Uuid, favourite: bool) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(async move { editor.set_favourite(id, favourite).await }, |reason| {
            crate::i18n::gettext_f("The favorites could not be saved. {reason}", &[("reason", reason)])
        });
    }

    /// Put a colour on a connection, or take the one it has off.
    pub(super) fn on_set_connection_color(&self, id: Uuid, color: Option<ConnectionColor>) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(async move { editor.set_color(id, color).await }, |reason| {
            crate::i18n::gettext_f("The color could not be saved. {reason}", &[("reason", reason)])
        });
    }

    pub(super) fn on_set_connection_tag(&self, id: Uuid, tag: Uuid, carried: bool) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(async move { editor.set_tag(id, tag, carried).await }, |reason| {
            crate::i18n::gettext_f("The tag could not be saved. {reason}", &[("reason", reason)])
        });
    }

    pub(super) fn on_create_tag(&self, name: ConnectionTagName, color: ConnectionColor, on: Option<Uuid>) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(
            async move { editor.create_tag(name, color, on).await.map(drop) },
            |reason| crate::i18n::gettext_f("The tag could not be created. {reason}", &[("reason", reason)]),
        );
    }

    pub(super) fn on_update_tag(&self, tag: ConnectionTag) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(async move { editor.update_tag(tag).await }, |reason| {
            crate::i18n::gettext_f("The tag could not be saved. {reason}", &[("reason", reason)])
        });
    }

    pub(super) fn on_delete_tag(&self, id: Uuid) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        self.change_connection(async move { editor.delete_tag(id).await }, |reason| {
            crate::i18n::gettext_f("The tag could not be deleted. {reason}", &[("reason", reason)])
        });
    }

    /// One Manage Tags per window: a second ask brings the open one back.
    pub(super) fn on_manage_tags(&self) {
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        if let Some(open) = self.imp().manage_tags.borrow().as_ref() {
            open.dialog.present(Some(self));
            return;
        }
        let manage = crate::ui::tags::ManageTagsDialog::new(state.services.saved_connections.clone(), input);
        let window = self.downgrade();
        manage.dialog.connect_closed(move |_| {
            if let Some(window) = window.upgrade() {
                window.imp().manage_tags.take();
            }
        });
        manage.dialog.present(Some(self));
        self.imp().manage_tags.replace(Some(manage));
    }

    /// Move the session under `key` to `level`, and the saved connection
    /// with it. A level on the other side of Read-Only needs the
    /// connection opened again, so the window reconnects once the tabs
    /// may go; until then the saved level waits for the next connect.
    pub(super) fn on_set_safe_mode(&self, key: &SessionKey, level: SafeModeLevel) {
        // The level is the connection's, which its other databases took
        // when they opened (0030).
        let key = match key {
            SessionKey::SavedIn { id, .. } => SessionKey::Saved(*id),
            SessionKey::Saved(_) | SessionKey::File(_) => key.clone(),
        };
        let Some(sessions) = self.find_open(|open| {
            (open.claim.key() == &key).then(|| {
                open.with_databases()
                    .map(|open| (open.claim.key().clone(), open.session.clone()))
                    .collect::<Vec<_>>()
            })
        }) else {
            return;
        };
        let Some((_, session)) = sessions.first() else {
            return;
        };
        let saved = match &key {
            SessionKey::Saved(id) => self.stored_connection(*id),
            SessionKey::SavedIn { .. } | SessionKey::File(_) => None,
        };
        // The saved level can differ from the session's after a reconnect
        // was declined, and a level still being written can land after
        // this choice unless this one is written after it.
        let writing = saved
            .as_ref()
            .is_some_and(|saved| self.imp().level_saving.borrow().contains(&saved.id));
        let differs =
            session.safe_mode() != level || writing || saved.as_ref().is_some_and(|saved| saved.safe_mode != level);
        if differs {
            let applied = sessions
                .iter()
                .all(|(_, session)| session.safe_mode() == level || session.set_safe_mode(level));
            match (saved.map(|saved| saved.id), applied) {
                (Some(id), _) => self.save_safe_mode(LevelSave {
                    id,
                    level,
                    reopen: !applied,
                }),
                (None, true) => {}
                (None, false) => self.show_toast(&crate::i18n::gettext(
                    "Save this connection to change it to or from Read-Only while it is open.",
                )),
            }
            if applied {
                for (key, _) in &sessions {
                    self.deliver_to(key, WorkspaceInput::SafeModeChanged);
                }
            }
        }
        self.show_safe_mode();
    }

    /// Ask before letting SQL on the saved connection in front reach other files, then save that and connect again
    /// as Safe Mode's change does. A file opened without a saved connection is saved first.
    pub(super) fn on_allow_file_access(&self) {
        let Some((key, session)) = self.front_session() else {
            return;
        };
        let id = match key {
            SessionKey::Saved(id) | SessionKey::SavedIn { id, .. } => id,
            SessionKey::File(_) => {
                self.show_toast(&crate::i18n::gettext(
                    "Save this connection to allow file access, then turn it on in Edit Connection.",
                ));
                return;
            }
        };
        // The refused SQL ran on the file the session holds, and the saved connection can name another by now.
        let Some(path) = session.file().map(FileEndpoint::path) else {
            return;
        };
        match path.to_str() {
            Some(file) => self.ask_to_allow_file_access(id, file.to_owned()),
            None => self.show_toast(&crate::ui::error_text::path_not_text_message(path)),
        }
    }

    fn ask_to_allow_file_access(&self, id: Uuid, file: String) {
        let Some(saved) = self.stored_connection(id) else {
            return;
        };
        let dialog = adw::AlertDialog::new(
            Some(&crate::i18n::gettext("Allow File Access?")),
            Some(&crate::i18n::gettext_f(
                "SQL on {name} will be able to read and write files outside {file}, and so will the views and triggers stored in that database. Allow this only for a database you trust. The connection reconnects.",
                &[("name", &saved.name), ("file", &file)],
            )),
        );
        dialog.set_heading_use_markup(false);
        dialog.set_body_use_markup(false);
        dialog.add_response("cancel", &crate::i18n::gettext("_Cancel"));
        dialog.add_response("allow", &crate::i18n::gettext("_Allow and Reconnect"));
        dialog.set_response_appearance("allow", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let window = self.downgrade();
        dialog.connect_response(None, move |_, response| {
            if response == "allow"
                && let Some(window) = window.upgrade()
            {
                window.save_file_access(id, file.clone());
            }
        });
        dialog.present(Some(self));
    }

    fn save_file_access(&self, id: Uuid, file: String) {
        let Some(state) = self.state() else {
            return;
        };
        let editor = state.services.saved_connection_editor.clone();
        let hold = state.services.hold().acquire();
        let window = self.downgrade();
        let saving = async move { editor.allow_file_access(id, file).await };
        crate::runtime::spawn_and_deliver(&state.services.tasks, saving, move |outcome| {
            drop(hold);
            let Some(window) = window.upgrade() else {
                return;
            };
            match flatten(outcome) {
                Ok(Some(_)) => window.reopen_after_teardown(id),
                Ok(None) => window.ask_about_the_file_it_opens_now(id),
                Err(error) => window.show_saved_connection_error(
                    |reason| crate::i18n::gettext_f("File access could not be saved. {reason}", &[("reason", reason)]),
                    &error,
                ),
            }
        });
    }

    fn ask_about_the_file_it_opens_now(&self, id: Uuid) {
        let Some(saved) = self.stored_connection(id) else {
            return;
        };
        // A file on the SSH host, or a path another system names, such as a synced `C:\data\sales.duckdb`, is one this
        // app never opens, so access to it would be given for nothing.
        if !offers_file_access(&saved.driver_id)
            || saved.opens_elsewhere()
            || !std::path::Path::new(&saved.database).is_absolute()
            || saved.ssh.as_ref().is_some_and(SavedSshConfig::opens_remote_file)
        {
            self.show_toast(&crate::i18n::gettext(
                "This connection no longer opens that file, so nothing was changed.",
            ));
            return;
        }
        self.ask_to_allow_file_access(id, saved.database);
    }

    /// The saved connection `id` as the list on disk holds it now.
    fn stored_connection(&self, id: Uuid) -> Option<SavedConnection> {
        match self.state()?.services.storage.connections().snapshot().state {
            ConnectionListState::Ready(list) => list.connections.iter().find(|entry| entry.id == id).cloned(),
            ConnectionListState::Loading | ConnectionListState::Unavailable(_) => None,
        }
    }

    /// Each connection's writes run one at a time, in the order chosen;
    /// another connection's do not wait for them.
    fn save_safe_mode(&self, save: LevelSave) {
        let Some(state) = self.state() else {
            return;
        };
        let imp = self.imp();
        if !imp.level_saving.borrow_mut().insert(save.id) {
            imp.level_next.borrow_mut().insert(save.id, save);
            return;
        }
        let LevelSave { id, level, reopen } = save;
        let editor = state.services.saved_connection_editor.clone();
        let hold = state.services.hold().acquire();
        let window = self.downgrade();
        let saving = async move { editor.set_safe_mode(id, level).await };
        crate::runtime::spawn_and_deliver(&state.services.tasks, saving, move |outcome| {
            drop(hold);
            let Some(window) = window.upgrade() else {
                return;
            };
            window.imp().level_saving.borrow_mut().remove(&id);
            let next = window.imp().level_next.borrow_mut().remove(&id);
            if let Some(next) = next {
                window.save_safe_mode(next);
                return;
            }
            match flatten(outcome) {
                Ok(()) if reopen => window.reopen_after_teardown(id),
                Ok(()) => {}
                Err(error) => window.show_saved_connection_error(
                    |reason| crate::i18n::gettext_f("Safe Mode could not be saved. {reason}", &[("reason", reason)]),
                    &error,
                ),
            }
        });
    }

    /// Ask the tabs, as Disconnect does, then connect again.
    fn reopen_after_teardown(&self, id: Uuid) {
        let (Some(handles), Some(guards), Some(input)) = (
            self.teardown_handles(&SessionKey::Saved(id)),
            self.close_guards(),
            self.input(),
        ) else {
            return;
        };
        guards.begin_teardown();
        if guards.may_tear_down(&handles) {
            input.deliver(SessionWindowInput::ReopenApproved(id));
            return;
        }
        let window = self.downgrade();
        guards.ask_tear_down(self.upcast_ref(), &handles, move |decision| match decision {
            CloseDecision::Approved => input.deliver(SessionWindowInput::ReopenApproved(id)),
            _ => {
                if let Some(window) = window.upgrade() {
                    window.show_toast(&crate::i18n::gettext("Changes apply the next time you connect"));
                }
            }
        });
    }

    /// Tear the session down and connect it again through the window's
    /// one connect path, at the level just saved, with the other
    /// databases it had open. The window's other sessions and connects
    /// go on.
    pub(super) fn on_reopen_approved(&self, id: Uuid) {
        let key = SessionKey::Saved(id);
        let stored = self.stored_connection(id);
        let databases = self
            .find_open(|open| (open.claim.key() == &key).then(|| open.databases.names()))
            .unwrap_or_default();
        if !self.tear_down_session(&key) {
            return;
        }
        match stored {
            Some(saved) => self.connect_saved(saved, databases),
            None => self.show_toast(&crate::i18n::gettext("The connection was deleted.")),
        }
    }

    /// Connect `saved` through the window's one connect path, and open
    /// `databases` beside it once it joins.
    pub(super) fn connect_saved(&self, saved: SavedConnection, databases: Vec<String>) {
        self.connect_reopening(
            None,
            ConnectSource::Saved(Box::new(saved)),
            CredentialDemand::default(),
            databases,
        );
    }

    /// Tick the level of the session in front in the main menu.
    pub(super) fn show_safe_mode(&self) {
        let front = self.front_session().map(|(_, session)| session);
        super::window_actions::show_safe_mode(self.upcast_ref(), front.as_ref().map(|session| session.safe_mode()));
        crate::ui::workspace::show_transfer_actions(self.upcast_ref(), front.as_deref());
    }

    /// Run a change to a saved connection, holding the process until it
    /// lands so a quit right after it keeps it. Every picker redraws
    /// from the list the store then publishes.
    fn change_connection(
        &self,
        change: impl std::future::Future<Output = Result<(), SavedConnectionError>> + Send + 'static,
        failure: fn(&str) -> String,
    ) {
        let Some(state) = self.state() else {
            return;
        };
        let hold = state.services.hold().acquire();
        let window = self.downgrade();
        crate::runtime::spawn_and_deliver(&state.services.tasks, change, move |outcome| {
            drop(hold);
            if let (Err(error), Some(window)) = (flatten(outcome), window.upgrade()) {
                window.show_saved_connection_error(failure, &error);
            }
        });
    }

    /// Say a change did not happen, with `failure` putting the reason
    /// where the translation wants it.
    fn show_saved_connection_error(&self, failure: fn(&str) -> String, error: &SavedConnectionError) {
        tracing::warn!(%error, "a change to a saved connection did not happen");
        self.show_toast(&failure(&crate::ui::error_text::saved_connection_error_message(error)));
    }

    /// Write the connection list to a file the user picks.
    ///
    /// The file carries no passwords, and the dialog's name says what
    /// it does carry, because it is going somewhere the keyring does
    /// not protect.
    pub(super) fn on_export_connections(&self) {
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        let connections = state.services.storage.connections().clone();
        // What the picker lists: the active project's part, or the whole library in All Connections.
        let project = state
            .services
            .saved_connections
            .active_project()
            .map(|project| project.id);
        let reading = state
            .services
            .tasks
            .spawn_blocking_task(move || connections.export_scoped_blocking(project).map(|(bytes, _)| bytes));
        let window = self.downgrade();
        glib::spawn_future_local(async move {
            let error = match reading.await {
                Ok(Ok(bytes)) => {
                    if let Some(window) = window.upgrade() {
                        ask_where_to_export(&window, bytes, input);
                    }
                    return;
                }
                Ok(Err(tablepro_storage::StorageError::ProjectNotFound { .. })) => {
                    input.deliver(SessionWindowInput::ShowToast(crate::i18n::gettext(
                        "The project was deleted.",
                    )));
                    return;
                }
                Ok(Err(error)) => error.to_string(),
                Err(error) => error.to_string(),
            };
            tracing::warn!(%error, "could not read the connections to export");
            input.deliver(SessionWindowInput::ShowToast(crate::i18n::gettext(
                "The connections could not be read.",
            )));
        });
    }

    /// Ask for an exported file and read it off the GTK thread.
    pub(super) fn on_import_connections(&self) {
        let Some(input) = self.input() else {
            return;
        };
        let dialog = gtk::FileDialog::builder()
            .title(crate::i18n::gettext("Import Connections"))
            .modal(true)
            .default_filter(&json_filter())
            .filters(&json_filters())
            .build();
        dialog.open(Some(self), gio::Cancellable::NONE, move |outcome| {
            let Ok(file) = outcome else { return };
            glib::spawn_future_local(async move {
                let path = file.path().unwrap_or_default();
                input.deliver(match read_connections_file(&file).await {
                    Ok(bytes) => SessionWindowInput::ConnectionsFileRead { path, bytes },
                    Err(message) => SessionWindowInput::ShowToast(message),
                });
            });
        });
    }

    /// Work out what the file would do, writing nothing yet.
    pub(super) fn on_connections_file_read(&self, path: std::path::PathBuf, bytes: Vec<u8>) {
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        let connections = state.services.storage.connections().clone();
        let tasks = state.services.tasks.clone();
        let file = path.clone();
        // What the file files under no project lands in the active one; a project the file names wins.
        let project = state
            .services
            .saved_connections
            .active_project()
            .map(|project| project.id);
        crate::runtime::spawn_held(&state.services.tasks, &*state.services.hold(), async move {
            let previewed = tasks
                .spawn_blocking_task(move || connections.preview_import_into_blocking(&path, &bytes, project))
                .await;
            let message = match previewed {
                Ok(Ok(preview)) if preview.entries().is_empty() && !preview.changes_library() => {
                    crate::i18n::gettext("That file has no connections in it.")
                }
                Ok(Ok(preview)) => {
                    input.deliver(SessionWindowInput::ImportPreviewed(Box::new(preview)));
                    return;
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not read the connections to import");
                    import_failure_message(error, &file)
                }
                Err(error) => {
                    tracing::warn!(%error, "the import task did not finish");
                    crate::i18n::gettext("The connections could not be imported.")
                }
            };
            input.deliver(SessionWindowInput::ShowToast(message));
        });
    }

    /// Ask before writing, showing where each connection goes.
    pub(super) fn on_import_previewed(&self, preview: tablepro_storage::ImportPreview) {
        let Some(state) = self.state() else {
            return;
        };
        // Projects and groups alone carry no host to check, so there is nothing to ask about.
        if preview.entries().is_empty() {
            self.apply_import(preview);
            return;
        }
        let dialog = crate::ui::import_preview::import_preview_dialog(&preview, &state.services.drivers);
        let window = self.downgrade();
        dialog.connect_response(None, move |_, response| {
            if response == crate::ui::import_preview::IMPORT
                && let Some(window) = window.upgrade()
            {
                window.apply_import(preview.clone());
            }
        });
        dialog.present(Some(self));
    }

    fn apply_import(&self, preview: tablepro_storage::ImportPreview) {
        let Some(state) = self.state() else {
            return;
        };
        let connections = state.services.storage.connections().clone();
        let tasks = state.services.tasks.clone();
        let hold = state.services.hold().acquire();
        let window = self.downgrade();
        let applying = async move {
            match tasks
                .spawn_blocking_task(move || connections.apply_import_blocking(&preview))
                .await
            {
                Ok(imported) => applied_import(imported),
                Err(error) => {
                    tracing::warn!(%error, "the import task did not finish");
                    (
                        crate::i18n::gettext("The connections could not be imported."),
                        SetupEnding::Stay,
                    )
                }
            }
        };
        crate::runtime::spawn_and_deliver(&state.services.tasks, applying, move |outcome| {
            let (message, ending) = outcome.unwrap_or_else(|failure| {
                tracing::warn!(%failure, "the import task did not finish");
                (
                    crate::i18n::gettext("The connections could not be imported."),
                    SetupEnding::Stay,
                )
            });
            if let Some(window) = window.upgrade() {
                window.send(SessionWindowInput::ShowToast(message));
                window.hand_off_import(ending);
            }
            drop(hold);
        });
    }

    /// The list could not be read, so the user is told rather than shown
    /// an empty picker that looks like their connections vanished.
    pub(super) fn show_connection_list_banner(&self) {
        let (Some(state), Some(picker)) = (self.state(), self.imp().picker.get()) else {
            return;
        };
        let banner = picker.banner();
        let Some(content) =
            crate::ui::connection_list_banner::banner_content(&state.services.saved_connections.state())
        else {
            banner.set_revealed(false);
            return;
        };
        banner.set_title(&content.title);
        banner.set_button_label(Some(&content.button_label));
        banner.set_revealed(true);
    }

    /// The keyring refused, so the entry stays and the user is offered
    /// another go rather than being left with orphaned secrets. Try Again
    /// runs the delete they already confirmed.
    pub(super) fn on_secret_delete_failed(&self, id: Uuid, options: DeletionOptions) {
        let Some(input) = self.input() else {
            return;
        };
        let toast = crate::ui::plain_toast(&crate::i18n::gettext(
            "The stored passwords could not be deleted, so the connection was kept.",
        ));
        toast.set_button_label(Some(&crate::i18n::gettext("_Try Again")));
        toast.connect_button_clicked(move |_| input.deliver(SessionWindowInput::ConfirmDelete(id, options)));
        self.add_toast(toast);
    }

    pub(super) fn on_reset_connection_list(&self) {
        let dialog = adw::AlertDialog::new(
            Some(&crate::i18n::gettext("Reset Saved Connections?")),
            Some(&crate::i18n::gettext(
                "The unreadable file will be renamed so it can be recovered. Stored passwords stay in the keyring.",
            )),
        );
        dialog.add_response("cancel", &crate::i18n::gettext("_Cancel"));
        dialog.add_response("reset", &crate::i18n::gettext("_Reset"));
        dialog.set_response_appearance("reset", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let window = self.downgrade();
        dialog.connect_response(None, move |_, response| {
            if response == "reset"
                && let Some(window) = window.upgrade()
            {
                window.reset_connection_list();
            }
        });
        dialog.present(Some(self));
    }

    /// Move the unreadable list aside, holding the process until the
    /// rename lands so a quit right after Reset keeps it.
    pub(super) fn reset_connection_list(&self) {
        let (Some(state), Some(picker)) = (self.state(), self.imp().picker.get()) else {
            return;
        };
        let store = state.services.storage.connections().clone();
        let held = state.services.hold().acquire();
        let resetting = state
            .services
            .tasks
            .spawn_blocking_task(move || store.reset_unreadable_blocking(std::time::SystemTime::now()));
        let banner = picker.banner();
        let toasts = picker.toast_overlay();
        glib::spawn_future_local(async move {
            let reset = resetting.await;
            drop(held);
            let reason = match reset {
                Ok(Ok(moved)) => {
                    banner.set_revealed(false);
                    crate::ui::add_page_toast(
                        &toasts,
                        crate::ui::plain_toast(&crate::ui::connection_list_banner::reset_toast_text(&moved)),
                    );
                    return;
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, "could not reset the saved connections");
                    crate::ui::error_text::storage_io_message(&error)
                }
                Err(failure) => {
                    tracing::warn!(%failure, "the saved connections reset task failed");
                    Some(crate::ui::error_text::task_failure_message(&failure))
                }
            };
            crate::ui::add_page_toast(&toasts, crate::ui::plain_toast(&reset_failure_text(reason.as_deref())));
        });
    }
}

/// A Safe Mode level to write to the saved connection `id`, and whether
/// the window then connects again to apply it.
#[derive(Debug, Clone, Copy)]
pub(super) struct LevelSave {
    id: Uuid,
    level: SafeModeLevel,
    reopen: bool,
}

/// One result from work that can fail and a task that can die.
fn flatten<T>(
    outcome: Result<Result<T, SavedConnectionError>, tablepro_session::runtime::TaskFailure>,
) -> Result<T, SavedConnectionError> {
    outcome.map_err(SavedConnectionError::from).and_then(|result| result)
}

fn ask_where_to_export(window: &SessionWindow, bytes: Vec<u8>, input: InputSender<SessionWindowInput>) {
    let dialog = gtk::FileDialog::builder()
        .title(crate::i18n::gettext("Export Connections"))
        .modal(true)
        .initial_name("tablepro-connections.json")
        .default_filter(&json_filter())
        .filters(&json_filters())
        .build();
    dialog.save(Some(window), gio::Cancellable::NONE, move |outcome| {
        let Ok(file) = outcome else { return };
        glib::spawn_future_local(async move {
            let message = match crate::ui::file_write::replace_file(&file, bytes).await {
                Ok(()) => crate::i18n::gettext("Connections exported."),
                Err(error) => {
                    tracing::warn!(%error, uri = %file.uri(), "could not write the exported connections");
                    crate::i18n::gettext("The connections could not be written to that file.")
                }
            };
            input.deliver(SessionWindowInput::ShowToast(message));
        });
    });
}

/// Why an import changed nothing. Only a problem with the chosen file
/// is the file's fault; the saved list may be unreadable or the disk
/// full.
fn import_failure_message(error: tablepro_storage::StorageError, file: &std::path::Path) -> String {
    match error {
        tablepro_storage::StorageError::DocumentUnavailable(problem) if problem.path == file => {
            if problem.is_newer_version() {
                crate::i18n::gettext("That export comes from a newer version of TablePro.")
            } else {
                crate::i18n::gettext("That file is not a TablePro connection export.")
            }
        }
        other => crate::ui::error_text::saved_connection_error_message(&SavedConnectionError::Storage(other)),
    }
}

// The toast and how the import ends (core ADR 0057): a file anyone could have sent only shows what it wrote.
fn applied_import(
    imported: Result<tablepro_storage::ImportReport, tablepro_storage::StorageError>,
) -> (String, SetupEnding) {
    match imported {
        Ok(report) if report.total() == 0 => (
            crate::i18n::gettext("Imported the projects and groups in that file."),
            SetupEnding::Stay,
        ),
        Ok(report) => (
            crate::i18n::ngettext_f(
                "Imported {n} connection.",
                "Imported {n} connections.",
                report.total(),
                &[("n", &report.total().to_string())],
            ),
            handoff(&report.connection_ids, ImportSource::FileOrLink),
        ),
        Err(tablepro_storage::StorageError::ImportOutdated) => (
            crate::i18n::gettext("The saved connections changed while you were deciding. Import the file again."),
            SetupEnding::Stay,
        ),
        Err(error) => {
            tracing::warn!(%error, "could not import the connections");
            (
                crate::ui::error_text::saved_connection_error_message(&SavedConnectionError::Storage(error)),
                SetupEnding::Stay,
            )
        }
    }
}

/// An export holds names, hosts and options, never secrets, so even
/// thousands of connections come to well under this.
const MAX_CONNECTIONS_FILE_BYTES: usize = 8 * 1024 * 1024;

/// The chosen export, whole, or what to tell the user instead.
async fn read_connections_file(file: &gio::File) -> Result<Vec<u8>, String> {
    read_capped_file(file, MAX_CONNECTIONS_FILE_BYTES)
        .await
        .map_err(|error| match error {
            FileReadError::NotRegular => crate::i18n::gettext("Only regular files can be imported."),
            FileReadError::TooLarge => crate::i18n::gettext("That file is too large to be a connection export."),
            FileReadError::Io(error) => {
                tracing::warn!(%error, "could not read the file to import");
                crate::i18n::gettext("That file could not be read.")
            }
        })
}

fn reset_failure_text(reason: Option<&str>) -> String {
    match reason {
        Some(reason) => crate::i18n::gettext_f(
            "The saved connections could not be reset. {reason}",
            &[("reason", reason)],
        ),
        None => crate::i18n::gettext("The saved connections could not be reset."),
    }
}

/// The filter both file dialogs open with. Built fresh each time
/// because a GtkFileFilter belongs to the dialog it is given to.
fn json_filter() -> gtk::FileFilter {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(&crate::i18n::gettext("JSON files")));
    filter.add_suffix("json");
    filter.add_mime_type("application/json");
    filter
}

fn json_filters() -> gio::ListStore {
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&json_filter());
    filters
}

#[cfg(test)]
mod tests {
    #![allow(clippy::disallowed_methods, reason = "a test makes its FIFO with mkfifo")]

    use std::time::Duration;

    use secrecy::SecretString;
    use tablepro_core::credentials::{SecretError, SecretKind, SecretVault};
    use tablepro_storage::ConnectionColor;
    use tablepro_test_support::Call;

    use super::*;
    use crate::test_support::{drain_main_context, finish_on_main, respond, wait_until};
    use crate::ui::session_window::tests::{TestWindow, WAIT};
    use crate::workspace::{answer, visible_alert};

    fn read(path: &std::path::Path) -> Result<Vec<u8>, String> {
        let file = gio::File::for_path(path);
        crate::test_support::finish_on_main(
            Duration::from_secs(10),
            async move { read_connections_file(&file).await },
        )
        .expect("the read to end")
    }

    fn connected_to_duckdb(name: &str) -> (TestWindow, SavedConnection) {
        let test = TestWindow::picker(name);
        let sales = SavedConnection {
            id: Uuid::new_v4(),
            name: "Sales".to_owned(),
            driver_id: "duckdb".to_owned(),
            database: "/srv/sales.duckdb".to_owned(),
            ..test.saved.clone()
        };
        store_of(&test).upsert_blocking(sales.clone()).expect("save it");
        test.window.send(SessionWindowInput::OpenSaved(Box::new(sales.clone())));
        test.wait_for_page("workspace");
        (test, sales)
    }

    fn store_of(test: &TestWindow) -> tablepro_storage::ConnectionStore {
        test.services.storage.connections().clone()
    }

    fn held(test: &TestWindow, id: Uuid) -> SavedConnection {
        let list = store_of(test).load_blocking().expect("the list");
        list.iter().find(|saved| saved.id == id).expect("the entry").clone()
    }

    fn question_about(test: &TestWindow, file: &str) -> String {
        let mut body = String::new();
        wait_until(WAIT, || {
            body = visible_alert(&test.window)
                .map(|alert| alert.body().to_string())
                .unwrap_or_default();
            body.contains(file)
        })
        .unwrap_or_else(|_| panic!("no question about {file}: {body}"));
        body
    }

    #[gtk4::test]
    fn file_access_is_asked_for_by_connection_and_file_and_given_to_that_file() {
        let (test, sales) = connected_to_duckdb("AllowFileAccess");

        test.window.send(SessionWindowInput::AllowFileAccess);
        let question = question_about(&test, "/srv/sales.duckdb");
        assert!(question.contains("Sales"), "{question}");
        assert!(answer(&test.window, "allow"));

        wait_until(WAIT, || test.connector.calls().len() == 2).expect("the reconnect");
        assert!(held(&test, sales.id).allows_file_access());
    }

    #[gtk4::test]
    fn file_access_is_asked_for_again_once_the_connection_names_another_file() {
        let (test, sales) = connected_to_duckdb("AllowFileAccessMoved");
        store_of(&test)
            .update_blocking(sales.id, |saved| {
                saved.set_database_file("/srv/other.duckdb".to_owned())
            })
            .expect("the edit");

        test.window.send(SessionWindowInput::AllowFileAccess);
        question_about(&test, "/srv/sales.duckdb");
        assert!(answer(&test.window, "allow"));
        question_about(&test, "/srv/other.duckdb");

        assert!(!held(&test, sales.id).allows_file_access(), "given without an answer");
        assert!(answer(&test.window, "cancel"));
        drain_main_context();
        assert!(!held(&test, sales.id).allows_file_access());
        assert_eq!(test.connector.calls().len(), 1);
    }

    // The old workspace can stay in front while it reconnects, so this waits for a different session.
    fn reopened_file(test: &TestWindow, was_open: &std::sync::Arc<tablepro_session::Session>) -> (String, bool) {
        wait_until(WAIT, || {
            test.window
                .front_session()
                .is_some_and(|(_, session)| !std::sync::Arc::ptr_eq(&session, was_open))
        })
        .expect("the reconnected session in front");
        test.wait_for_page("workspace");
        let (_, session) = test.window.front_session().expect("the session in front");
        let file = session.file().expect("a file session");
        let path = file.path().to_str().expect("a path as text").to_owned();
        (path, file.allows_file_access())
    }

    #[gtk4::test]
    fn the_reconnect_after_file_access_opens_the_file_asked_about_with_access() {
        let (test, _) = connected_to_duckdb("AllowFileAccessReconnect");
        let (_, was_open) = test.window.front_session().expect("the session in front");

        test.window.send(SessionWindowInput::AllowFileAccess);
        question_about(&test, "/srv/sales.duckdb");
        assert!(answer(&test.window, "allow"));

        assert_eq!(reopened_file(&test, &was_open), ("/srv/sales.duckdb".to_owned(), true));
        assert_eq!(test.connector.calls().len(), 2);
    }

    #[gtk4::test]
    fn a_file_moved_while_the_question_is_open_is_asked_about_before_any_access() {
        let (test, sales) = connected_to_duckdb("AllowFileAccessMovedWhileAsked");
        let (_, was_open) = test.window.front_session().expect("the session in front");

        test.window.send(SessionWindowInput::AllowFileAccess);
        question_about(&test, "/srv/sales.duckdb");
        store_of(&test)
            .update_blocking(sales.id, |saved| {
                saved.set_database_file("/srv/other.duckdb".to_owned())
            })
            .expect("the edit");
        assert!(answer(&test.window, "allow"));
        question_about(&test, "/srv/other.duckdb");

        assert!(!held(&test, sales.id).allows_file_access(), "given without an answer");
        assert_eq!(test.connector.calls().len(), 1, "reconnected without an answer");
        assert!(answer(&test.window, "allow"));
        assert_eq!(reopened_file(&test, &was_open), ("/srv/other.duckdb".to_owned(), true));
        assert!(held(&test, sales.id).allows_file_access());
        assert_eq!(test.connector.calls().len(), 2);
    }

    #[gtk4::test]
    fn file_access_is_not_asked_for_a_file_on_the_ssh_host() {
        let (test, sales) = connected_to_duckdb("AllowFileAccessRemoteFile");

        test.window.send(SessionWindowInput::AllowFileAccess);
        question_about(&test, "/srv/sales.duckdb");
        store_of(&test)
            .update_blocking(sales.id, |saved| {
                saved.set_database_file("/srv/other.duckdb".to_owned());
                let mut ssh = SavedSshConfig::new("db.example.com", tablepro_storage::SavedSshAuth::Agent);
                ssh.remote_file.path = Some("/srv/other.duckdb".to_owned());
                saved.ssh = Some(ssh);
            })
            .expect("the edit");
        assert!(answer(&test.window, "allow"));
        wait_until(WAIT, || {
            test.window
                .toast_titles()
                .iter()
                .any(|title| title == "This connection no longer opens that file, so nothing was changed")
        })
        .expect("the refusal");
        drain_main_context();

        assert!(
            visible_alert(&test.window).is_none(),
            "asked about a file on the SSH host"
        );
        assert!(!held(&test, sales.id).allows_file_access());
        assert_eq!(test.connector.calls().len(), 1);
    }

    // Another device moved the connection to a path this system cannot open, so a reconnect would fail on it.
    #[gtk4::test]
    fn file_access_is_not_asked_for_a_path_this_system_cannot_open() {
        let (test, sales) = connected_to_duckdb("AllowFileAccessForeignPath");

        test.window.send(SessionWindowInput::AllowFileAccess);
        question_about(&test, "/srv/sales.duckdb");
        store_of(&test)
            .update_blocking(sales.id, |saved| {
                saved.set_database_file("C:\\data\\sales.duckdb".to_owned());
            })
            .expect("a sync's move");
        assert!(answer(&test.window, "allow"));
        wait_until(WAIT, || {
            test.window
                .toast_titles()
                .iter()
                .any(|title| title == "This connection no longer opens that file, so nothing was changed")
        })
        .expect("the refusal");
        drain_main_context();

        assert!(
            visible_alert(&test.window).is_none(),
            "asked about a path it cannot open"
        );
        assert!(!held(&test, sales.id).allows_file_access());
        assert_eq!(test.connector.calls().len(), 1);
    }

    #[gtk4::test]
    fn an_import_from_a_pipe_is_refused_without_waiting_for_a_writer() {
        let root = tempfile::tempdir().expect("tempdir");
        let path = root.path().join("connections.json");
        let made = std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .expect("mkfifo");
        assert!(made.success());

        let refused = read(&path).expect_err("a refusal");

        assert!(refused.contains("regular files"), "{refused}");
    }

    #[gtk4::test]
    fn an_import_past_the_limit_is_refused() {
        let root = tempfile::tempdir().expect("tempdir");
        let path = root.path().join("connections.json");
        std::fs::write(&path, vec![b' '; MAX_CONNECTIONS_FILE_BYTES + 1]).expect("write");

        let refused = read(&path).expect_err("a refusal");

        assert!(refused.contains("too large"), "{refused}");
    }

    #[test]
    fn only_a_problem_with_the_chosen_file_blames_it() {
        use tablepro_storage::{DocumentProblem, DocumentProblemKind, StorageError};

        let chosen = std::path::Path::new("/home/u/export.json");
        let problem = |path: &str| {
            StorageError::DocumentUnavailable(DocumentProblem::new(path, DocumentProblemKind::MissingVersion))
        };

        assert_eq!(
            import_failure_message(problem("/home/u/export.json"), chosen),
            "That file is not a TablePro connection export."
        );
        let list_unreadable = import_failure_message(problem("/home/u/.local/share/connections.json"), chosen);
        assert!(!list_unreadable.contains("That file"), "{list_unreadable}");
        let disk_full = import_failure_message(
            StorageError::Io {
                path: "/home/u/.local/share/tablepro/connections.json".into(),
                source: std::io::Error::from(std::io::ErrorKind::StorageFull),
            },
            chosen,
        );
        assert_eq!(
            disk_full,
            "Could not write /home/u/.local/share/tablepro/connections.json: the disk is full."
        );
    }

    #[test]
    fn a_written_import_shows_the_ids_it_wrote_and_a_refused_one_none() {
        use tablepro_storage::{ImportReport, StorageError};

        let ids = vec![Uuid::new_v4(), Uuid::new_v4()];
        let written = ImportReport {
            added: 1,
            updated: 1,
            connection_ids: ids.clone(),
        };

        assert_eq!(
            applied_import(Ok(written)),
            ("Imported 2 connections.".to_owned(), SetupEnding::Select(ids))
        );
        assert_eq!(
            applied_import(Ok(ImportReport::default())),
            (
                "Imported the projects and groups in that file.".to_owned(),
                SetupEnding::Stay
            )
        );
        let (outdated, none) = applied_import(Err(StorageError::ImportOutdated));
        assert_eq!(
            outdated,
            "The saved connections changed while you were deciding. Import the file again."
        );
        assert_eq!(none, SetupEnding::Stay);
        assert_eq!(applied_import(Err(StorageError::NotInitialised)).1, SetupEnding::Stay);
    }

    #[test]
    fn a_connections_file_of_one_connection_shows_it_and_never_opens_it() {
        use tablepro_storage::ImportReport;

        let id = Uuid::new_v4();
        let one = ImportReport {
            added: 1,
            updated: 0,
            connection_ids: vec![id],
        };

        assert_eq!(
            applied_import(Ok(one)),
            ("Imported 1 connection.".to_owned(), SetupEnding::Select(vec![id]))
        );
    }

    #[test]
    fn a_failed_reset_says_why_in_the_apps_words() {
        use tablepro_storage::StorageError;

        let read_only = StorageError::Io {
            path: "/home/u/.local/share/tablepro/connections.json".into(),
            source: std::io::Error::from(std::io::ErrorKind::ReadOnlyFilesystem),
        };
        let readable = StorageError::Schema("the saved connections are readable; there is nothing to reset".to_owned());
        let text =
            |error: &StorageError| reset_failure_text(crate::ui::error_text::storage_io_message(error).as_deref());

        assert_eq!(
            text(&read_only),
            "The saved connections could not be reset. Could not write /home/u/.local/share/tablepro/connections.json: the disk is read-only."
        );
        assert_eq!(text(&readable), "The saved connections could not be reset.");
    }

    #[gtk4::test]
    fn an_export_is_read_whole() {
        let root = tempfile::tempdir().expect("tempdir");
        let path = root.path().join("connections.json");
        std::fs::write(&path, br#"{"connections":[]}"#).expect("write");

        assert_eq!(read(&path).as_deref(), Ok(&br#"{"connections":[]}"#[..]));
    }

    fn open_alert(window: &SessionWindow) -> Option<adw::AlertDialog> {
        window
            .dialogs()
            .iter::<glib::Object>()
            .filter_map(|item| item.ok()?.downcast::<adw::AlertDialog>().ok())
            .next()
    }

    fn wait_for_alert(window: &SessionWindow) -> adw::AlertDialog {
        let mut shown = None;
        wait_until(WAIT, || {
            shown = open_alert(window);
            shown.is_some()
        })
        .expect("a dialog");
        shown.expect("the dialog")
    }

    /// The picker lists the test's connection, which names it in the
    /// dialogs.
    fn wait_for_list(window: &SessionWindow) {
        let list = window
            .state()
            .expect("the window's state")
            .services
            .saved_connections
            .clone();
        wait_until(WAIT, || !list.connections().is_empty()).expect("the connection list");
    }

    fn listed(test: &TestWindow, id: Uuid) -> bool {
        test.services
            .storage
            .connections()
            .load_blocking()
            .expect("the list")
            .iter()
            .any(|saved| saved.id == id)
    }

    fn store_password(test: &TestWindow) {
        let (vault, id) = (test.vault.clone(), test.saved.id);
        finish_on_main(WAIT, async move {
            vault
                .store(id, SecretKind::DatabasePassword, &SecretString::from("s3cret"), "label")
                .await
        })
        .expect("the store to end")
        .expect("the password stored");
    }

    #[gtk4::test]
    fn open_connection_shows_is_open_dialog() {
        let test = TestWindow::connected("DeleteOpen");
        let other = test
            .app
            .open_window(crate::application::WindowLaunch::Picker)
            .and_then(|window| window.downcast::<SessionWindow>().ok())
            .expect("a second window");
        wait_until(WAIT, || other.page_name() == "picker").expect("the second window's picker");
        wait_for_list(&other);
        test.window.set_visible(false);

        other.send(SessionWindowInput::DeleteConnection(test.saved.id));
        let alert = wait_for_alert(&other);
        assert_eq!(alert.heading().as_deref(), Some("“Fake” Is Open"));
        respond(&alert, delete_connection_dialog::SHOW);
        wait_until(WAIT, || test.window.is_visible()).expect("the owner to come forward");

        assert!(listed(&test, test.saved.id), "an open connection was deleted");
        assert!(
            !test.vault.calls().contains(&Call::DeleteConnection(test.saved.id)),
            "an open connection's secrets were deleted"
        );
    }

    /// A file whose entry takes a saved connection's name but connects
    /// to another host without TLS: the dialog shows where it goes, that
    /// it skips TLS, and the suffixed name before anything is written,
    /// and only Import writes it.
    #[gtk4::test]
    fn an_import_shows_where_each_connection_goes_before_writing() {
        let test = TestWindow::with_script(
            "ImportPreview",
            crate::ui::session_window::tests::Script {
                network: true,
                ..Default::default()
            },
        );
        wait_for_list(&test.window);
        let lookalike = SavedConnection {
            id: Uuid::new_v4(),
            host: "db.elsewhere.example".to_owned(),
            tls: tablepro_core::TlsConfig::disabled(),
            ..test.saved.clone()
        };
        let entry = serde_json::to_string(&lookalike).expect("the entry");
        let bytes = format!(r#"{{"version": 1, "connections": [{entry}]}}"#).into_bytes();

        test.window.send(SessionWindowInput::ConnectionsFileRead {
            path: "/tmp/connections.json".into(),
            bytes,
        });
        let alert = wait_for_alert(&test.window);
        let list = alert.extra_child().expect("the dialog's rows");
        // A list view's row is its item widget, which holds the title and subtitle labels.
        let mut rows: Vec<(String, String)> = Vec::new();
        wait_until(WAIT, || {
            rows = crate::test_support::descendants(&list)
                .into_iter()
                .filter(|widget| widget.css_name() == "row")
                .filter_map(|row| {
                    let labels: Vec<String> = crate::test_support::descendants(&row)
                        .into_iter()
                        .filter_map(|widget| widget.downcast::<gtk::Label>().ok())
                        .map(|label| label.label().to_string())
                        .collect();
                    match labels.as_slice() {
                        [title, subtitle] if !title.is_empty() => Some((title.clone(), subtitle.clone())),
                        _ => None,
                    }
                })
                .collect();
            !rows.is_empty()
        })
        .expect("the rows");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, format!("{} (imported)", test.saved.name));
        let subtitle = &rows[0].1;
        assert!(subtitle.contains("app@db.elsewhere.example"), "{subtitle}");
        assert!(subtitle.contains("Connects without TLS"), "{subtitle}");
        assert!(!listed(&test, lookalike.id), "the preview wrote the list");

        respond(&alert, crate::ui::import_preview::IMPORT);
        wait_until(WAIT, || listed(&test, lookalike.id)).expect("the import to land");
        wait_until(WAIT, || {
            test.window
                .imp()
                .toasts
                .borrow()
                .iter()
                .any(|toast| toast.title().as_deref() == Some("Imported 1 connection"))
        })
        .expect("the import's toast");
        drain_main_context();
        assert_eq!(test.window.page_name(), "picker", "the imported connection was opened");
    }

    #[gtk4::test]
    fn a_confirmed_delete_removes_the_entry_and_its_secrets() {
        let test = TestWindow::picker("DeleteConfirmed");
        wait_for_list(&test.window);
        store_password(&test);

        test.window.send(SessionWindowInput::DeleteConnection(test.saved.id));
        let alert = wait_for_alert(&test.window);
        assert_eq!(alert.heading().as_deref(), Some("Delete “Fake”?"));
        let switch = crate::test_support::descendants(&alert.extra_child().expect("the dialog's rows"))
            .into_iter()
            .find_map(|widget| widget.downcast::<adw::SwitchRow>().ok())
            .expect("the history switch");
        assert!(!switch.is_active(), "the history would go by default");
        respond(&alert, delete_connection_dialog::DELETE);

        wait_until(WAIT, || !listed(&test, test.saved.id)).expect("the entry to go");
        assert!(test.vault.is_empty(), "the secrets outlived the entry");
        wait_until(WAIT, || test.services.saved_connections.connections().is_empty())
            .expect("the picker to drop the entry");
    }

    #[gtk4::test]
    fn retry_toast_reruns_deletion() {
        let test = TestWindow::picker("DeleteRetry");
        wait_for_list(&test.window);
        store_password(&test);
        test.vault.fail_delete_connection(SecretError::Locked);

        test.window.send(SessionWindowInput::DeleteConnection(test.saved.id));
        respond(&wait_for_alert(&test.window), delete_connection_dialog::DELETE);
        let mut retry = None;
        wait_until(WAIT, || {
            retry = test
                .window
                .imp()
                .toasts
                .borrow()
                .iter()
                .find(|toast| toast.button_label().is_some())
                .cloned();
            retry.is_some()
        })
        .expect("a toast offering Retry");
        assert!(listed(&test, test.saved.id), "the entry went while its secrets stayed");
        assert!(!test.vault.is_empty());
        test.vault.clear_failures();

        retry.expect("the toast").emit_by_name::<()>("button-clicked", &[]);

        wait_until(WAIT, || !listed(&test, test.saved.id)).expect("the retried delete");
        assert!(test.vault.is_empty());
        assert!(open_alert(&test.window).is_none(), "Retry asked again");
    }

    #[gtk4::test]
    fn connection_list_writes_hold_the_process_until_they_land() {
        let test = TestWindow::picker("ListWritesHeld");
        wait_for_list(&test.window);
        wait_until(WAIT, || test.hold.live() == 0).expect("nothing else to hold the process");
        let id = test.saved.id;
        let stored = || test.services.storage.connections().load_blocking().expect("the list");

        test.window.on_set_connection_color(id, Some(ConnectionColor::Red));
        assert_eq!(test.hold.live(), 1, "the colour was written without a hold");
        wait_until(WAIT, || test.hold.live() == 0).expect("the hold to end");
        assert_eq!(
            stored()[0].color,
            Some(ConnectionColor::Red),
            "the hold ended before the write"
        );

        test.window.on_duplicate_connection(test.saved.id);
        assert_eq!(test.hold.live(), 1, "the copy was written without a hold");
        wait_until(WAIT, || test.hold.live() == 0).expect("the hold to end");
        let copy = stored()
            .iter()
            .find(|saved| saved.id != id)
            .cloned()
            .expect("the copy, written before the hold ended");

        test.window.on_confirm_delete(copy.id, DeletionOptions::default());
        assert_eq!(test.hold.live(), 1, "the delete ran without a hold");
        wait_until(WAIT, || test.hold.live() == 0).expect("the hold to end");
        assert!(!listed(&test, copy.id), "the hold ended before the delete");
    }

    #[gtk4::test]
    fn group_and_favourite_changes_reach_the_store_and_a_refusal_says_so() {
        let test = TestWindow::picker("GroupChanges");
        wait_for_list(&test.window);
        let id = test.saved.id;
        let library = || test.services.storage.connections().list_blocking().expect("the list");
        let name = |text: &str| ConnectionGroupName::new(text).expect("a group name");

        test.window.send(SessionWindowInput::Library(LibraryEdit::CreateGroup {
            parent: None,
            name: name("Work"),
            with: Some(id),
        }));
        wait_until(WAIT, || library().groups.iter().any(|group| group.name == name("Work"))).expect("the new group");
        let work = library().groups[0].id;
        assert_eq!(
            library()
                .connections
                .iter()
                .find(|saved| saved.id == id)
                .and_then(|saved| saved.group_id),
            Some(work),
            "the connection was not filed in the new group"
        );

        test.window
            .send(SessionWindowInput::Library(LibraryEdit::SetFavourite(id, true)));
        wait_until(WAIT, || library().favorites.contains(&id)).expect("the favourite");

        test.window.send(SessionWindowInput::Library(LibraryEdit::RenameGroup(
            work,
            name("Office"),
        )));
        wait_until(WAIT, || {
            library().groups.iter().any(|group| group.name == name("Office"))
        })
        .expect("the renamed group");

        test.window.send(SessionWindowInput::Library(LibraryEdit::Change(
            LibraryMove::Connections {
                ids: vec![id],
                group: None,
                before: None,
            },
        )));
        wait_until(WAIT, || {
            library()
                .connections
                .iter()
                .any(|saved| saved.id == id && saved.group_id.is_none())
        })
        .expect("the move to the top level");

        test.window
            .send(SessionWindowInput::Library(LibraryEdit::DeleteGroup(work)));
        wait_until(WAIT, || library().groups.is_empty()).expect("the group deleted");

        let toasts = || -> Vec<String> {
            test.window
                .imp()
                .toasts
                .borrow()
                .iter()
                .filter_map(|toast| toast.title().map(|title| title.to_string()))
                .collect()
        };
        assert!(toasts().is_empty(), "{:?}", toasts());
        test.window.send(SessionWindowInput::Library(LibraryEdit::RenameGroup(
            work,
            name("Gone"),
        )));
        wait_until(WAIT, || !toasts().is_empty()).expect("the refusal");
        assert!(
            toasts()[0].starts_with("The group could not be renamed. "),
            "{:?}",
            toasts()
        );
    }

    #[gtk4::test]
    fn a_refused_copy_says_what_failed_and_why() {
        let test = TestWindow::picker("CopyRefused");
        wait_for_list(&test.window);
        store_password(&test);
        test.vault.fail_store(SecretKind::DatabasePassword, SecretError::Locked);

        let toasts = || -> Vec<String> {
            test.window
                .imp()
                .toasts
                .borrow()
                .iter()
                .filter_map(|toast| toast.title().map(|title| title.to_string()))
                .collect()
        };

        test.window.on_duplicate_connection(test.saved.id);
        wait_until(WAIT, || !toasts().is_empty()).expect("the refusal");

        assert_eq!(
            toasts(),
            [
                "The connection could not be duplicated. The keyring is locked. Unlock the keyring, accept its \
              prompt and try again. With automatic login, GNOME may have no default keyring yet: create one \
              in Passwords and Keys and make it the default."
            ]
        );
    }

    #[gtk4::test]
    fn a_delete_keeps_the_connection_from_opening_until_it_ends() {
        let test = TestWindow::picker("DeleteClaims");
        wait_for_list(&test.window);
        let key = test.key();

        test.window.on_confirm_delete(test.saved.id, DeletionOptions::default());

        assert!(
            test.services
                .sessions
                .claim(key.clone(), test.window.id() + 100)
                .is_err(),
            "a connect could claim the entry being deleted"
        );
        wait_until(WAIT, || test.hold.live() == 0).expect("the delete to end");
        assert!(!listed(&test, test.saved.id));
        assert_eq!(
            test.services.sessions.window_for(&key),
            None,
            "the key stayed claimed after the delete"
        );
    }

    #[gtk4::test]
    fn a_deleted_connection_still_listed_elsewhere_does_not_open() {
        let test = TestWindow::picker("DeletedRow");
        wait_for_list(&test.window);
        test.window.on_confirm_delete(test.saved.id, DeletionOptions::default());
        wait_until(WAIT, || test.hold.live() == 0).expect("the delete to end");

        test.window
            .send(SessionWindowInput::OpenSaved(Box::new(test.saved.clone())));
        wait_until(WAIT, || {
            test.window
                .imp()
                .toasts
                .borrow()
                .iter()
                .any(|toast| toast.title().as_deref() == Some("The connection was deleted"))
        })
        .expect("the user to be told");

        assert_eq!(test.window.page_name(), "picker");
        assert!(
            test.connector.calls().is_empty(),
            "a deleted connection was connected to"
        );
        assert_eq!(test.services.sessions.window_for(&test.key()), None);
    }

    #[gtk4::test]
    fn reset_holds_the_process_until_the_list_is_moved_aside() {
        let test = TestWindow::with_script(
            "ResetHeld",
            crate::ui::session_window::tests::Script {
                unreadable_list: true,
                ..Default::default()
            },
        );
        let state = || test.services.storage.connections().snapshot().state;
        wait_until(WAIT, || matches!(state(), ConnectionListState::Unavailable(_))).expect("the unreadable list");
        wait_until(WAIT, || test.hold.live() == 0).expect("nothing else to hold the process");

        test.window.reset_connection_list();
        assert_eq!(test.hold.live(), 1, "the reset ran without a hold");
        wait_until(WAIT, || test.hold.live() == 0).expect("the hold to end");

        assert!(
            matches!(state(), ConnectionListState::Ready(_)),
            "the hold ended before the list was moved aside"
        );
    }

    #[gtk4::test]
    fn reset_closes_its_alert_once() {
        let test = TestWindow::with_script(
            "ResetClosedOnce",
            crate::ui::session_window::tests::Script {
                unreadable_list: true,
                ..Default::default()
            },
        );
        let state = || test.services.storage.connections().snapshot().state;
        wait_until(WAIT, || matches!(state(), ConnectionListState::Unavailable(_))).expect("the unreadable list");
        test.window.on_reset_connection_list();
        wait_for_alert(&test.window);

        // With animations off, closing the alert after its click already
        // closed it logs a critical, which this makes abort the test.
        let previous = glib::log_set_always_fatal(glib::LogLevels::LEVEL_CRITICAL);
        let answered = crate::workspace::answer(&test.window, "reset");
        crate::test_support::drain_main_context();
        glib::log_set_always_fatal(previous);

        assert!(answered, "the alert has no Reset button");
        assert!(open_alert(&test.window).is_none(), "the alert stayed open");
        wait_until(WAIT, || matches!(state(), ConnectionListState::Ready(_))).expect("the list to be moved aside");
    }

    #[gtk4::test]
    fn an_edit_saved_while_the_connection_is_open_says_when_it_applies() {
        let test = TestWindow::connected("EditWhileOpen");
        let other = test
            .app
            .open_window(crate::application::WindowLaunch::Picker)
            .and_then(|window| window.downcast::<SessionWindow>().ok())
            .expect("a second window");
        wait_until(WAIT, || other.page_name() == "picker").expect("the second window's picker");

        other.send(SessionWindowInput::ConnectionSaved(test.saved.id));

        wait_until(WAIT, || {
            other
                .imp()
                .toasts
                .borrow()
                .iter()
                .any(|toast| toast.title().as_deref() == Some("Changes apply the next time you connect"))
        })
        .expect("the user to be told");
        assert_eq!(
            test.window.page_name(),
            "workspace",
            "the edit touched the open session"
        );
        assert_eq!(test.connector.calls().len(), 1, "the edit reconnected the session");
    }

    #[gtk4::test]
    fn an_edit_of_a_closed_connection_says_nothing() {
        let test = TestWindow::picker("EditWhileClosed");

        test.window.send(SessionWindowInput::ConnectionSaved(test.saved.id));
        drain_main_context();

        assert!(test.window.imp().toasts.borrow().is_empty());
        assert_eq!(test.window.page_name(), "picker");
    }
}
