//! The window's own actions. Their keys are application accelerators,
//! from the accelerator table.
//!
//! The actions go on the window's own action map, which GTK already
//! exports as `win`: a second group inserted under that name would hide
//! it from the application's accelerators and from D-Bus.

use gtk4 as gtk;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;

use tablepro_core::SafeModeLevel;
use tablepro_session::SessionKey;

use super::session_page::SessionPage;
use super::session_window_command::ConnectFailure;
use super::{LibraryEdit, SessionWindow, SessionWindowInput};
use crate::runtime::{DeliverInput, InputSender};

/// Builds the input an action sends.
type ActionInput = fn() -> SessionWindowInput;

/// Builds the input an action that names a session sends.
type SessionInput = fn(SessionKey) -> SessionWindowInput;

const SAFE_MODE: &str = "safe-mode";

/// The window's actions and the input each one sends. A closure holds
/// only the window's input sender, so an action that outlives the window
/// drops its input rather than reaching a window that is gone.
const ACTIONS: [(&str, ActionInput); 15] = [
    ("new-connection", || SessionWindowInput::OpenConnectDialog),
    ("close-current", || SessionWindowInput::CloseCurrent),
    ("disconnect", || SessionWindowInput::Disconnect),
    ("reconnect", || SessionWindowInput::Reconnect),
    ("allow-file-access", || SessionWindowInput::AllowFileAccess),
    ("cancel-connect", || SessionWindowInput::CancelConnect),
    ("retry-connect", || SessionWindowInput::RetryConnect),
    ("edit-connection", || SessionWindowInput::EditConnection),
    ("reset-workspace-layout", || SessionWindowInput::ResetWorkspaceLayout),
    ("export-connections", || SessionWindowInput::ExportConnections),
    ("import-connections", || SessionWindowInput::ImportConnections),
    ("import-from-app", || SessionWindowInput::ImportFromApp),
    ("manage-tags", || SessionWindowInput::ManageTags),
    (crate::ui::projects::NEW_PROJECT, || SessionWindowInput::NewProject),
    (crate::ui::projects::MANAGE_PROJECTS, || {
        SessionWindowInput::ManageProjects
    }),
];

/// The actions a connection tree row, a pane or a toast fires for its own
/// session, which take the session as their target (`session_target`).
const SESSION_ACTIONS: [(&str, SessionInput); 13] = [
    ("show-session", SessionWindowInput::ShowSession),
    ("disconnect-session", SessionWindowInput::DisconnectSession),
    ("stop-connecting", SessionWindowInput::StopConnecting),
    ("new-query-in", SessionWindowInput::NewQueryIn),
    ("refresh-in", SessionWindowInput::RefreshIn),
    ("open-database-in", SessionWindowInput::ChooseDatabaseIn),
    ("new-table-in", SessionWindowInput::NewTableIn),
    ("new-database-in", SessionWindowInput::NewDatabaseIn),
    ("new-schema-in", SessionWindowInput::NewSchemaIn),
    ("drop-database-in", SessionWindowInput::DropDatabaseIn),
    ("show-connect-failure", SessionWindowInput::ShowConnectFailure),
    ("forget-connect-failure", SessionWindowInput::ForgetConnectFailure),
    ("edit-assistant-setting", SessionWindowInput::EditAssistantSetting),
];

pub(super) fn install(window: &adw::ApplicationWindow, input: &InputSender<SessionWindowInput>) {
    let entries = ACTIONS.map(|(name, message)| {
        let input = input.clone();
        gio::ActionEntry::<adw::ApplicationWindow>::builder(name)
            .activate(move |_, _, _| input.deliver(message()))
            .build()
    });
    window.add_action_entries(entries);
    window.add_action_entries(SESSION_ACTIONS.map(|(name, message)| session_action(name, message, input.clone())));
    window.add_action_entries([
        retry_with_new_secret(input.clone()),
        safe_mode(input.clone()),
        new_group(input.clone()),
        switch_project(),
        setup_guide(),
        open_database(input.clone()),
    ]);
}

fn open_database(input: InputSender<SessionWindowInput>) -> gio::ActionEntry<adw::ApplicationWindow> {
    gio::ActionEntry::builder(OPEN_DATABASE)
        .parameter_type(Some(&<(String, String)>::static_variant_type()))
        .activate(move |_, _, target| {
            if let Some((key, database)) = target.and_then(crate::ui::session_target::database_from_variant) {
                input.deliver(SessionWindowInput::OpenDatabaseIn { key, database });
            }
        })
        .build()
}

// Stateful, so every menu shows the projects as radio items with the active one ticked.
// The state moves once the list follows the setting the pick writes.
fn switch_project() -> gio::ActionEntry<adw::ApplicationWindow> {
    gio::ActionEntry::builder(crate::ui::projects::SWITCH_PROJECT)
        .parameter_type(Some(glib::VariantTy::STRING))
        .state(crate::ui::projects::project_target(None).to_variant())
        .change_state(|window: &adw::ApplicationWindow, _, target| {
            if let (Some(window), Some(project)) = (
                window.downcast_ref::<SessionWindow>(),
                target
                    .and_then(|target| target.str())
                    .and_then(crate::ui::projects::project_from_target),
            ) {
                window.switch_project(project);
            }
        })
        .build()
}

// The main menu's Setup Guide and the empty library's Set Up…, after the menu that fired it has closed.
fn setup_guide() -> gio::ActionEntry<adw::ApplicationWindow> {
    gio::ActionEntry::builder("setup-guide")
        .activate(|window: &adw::ApplicationWindow, _, _| {
            let Some(window) = window.downcast_ref::<SessionWindow>().map(|window| window.downgrade()) else {
                return;
            };
            glib::idle_add_local_once(move || {
                if let Some(window) = window.upgrade() {
                    window.open_setup_guide();
                }
            });
        })
        .build()
}

pub(super) fn show_project(window: &adw::ApplicationWindow, project: Option<uuid::Uuid>) {
    if let Some(action) = window
        .lookup_action(crate::ui::projects::SWITCH_PROJECT)
        .and_downcast::<gio::SimpleAction>()
    {
        action.set_state(&crate::ui::projects::project_target(project).to_variant());
    }
}

// The main menu's New Group…, which always makes a group at the top level, as macOS does.
fn new_group(input: InputSender<SessionWindowInput>) -> gio::ActionEntry<adw::ApplicationWindow> {
    gio::ActionEntry::builder("new-group")
        .activate(move |window: &adw::ApplicationWindow, _, _| {
            let Some(list) = window
                .downcast_ref::<SessionWindow>()
                .and_then(SessionWindow::state)
                .map(|state| state.services.saved_connections.clone())
            else {
                return;
            };
            let (parent, input) = (window.clone().upcast::<gtk::Widget>(), input.clone());
            glib::spawn_future_local(async move {
                let outline = list.outline();
                if let Some(name) = crate::ui::picker::ask_group_name(&parent, &outline, None).await {
                    input.deliver(SessionWindowInput::Library(LibraryEdit::CreateGroup {
                        parent: None,
                        name,
                        with: None,
                    }));
                }
            });
        })
        .build()
}

/// A target that names no session does nothing.
fn session_action(
    name: &str,
    message: SessionInput,
    input: InputSender<SessionWindowInput>,
) -> gio::ActionEntry<adw::ApplicationWindow> {
    gio::ActionEntry::builder(name)
        .parameter_type(Some(glib::VariantTy::STRING))
        .activate(move |_, _, target| {
            if let Some(key) = target.and_then(crate::ui::session_target::from_variant) {
                input.deliver(message(key));
            }
        })
        .build()
}

pub(super) const NEW_TERMINAL: &str = "new-terminal";
pub(super) const OPEN_CLI: &str = "open-cli";
// The connection tree's Open in item, for the session its row names.
pub(super) const OPEN_CLI_IN: &str = "open-cli-in";
// The connection tree's database row: open a named database beside the connection.
pub(super) const OPEN_DATABASE: &str = "open-database";
// The editor menu's item, which hides while the action is off or gone.
pub(super) const RUN_FILE: &str = "run-file-in-cli";
pub(super) const OPEN_SSH_SHELL: &str = "open-ssh-shell";

// The terminal's actions exist only while its module is on, so its menu items and Ctrl+` go with it.
pub(super) fn show_terminal(window: &adw::ApplicationWindow, input: &InputSender<SessionWindowInput>, on: bool) {
    if !on {
        window.remove_action(NEW_TERMINAL);
        window.remove_action(OPEN_CLI);
        window.remove_action(OPEN_CLI_IN);
        window.remove_action(RUN_FILE);
        window.remove_action(OPEN_SSH_SHELL);
        return;
    }
    if window.lookup_action(NEW_TERMINAL).is_some() {
        return;
    }
    // The session in front when the key or menu item was used, not whichever is in front once the input is read.
    let entries: [(&str, SessionInput); 4] = [
        (NEW_TERMINAL, SessionWindowInput::NewTerminal),
        (OPEN_CLI, SessionWindowInput::OpenCli),
        (RUN_FILE, SessionWindowInput::RunFile),
        (OPEN_SSH_SHELL, SessionWindowInput::OpenSshShell),
    ];
    window.add_action_entries(entries.map(|(name, message)| {
        let input = input.clone();
        gio::ActionEntry::<adw::ApplicationWindow>::builder(name)
            .activate(move |window: &adw::ApplicationWindow, _, _| {
                if let Some((key, _)) = window
                    .downcast_ref::<SessionWindow>()
                    .and_then(SessionWindow::front_session)
                {
                    input.deliver(message(key));
                }
            })
            .build()
    }));
    let named = input.clone();
    window.add_action_entries([gio::ActionEntry::<adw::ApplicationWindow>::builder(OPEN_CLI_IN)
        .parameter_type(Some(&<(String, String)>::static_variant_type()))
        .activate(move |_, _, target| {
            if let Some((key, client)) = target.and_then(crate::ui::session_target::client_from_variant) {
                named.deliver(SessionWindowInput::OpenCliIn(key, client));
            }
        })
        .build()]);
}

// Open in Client is off where the session in front has no client to offer or Safe Mode refuses one, as Export
// Database is where it has no dump. Run File in Client is off where that client runs no file too. Open SSH Shell is off
// the same way, and its menu item hides while it is: most connections go through no tunnel.
#[cfg(feature = "terminal")]
pub(super) fn sync_terminal(window: &adw::ApplicationWindow, front: Option<&tablepro_session::Session>) {
    let client = front.and_then(crate::services::terminal::openable_client).is_some();
    let runs_files = front.is_some_and(crate::services::terminal::runs_files);
    let ssh_shell = front.is_some_and(|session| crate::services::terminal::ssh_shell_offer(session).is_ok());
    for (name, enabled) in [(OPEN_CLI, client), (RUN_FILE, runs_files), (OPEN_SSH_SHELL, ssh_shell)] {
        if let Some(action) = window.lookup_action(name).and_downcast::<gio::SimpleAction>() {
            action.set_enabled(enabled);
        }
    }
}

/// Stateful, so the main menu shows the levels as radio items with the
/// session's own ticked. The state moves only once a level applies.
fn safe_mode(input: InputSender<SessionWindowInput>) -> gio::ActionEntry<adw::ApplicationWindow> {
    gio::ActionEntry::builder(SAFE_MODE)
        .parameter_type(Some(glib::VariantTy::STRING))
        .state(crate::ui::safe_mode::action_target(SafeModeLevel::Silent).to_variant())
        .change_state(move |window: &adw::ApplicationWindow, _, target| {
            // The session is read now: a tab switched before the input is
            // handled must not move another connection's level.
            let key = window
                .downcast_ref::<SessionWindow>()
                .and_then(|window| window.front_session())
                .map(|(key, _)| key);
            if let (Some(key), Some(level)) = (
                key,
                target
                    .and_then(|target| target.str())
                    .and_then(crate::ui::safe_mode::from_action_target),
            ) {
                input.deliver(SessionWindowInput::SetSafeMode { key, level });
            }
        })
        .build()
}

/// Tick the level the session in front runs at, or disable the levels
/// with no session.
pub(super) fn show_safe_mode(window: &adw::ApplicationWindow, level: Option<SafeModeLevel>) {
    let Some(action) = window.lookup_action(SAFE_MODE).and_downcast::<gio::SimpleAction>() else {
        return;
    };
    action.set_enabled(level.is_some());
    if let Some(shell) = window.downcast_ref::<SessionWindow>().and_then(SessionWindow::shell) {
        shell.show_safe_mode(level);
    }
    if let Some(level) = level {
        action.set_state(&crate::ui::safe_mode::action_target(level).to_variant());
    }
}

/// Takes the secret to ask for as its target, named the way the keyring
/// attribute names it.
fn retry_with_new_secret(input: InputSender<SessionWindowInput>) -> gio::ActionEntry<adw::ApplicationWindow> {
    gio::ActionEntry::builder("retry-with-new-secret")
        .parameter_type(Some(glib::VariantTy::STRING))
        .activate(move |_, _, target| {
            if let Some(kind) = target
                .and_then(|target| target.str())
                .and_then(super::secret_retry::secret_kind_named)
            {
                input.deliver(SessionWindowInput::RetryWithNewSecret(kind));
            }
        })
        .build()
}

/// Enable each action on the page it means something on, so its menu
/// item and button are insensitive elsewhere. `failed` is the failed
/// page's failure, and whether the connect dialog can edit what failed.
pub(super) fn sync(window: &adw::ApplicationWindow, page: SessionPage, failed: Option<(&ConnectFailure, bool)>) {
    let shell = page == SessionPage::Shell;
    let reenter = failed.is_some_and(|(failure, _)| failure.reenter.is_some());
    for (name, enabled) in [
        ("disconnect", shell),
        ("reconnect", shell),
        ("allow-file-access", shell),
        ("reset-workspace-layout", shell),
        (
            "cancel-connect",
            matches!(page, SessionPage::Connecting(_)) || failed.is_some(),
        ),
        ("retry-connect", failed.is_some()),
        ("retry-with-new-secret", reenter),
        ("edit-connection", failed.is_some_and(|(_, editable)| editable)),
        ("setup-guide", page != SessionPage::Setup),
    ] {
        if let Some(action) = window.lookup_action(name).and_downcast::<gio::SimpleAction>() {
            action.set_enabled(enabled);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::Delivery;
    use crate::test_support::wait_until;
    use crate::ui::name_prompt::tests::ShownPrompt;
    use crate::ui::session_window::tests::{TestWindow, WAIT, editors};

    #[gtk4::test]
    fn actions_live_on_application_window_map() {
        let window = crate::test_support::OwnedWindow::new(adw::ApplicationWindow::builder().build());
        let (input, mut receiver) = crate::runtime::input_queue::<SessionWindowInput>();

        install(&window, &input);
        sync(&window, SessionPage::Picker, None);

        assert!(
            window
                .lookup_action("disconnect")
                .is_some_and(|action| !action.is_enabled())
        );
        for moved in ["quit", "about", "preferences"] {
            assert!(
                window.lookup_action(moved).is_none(),
                "win.{moved} is still on the window"
            );
        }
        WidgetExt::activate_action(&*window, "win.export-connections", None)
            .expect("win resolves to the window's own map");
        assert!(matches!(receiver.try_recv(), Ok(SessionWindowInput::ExportConnections)));
    }

    #[gtk4::test]
    fn a_terminal_brings_its_actions_and_takes_them_away() {
        let window = crate::test_support::OwnedWindow::new(adw::ApplicationWindow::builder().build());
        let (input, mut receiver) = crate::runtime::input_queue::<SessionWindowInput>();

        show_terminal(&window, &input, false);
        assert!(window.lookup_action(NEW_TERMINAL).is_none());
        assert!(window.lookup_action(OPEN_CLI).is_none());
        assert!(window.lookup_action(OPEN_SSH_SHELL).is_none());

        show_terminal(&window, &input, true);
        assert!(window.lookup_action(NEW_TERMINAL).is_some());
        assert!(window.lookup_action(OPEN_CLI).is_some());
        assert!(window.lookup_action(RUN_FILE).is_some());
        assert!(window.lookup_action(OPEN_SSH_SHELL).is_some());
        // A plain window has no session in front, so neither names one to open in.
        WidgetExt::activate_action(&*window, "win.new-terminal", None).expect("win.new-terminal");
        assert!(receiver.try_recv().is_err());
        // A tree row names its own session, whichever is in front.
        let key = SessionKey::File("file:///srv/app.db".to_owned());
        WidgetExt::activate_action(
            &*window,
            "win.open-cli-in",
            Some(&crate::ui::session_target::with_client(&key, "sqlite3")),
        )
        .expect("win.open-cli-in");
        assert!(matches!(
            receiver.try_recv(),
            Ok(SessionWindowInput::OpenCliIn(sent, client)) if sent == key && client == "sqlite3"
        ));

        show_terminal(&window, &input, false);
        assert!(window.lookup_action(NEW_TERMINAL).is_none());
        assert!(window.lookup_action(OPEN_CLI).is_none());
        assert!(window.lookup_action(OPEN_CLI_IN).is_none());
        assert!(window.lookup_action(RUN_FILE).is_none());
        assert!(window.lookup_action(OPEN_SSH_SHELL).is_none());
    }

    #[gtk4::test]
    fn a_session_action_sends_the_session_it_names() {
        let window = crate::test_support::OwnedWindow::new(adw::ApplicationWindow::builder().build());
        let (input, mut receiver) = crate::runtime::input_queue::<SessionWindowInput>();
        install(&window, &input);
        let key = SessionKey::File("file:///srv/app.db".to_owned());

        WidgetExt::activate_action(
            &*window,
            "win.stop-connecting",
            Some(&crate::ui::session_target::to_variant(&key)),
        )
        .expect("win.stop-connecting");
        WidgetExt::activate_action(&*window, "win.disconnect-session", Some(&"table:users".to_variant()))
            .expect("win.disconnect-session");

        assert!(matches!(receiver.try_recv(), Ok(SessionWindowInput::StopConnecting(sent)) if sent == key));
        assert!(receiver.try_recv().is_err(), "a target naming no session was sent");
    }

    #[gtk4::test]
    fn action_after_workspace_drop_does_not_panic() {
        let test = TestWindow::connected("ActionAfterDrop");
        let action = test
            .window
            .lookup_action("reopen-closed-tab")
            .expect("the workspace's reopen action");
        let input = test.workspace().sender().expect("the workspace's input");

        test.window.send(SessionWindowInput::Disconnect);
        test.wait_for_page("picker");
        crate::test_support::drain_main_context();

        assert!(
            test.window.lookup_action("reopen-closed-tab").is_none(),
            "the action outlived its workspace"
        );
        action.activate(None);
        assert_eq!(
            input.try_deliver(crate::ui::workspace::WorkspaceInput::RefreshPage(None)),
            Delivery::ReceiverGone
        );
    }

    /// An accelerator for an action nobody adds does nothing, silently.
    #[gtk4::test]
    fn application_accelerators_name_actions_a_connected_window_has() {
        use crate::application::{ACCELERATORS, AcceleratorScope};
        let test = TestWindow::connected("AcceleratorActions");

        for entry in ACCELERATORS
            .iter()
            .filter(|entry| entry.scope == AcceleratorScope::Application)
        {
            // It exists only while the terminal is on; a_terminal_brings_its_actions_and_takes_them_away covers it.
            if entry.action == "win.new-terminal" {
                continue;
            }
            let found = match entry.action.split_once('.') {
                Some(("win", name)) => test.window.lookup_action(name).is_some(),
                Some(("app", name)) => test.app.lookup_action(name).is_some(),
                _ => false,
            };
            assert!(found, "{} has an accelerator and no action", entry.action);
        }
    }

    #[gtk4::test]
    fn new_group_asks_for_a_name_and_makes_a_top_level_group() {
        let test = TestWindow::picker("NewGroupFromTheMenu");

        WidgetExt::activate_action(&test.window, "win.new-group", None).expect("win.new-group");
        let prompt = ShownPrompt::wait(&test.window);
        assert_eq!(prompt.title(), "New Group");
        prompt.entry.set_text("Archive");
        prompt.submit();

        wait_until(WAIT, || {
            test.services.storage.connections().list_blocking().is_ok_and(|list| {
                list.groups
                    .iter()
                    .any(|group| group.name.as_str() == "Archive" && group.parent_id.is_none())
            })
        })
        .expect("the group saved at the top level");
    }

    #[gtk4::test]
    fn close_current_closes_a_window_with_no_workspace() {
        let test = TestWindow::picker("CloseCurrentPicker");

        WidgetExt::activate_action(&test.window, "win.close-current", None).expect("win.close-current");

        wait_until(WAIT, || test.app.windows().is_empty()).expect("the picker's window to close");
    }

    #[gtk4::test]
    fn close_current_closes_the_tab_and_still_works_after_a_disconnect() {
        let test = TestWindow::connected("CloseCurrentTab");
        WidgetExt::activate_action(&test.window, "win.new-editor-tab", None).expect("win.new-editor-tab");
        wait_until(WAIT, || editors(&test.window).len() == 1).expect("an editor tab");

        WidgetExt::activate_action(&test.window, "win.close-current", None).expect("win.close-current");
        wait_until(WAIT, || editors(&test.window).is_empty()).expect("the tab to close");
        assert_eq!(test.app.windows().len(), 1, "the window closed with its tab");

        test.window.send(SessionWindowInput::Disconnect);
        test.wait_for_page("picker");
        WidgetExt::activate_action(&test.window, "win.close-current", None).expect("win.close-current on the picker");

        wait_until(WAIT, || test.app.windows().is_empty()).expect("the window to close");
    }
}
