//! A window of connection sessions. It holds two lists, the sessions it
//! adopted and the connects it runs, and shows what they call for: the
//! shell while it holds a session, the failed page when a connect failed
//! with nothing else to show, the connecting page for its first connect,
//! and the picker otherwise. Every connect, wherever it starts, runs
//! beside the others and its session joins the shell, each with its own
//! workspace. A disconnect tears one session's workspace down in order.
//! A workspace never moves to another session.

mod application_notification_sink;
mod connect_failed_page;
mod connect_failure_details;
mod connect_failure_view;
mod connect_flow;
mod connecting_page;
mod connections;
mod file_location_dialog;
mod imp;
mod import_from_app;
mod launch_notice;
mod locate_file;
mod notification_request;
mod notification_sink;
mod notifications;
mod other_databases;
mod picker_page;
mod resolve_file_identity;
mod secret_retry;
mod session_page;
mod session_restore;
mod session_teardown;
mod session_window_command;
mod session_window_input;
mod state_file_status;
#[cfg(test)]
pub(crate) mod tests;
mod window_actions;
mod work_notifier;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use futures::FutureExt;
use futures::future::BoxFuture;
use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::AdwApplicationWindowExt;
use tokio_util::sync::CancellationToken;

use tablepro_core::{DataModel, DatabaseDriver, DriverError, SafeModeLevel, TransportClass};
use tablepro_session::connect::StoreConnectionWrites;
use tablepro_session::registry::FileIdentity;
use tablepro_session::runtime::ProcessHold;
use tablepro_session::{
    ClaimError, ConnectError, ConnectIntent, ConnectSource, CredentialSource, MonitorSignal, PendingSession,
    RequestTarget, Session, SessionClaim, SessionKey,
};
use tablepro_storage::{ConnectionListState, CredentialDemand, SavedConnection};

pub(super) use self::connect_failed_page::ConnectFailedPage;
use self::connect_failure_view::ConnectFailureView;
pub(super) use self::connecting_page::ConnectingPage;
use self::file_location_dialog::FileCheck;
pub(crate) use self::launch_notice::LaunchNotice;
pub(super) use self::picker_page::PickerPage;
use self::resolve_file_identity::{FileResolveError, FileTarget, ResolvedFile, resolve_file_blocking};
use self::session_page::{FailedConnect, OpenSession, PendingConnect, SessionPage, TakenFailure, source_key};
use self::session_window_command::{AttemptError, ConnectFailure, Connected, SessionWindowCommand};
pub(crate) use self::session_window_input::{LibraryEdit, MovedTab, ScriptInput, SessionWindowInput, WaitingScript};
use crate::application::{AppServices, WindowHost, WindowLaunch};
use crate::runtime::{DeliverInput, InputSender};
use crate::services::connection_link::without_password;
use crate::services::secret_save_report::{ReportingCredentials, SecretSaveOutcome};
use crate::services::session_context::SessionContext;
use crate::services::setup_guide::{SetupEnding, SetupGate, should_show};
use crate::ui::connect_dialog::{ConnectDialogMode, ConnectSubmission};
use crate::ui::setup_guide::{SetupGuide, SetupGuideInit};
use crate::ui::welcome_view::WelcomeView;
use crate::ui::workspace::{Workspace, WorkspaceInit, WorkspaceInput, WorkspaceShell};
use crate::workspace::{
    ApplicationInhibit, CloseDecision, CloseGuards, CloseReason, InhibitReason, WindowInhibitor, WorkspaceHandle,
};

glib::wrapper! {
    pub struct SessionWindow(ObjectSubclass<imp::SessionWindow>)
        @extends adw::ApplicationWindow, gtk::ApplicationWindow, gtk::Window, gtk::Widget,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable,
            gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

/// What the application hands each window it opens.
pub struct SessionWindowInit {
    pub services: Rc<AppServices>,
    pub host: Rc<dyn WindowHost>,
    pub launch: WindowLaunch,
}

/// What a window keeps from its init for as long as it is open.
pub(crate) struct WindowState {
    services: Rc<AppServices>,
    /// Reaches the application's other windows.
    host: Rc<dyn WindowHost>,
    context: Rc<SessionContext>,
    // The setup guide, while it is the window's page.
    setup: RefCell<Option<SetupGuide>>,
    // Only the launch's first picker window offers the guide, once, when its library is read.
    offer_guide: Cell<bool>,
}

impl Default for SessionWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionWindow {
    pub fn new() -> Self {
        glib::Object::new()
    }

    /// Start the window on `init.launch`. Called once the window is
    /// added to the application, which gives it the id its sessions are
    /// claimed under.
    pub fn start(&self, init: SessionWindowInit) {
        let SessionWindowInit { services, host, launch } = init;
        let imp = self.imp();
        let (context, prompts) = services.window_context();
        let (input, receiver) = crate::runtime::input_queue::<SessionWindowInput>();
        let _ = imp.input.set(input.clone());
        let (tasks, hold) = (services.tasks.clone(), services.hold());
        imp.pump.replace(Some(crate::runtime::pump_inputs_with_leftovers(
            self,
            receiver,
            |window, message| window.handle_input(message),
            move |message| {
                if let Some(pending) = unadopted(message) {
                    discard_pending(pending, &tasks, &*hold);
                }
            },
        )));
        if crate::config::profile() == crate::config::Profile::Development {
            self.add_css_class("devel");
        }
        crate::ui::window_geometry::restore(self.upcast_ref(), &services.settings);
        window_actions::install(self.upcast_ref(), &input);
        self.follow_terminal_setting(&services.settings, &input);
        self.install_notifier(&input);
        self.follow_input();
        imp.prompt_presenter
            .replace(Some(crate::ui::credential_prompt::CredentialPromptPresenter::start(
                prompts, self,
            )));

        let _ = imp.close_guards.set(self.close_guards_for_window());
        imp.inhibitor
            .replace(Some(WindowInhibitor::new(ApplicationInhibit::new(self))));

        let list = services.saved_connections.clone();
        let welcome = WelcomeView::new(list.clone(), Some(services.tasks.clone()));
        crate::ui::picker::install_picker_actions(&welcome, list.clone(), input.clone());
        let picker = PickerPage::new(&welcome, self.application().as_ref());
        picker.set_project_menu(&services.project_menu.section());
        picker.follow_support_prompt(services.shows_support_prompt());
        if let Some(app) = self.application() {
            services.project_menu.attach(&app);
        }
        let searching = welcome.downgrade();
        picker.search_entry().connect_search_changed(move |entry| {
            if let Some(welcome) = searching.upgrade() {
                welcome.set_search(&entry.text());
            }
        });
        let connecting = welcome.downgrade();
        picker.search_entry().connect_activate(move |entry| {
            if let Some(welcome) = connecting.upgrade() {
                // Enter can come before search-changed, which waits for typing to pause.
                welcome.set_search(&entry.text());
                welcome.activate_first();
            }
        });
        let reset_input = input.clone();
        picker
            .banner()
            .connect_button_clicked(move |_| reset_input.deliver(SessionWindowInput::ResetConnectionList));
        let drop_input = input.clone();
        picker
            .script_banner()
            .connect_button_clicked(move |_| drop_input.deliver(SessionWindowInput::Script(ScriptInput::DropWaiting)));
        let window = self.downgrade();
        imp.list_observer.set(Some(list.connect_state_changed(move |_| {
            if let Some(window) = window.upgrade() {
                window.show_connection_list_banner();
                window.show_active_project();
                window.offer_setup_guide();
            }
        })));
        // A switch publishes no list, so the label and the radio follow the scope apart from it.
        let window = self.downgrade();
        imp.scope_observer.set(Some(list.connect_scope_changed(move || {
            if let Some(window) = window.upgrade() {
                window.show_active_project();
            }
        })));
        imp.welcome.replace(Some(welcome));
        let _ = imp.picker.set(picker);
        let offer_guide = matches!(launch, WindowLaunch::Picker) && services.claim_first_picker_window();
        let _ = imp.state.set(WindowState {
            services,
            host,
            context,
            setup: RefCell::new(None),
            offer_guide: Cell::new(offer_guide),
        });

        self.render();
        self.show_connection_list_banner();
        self.show_active_project();
        self.watch_state_files();
        input.deliver(SessionWindowInput::LoadConnections);
        self.open_launch(launch, &input);
        self.offer_setup_guide();
    }

    fn open_launch(&self, launch: WindowLaunch, input: &InputSender<SessionWindowInput>) {
        let imp = self.imp();
        match launch {
            WindowLaunch::Picker => {}
            WindowLaunch::Connect(saved) => input.deliver(SessionWindowInput::OpenSaved(saved)),
            WindowLaunch::OpenFile(file) => {
                imp.opening_file.set(true);
                imp.opened_for_file.set(true);
                input.deliver(SessionWindowInput::OpenFile(file));
            }
            // Every recorded session connects at once, beside the others.
            WindowLaunch::Restore(keys) => {
                for key in &keys {
                    input.deliver(SessionWindowInput::Restore(key.clone()));
                }
                imp.restoring.replace(keys);
            }
            WindowLaunch::Setup => self.show_setup_guide(),
        }
    }

    /// The banner over the picker that says the list cannot be read.
    #[cfg(test)]
    pub(crate) fn connection_list_banner(&self) -> Option<adw::Banner> {
        self.imp().picker.get().map(PickerPage::banner)
    }

    #[cfg(test)]
    pub(crate) fn picker_search(&self) -> Option<(gtk4::SearchBar, gtk4::SearchEntry)> {
        self.imp()
            .picker
            .get()
            .map(|picker| (picker.search_bar(), picker.search_entry()))
    }

    #[cfg(test)]
    pub(crate) fn connect_dialog(&self) -> Option<crate::ui::connect_dialog::ConnectDialog> {
        self.imp().dialog.borrow().clone()
    }

    #[cfg(test)]
    pub(crate) fn manage_tags(&self) -> Option<std::rc::Rc<crate::ui::tags::ManageTagsDialog>> {
        self.imp().manage_tags.borrow().clone()
    }

    #[cfg(test)]
    pub(crate) fn manage_projects(&self) -> Option<std::rc::Rc<crate::ui::projects::ManageProjectsDialog>> {
        self.imp().manage_projects.borrow().clone()
    }

    #[cfg(test)]
    pub(crate) fn picker_page(&self) -> Option<PickerPage> {
        self.imp().picker.get().cloned()
    }

    /// What the window's actions, pages and background work send it.
    pub(crate) fn input(&self) -> Option<InputSender<SessionWindowInput>> {
        self.imp().input.get().cloned()
    }

    pub(crate) fn send(&self, message: SessionWindowInput) {
        if let Some(input) = self.imp().input.get() {
            // Routing must see the reservation before the input queue runs.
            if matches!(&message, SessionWindowInput::ConnectFromLink(_)) {
                self.imp().link_queued.set(true);
            }
            input.deliver(message);
        }
    }

    /// On the picker with nothing under way, so a file handed to the
    /// application can open here.
    pub(crate) fn is_idle(&self) -> bool {
        let imp = self.imp();
        self.page() == SessionPage::Picker
            && !imp.opening_file.get()
            && !imp.dialog_opening.get()
            && !imp.link_queued.get()
            && imp.dialog.try_borrow().is_ok_and(|dialog| dialog.is_none())
    }

    /// Whether the window shows the session under `key` or connects it.
    /// A failed connect's claim is not a session to reopen.
    pub(crate) fn keeps_session(&self, key: &SessionKey) -> bool {
        self.holds_session(key) || self.is_connecting(key)
    }

    /// Whether the window holds logout back now, for its unsaved
    /// changes or for an export a workspace is writing.
    pub(crate) fn is_inhibiting(&self) -> bool {
        let exporting = self
            .workspaces()
            .iter()
            .filter_map(Workspace::exports)
            .any(|exports| exports.is_inhibiting());
        exporting
            || self
                .imp()
                .inhibitor
                .borrow()
                .as_ref()
                .is_some_and(WindowInhibitor::is_held)
    }

    /// A test session has no session manager to grant an inhibition.
    #[cfg(test)]
    pub(crate) fn set_inhibitor(&self, inhibitor: WindowInhibitor) {
        self.imp().inhibitor.replace(Some(inhibitor));
    }

    /// Stop the window's input and close what it still holds: its
    /// sessions and its connects. Runs once, from the application as the
    /// window goes, or from dispose.
    pub fn shutdown(&self) {
        let imp = self.imp();
        if imp.shut_down.replace(true) {
            return;
        }
        if let Some(pump) = imp.pump.take() {
            pump.abort();
        }
        if let Some(notifier) = imp.notifier.take() {
            notifier.withdraw_all();
        }
        if let Some(presenter) = imp.prompt_presenter.take() {
            presenter.abort();
        }
        self.stop_state_file_watches();
        self.forget_launch_notices();
        // Closing the window is quitting: the guide ends unseen (core ADR 0057).
        if let Some(guide) = self.state().and_then(|state| state.setup.take()) {
            guide.shutdown();
        }
        self.release_session();
        drop(imp.dialog.take());
        if let Some(welcome) = imp.welcome.take() {
            welcome.shutdown();
        }
        if let (Some(observer), Some(state)) = (imp.list_observer.take(), imp.state.get()) {
            state.services.saved_connections.disconnect_state_changed(observer);
        }
        if let (Some(observer), Some(state)) = (imp.scope_observer.take(), imp.state.get()) {
            state.services.saved_connections.disconnect_scope_changed(observer);
        }
        drop(imp.inhibitor.take());
    }

    fn state(&self) -> Option<&WindowState> {
        self.imp().state.get()
    }

    fn close_guards(&self) -> Option<&Rc<CloseGuards>> {
        self.imp().close_guards.get()
    }

    /// What the window shows, from what it holds.
    fn page(&self) -> SessionPage {
        let imp = self.imp();
        if imp.sessions.try_borrow().is_ok_and(|sessions| !sessions.is_empty()) {
            return SessionPage::Shell;
        }
        if imp.failed.try_borrow().is_ok_and(|failed| failed.is_some()) {
            return SessionPage::Failed;
        }
        match imp
            .connects
            .try_borrow()
            .ok()
            .and_then(|connects| connects.first().map(|pending| pending.id))
        {
            Some(id) => SessionPage::Connecting(id),
            None if self
                .state()
                .is_some_and(|state| state.setup.try_borrow().is_ok_and(|setup| setup.is_some())) =>
            {
                SessionPage::Setup
            }
            None => SessionPage::Picker,
        }
    }

    fn holds_session(&self, key: &SessionKey) -> bool {
        self.find_open(|open| (open.claim.key() == key).then_some(())).is_some()
    }

    /// What `pick` finds first among the window's sessions, the other
    /// databases open beside them included.
    fn find_open<R>(&self, pick: impl FnMut(&OpenSession) -> Option<R>) -> Option<R> {
        let sessions = self.imp().sessions.try_borrow().ok()?;
        sessions.iter().flat_map(OpenSession::with_databases).find_map(pick)
    }

    fn is_connecting(&self, key: &SessionKey) -> bool {
        self.imp()
            .connects
            .try_borrow()
            .is_ok_and(|connects| connects.iter().any(|pending| pending.claim.key() == key))
    }

    /// The workspace of the session in front: the one whose tab is on
    /// screen.
    pub(crate) fn workspace(&self) -> Option<Workspace> {
        self.shell()?.front()
    }

    /// The workspace of every session the window holds.
    pub(crate) fn workspaces(&self) -> Vec<Workspace> {
        self.imp().sessions.try_borrow().map_or_else(
            |_| Vec::new(),
            |sessions| {
                sessions
                    .iter()
                    .flat_map(OpenSession::with_databases)
                    .map(|open| open.workspace.clone())
                    .collect()
            },
        )
    }

    /// The workspace that holds tab `tab`.
    pub(crate) fn workspace_with_tab(&self, tab: uuid::Uuid) -> Option<Workspace> {
        self.workspaces()
            .into_iter()
            .find(|workspace| workspace.open_tabs().is_some_and(|tabs| tabs.contains(&tab)))
    }

    /// The window's shell, while it holds a session.
    pub(crate) fn shell(&self) -> Option<WorkspaceShell> {
        self.imp().shell.try_borrow().ok()?.clone()
    }

    /// The workspace of the session under `key`.
    fn session_workspace(&self, key: &SessionKey) -> Option<Workspace> {
        self.find_open(|open| (open.claim.key() == key).then(|| open.workspace.clone()))
    }

    /// The key and session of the session in front.
    pub(super) fn front_session(&self) -> Option<(SessionKey, Arc<Session>)> {
        let front = self.workspace()?;
        self.find_open(|open| (open.workspace == front).then(|| (open.claim.key().clone(), open.session.clone())))
    }

    /// The shell for the window's first session, which the later ones
    /// join. Its tree hears the connects and failures the window already
    /// has.
    fn new_shell(&self, state: &WindowState, input: &InputSender<SessionWindowInput>) -> WorkspaceShell {
        let shell = WorkspaceShell::new(self.upcast_ref(), &state.services, input.clone());
        let front = input.clone();
        shell.connect_notify_local(Some("front"), move |_, _| {
            front.deliver(SessionWindowInput::FrontChanged);
        });
        self.imp().shell.replace(Some(shell.clone()));
        self.sync_tree();
        if let Some(tree) = shell.tree() {
            for (key, (source, failure, _)) in self.imp().failures.borrow().iter() {
                tree.set_failure(key, Some((&source_name(source), failure.message.as_str())));
            }
        }
        shell
    }

    /// Every session's, for the window's own close.
    fn workspace_handles(&self) -> Vec<WorkspaceHandle> {
        self.workspaces().iter().filter_map(Workspace::prompt_handle).collect()
    }

    /// Whether any session has something to lose or a save running, read
    /// from the sessions whenever one says it changed.
    fn refresh_dirty(&self) {
        let workspaces = self.workspaces();
        let imp = self.imp();
        imp.dirty.set(workspaces.iter().any(Workspace::is_dirty));
        let saving = workspaces.iter().any(Workspace::is_saving);
        if imp.saving.replace(saving) != saving {
            self.notify_saving();
        }
        self.refresh_inhibitor();
    }

    fn handle_input(&self, message: SessionWindowInput) {
        match message {
            SessionWindowInput::OpenSaved(saved) => self.on_open_saved(*saved),
            SessionWindowInput::OpenFile(file) => self.on_open_file(file),
            SessionWindowInput::FileResolved(resolved) => self.on_file_resolved(*resolved),
            SessionWindowInput::Script(input) => self.on_script_input(input),
            SessionWindowInput::Restore(key) => self.on_restore(key),
            SessionWindowInput::RestoreSaved { id, saved } => self.on_restore_saved(id, saved.map(|saved| *saved)),
            SessionWindowInput::RestoreUnread(key) => self.end_restore(&key),
            SessionWindowInput::OpenConnectDialog => self.present_connect_dialog(ConnectDialogMode::Create, None, None),
            SessionWindowInput::ConnectFromLink(url) => self.on_connect_from_link(url),
            SessionWindowInput::ConnectFromDialog(submission) => self.on_connect_from_dialog(*submission),
            SessionWindowInput::DialogClosed => drop(self.imp().dialog.take()),
            SessionWindowInput::CancelConnect => self.on_cancel_connect(),
            SessionWindowInput::StopConnecting(key) => self.stop_connecting(&key),
            SessionWindowInput::RetryConnect => self.on_failed(|key| self.on_retry_connect(key)),
            SessionWindowInput::RetryWithNewSecret(kind) => {
                self.on_failed(|key| self.on_retry_with_new_secret(key, kind));
            }
            SessionWindowInput::EditConnection => self.on_failed(|key| self.on_edit_connection(key)),
            SessionWindowInput::Remedy { key, remedy } => self.on_remedy(key, remedy),
            SessionWindowInput::ShowConnectFailure(key) => self.on_show_connect_failure(key),
            SessionWindowInput::ForgetConnectFailure(key) => self.forget_failure(&key),
            SessionWindowInput::EditSavedConnection(id) => self.on_edit_saved_connection(id),
            SessionWindowInput::ConnectionSaved(id) => self.on_connection_saved(id),
            SessionWindowInput::Disconnect => self.on_disconnect_front(),
            SessionWindowInput::DisconnectSession(key) => self.on_disconnect(key),
            SessionWindowInput::ChooseDatabaseIn(key) => self.choose_database_in(key),
            SessionWindowInput::NewTableIn(key) => self.deliver_to(&key, WorkspaceInput::NewTableTab { schema: None }),
            SessionWindowInput::NewDatabaseIn(key) => self.deliver_to(&key, WorkspaceInput::NewDatabasePrompt),
            SessionWindowInput::NewSchemaIn(key) => self.deliver_to(&key, WorkspaceInput::NewSchemaPrompt),
            SessionWindowInput::DropDatabaseIn(key) => self.drop_database_in(key),
            SessionWindowInput::ReleaseDatabase { target, options } => self.release_database(target, options),
            SessionWindowInput::DatabaseDropFinished(target) => self.lift_reservation(&target),
            SessionWindowInput::DatabasesChanged(key) => self.databases_changed(&key),
            SessionWindowInput::OpenDatabaseIn { key, database } => self.open_database_in(&key, database),
            SessionWindowInput::MovedTab(asked) => self.on_moved_tab(asked),
            SessionWindowInput::SessionTeardownApproved(key) => self.on_session_teardown_approved(&key),
            SessionWindowInput::ShowSession(key) => self.show_session(&key),
            SessionWindowInput::NewQueryIn(key) => self.deliver_to(&key, WorkspaceInput::NewEditorTab),
            SessionWindowInput::RefreshIn(key) => self.deliver_to(&key, WorkspaceInput::RefreshCatalog),
            SessionWindowInput::NewTerminal(key) => self.open_terminal(&key, None),
            SessionWindowInput::OpenCli(key) => self.open_terminal(&key, Some(None)),
            SessionWindowInput::OpenCliIn(key, client) => self.open_terminal(&key, Some(Some(client))),
            SessionWindowInput::RunFile(key) => self.run_file(&key),
            SessionWindowInput::OpenSshShell(key) => self.open_ssh_shell(&key),
            SessionWindowInput::TerminalEnabled(on) => self.on_terminal_enabled(on),
            SessionWindowInput::FrontChanged => self.sync_actions(),
            SessionWindowInput::ReturnTab(page) => {
                if let Some(page) = page.upgrade() {
                    self.on_return_tab(&page);
                }
            }
            SessionWindowInput::SetSafeMode { key, level } => self.on_set_safe_mode(&key, level),
            SessionWindowInput::ReopenApproved(id) => self.on_reopen_approved(id),
            SessionWindowInput::CloseCurrent => self.on_close_current(),
            SessionWindowInput::Reconnect => self.on_reconnect(),
            SessionWindowInput::AllowFileAccess => self.on_allow_file_access(),
            SessionWindowInput::ResetWorkspaceLayout => self.on_reset_workspace_layout(),
            SessionWindowInput::CloseRequested(reason) => self.on_close_requested(reason),
            SessionWindowInput::DirtyChanged | SessionWindowInput::SavesInFlightChanged => self.refresh_dirty(),
            SessionWindowInput::WorkCompleted(work) => self.on_work_completed(work),
            #[cfg(feature = "terminal")]
            SessionWindowInput::TerminalNotice(notice) => self.on_terminal_notice(&notice),
            SessionWindowInput::TabsChanged => self.on_tabs_changed(),
            SessionWindowInput::FocusTab(tab) => self.on_focus_tab(tab),
            SessionWindowInput::Command(command) => match *command {
                SessionWindowCommand::Attempt { id, result } => self.on_attempt(id, result),
            },
            SessionWindowInput::LocationChosen { id, choice } => self.on_location_chosen(id, choice),
            SessionWindowInput::FileLocated { id, path } => self.on_file_located(id, path),
            SessionWindowInput::LocatedSaved(located) => self.on_located_saved(*located),
            SessionWindowInput::LoadConnections => self.on_load_connections(),
            SessionWindowInput::ResetConnectionList => self.on_reset_connection_list(),
            SessionWindowInput::SecretDeleteFailed(id, options) => self.on_secret_delete_failed(id, options),
            SessionWindowInput::DeleteConnection(id) => self.on_delete_connection(id),
            SessionWindowInput::ConfirmDelete(id, options) => self.on_confirm_delete(id, options),
            SessionWindowInput::DuplicateConnection(id) => self.on_duplicate_connection(id),
            SessionWindowInput::SetConnectionColor(id, color) => self.on_set_connection_color(id, color),
            SessionWindowInput::SetConnectionGroup(id, group) => self.on_set_connection_group(id, group),
            SessionWindowInput::SetConnectionTag(id, tag, carried) => self.on_set_connection_tag(id, tag, carried),
            SessionWindowInput::Library(edit) => self.on_library_edit(edit),
            SessionWindowInput::CreateTag { name, color, on } => self.on_create_tag(name, color, on),
            SessionWindowInput::UpdateTag(tag) => self.on_update_tag(tag),
            SessionWindowInput::DeleteTag(id) => self.on_delete_tag(id),
            SessionWindowInput::ManageTags => self.on_manage_tags(),
            SessionWindowInput::NewProject => self.on_new_project(),
            SessionWindowInput::ManageProjects => self.on_manage_projects(),
            SessionWindowInput::ExportConnections => self.on_export_connections(),
            SessionWindowInput::ImportConnections => self.on_import_connections(),
            SessionWindowInput::ConnectionsFileRead { path, bytes } => self.on_connections_file_read(path, bytes),
            SessionWindowInput::ImportPreviewed(preview) => self.on_import_previewed(*preview),
            SessionWindowInput::ImportFromApp => self.on_import_from_app(),
            SessionWindowInput::StateFileStatus(kind) => self.show_state_file_status(kind),
            SessionWindowInput::RetryStateFile(kind) => self.retry_state_file(kind),
            SessionWindowInput::ShowToast(message) => self.show_toast(&message),
            SessionWindowInput::SecretSave(outcome) => self.on_secret_save(outcome),
        }
    }

    /// The health banner's Retry, for the session in front.
    fn on_reconnect(&self) {
        if let Some((_, session)) = self.front_session() {
            session.signal(MonitorSignal::RetryNow);
        }
    }

    fn on_close_requested(&self, reason: CloseReason) {
        let CloseReason::Quit(reply) = reason;
        if let Some(guards) = self.close_guards() {
            guards.request_window_close(self, move |decision: CloseDecision| {
                // A quit that went away no longer needs the answer.
                let _ = reply.send(decision);
            });
        }
    }

    fn on_reset_workspace_layout(&self) {
        if let Some(input) = self.workspace().and_then(|workspace| workspace.sender()) {
            input.deliver(WorkspaceInput::ResetWorkspaceLayout);
        }
    }

    fn show_toast(&self, message: &str) {
        self.add_toast(crate::ui::plain_toast(message));
    }

    // The refusal toast stays until dismissed, so a save the keyring took since takes it down.
    fn on_secret_save(&self, outcome: SecretSaveOutcome) {
        match outcome {
            SecretSaveOutcome::Refused(report) => {
                let toast = self.imp().unsaved_secrets.replace(report, self);
                self.add_toast(toast);
            }
            SecretSaveOutcome::Kept => self.imp().unsaved_secrets.dismiss(),
        }
    }

    /// On the page on screen: a toast for a page left behind would never
    /// show.
    fn add_toast(&self, toast: adw::Toast) {
        #[cfg(test)]
        self.imp().toasts.borrow_mut().push(toast.clone());
        let overlay = self.imp().page_toasts.borrow().clone();
        match overlay {
            Some(overlay) => self.add_toast_to(&overlay, toast),
            None => tracing::debug!(title = ?toast.title(), "a toast with no page to show it on"),
        }
    }

    /// Show the page the window's state calls for, building it only when
    /// it changed. What a page shows lives in the window's state, so the
    /// page left behind drops with nothing of its own.
    /// Show `failed` on the failed page, built again even when the page
    /// already shows another failure, so its remedies act on this one.
    fn show_failure(&self, failed: FailedConnect) {
        let imp = self.imp();
        imp.failed.replace(Some(failed));
        imp.shown.replace(None);
        self.render();
    }

    fn render(&self) {
        let page = self.page();
        if page != SessionPage::Setup {
            self.leave_setup_guide();
        }
        if self.imp().shown.replace(Some(page)) != Some(page) {
            self.show_page(page);
        }
        self.sync_actions();
    }

    fn show_page(&self, page: SessionPage) {
        let imp = self.imp();
        let app = self.application();
        let (child, toasts, shown): (Option<gtk::Widget>, Option<adw::ToastOverlay>, ShownPage) = match page {
            SessionPage::Picker => {
                self.set_title(Some(&crate::i18n::gettext("TablePro")));
                let picker = imp.picker.get();
                (
                    picker.map(|picker| picker.clone().upcast()),
                    picker.map(PickerPage::toast_overlay),
                    ShownPage::Other,
                )
            }
            SessionPage::Connecting(id) => {
                let name = imp
                    .connects
                    .borrow()
                    .iter()
                    .find(|pending| pending.id == id)
                    .map(|pending| source_name(&pending.source))
                    .unwrap_or_default();
                let connecting = ConnectingPage::new(app.as_ref());
                let toasts = connecting.toast_overlay();
                (
                    Some(connecting.clone().upcast()),
                    Some(toasts),
                    ShownPage::Connecting(connecting, name),
                )
            }
            SessionPage::Failed => match imp.failed.borrow().as_ref() {
                Some(failed) => {
                    let view = ConnectFailureView::new(&failed.failure, &failed.source);
                    let page = ConnectFailedPage::new(
                        &view,
                        &edit_label(&failed.failure),
                        failed.failure.reenter,
                        app.as_ref(),
                    );
                    let toasts = page.toast_overlay();
                    (Some(page.clone().upcast()), Some(toasts), ShownPage::Failed(page))
                }
                None => (None, None, ShownPage::Other),
            },
            SessionPage::Shell => {
                let shell = self.shell();
                (
                    shell.clone().map(|shell| shell.upcast()),
                    shell.map(|shell| shell.toast_overlay()),
                    ShownPage::Other,
                )
            }
            SessionPage::Setup => {
                self.set_title(Some(&crate::i18n::gettext("TablePro")));
                let guide = self.state().and_then(|state| state.setup.borrow().clone());
                (
                    guide.clone().map(|guide| guide.upcast()),
                    guide.map(|guide| guide.toast_overlay()),
                    ShownPage::Other,
                )
            }
        };
        if page != SessionPage::Picker {
            imp.opened_for_file.set(false);
        }
        imp.page_toasts.replace(toasts);
        self.show_launch_notices();
        // A Cancel or Retry left as the default would take Enter on a
        // page that no longer shows it.
        self.set_default_widget(None::<&gtk::Widget>);
        // Unparented with the focus inside, GTK 4.22 keeps the focus on the detached widget and never frees the page.
        let refocus = self.content().is_some_and(|page| crate::ui::a11y::holds_focus(&page));
        if refocus {
            GtkWindowExt::set_focus(self, None::<&gtk::Widget>);
        }
        self.set_content(child.as_ref());
        if refocus {
            self.focus_first_control_after_paint();
        }
        match shown {
            ShownPage::Connecting(page, name) => page.show(&name),
            ShownPage::Failed(page) => page.show(),
            ShownPage::Other => {}
        }
    }

    // Where GTK moves the focus of a removed page once the window paints, unless something took it first.
    fn focus_first_control_after_paint(&self) {
        let Some(clock) = self.frame_clock() else {
            return;
        };
        let window = self.downgrade();
        let handler: Rc<std::cell::Cell<Option<glib::SignalHandlerId>>> = Rc::default();
        let connected = handler.clone();
        let id = clock.connect_after_paint(move |clock| {
            if let Some(id) = connected.take() {
                clock.disconnect(id);
            }
            if let Some(window) = window.upgrade()
                && GtkWindowExt::focus(&window).is_none()
            {
                window.child_focus(gtk::DirectionType::TabForward);
            }
        });
        handler.set(Some(id));
        clock.request_phase(gtk::gdk::FrameClockPhase::AFTER_PAINT);
    }

    /// Each action is enabled where it means something, and the Safe
    /// Mode levels tick the session in front's.
    fn sync_actions(&self) {
        let page = self.page();
        if let Ok(failed) = self.imp().failed.try_borrow() {
            let failure = failed.as_ref().filter(|_| page == SessionPage::Failed).map(|failed| {
                let editable = ConnectFailureView::new(&failed.failure, &failed.source).can_edit;
                (&failed.failure, editable)
            });
            window_actions::sync(self.upcast_ref(), page, failure);
        }
        #[cfg(feature = "terminal")]
        window_actions::sync_terminal(
            self.upcast_ref(),
            self.front_session().map(|(_, session)| session).as_deref(),
        );
        self.show_safe_mode();
    }

    /// A connect ended. One the window stopped, or started again after
    /// its file question, is not among its connects any more, and a
    /// connection it made is closed rather than adopted.
    fn on_attempt(&self, id: u64, result: Result<Connected, AttemptError>) {
        let position = self.imp().connects.borrow().iter().position(|pending| pending.id == id);
        let Some(position) = position else {
            if let Ok(connected) = result {
                self.discard_pending(connected.pending);
            }
            return;
        };
        if let Err(AttemptError::AskLocation(kind)) = &result {
            self.ask_about_location(id, kind);
            return;
        }
        let PendingConnect {
            claim,
            source,
            databases,
            ..
        } = self.imp().connects.borrow_mut().remove(position);
        match result {
            Ok(connected) => {
                // The tree never shows a key both connecting and open.
                self.sync_tree();
                let reopens = match claim.key() {
                    SessionKey::Saved(id) => Some(*id),
                    SessionKey::SavedIn { .. } | SessionKey::File(_) => None,
                };
                self.adopt(claim, source, connected);
                for (id, database) in databases.into_iter().filter_map(|database| Some((reopens?, database))) {
                    self.open_database(id, database);
                }
            }
            Err(AttemptError::Failed(failure)) => self.on_connect_failed(claim, source, failure, databases),
            // A location question was asked above, so this is a stop.
            Err(AttemptError::Cancelled | AttemptError::AskLocation(_)) => {
                let key = claim.key().clone();
                drop(claim);
                self.forget_session(&key);
            }
        }
        self.connects_changed();
    }

    /// With nothing else to show, the failed page says why and keeps the
    /// claim for its ways on. Beside a session or another connect, a
    /// toast says so and its Details say why. A session restored at
    /// launch that no longer opens is not tried again at the next one; a
    /// Retry that works records it again.
    /// The connection's other databases wait with the failure for the
    /// connect that brings it back.
    fn on_connect_failed(
        &self,
        claim: SessionClaim,
        source: ConnectSource,
        failure: ConnectFailure,
        databases: Vec<String>,
    ) {
        tracing::warn!(error = %failure.message, "connect failed");
        let imp = self.imp();
        let key = claim.key().clone();
        self.forget_session(&key);
        let alone = imp.sessions.borrow().is_empty() && imp.connects.borrow().is_empty();
        if alone {
            let missing = match &source {
                ConnectSource::Saved(saved) => failure.missing_file.clone().map(|missing| (saved.id, missing)),
                _ => None,
            };
            self.show_failure(FailedConnect {
                claim,
                source,
                failure,
                databases,
            });
            if let Some((id, missing)) = missing {
                self.offer_locate(id, missing);
            }
            return;
        }
        drop(claim);
        let name = source_name(&source);
        if let Some(tree) = self.shell().and_then(|shell| shell.tree()) {
            tree.set_failure(&key, Some((&name, failure.message.as_str())));
        }
        imp.failures
            .borrow_mut()
            .insert(key.clone(), (source, failure, databases));
        // The toast goes to the page that shows from here on, which may
        // be another connect's progress.
        self.connects_changed();
        self.toast_failure(&key, &name);
    }

    /// Bring the session under `key` to the front: its last tab, or a new
    /// SQL editor when it has none.
    fn show_session(&self, key: &SessionKey) {
        if let (Some(shell), Some(workspace)) = (self.shell(), self.session_workspace(key)) {
            shell.show_session(&workspace);
        }
    }

    // Off, the module leaves no action, menu item or key behind; on, its folder of client logins is swept first.
    fn follow_terminal_setting(
        &self,
        settings: &Rc<tablepro_linux_platform::AppSettings>,
        input: &crate::runtime::InputSender<SessionWindowInput>,
    ) {
        if !cfg!(feature = "terminal") {
            return;
        }
        #[cfg(feature = "terminal")]
        if settings.terminal_enabled() {
            crate::services::terminal::sweep_at_start();
        }
        window_actions::show_terminal(self.upcast_ref(), input, settings.terminal_enabled());
        let changed = input.clone();
        let handler = settings.connect_terminal_enabled_changed(move |on| {
            changed.deliver(SessionWindowInput::TerminalEnabled(on));
        });
        self.imp()
            .terminal_setting
            .replace(Some(crate::ui::handler_guard::HandlerGuard::new(
                settings.gio(),
                handler,
            )));
    }

    #[cfg(feature = "terminal")]
    fn on_terminal_enabled(&self, on: bool) {
        if let Some(input) = self.imp().input.get() {
            window_actions::show_terminal(self.upcast_ref(), input, on);
        }
        if on {
            std::thread::spawn(crate::services::terminal::sweep);
            self.sync_actions();
            return;
        }
        for workspace in self.workspaces() {
            if let Some(input) = workspace.sender() {
                input.deliver(WorkspaceInput::Terminal(crate::ui::workspace::TerminalInput::Disabled));
            }
        }
    }

    #[cfg(not(feature = "terminal"))]
    fn on_terminal_enabled(&self, _on: bool) {}

    // `client` is none for the shell, else the client by name or, with none named, the first one found. A session
    // closed since its action ran has no workspace left, and the request goes with it.
    #[cfg(feature = "terminal")]
    fn open_terminal(&self, key: &SessionKey, client: Option<Option<String>>) {
        use crate::ui::workspace::{TerminalInput, TerminalOpen};
        let open = match client {
            Some(name) => TerminalOpen::Client { name, script: None },
            None => TerminalOpen::Shell,
        };
        self.deliver_to(key, WorkspaceInput::Terminal(TerminalInput::Open(open)));
    }

    #[cfg(not(feature = "terminal"))]
    fn open_terminal(&self, _key: &SessionKey, _client: Option<Option<String>>) {}

    #[cfg(feature = "terminal")]
    fn run_file(&self, key: &SessionKey) {
        self.deliver_to(
            key,
            WorkspaceInput::Terminal(crate::ui::workspace::TerminalInput::RunFile),
        );
    }

    #[cfg(not(feature = "terminal"))]
    fn run_file(&self, _key: &SessionKey) {}

    #[cfg(feature = "terminal")]
    fn open_ssh_shell(&self, key: &SessionKey) {
        use crate::ui::workspace::{TerminalInput, TerminalOpen};
        self.deliver_to(
            key,
            WorkspaceInput::Terminal(TerminalInput::Open(TerminalOpen::SshShell)),
        );
    }

    #[cfg(not(feature = "terminal"))]
    fn open_ssh_shell(&self, _key: &SessionKey) {}

    fn deliver_to(&self, key: &SessionKey, message: WorkspaceInput) {
        if let Some(input) = self.session_workspace(key).and_then(|workspace| workspace.sender()) {
            input.deliver(message);
        }
    }

    /// A tab belongs to its session, and a session to one window. A tab
    /// that landed here goes back to its session's view, where the drag
    /// took it from; one whose session closed meanwhile closes, since that
    /// close already asked about it.
    fn on_return_tab(&self, page: &adw::TabPage) {
        let (Some(shell), Some(app)) = (self.shell(), self.application()) else {
            return;
        };
        let view = shell.tab_view();
        if crate::ui::workspace::page_position(&view, page).is_none() {
            return;
        }
        let owner = app
            .windows()
            .into_iter()
            .filter_map(|window| window.downcast::<SessionWindow>().ok())
            .filter_map(|window| window.shell())
            .find(|other| other.owner_of(page).is_some());
        let Some(owner) = owner else {
            view.close_page(page);
            return;
        };
        let target = owner.tab_view();
        let left_at = owner.take_departure(page);
        if target == view {
            if let Some(position) = left_at {
                view.reorder_page(page, position.min(view.n_pages() - 1));
            }
        } else {
            let position = left_at.unwrap_or(i32::MAX).min(target.n_pages());
            view.transfer_page(page, &target, position);
        }
    }

    /// Start the session that connected and build its workspace in the
    /// window's shell, which the first session builds.
    fn adopt(&self, claim: SessionClaim, source: ConnectSource, connected: Connected) {
        let Connected {
            pending,
            saved,
            secrets,
            session_only,
        } = connected;
        let (Some(state), Some(_), Some(input)) = (self.state(), self.close_guards(), self.input()) else {
            self.discard_pending(pending);
            return;
        };
        let key = claim.key().clone();
        let refused = input.clone();
        let credentials: Arc<dyn CredentialSource> = Arc::new(ReportingCredentials::new(
            state.context.session_credentials(saved.as_ref(), &session_only),
            move |outcome| refused.deliver(SessionWindowInput::SecretSave(outcome)),
        ));
        let session = Session::start(pending, state.context.session_deps(credentials));
        claim.attach(&session);
        self.remember_session(&key, saved.as_ref());
        if let ConnectSource::Intent(intent) = &source
            && let Err(error) = state
                .services
                .settings
                .set_connect_dialog_driver(&intent.request.metadata.driver_id)
        {
            tracing::warn!(%error, "could not remember the connect dialog driver");
        }
        let shell = self.shell().unwrap_or_else(|| self.new_shell(state, &input));
        let Some(workspace) = self.new_workspace(key.clone(), &session, &shell) else {
            drop(session.begin_shutdown());
            return;
        };
        self.imp()
            .sessions
            .borrow_mut()
            .push(OpenSession::new(claim, session, workspace.clone()));
        self.render();
        shell.add_session(&workspace);
        workspace.start();
        // The picker that asked is gone from view, so a session that runs no SQL hands the question on.
        let waiting = self.imp().waiting_scripts.take();
        self.show_waiting_scripts();
        self.open_scripts_in(&workspace, waiting);
        self.sync_actions();
        if let Some(outcome) = secrets {
            self.on_secret_save(outcome);
        }
        if let SessionKey::Saved(id) = key {
            self.touch_last_opened(id);
        }
    }

    /// The workspace that shows `session` in `shell`, wired to the
    /// window.
    fn new_workspace(&self, key: SessionKey, session: &Arc<Session>, shell: &WorkspaceShell) -> Option<Workspace> {
        let (Some(state), Some(guards), Some(input)) = (self.state(), self.close_guards(), self.input()) else {
            return None;
        };
        let workspace = Workspace::new(WorkspaceInit {
            key,
            session: session.clone(),
            services: state.services.clone(),
            context: state.context.clone(),
            window: self.clone().upcast(),
            close_guards: guards.clone(),
            shell: shell.clone(),
        });
        self.connect_workspace(&workspace, &input);
        Some(workspace)
    }

    fn connect_workspace(&self, workspace: &Workspace, input: &InputSender<SessionWindowInput>) {
        let dirty = input.clone();
        workspace.connect_dirty_changed(move |_, _| dirty.deliver(SessionWindowInput::DirtyChanged));
        let saves = input.clone();
        workspace.connect_saves_in_flight_changed(move |_, _| saves.deliver(SessionWindowInput::SavesInFlightChanged));
        self.follow_workspace_tabs(workspace, input);
    }

    fn discard_pending(&self, pending: PendingSession) {
        if let Some(state) = self.state() {
            discard_pending(pending, &state.services.tasks, &*state.services.hold());
        }
    }

    /// Claim the key, then connect, so a second window asking for the
    /// same database brings the first forward instead of connecting.
    fn claim(&self, key: SessionKey) -> Option<SessionClaim> {
        let state = self.state()?;
        match state.context.sessions.claim(key.clone(), self.id()) {
            Ok(claim) => Some(claim),
            Err(ClaimError::AlreadyOpen { window_id }) => {
                // A window that stayed to say the owner could not be
                // shown is the user's picker from then on.
                let opened_for_file = self.imp().opened_for_file.replace(false);
                let presented = self.present_owner(window_id, &key);
                if presented {
                    self.hand_waiting_scripts_to(window_id, &key);
                }
                if presented && opened_for_file {
                    self.close();
                }
                None
            }
        }
    }

    /// False when the owner could not be brought forward, and this
    /// window says so instead.
    fn present_owner(&self, window_id: u32, key: &SessionKey) -> bool {
        let presented = self
            .state()
            .is_some_and(|state| state.host.present_session(window_id, key));
        if !presented {
            self.show_toast(&crate::i18n::gettext(
                "This connection is already open in another window.",
            ));
        }
        presented
    }

    /// The claim for a connect to `key`, unless the window shows that
    /// session already, which comes forward, or connects it already. A
    /// failed page about another key goes first; one about this key hands
    /// its claim over, since the dialog may be editing that connection.
    fn claim_for(&self, key: &SessionKey) -> Option<SessionClaim> {
        if self.holds_session(key) {
            self.show_session(key);
            return None;
        }
        if self.is_connecting(key) {
            return None;
        }
        match self.imp().failed.take() {
            Some(FailedConnect {
                claim,
                source,
                failure,
                databases,
            }) if claim.key() == key => {
                // The connect this claim starts takes them, as it takes
                // a failure beside the window's sessions.
                self.imp()
                    .failures
                    .borrow_mut()
                    .insert(key.clone(), (source, failure, databases));
                Some(claim)
            }
            failed => {
                let left = failed.is_some();
                drop(failed);
                let claim = self.claim(key.clone());
                if claim.is_none() && left {
                    self.render();
                }
                claim
            }
        }
    }

    /// Every connect starts here, whatever asked for it: the picker, the
    /// tree, the connect dialog, a file, a restore, a Retry or MCP.
    fn connect(&self, source: ConnectSource, demand: CredentialDemand) {
        if let Some(claim) = self.claim_for(&source_key(&source)) {
            self.start_connect(claim, source, None, demand);
        }
    }

    /// Connect with the failed page's claim when there is one, else as
    /// any connect does.
    /// Connect `source` with `claim`, or a claim of its own, and open
    /// `databases` beside it once it joins: a reconnect's or a restore's.
    pub(super) fn connect_reopening(
        &self,
        claim: Option<SessionClaim>,
        source: ConnectSource,
        demand: CredentialDemand,
        databases: Vec<String>,
    ) {
        let key = source_key(&source);
        let claim = match claim {
            Some(claim) => claim,
            None => match self.claim_for(&key) {
                Some(claim) => claim,
                None => {
                    self.open_beside(&key, databases);
                    return;
                }
            },
        };
        if let Some(mut pending) = self.spawn_connect(claim, source, None, demand) {
            pending.databases.extend(databases);
            self.imp().connects.borrow_mut().push(pending);
        }
        self.connects_changed();
    }

    /// Open `databases` beside the connection under `key` that is open or
    /// connecting already, in this window or the one that holds it.
    fn open_beside(&self, key: &SessionKey, databases: Vec<String>) {
        let SessionKey::Saved(id) = *key else {
            return;
        };
        if self.holds_session(key) {
            for database in databases {
                self.open_database(id, database);
            }
            return;
        }
        let joined = {
            let mut connects = self.imp().connects.borrow_mut();
            match connects.iter_mut().find(|pending| pending.claim.key() == key) {
                Some(pending) => {
                    pending.databases.extend(databases.iter().cloned());
                    true
                }
                None => false,
            }
        };
        if joined {
            return;
        }
        // Another window holds the connection, and its databases open
        // there.
        let owner = self
            .state()
            .and_then(|state| state.context.sessions.window_for(key))
            .filter(|owner| *owner != self.id());
        let owner = owner.and_then(|owner| {
            self.application()?
                .windows()
                .into_iter()
                .filter_map(|window| window.downcast::<SessionWindow>().ok())
                .find(|window| window.id() == owner)
        });
        if let Some(owner) = owner {
            owner.open_beside(key, databases);
        }
    }

    fn connect_with(&self, claim: Option<SessionClaim>, source: ConnectSource, demand: CredentialDemand) {
        match claim {
            Some(claim) => self.start_connect(claim, source, None, demand),
            None => self.connect(source, demand),
        }
    }

    fn on_open_saved(&self, saved: SavedConnection) {
        // A picker another window deleted the entry under still lists it.
        match self.saved_as_stored(&saved) {
            Some(saved) => self.connect(ConnectSource::Saved(Box::new(saved)), CredentialDemand::default()),
            None => self.show_toast(&crate::i18n::gettext("The connection was deleted.")),
        }
    }

    /// The file is resolved off the GTK thread: canonicalizing its path
    /// and matching it against the saved connections read the disk.
    fn on_open_file(&self, file: gio::File) {
        let Some(state) = self.state() else {
            return;
        };
        self.imp().opening_file.set(true);
        let path = file.path();
        let uri = file.uri().to_string();
        let resolving_uri = uri.clone();
        let connections = state.services.storage.connections().clone();
        let drivers = state.services.drivers.clone();
        let resolving = state
            .services
            .tasks
            .spawn_blocking_task(move || resolve_file_blocking(path, resolving_uri, &connections, &drivers));
        let input = self.input();
        glib::spawn_future_local(async move {
            let resolved = resolving.await.unwrap_or_else(|failure| ResolvedFile {
                uri,
                target: Err(FileResolveError::Interrupted(failure)),
            });
            if let Some(input) = input {
                input.deliver(SessionWindowInput::FileResolved(Box::new(resolved)));
            }
        });
    }

    /// A file restored under a key it no longer resolves to would be
    /// reopened under both, so that key is forgotten.
    fn on_file_resolved(&self, resolved: ResolvedFile) {
        self.imp().opening_file.set(false);
        let ResolvedFile { uri, target } = resolved;
        let arrived = SessionKey::File(uri.clone());
        self.end_restore(&arrived);
        match target {
            Ok(FileTarget::Saved(saved)) => {
                self.forget_unclaimed(&arrived);
                self.on_open_saved(*saved);
            }
            Ok(FileTarget::File(identity)) => {
                if identity.uri != uri {
                    self.forget_unclaimed(&arrived);
                }
                self.connect(ConnectSource::File(identity), CredentialDemand::default());
            }
            Ok(FileTarget::Script) => {
                self.forget_unclaimed(&arrived);
                self.on_open_script(gio::File::for_uri(&uri));
            }
            Err(error) => {
                tracing::warn!(%error, uri = %without_password(&uri), "could not open the file");
                self.forget_unclaimed(&arrived);
                let message = file_failure_message(&uri, &error);
                if !matches!(self.page(), SessionPage::Picker | SessionPage::Failed) {
                    self.show_toast(&message);
                    return;
                }
                let Some(claim) = self.claim_for(&arrived) else {
                    return;
                };
                self.show_failure(FailedConnect {
                    claim,
                    source: ConnectSource::File(FileIdentity::new(None, uri)),
                    failure: ConnectFailure::new(message),
                    databases: Vec::new(),
                });
            }
        }
    }

    // Sessions still to restore, connecting, or reading their saved tabs may hold a script in a tab
    // that is not there yet.
    pub(crate) fn settling(&self) -> bool {
        let imp = self.imp();
        !imp.restoring.try_borrow().is_ok_and(|restoring| restoring.is_empty())
            || !imp.connects.try_borrow().is_ok_and(|connects| connects.is_empty())
            || !imp
                .sessions
                .try_borrow()
                .is_ok_and(|sessions| sessions.iter().all(|open| !open.databases.is_opening()))
            || self.workspaces().iter().any(Workspace::tabs_loading)
    }

    // Every window: while a script waited, a tab bound to its file may have come back in another one.
    fn focus_bound_tab(&self, file: &gio::File) -> bool {
        self.application()
            .is_some_and(|app| Self::focus_tab_bound_to(&app, file))
    }

    // A workspace handling input answers no lookup, so the caller checks its own tabs itself.
    pub(crate) fn focus_tab_bound_to(app: &impl IsA<gtk::Application>, file: &gio::File) -> bool {
        let found = app
            .windows()
            .into_iter()
            .filter_map(|window| window.downcast::<SessionWindow>().ok())
            .find_map(|window| window.script_tab(file).map(|tab| (window, tab)));
        let Some((window, tab)) = found else {
            return false;
        };
        window.send(SessionWindowInput::FocusTab(tab));
        window.present();
        true
    }

    pub(crate) fn script_tab(&self, file: &gio::File) -> Option<uuid::Uuid> {
        self.workspaces()
            .iter()
            .find_map(|workspace| workspace.editor_tab_for(file))
    }

    // Read the way Open SQL File reads, with the same limit and messages.
    fn on_script_input(&self, input: ScriptInput) {
        match input {
            ScriptInput::Open(file) => self.on_open_script(file),
            ScriptInput::Loaded { file, text, target } => self.on_script_loaded(file, text, target),
            ScriptInput::Shared { title, sql } => {
                let target = self.relational_front().and_then(|workspace| workspace.key());
                self.place_waiting_script(WaitingScript::Shared { title, sql }, target);
            }
            ScriptInput::For { key, scripts } => self.on_scripts_for(key, scripts),
            ScriptInput::DropWaiting => {
                self.imp().waiting_scripts.borrow_mut().clear();
                self.show_waiting_scripts();
            }
        }
    }

    fn relational_front(&self) -> Option<Workspace> {
        self.workspace()
            .filter(|workspace| workspace.data_model() == Some(DataModel::Relational))
    }

    // The session in front now is the one it goes to, even if another comes forward during a slow read.
    fn on_open_script(&self, file: gio::File) {
        let Some(input) = self.input() else {
            return;
        };
        let target = self.relational_front().and_then(|workspace| workspace.key());
        glib::spawn_future_local(async move {
            let text = crate::ui::editor::load_text(&file).await;
            input.deliver(SessionWindowInput::Script(ScriptInput::Loaded { file, text, target }));
        });
    }

    fn on_script_loaded(&self, file: gio::File, text: Result<String, String>, target: Option<SessionKey>) {
        let text = match text {
            Ok(text) => text,
            Err(reason) => {
                let name = file.parse_name().to_string();
                self.show_toast(&crate::i18n::gettext_f(
                    "{file} could not be opened. {reason}",
                    &[("file", &name), ("reason", &reason)],
                ));
                return;
            }
        };
        if self.focus_bound_tab(&file) {
            return;
        }
        self.place_waiting_script(WaitingScript::File { file, text }, target);
    }

    // A script opens in the relational session in front and is never run.
    fn place_waiting_script(&self, script: WaitingScript, target: Option<SessionKey>) {
        let chosen = target.and_then(|key| {
            self.workspaces()
                .into_iter()
                .find(|workspace| workspace.key().as_ref() == Some(&key))
        });
        let front = chosen
            .or_else(|| self.workspace())
            .filter(|workspace| workspace.data_model() == Some(DataModel::Relational))
            .and_then(|workspace| workspace.sender());
        match front {
            Some(input) => input.deliver(script_input(script)),
            None if self.page() != SessionPage::Shell => self.wait_for_session(script),
            None => self.ask_elsewhere(vec![script]),
        }
    }

    fn wait_for_session(&self, script: WaitingScript) {
        {
            let mut waiting = self.imp().waiting_scripts.borrow_mut();
            waiting.retain(|kept| !kept.same_as(&script));
            waiting.push(script);
        }
        self.show_waiting_scripts();
    }

    // A session that holds keys or documents runs no SQL, so the script
    // asks for a connection in a window of its own.
    fn ask_elsewhere(&self, scripts: Vec<WaitingScript>) {
        if scripts.is_empty() {
            return;
        }
        let window = self
            .application()
            .and_downcast::<crate::application::TableProApplication>()
            .and_then(|app| app.open_window(WindowLaunch::Picker))
            .and_downcast::<SessionWindow>();
        let Some(window) = window else {
            tracing::warn!("no window to open a SQL file in");
            return;
        };
        for script in scripts {
            window.send(SessionWindowInput::Script(match script {
                WaitingScript::File { file, text } => ScriptInput::Loaded {
                    file,
                    text: Ok(text),
                    target: None,
                },
                WaitingScript::Shared { title, sql } => ScriptInput::Shared { title, sql },
            }));
        }
    }

    // Only to a session that has joined there: one still connecting could fail or be cancelled, and
    // the scripts would no longer be asked for anywhere.
    fn hand_waiting_scripts_to(&self, window_id: u32, key: &SessionKey) {
        let Some(owner) = self
            .application()
            .and_then(|app| app.window_by_id(window_id))
            .and_downcast::<SessionWindow>()
        else {
            return;
        };
        if self.imp().waiting_scripts.borrow().is_empty() {
            return;
        }
        if !owner
            .workspaces()
            .iter()
            .any(|workspace| workspace.key().as_ref() == Some(key))
        {
            self.show_toast(&crate::i18n::gettext(
                "That connection is still connecting in another window. Choose it again once it is open.",
            ));
            return;
        }
        let scripts = self.imp().waiting_scripts.take();
        owner.send(SessionWindowInput::Script(ScriptInput::For {
            key: key.clone(),
            scripts,
        }));
        self.show_waiting_scripts();
    }

    // The session left between the hand-over and now: they wait here instead, behind the picker's banner.
    fn on_scripts_for(&self, key: SessionKey, scripts: Vec<WaitingScript>) {
        match self
            .workspaces()
            .into_iter()
            .find(|workspace| workspace.key().as_ref() == Some(&key))
        {
            Some(workspace) => self.open_scripts_in(&workspace, scripts),
            None => {
                for script in scripts {
                    self.wait_for_session(script);
                }
            }
        }
    }

    // A session that runs no SQL leaves them waiting for one that does.
    fn open_scripts_in(&self, workspace: &Workspace, scripts: Vec<WaitingScript>) {
        let scripts: Vec<WaitingScript> = scripts
            .into_iter()
            .filter(|script| !script.file().is_some_and(|file| self.focus_bound_tab(file)))
            .collect();
        let input = workspace
            .sender()
            .filter(|_| workspace.data_model() == Some(DataModel::Relational));
        match input {
            Some(input) => {
                for script in scripts {
                    input.deliver(script_input(script));
                }
            }
            None => self.ask_elsewhere(scripts),
        }
    }

    fn show_waiting_scripts(&self) {
        let Some(picker) = self.imp().picker.get() else {
            return;
        };
        let banner = picker.script_banner();
        let title = waiting_title(&self.imp().waiting_scripts.borrow());
        match title {
            Some(title) => {
                banner.set_title(&title);
                banner.set_revealed(true);
            }
            None => banner.set_revealed(false),
        }
    }

    #[cfg(test)]
    pub(crate) fn script_banner(&self) -> Option<adw::Banner> {
        self.imp().picker.get().map(PickerPage::script_banner)
    }

    #[cfg(test)]
    pub(crate) fn toast_titles(&self) -> Vec<String> {
        self.imp()
            .toasts
            .borrow()
            .iter()
            .filter_map(|toast| toast.title().map(String::from))
            .collect()
    }

    /// The dialog may be editing a connection the window shows or already
    /// connects, or one open in another window: its edits are kept for
    /// that connection's next connect.
    fn on_connect_from_dialog(&self, submission: ConnectSubmission) {
        let ConnectSubmission { request, pending_save } = submission;
        let key = SessionKey::Saved(pending_save.connection.id);
        match self.claim_for(&key) {
            Some(claim) => self.start_connect(
                claim,
                ConnectSource::Intent(Box::new(ConnectIntent {
                    key,
                    request,
                    pending_save: Some(pending_save),
                })),
                None,
                CredentialDemand::default(),
            ),
            None => self.persist_pending_save(pending_save),
        }
    }

    fn start_connect(
        &self,
        claim: SessionClaim,
        source: ConnectSource,
        answer: Option<bool>,
        demand: CredentialDemand,
    ) {
        if let Some(pending) = self.spawn_connect(claim, source, answer, demand) {
            self.imp().connects.borrow_mut().push(pending);
        }
        self.connects_changed();
    }

    /// Start connecting `source` under a new id, and give back what the
    /// window keeps of it. `answer` is how the user chose to open a
    /// database file on a filesystem whose locking the engines cannot
    /// trust, once asked. The key's last failure goes: this connect
    /// speaks for it now.
    fn spawn_connect(
        &self,
        claim: SessionClaim,
        source: ConnectSource,
        answer: Option<bool>,
        demand: CredentialDemand,
    ) -> Option<PendingConnect> {
        let state = self.state()?;
        let imp = self.imp();
        let id = imp.next_connect.get().wrapping_add(1);
        imp.next_connect.set(id);
        let key = claim.key();
        // Whatever brings a failed connection back reopens the other
        // databases its failure kept.
        let databases = match imp.failures.borrow_mut().remove(key) {
            Some((_, _, databases)) => {
                if let Some(tree) = self.shell().and_then(|shell| shell.tree()) {
                    tree.set_failure(key, None);
                }
                databases
            }
            None => Vec::new(),
        };
        let cancel = CancellationToken::new();
        let check = self.file_check(&source, answer);
        let work = connect_work(state, &source, check, demand, cancel.clone());
        self.deliver_attempt(work, id);
        Some(PendingConnect {
            id,
            claim,
            source,
            cancel,
            demand,
            databases,
        })
    }

    /// The tree and the page follow the window's connects.
    fn connects_changed(&self) {
        self.sync_tree();
        self.render();
    }

    /// The tree shows a row connecting for each connect the window runs,
    /// and sets none itself.
    fn sync_tree(&self) {
        let Some(shell) = self.shell() else {
            return;
        };
        let connects: Vec<(SessionKey, String)> = self
            .imp()
            .connects
            .borrow()
            .iter()
            .map(|pending| (pending.claim.key().clone(), source_name(&pending.source)))
            .collect();
        if let Some(tree) = shell.tree() {
            tree.set_connects(&connects);
        }
    }

    /// Stop the connect for `key`. A result that still lands finds none
    /// waiting for it and is closed.
    fn stop_connecting(&self, key: &SessionKey) {
        let stopped = {
            let mut connects = self.imp().connects.borrow_mut();
            connects
                .iter()
                .position(|pending| pending.claim.key() == key)
                .map(|position| connects.remove(position))
        };
        if let Some(stopped) = stopped {
            self.drop_connect(stopped);
            self.connects_changed();
        }
    }

    /// Stop every connect the window runs.
    fn stop_connects(&self) {
        let stopped = match self.imp().connects.try_borrow_mut() {
            Ok(mut connects) => std::mem::take(&mut *connects),
            Err(_) => {
                tracing::warn!("the window's connects were stopped while they were read");
                return;
            }
        };
        for pending in stopped {
            self.drop_connect(pending);
        }
    }

    fn drop_connect(&self, pending: PendingConnect) {
        let PendingConnect { claim, cancel, .. } = pending;
        cancel.cancel();
        let key = claim.key().clone();
        drop(claim);
        self.forget_session(&key);
    }

    fn deliver_attempt(&self, work: BoxFuture<'static, Result<Connected, AttemptError>>, id: u64) {
        let Some(state) = self.state() else {
            return;
        };
        let input = self.input();
        let (tasks, hold) = (state.services.tasks.clone(), state.services.hold());
        crate::runtime::spawn_and_deliver(&state.services.tasks, work, move |outcome| {
            let result = outcome.unwrap_or_else(|failure| {
                Err(AttemptError::Failed(ConnectFailure::new(
                    crate::ui::error_text::task_failure_message(&failure),
                )))
            });
            let Some(input) = input else {
                return;
            };
            let attempt = SessionWindowCommand::Attempt { id, result };
            if let Err(unsent) = input.send(SessionWindowInput::Command(Box::new(attempt)))
                && let Some(pending) = unadopted(unsent.0)
            {
                discard_pending(pending, &tasks, &*hold);
            }
        });
    }

    /// The connecting page's Cancel stops every connect, since the window
    /// has nothing else; the failed page's Choose Connection leaves it.
    fn on_cancel_connect(&self) {
        match self.page() {
            SessionPage::Connecting(_) => self.stop_connects(),
            SessionPage::Failed => drop(self.imp().failed.take()),
            SessionPage::Picker | SessionPage::Shell | SessionPage::Setup => return,
        }
        self.connects_changed();
    }

    // The failure page's buttons act on the connect that failed.
    fn on_failed(&self, act: impl FnOnce(&SessionKey)) {
        if let Some(key) = self.failed_key() {
            act(&key);
        }
    }

    fn failed_key(&self) -> Option<SessionKey> {
        self.imp()
            .failed
            .borrow()
            .as_ref()
            .map(|failed| failed.claim.key().clone())
    }

    /// Read the last failure for `key`: the failed page's, or one beside
    /// the window's sessions.
    pub(super) fn with_failure<R>(
        &self,
        key: &SessionKey,
        read: impl FnOnce(&ConnectSource, &ConnectFailure) -> R,
    ) -> Option<R> {
        let imp = self.imp();
        if let Some(failed) = imp.failed.borrow().as_ref().filter(|failed| failed.claim.key() == key) {
            return Some(read(&failed.source, &failed.failure));
        }
        imp.failures
            .borrow()
            .get(key)
            .map(|(source, failure, _)| read(source, failure))
    }

    /// Take the last failure for `key` to act on it, with the failed
    /// page's claim when it is the page's.
    pub(super) fn take_failure(&self, key: &SessionKey) -> Option<TakenFailure> {
        let imp = self.imp();
        let page = imp.failed.borrow_mut().take_if(|failed| failed.claim.key() == key);
        if let Some(FailedConnect {
            claim,
            source,
            databases,
            ..
        }) = page
        {
            return Some(TakenFailure {
                claim: Some(claim),
                source,
                databases,
            });
        }
        let (source, _, databases) = imp.failures.borrow_mut().remove(key)?;
        if let Some(tree) = self.shell().and_then(|shell| shell.tree()) {
            tree.set_failure(key, None);
        }
        Some(TakenFailure {
            claim: None,
            source,
            databases,
        })
    }

    /// Drop the last failure for `key` beside the window's sessions, and
    /// the tree's row for it when no saved connection names it.
    fn forget_failure(&self, key: &SessionKey) {
        if self.imp().failures.borrow_mut().remove(key).is_some()
            && let Some(tree) = self.shell().and_then(|shell| shell.tree())
        {
            tree.set_failure(key, None);
        }
    }

    /// Connect again from where the failed connect came from, reading
    /// the keyring again.
    fn on_retry_connect(&self, key: &SessionKey) {
        if let Some(taken) = self.take_failure(key) {
            self.reconnect(taken, CredentialDemand::default());
        }
    }

    /// Connect `source` again as it is now: a file is resolved again,
    /// since it may have moved, and a saved connection read as saved now,
    /// since another window may have edited or deleted it.
    fn reconnect(&self, taken: TakenFailure, demand: CredentialDemand) {
        let TakenFailure {
            claim,
            source,
            databases,
        } = taken;
        match source {
            ConnectSource::File(identity) => {
                drop(claim);
                self.render();
                self.on_open_file(gio::File::for_uri(&identity.uri));
            }
            ConnectSource::Saved(saved) => match self.saved_as_stored(&saved) {
                Some(current) => {
                    self.connect_reopening(claim, ConnectSource::Saved(Box::new(current)), demand, databases)
                }
                None => {
                    drop(claim);
                    self.render();
                    self.show_toast(&crate::i18n::gettext("The connection was deleted."));
                }
            },
            // An edited connection's retry brings its databases back too.
            source => self.connect_reopening(claim, source, demand, databases),
        }
    }

    /// Edit Connection for a failed connect. A saved connection opens as
    /// an Edit of the entry as saved now, whose Save connects again; a
    /// new one reopens the connect dialog on what was typed.
    fn on_edit_connection(&self, key: &SessionKey) {
        let edit = self.with_failure(key, |source, failure| {
            (
                match source {
                    ConnectSource::Saved(saved) => Some((**saved).clone()),
                    _ => None,
                },
                connections::prefill_for(source),
                failure.remedy.map(crate::ui::connect_dialog::remedy_field),
            )
        });
        let Some((saved, prefill, focus)) = edit else {
            return;
        };
        match (saved, prefill) {
            (Some(saved), _) => match self.saved_as_stored(&saved) {
                Some(current) => self.present_connect_dialog(ConnectDialogMode::Edit(Box::new(current)), None, focus),
                None => self.show_toast(&crate::i18n::gettext("The connection was deleted.")),
            },
            (None, Some(prefill)) => {
                // What was typed becomes a new connection, under another
                // id, so this failure is left with nothing to try again.
                self.forget_failure(key);
                self.present_connect_dialog(ConnectDialogMode::Create, Some(prefill), focus);
            }
            (None, None) => {}
        }
    }

    fn on_disconnect_front(&self) {
        if let Some((key, _)) = self.front_session() {
            self.on_disconnect(key);
        }
    }

    fn on_session_teardown_approved(&self, key: &SessionKey) {
        if self.tear_down_session(key) {
            tracing::info!("disconnected");
        }
    }

    /// Close the session under `key` through its own prompts, then tear
    /// it down. A connection's other databases go with it, under one
    /// question for all of them. The window's other sessions and connects
    /// go on.
    fn on_disconnect(&self, key: SessionKey) {
        let (Some(handles), Some(guards)) = (self.teardown_handles(&key), self.close_guards()) else {
            return;
        };
        let approved = move || SessionWindowInput::SessionTeardownApproved(key.clone());
        guards.begin_teardown();
        if guards.may_tear_down(&handles) {
            self.send(approved());
            return;
        }
        let input = self.input();
        guards.ask_tear_down(self.upcast_ref(), &handles, move |decision| {
            if decision == CloseDecision::Approved
                && let Some(input) = input
            {
                input.deliver(approved());
            }
        });
    }

    /// The prompt handles of the session under `key` and of the other
    /// databases open beside it, which a teardown of it takes too.
    fn teardown_handles(&self, key: &SessionKey) -> Option<Vec<WorkspaceHandle>> {
        self.find_open(|open| {
            (open.claim.key() == key).then(|| {
                open.with_databases()
                    .filter_map(|open| open.workspace.prompt_handle())
                    .collect()
            })
        })
    }

    /// Ctrl+W: the tab on screen closes through its session's prompts,
    /// and with no tab on screen the window closes through its own.
    fn on_close_current(&self) {
        let shown = self
            .shell()
            .is_some_and(|shell| shell.tab_view().selected_page().is_some());
        match self
            .workspace()
            .filter(|_| shown)
            .and_then(|workspace| workspace.sender())
        {
            Some(input) => input.deliver(WorkspaceInput::CloseActiveWorkspaceTab),
            None => self.close(),
        }
    }

    fn close_guards_for_window(&self) -> Rc<CloseGuards> {
        let guards = CloseGuards::new();
        let window = self.downgrade();
        guards.set_window_preflight(move || {
            let window = window.clone();
            let discarded = Rc::new(std::cell::Cell::new(None));
            Rc::new(move |_| {
                let window = window.upgrade();
                let discarded = discarded.clone();
                Box::pin(async move {
                    match window {
                        Some(window) => window.confirm_state_files_before_close(&discarded).await,
                        None => CloseDecision::Approved,
                    }
                })
            })
        });
        let window = self.downgrade();
        guards.connect_window(
            self,
            move || {
                window
                    .upgrade()
                    .map(|window| window.workspace_handles())
                    .unwrap_or_default()
            },
            SessionWindow::on_close_approved,
        );
        guards
    }

    /// The close prompts approved the window's close, which goes ahead
    /// once this returns: what it holds is written and closed first.
    fn on_close_approved(&self) {
        if let Some(state) = self.state() {
            crate::ui::window_geometry::persist(self.upcast_ref(), &state.services.settings);
        }
        self.release_session();
    }

    /// Close every session the window holds, stop every connect it runs
    /// and let a failed connect's claim go.
    fn release_session(&self) {
        let imp = self.imp();
        self.abandon_restore();
        self.stop_connects();
        self.tear_down();
        match imp.failed.try_borrow_mut() {
            Ok(mut failed) => drop(failed.take()),
            Err(_) => tracing::warn!("the window closed while its failed connect was read"),
        }
        if let Ok(mut failures) = imp.failures.try_borrow_mut() {
            failures.clear();
        }
    }

    fn refresh_inhibitor(&self) {
        let imp = self.imp();
        let reason = InhibitReason::for_state(imp.dirty.get(), imp.saving.get());
        if let Some(inhibitor) = imp.inhibitor.borrow_mut().as_mut() {
            inhibitor.update(reason);
        }
    }

    #[cfg(test)]
    pub(crate) fn page_name(&self) -> &'static str {
        self.page().name()
    }
}

/// The connection a message carries that its window will never adopt
/// now. It is closed rather than dropped, so the server sees it end.
fn unadopted(message: SessionWindowInput) -> Option<PendingSession> {
    match message {
        SessionWindowInput::Command(command) => match *command {
            SessionWindowCommand::Attempt { result, .. } => result.ok().map(|connected| connected.pending),
        },
        _ => None,
    }
}

/// Throw away a connection nobody adopted, closing it under the close
/// deadline while the process stays alive for it.
fn discard_pending(pending: PendingSession, tasks: &tablepro_session::runtime::Tasks, hold: &dyn ProcessHold) {
    crate::runtime::spawn_held(tasks, hold, async move {
        let report = pending.discard().await;
        tracing::debug!(?report, "closed a connection that was not adopted");
    });
}

/// The connect a source makes, off the GTK thread, once `check` finds
/// its file safe to open. Reading the keyring, asking for what it lacks
/// and connecting all happen there; only the outcome comes back.
fn connect_work(
    state: &WindowState,
    source: &ConnectSource,
    check: FileCheck,
    demand: CredentialDemand,
    cancel: CancellationToken,
) -> BoxFuture<'static, Result<Connected, AttemptError>> {
    let connecting = connect_source(state, source, check.read_only(), demand, cancel.clone());
    check.guard(&state.services.tasks, cancel, connecting)
}

/// `read_only` opens it read-only whatever the source says.
fn connect_source(
    state: &WindowState,
    source: &ConnectSource,
    read_only: bool,
    demand: CredentialDemand,
    cancel: CancellationToken,
) -> BoxFuture<'static, Result<Connected, AttemptError>> {
    match source {
        ConnectSource::Saved(saved) => connect_saved(&state.context, saved, read_only, demand, cancel),
        ConnectSource::Intent(intent) => connect_intent(state, intent, read_only, cancel),
        ConnectSource::File(identity) => connect_file(&state.context, identity, read_only, cancel),
    }
}

fn connect_saved(
    context: &SessionContext,
    saved: &SavedConnection,
    read_only: bool,
    demand: CredentialDemand,
    cancel: CancellationToken,
) -> BoxFuture<'static, Result<Connected, AttemptError>> {
    let connector = context.connector.clone();
    let interaction = context.attended();
    let saved = saved.clone();
    let mut opened = saved.clone();
    if read_only {
        opened.safe_mode = SafeModeLevel::ReadOnly;
    }
    let drivers = context.drivers.clone();
    let credentials = context.credentials_for(Some(&saved));
    let server_name_shown = crate::ui::connect_dialog::driver_shows_server_name(
        drivers
            .get(&saved.driver_id)
            .as_deref()
            .map(DatabaseDriver::capabilities),
        route(saved.ssh.as_ref().is_some_and(|ssh| ssh.enabled)),
    );
    async move {
        let connected = connect_flow::connect_saved(
            &opened,
            &drivers,
            &*credentials,
            &*connector,
            interaction,
            demand,
            cancel,
        )
        .await;
        match connected {
            Ok(login) => Ok(Connected {
                pending: login.pending,
                saved: Some(saved),
                secrets: SecretSaveOutcome::of_connection(login.asked_to_keep, &login.refused),
                session_only: login.session_only,
            }),
            Err(error) => Err(match attempt_error(&error, server_name_shown) {
                AttemptError::Failed(failure) => AttemptError::Failed(ConnectFailure {
                    reenter: secret_retry::refused_secret(&error, &saved),
                    ..failure
                }),
                cancelled => cancelled,
            }),
        }
    }
    .boxed()
}

/// A connection typed into the connect dialog, saved first when the
/// dialog asked for that.
fn connect_intent(
    state: &WindowState,
    intent: &ConnectIntent,
    read_only: bool,
    cancel: CancellationToken,
) -> BoxFuture<'static, Result<Connected, AttemptError>> {
    let context = &state.context;
    let connector = context.connector.clone();
    let interaction = context.attended();
    let mut request = intent.request.clone();
    if read_only {
        request.open_read_only();
    }
    let server_name_shown = match &request.target {
        RequestTarget::Network { ssh, .. } => crate::ui::connect_dialog::driver_shows_server_name(
            Some(request.driver.capabilities()),
            route(ssh.is_some()),
        ),
        RequestTarget::File(_) => false,
    };
    let Some(pending_save) = intent.pending_save.clone() else {
        return async move {
            connect_flow::connect_request(&*connector, request, interaction, cancel)
                .await
                .map(unsaved)
                .map_err(|error| attempt_error(&error, server_name_shown))
        }
        .boxed();
    };
    let asked_to_keep = pending_save.secrets.len();
    let secrets = context.secrets.clone();
    let writes = StoreConnectionWrites::new(
        state.services.storage.connections().clone(),
        state.services.tasks.clone(),
    );
    async move {
        let saving = connect_flow::connect_then_save(
            &*connector,
            request,
            interaction,
            cancel,
            &*secrets,
            &writes,
            pending_save,
        )
        .await;
        match saving {
            Ok((pending, report)) => Ok(Connected {
                pending,
                secrets: SecretSaveOutcome::of_connection(asked_to_keep, &report.secret_failures),
                session_only: report.secret_failures.iter().map(|(kind, _)| *kind).collect(),
                saved: Some(report.saved),
            }),
            Err(connect_flow::SubmitError::Connect(error)) => Err(attempt_error(&error, server_name_shown)),
            Err(connect_flow::SubmitError::Save(error)) => Err(AttemptError::Failed(ConnectFailure {
                heading: Some(crate::i18n::gettext("Could Not Save the Connection")),
                ..ConnectFailure::new(crate::ui::error_text::saved_connection_error_message(
                    &crate::services::saved_connection_error::SavedConnectionError::Storage(error),
                ))
            })),
        }
    }
    .boxed()
}

fn connect_file(
    context: &SessionContext,
    identity: &FileIdentity,
    read_only: bool,
    cancel: CancellationToken,
) -> BoxFuture<'static, Result<Connected, AttemptError>> {
    let connector = context.connector.clone();
    let interaction = context.attended();
    let drivers = context.drivers.clone();
    let identity = identity.clone();
    let path = resolve_file_identity::file_path(&identity);
    let header_len = drivers.file_header_len();
    // Which engine opens the file is in its first bytes, read off the
    // GTK thread.
    let reading = context
        .tasks
        .spawn_blocking_task(move || resolve_file_identity::read_header_blocking(&path, header_len));
    async move {
        let header = cancel
            .run_until_cancelled(reading)
            .await
            .ok_or(AttemptError::Cancelled)?
            .map_err(|failure| DriverError::Protocol(format!("reading the file stopped: {failure}")))
            .and_then(|read| read)
            .map_err(|error| attempt_error(&ConnectError::Driver(error), false))?;
        let request = resolve_file_identity::file_request(&identity, &drivers, &header, read_only)
            .map_err(|error| attempt_error(&error, false))?;
        connect_flow::connect_request(&*connector, request, interaction, cancel)
            .await
            .map(unsaved)
            .map_err(|error| attempt_error(&error, false))
    }
    .boxed()
}

fn unsaved(pending: PendingSession) -> Connected {
    Connected {
        pending,
        saved: None,
        secrets: None,
        session_only: Vec::new(),
    }
}

fn route(tunnelled: bool) -> TransportClass {
    if tunnelled {
        TransportClass::SshForward
    } else {
        TransportClass::DirectTcp
    }
}

/// `server_name_shown` says whether the connect dialog shows the server
/// name row for this connection, so a remedy never opens a hidden row.
fn attempt_error(error: &ConnectError, server_name_shown: bool) -> AttemptError {
    match error {
        ConnectError::Cancelled => AttemptError::Cancelled,
        error => AttemptError::Failed(ConnectFailure {
            message: crate::ui::error_text::connect_error_message(error),
            remedy: crate::ui::error_text::connect_remedy(error, server_name_shown),
            reenter: None,
            missing_file: match error {
                ConnectError::Driver(DriverError::FileNotFound { path }) => Some(path.clone()),
                _ => None,
            },
            heading: None,
        }),
    }
}

/// What the connecting page, the tree and a failure's toast call a
/// connect: the connection, or the file.
fn source_name(source: &ConnectSource) -> String {
    match source {
        ConnectSource::Saved(saved) => tablepro_storage::shown_name(&saved.name),
        ConnectSource::Intent(intent) => intent.request.metadata.name.clone(),
        ConnectSource::File(identity) => file_display_name(&identity.uri),
    }
}

fn script_input(script: WaitingScript) -> WorkspaceInput {
    match script {
        WaitingScript::File { file, text } => WorkspaceInput::OpenScript { file, text },
        WaitingScript::Shared { sql, .. } => WorkspaceInput::OpenInEditor { sql, database: None },
    }
}

fn waiting_title(waiting: &[WaitingScript]) -> Option<String> {
    match waiting {
        [] => None,
        [WaitingScript::File { file, .. }] => Some(crate::i18n::gettext_f(
            "Choose a connection to open “{name}”",
            &[("name", &file_display_name(&file.uri()))],
        )),
        [WaitingScript::Shared { title, .. }] if !title.trim().is_empty() => Some(crate::i18n::gettext_f(
            "Choose a connection to open “{name}”",
            &[("name", title.trim())],
        )),
        [WaitingScript::Shared { .. }] => Some(crate::i18n::gettext("Choose a connection to open the shared query")),
        waiting if waiting.iter().all(|script| script.file().is_some()) => {
            let count = waiting.len();
            Some(crate::i18n::ngettext_f(
                "Choose a connection to open {n} SQL file",
                "Choose a connection to open {n} SQL files",
                u32::try_from(count).unwrap_or(u32::MAX),
                &[("n", &count.to_string())],
            ))
        }
        waiting => {
            let count = waiting.len();
            Some(crate::i18n::ngettext_f(
                "Choose a connection to open {n} query",
                "Choose a connection to open {n} queries",
                u32::try_from(count).unwrap_or(u32::MAX),
                &[("n", &count.to_string())],
            ))
        }
    }
}

fn file_display_name(uri: &str) -> String {
    let file = gio::File::for_uri(uri);
    file.basename()
        .map_or_else(|| uri.to_owned(), |name| name.to_string_lossy().into_owned())
}

impl SessionWindow {
    // The gate's launch rows, read once the first picker window's library has an answer (core ADR 0057).
    fn offer_setup_guide(&self) {
        let Some(state) = self.state().filter(|state| state.offer_guide.get()) else {
            return;
        };
        let list = state.services.saved_connections.state();
        if matches!(list, ConnectionListState::Loading) {
            return;
        }
        state.offer_guide.set(false);
        let gate = SetupGate {
            opened_from_menu: false,
            library_ready: matches!(list, ConnectionListState::Ready(_)),
            connections: state.services.saved_connections.connections().len(),
            seen: state.services.settings.setup_guide_seen(),
            first_picker_window: true,
        };
        if self.page() == SessionPage::Picker && should_show(&gate) {
            self.show_setup_guide();
        }
    }

    // The menu's Setup Guide opens over the picker, or in a window of its own beside a busy one.
    fn open_setup_guide(&self) {
        match self.page() {
            SessionPage::Picker => self.show_setup_guide(),
            SessionPage::Setup => {}
            SessionPage::Connecting(_) | SessionPage::Failed | SessionPage::Shell => {
                let opened = self
                    .application()
                    .and_downcast::<crate::application::TableProApplication>()
                    .and_then(|app| app.open_window(WindowLaunch::Setup));
                if opened.is_none() {
                    tracing::warn!("no window opened for the setup guide");
                }
            }
        }
    }

    fn show_setup_guide(&self) {
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        if state.setup.borrow().is_some() {
            return;
        }
        let services = &state.services;
        let (importing, filing, finishing) = (self.downgrade(), self.downgrade(), self.downgrade());
        let guide = SetupGuide::new(SetupGuideInit {
            dirs: tablepro_linux_platform::foreign_app_dirs(),
            drivers: services.drivers.clone(),
            connections: services.storage.connections().clone(),
            tasks: services.tasks.clone(),
            settings: services.settings.clone(),
            on_import: Box::new(move |review, plan, done| {
                if let Some(window) = importing.upgrade() {
                    window.import_from_app(
                        review,
                        plan,
                        Box::new(move |written: Vec<SavedConnection>| {
                            done(written.iter().map(|saved| saved.id).collect());
                        }),
                    );
                }
            }),
            on_import_file: Box::new(move || {
                if let Some(window) = filing.upgrade() {
                    window.end_setup_guide(None);
                    input.deliver(SessionWindowInput::ImportConnections);
                }
            }),
            on_end: Box::new(move |ending| {
                if let Some(window) = finishing.upgrade() {
                    window.end_setup_guide(Some(ending));
                }
            }),
        });
        state.setup.replace(Some(guide.clone()));
        self.render();
        guide.start();
    }

    // Finish and Skip run the guide's ending; the file import has its own way on.
    fn end_setup_guide(&self, ending: Option<SetupEnding>) {
        let Some(state) = self.state() else {
            return;
        };
        let Some(guide) = state.setup.take() else {
            return;
        };
        guide.shutdown();
        mark_setup_guide_seen(state);
        self.render();
        match ending {
            Some(SetupEnding::NewConnection) => self.send(SessionWindowInput::OpenConnectDialog),
            Some(SetupEnding::Sample) => self.open_sample(),
            Some(SetupEnding::Open(id)) => self.open_stored(id),
            Some(SetupEnding::Select(ids)) => self.focus_connections(&ids),
            Some(SetupEnding::Stay) | None => {}
        }
    }

    // Leaving the page by another route, such as a connect from the menu, ends the guide with nothing run.
    fn leave_setup_guide(&self) {
        let Some(state) = self.state() else {
            return;
        };
        let Some(guide) = state.setup.try_borrow_mut().ok().and_then(|mut setup| setup.take()) else {
            return;
        };
        guide.shutdown();
        mark_setup_guide_seen(state);
    }

    fn open_sample(&self) {
        let (Some(state), Some(input)) = (self.state(), self.input()) else {
            return;
        };
        let data = state.services.storage.paths().data.clone();
        let store = state.services.storage.connections().clone();
        let name = crate::i18n::gettext("Chinook (Sample)");
        let blocking = state.services.tasks.clone();
        crate::runtime::spawn_held(&state.services.tasks, &*state.services.hold(), async move {
            let made = blocking
                .spawn_blocking_task(move || crate::services::sample_database::ensure_blocking(&data, &store, &name))
                .await;
            let failure = match made {
                Ok(Ok(saved)) => {
                    input.deliver(SessionWindowInput::OpenSaved(Box::new(saved)));
                    return;
                }
                Ok(Err(error)) => error.to_string(),
                Err(failure) => failure.to_string(),
            };
            tracing::warn!(%failure, "the sample database was not set up");
            input.deliver(SessionWindowInput::ShowToast(crate::i18n::gettext(
                "The sample database could not be set up.",
            )));
        });
    }

    // The store's own list, which holds a write at once; the pickers' list follows it a moment later.
    fn open_stored(&self, id: uuid::Uuid) {
        let stored = self
            .state()
            .and_then(|state| match state.services.storage.connections().snapshot().state {
                ConnectionListState::Ready(list) => list.connections.iter().find(|saved| saved.id == id).cloned(),
                ConnectionListState::Loading | ConnectionListState::Unavailable(_) => None,
            });
        match stored {
            Some(saved) => self.send(SessionWindowInput::OpenSaved(Box::new(saved))),
            None => tracing::warn!(%id, "an imported connection to open is gone"),
        }
    }

    // Every way an import shows its connections comes here, the picker window an import elsewhere picks included.
    fn focus_connections(&self, ids: &[uuid::Uuid]) {
        if let Some(picker) = self.imp().picker.get() {
            picker.end_search();
        }
        if let Some(welcome) = self.imp().welcome.borrow().as_ref() {
            welcome.focus_connections(ids);
        }
    }
}

fn mark_setup_guide_seen(state: &WindowState) {
    if let Err(error) = state.services.settings.set_setup_guide_seen(true) {
        tracing::warn!(%error, "the setup guide was not marked seen");
    }
}

/// The Edit button: named after the setting that fixes a TLS failure
/// when there is one.
fn edit_label(failure: &ConnectFailure) -> String {
    failure
        .remedy
        .map_or_else(|| crate::i18n::gettext("Edit Connection…"), |remedy| remedy.label())
}

/// A page that says what it shows once it is in the window.
enum ShownPage {
    Connecting(ConnectingPage, String),
    Failed(ConnectFailedPage),
    Other,
}

fn file_failure_message(uri: &str, error: &FileResolveError) -> String {
    let name = without_password(&gio::File::for_uri(uri).parse_name());
    match error {
        FileResolveError::NotLocal => crate::i18n::gettext_f(
            "{file} is not on this computer. Copy it to a local folder to open it.",
            &[("file", &name)],
        ),
        FileResolveError::NotFound(_) => crate::i18n::gettext_f("{file} could not be found.", &[("file", &name)]),
        FileResolveError::Interrupted(failure) => crate::i18n::gettext_f(
            "{file} could not be opened. {reason}",
            &[
                ("file", &name),
                ("reason", &crate::ui::error_text::task_failure_message(failure)),
            ],
        ),
    }
}
