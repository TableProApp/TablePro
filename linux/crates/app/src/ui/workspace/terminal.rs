use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use gtk4::glib;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_session::health::SessionHealth;
use tablepro_terminal::{CliGate, CliScript, Session, SessionError};
use uuid::Uuid;

use super::tab_spec::{TabSpec, TerminalOpen};
use super::terminal_ssh::SshShellInput;
use super::workspace_tabs::whole_text;
use super::{WorkspaceInput, WorkspaceModel, WorkspaceTab};
use crate::runtime::DeliverInput;
use crate::services::terminal::{
    OpenRefusal, Prechecked, PreparedClient, credential_root, precheck, prepare_client, shell_config,
};
use crate::ui::terminal::{TerminalState, TerminalTab, folder_of};
use crate::workspace::TerminalNotice;

pub(super) const CANCEL: &str = "cancel";
pub(super) const OPEN: &str = "open";

type Script = Option<Arc<CliScript>>;

#[derive(Debug)]
pub(crate) enum TerminalInput {
    Open(TerminalOpen),
    // The query tab in front, through the connection's own client.
    RunFile,
    Confirmed {
        checked: Prechecked,
        into: Option<Uuid>,
    },
    Prepared {
        tab: Uuid,
        launch: u64,
        client: &'static str,
        prepared: Result<Box<PreparedClient>, OpenRefusal>,
    },
    // The folder a new shell starts in, none for home.
    Folder {
        tab: Uuid,
        launch: u64,
        folder: Option<PathBuf>,
    },
    SshShell(SshShellInput),
    Title {
        tab: Uuid,
        title: String,
    },
    Notification(TerminalNotice),
    Bell {
        tab: Uuid,
    },
    Reopen {
        tab: Uuid,
    },
    // The module turned off: every terminal tab closes.
    Disabled,
}

pub(super) struct Slot {
    pub(super) tab: TerminalTab,
    page: adw::TabPage,
    open: TerminalOpen,
    pub(super) closed: Arc<AtomicBool>,
}

impl WorkspaceModel {
    pub(super) fn on_terminal_input(&mut self, input: TerminalInput) {
        match input {
            TerminalInput::Open(open) => self.open_terminal(open),
            TerminalInput::RunFile => self.run_file(),
            // The module may have turned off while the question was open.
            TerminalInput::Confirmed { mut checked, into } => {
                if self.settings.terminal_enabled() {
                    checked.confirmed = true;
                    self.launch_client(checked, into);
                }
            }
            TerminalInput::Prepared {
                tab,
                launch,
                client,
                prepared,
            } => self.on_prepared(tab, launch, client, prepared),
            TerminalInput::SshShell(input) => self.on_ssh_shell_input(input),
            TerminalInput::Title { tab, title } => {
                if let Some(WorkspaceTab::Terminal(slot)) = self.workspace_tabs.borrow_mut().get_mut(&tab) {
                    slot.title = title;
                }
                self.retitle_tab(tab);
            }
            TerminalInput::Bell { tab } => {
                if let Some(slot) = self.terminal_slot(tab)
                    && !slot.page.is_selected()
                {
                    slot.page.set_needs_attention(true);
                }
            }
            TerminalInput::Folder { tab, launch, folder } => {
                if self
                    .terminal_slot(tab)
                    .is_some_and(|slot| slot.tab.finish_preparing(launch))
                {
                    self.launch_shell(tab, folder);
                }
            }
            TerminalInput::Notification(notice) => self.report_terminal_notice(notice),
            TerminalInput::Reopen { tab } => self.reopen_terminal(tab),
            TerminalInput::Disabled => self.close_terminals(),
        }
    }

    pub(super) fn terminal_slot(&self, id: Uuid) -> Option<Slot> {
        match self.workspace_tabs.borrow().get(&id)? {
            WorkspaceTab::Terminal(slot) => Some(Slot {
                tab: slot.tab.clone(),
                page: slot.page.clone(),
                open: slot.open.clone(),
                closed: Arc::clone(&slot.closed),
            }),
            _ => None,
        }
    }

    fn open_terminal(&mut self, open: TerminalOpen) {
        if !self.settings.terminal_enabled() {
            return;
        }
        match open {
            TerminalOpen::Shell => {
                let from = self.front_terminal();
                if let Some(id) = self.new_terminal_tab(TerminalOpen::Shell) {
                    self.start_shell(id, from);
                }
            }
            TerminalOpen::Client { name, script } => self.open_client(name.as_deref(), script, None),
            TerminalOpen::SshShell => self.open_ssh_shell(None),
        }
    }

    // The whole script, never the selection, in the database its tab works on.
    fn run_file(&mut self) {
        let editor = self
            .selected_workspace_tab_id()
            .and_then(|id| match self.workspace_tabs.borrow().get(&id) {
                Some(WorkspaceTab::Editor(slot)) => Some(slot.editor.clone()),
                _ => None,
            });
        let Some(editor) = editor else {
            return;
        };
        let sql = whole_text(&editor.buffer());
        if sql.trim().is_empty() {
            self.show_toast(&crate::i18n::gettext("There is nothing to run."));
            return;
        }
        self.open_terminal(TerminalOpen::Client {
            name: None,
            script: Some(Arc::new(CliScript {
                sql,
                database: editor.tab_database(),
                schema: None,
            })),
        });
    }

    // AdwTabView moves the focus to the page it selects only from the page that held it, so the terminal takes it
    // here, from the sidebar's search too; a start that ends late then leaves it where the user put it since.
    pub(super) fn new_terminal_tab(&mut self, open: TerminalOpen) -> Option<Uuid> {
        let page = self.open_tab(TabSpec::Terminal { open })?;
        let id = self.index.id_of(&page)?;
        if let Some(slot) = self.terminal_slot(id) {
            slot.tab.view().grab_focus();
        }
        Some(id)
    }

    fn front_terminal(&self) -> Option<Session> {
        let page = self.tab_view.selected_page()?;
        self.terminal_slot(self.index.id_of(&page)?)?.tab.view().session()
    }

    // A shell opened from a terminal starts in its folder, once the folder is known to be there; any other, and a
    // Reopen, starts at home.
    fn start_shell(&self, id: Uuid, from: Option<Session>) {
        let Some(slot) = self.terminal_slot(id) else {
            return;
        };
        let Some(from) = from else {
            self.launch_shell(id, None);
            return;
        };
        let Some(launch) = slot.tab.begin_preparing() else {
            return;
        };
        let input = self.input.clone();
        glib::spawn_future_local(async move {
            let folder = folder_of(from).await;
            input.deliver(WorkspaceInput::Terminal(TerminalInput::Folder {
                tab: id,
                launch,
                folder,
            }));
        });
    }

    fn launch_shell(&self, id: Uuid, folder: Option<PathBuf>) {
        let Some(slot) = self.terminal_slot(id) else {
            return;
        };
        if slot.tab.is_busy() {
            return;
        }
        if tablepro_process::flatpak::is_flatpak() && !tablepro_process::flatpak::host_access() {
            slot.tab.show_state(TerminalState::NoHostAccess);
            return;
        }
        // The host's shell can take a moment to find; a tab closed meanwhile starts none.
        let mut config = shell_config();
        config.cwd = folder;
        let closed = Arc::clone(&slot.closed);
        config.guard_launch(move || match closed.load(Ordering::Acquire) {
            true => Err(tablepro_terminal::LaunchRefused),
            false => Ok(()),
        });
        self.name_terminal(id, String::new());
        let shown = slot.tab.clone();
        slot.tab.start(config, None, move |started| {
            if let Err(error) = started {
                shown.show_state(failed_state(&error, None));
            }
        });
    }

    // A new program starts with no title of its own, whatever the last one in the tab set.
    fn name_terminal(&self, id: Uuid, name: String) {
        if let Some(WorkspaceTab::Terminal(slot)) = self.workspace_tabs.borrow_mut().get_mut(&id) {
            slot.title = name;
        }
        self.retitle_tab(id);
    }

    pub(super) fn name_ssh_terminal(&self, id: Uuid, server: String) {
        if let Some(WorkspaceTab::Terminal(slot)) = self.workspace_tabs.borrow_mut().get_mut(&id) {
            slot.title.clear();
            slot.server = Some(server);
        }
        self.retitle_tab(id);
    }

    // A Reopen pressed again while the last one prepares or starts does nothing.
    fn reopen_terminal(&mut self, id: Uuid) {
        let Some(slot) = self.terminal_slot(id) else {
            return;
        };
        if slot.tab.is_busy() {
            return;
        }
        match slot.open {
            TerminalOpen::Shell => self.start_shell(id, None),
            TerminalOpen::Client { name, script } => self.open_client(name.as_deref(), script, Some(id)),
            TerminalOpen::SshShell => self.open_ssh_shell(Some(id)),
        }
    }

    // Safe Mode, the route and the target first, so a refusal reads no secret; a Confirm level asks once.
    fn open_client(&mut self, name: Option<&str>, script: Script, into: Option<Uuid>) {
        let Some(session) = self.context.active.get() else {
            return;
        };
        let checked = match precheck(&session, name).and_then(|checked| checked.running(script)) {
            Ok(checked) => checked,
            Err(refusal) => {
                let client = name.map_or_else(|| crate::i18n::gettext("the Client"), str::to_owned);
                let (title, description) = refusal.wording(&client);
                match into.and_then(|id| self.terminal_slot(id)) {
                    Some(slot) => slot.tab.show_state(TerminalState::Refused { title, description }),
                    None => self.show_error_alert(&title, &description),
                }
                return;
            }
        };
        match checked.gate {
            CliGate::Confirm { .. } => self.confirm_client(checked, into),
            CliGate::Run | CliGate::Refuse => self.launch_client(checked, into),
        }
    }

    fn confirm_client(&self, checked: Prechecked, into: Option<Uuid>) {
        let Some(parent) = self.dialog_parent() else {
            return;
        };
        let dialog = confirm_dialog(&checked.candidates(), &self.label.name(), checked.script.is_some());
        let input = self.input.clone();
        glib::spawn_future_local(async move {
            if crate::workspace::respond(&dialog, &parent).await == OPEN {
                input.deliver(WorkspaceInput::Terminal(TerminalInput::Confirmed { checked, into }));
            }
        });
    }

    fn launch_client(&mut self, checked: Prechecked, into: Option<Uuid>) {
        let Some(session) = self.context.active.get() else {
            return;
        };
        let client = checked.client();
        let id = match into {
            Some(id) => id,
            None => match self.new_terminal_tab(TerminalOpen::Client {
                name: checked.requested.clone(),
                script: checked.script.clone(),
            }) {
                Some(id) => id,
                None => return,
            },
        };
        let Some(slot) = self.terminal_slot(id) else {
            return;
        };
        // The newest open of a tab wins; one that finishes after it lets its plan go.
        let Some(launch) = slot.tab.begin_preparing() else {
            return;
        };
        let input = self.input.clone();
        let closed = Arc::clone(&slot.closed);
        let task = self
            .tasks
            .spawn_task(async move { prepare_client(session, checked, closed, credential_root()).await });
        glib::spawn_future_local(async move {
            let prepared = task
                .await
                .unwrap_or(Err(OpenRefusal::Session("terminal.task_failed")))
                .map(Box::new);
            input.deliver(WorkspaceInput::Terminal(TerminalInput::Prepared {
                tab: id,
                launch,
                client,
                prepared,
            }));
        });
    }

    fn on_prepared(
        &self,
        id: Uuid,
        launch: u64,
        client: &'static str,
        prepared: Result<Box<PreparedClient>, OpenRefusal>,
    ) {
        let Some(slot) = self.terminal_slot(id) else {
            return;
        };
        if !slot.tab.finish_preparing(launch) {
            return;
        }
        let PreparedClient { config, relay } = match prepared {
            Ok(prepared) => *prepared,
            Err(refusal) => {
                tracing::info!(code = refusal.code(), "the client did not open");
                let (title, description) = refusal.wording(client);
                slot.tab.show_state(match refusal {
                    OpenRefusal::HostUnavailable => TerminalState::NoHostAccess,
                    _ => TerminalState::Refused { title, description },
                });
                return;
            }
        };
        // Until the program sets a title, the tab names the client it found.
        let name = match &config.command {
            tablepro_terminal::SessionCommand::Program { program, .. } => program
                .path()
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or_default()
                .to_owned(),
            _ => String::new(),
        };
        self.name_terminal(id, name);
        let shown = slot.tab.clone();
        let session = self.context.active.get();
        slot.tab.start(config, relay, move |started| {
            if let Err(error) = started {
                shown.show_state(failed_state(&error, Some(client)));
                return;
            }
            // The connection may have gone between the last check and the attach, with no health change left to
            // end the client.
            let gone = |health: &SessionHealth| matches!(health, SessionHealth::Offline | SessionHealth::Failed { .. });
            if session.is_some_and(|session| gone(&session.health().borrow())) {
                shown.end_session();
                shown.show_state(TerminalState::ConnectionLost);
            }
        });
    }

    // Offline or failed, the server is out of reach: a client tab ends and says so. A reconnect in progress leaves
    // it: a direct client holds a connection of its own, and one through the tunnel dials its relay again. An SSH
    // shell ends with its SSH session alone, since it may be there to bring the database back.
    pub(super) fn terminals_follow_health(&self, health: &SessionHealth) {
        if !matches!(health, SessionHealth::Offline | SessionHealth::Failed { .. }) {
            return;
        }
        let clients: Vec<TerminalTab> = self
            .workspace_tabs
            .borrow()
            .values()
            .filter_map(|tab| match tab {
                WorkspaceTab::Terminal(slot) if matches!(slot.open, TerminalOpen::Client { .. }) => {
                    Some(slot.tab.clone())
                }
                _ => None,
            })
            .collect();
        for tab in clients.into_iter().filter(TerminalTab::is_running) {
            tab.end_session();
            tab.show_state(TerminalState::ConnectionLost);
        }
    }

    // A tab closed since has nothing left to show or bring forward, so the window is not told.
    fn report_terminal_notice(&self, notice: TerminalNotice) {
        if self.terminal_slot(notice.tab).is_none() {
            return;
        }
        if let Some(workspace) = self.this.upgrade() {
            workspace.emit_by_name::<()>("terminal-notice", &[&glib::BoxedAnyObject::new(notice)]);
        }
    }

    fn close_terminals(&mut self) {
        let pages: Vec<adw::TabPage> = self
            .workspace_tabs
            .borrow()
            .values()
            .filter_map(|tab| match tab {
                WorkspaceTab::Terminal(slot) => {
                    slot.closed.store(true, Ordering::Release);
                    Some(slot.page.clone())
                }
                _ => None,
            })
            .collect();
        for page in pages {
            self.tab_view.close_page(&page);
        }
    }
}

fn confirm_dialog(client: &str, connection: &str, runs_file: bool) -> adw::AlertDialog {
    let (heading, body, open) = match runs_file {
        true => (
            crate::i18n::gettext_f("Run File in {client}?", &[("client", client)]),
            crate::i18n::gettext_f(
                "Safe Mode asks before changes to {connection}, and {client} runs the whole file without asking about \
                 each statement.",
                &[("connection", connection), ("client", client)],
            ),
            crate::i18n::gettext("_Run"),
        ),
        false => (
            crate::i18n::gettext_f("Open {client}?", &[("client", client)]),
            crate::i18n::gettext_f(
                "Safe Mode asks before changes to {connection}, and {client} can run any statement.",
                &[("connection", connection), ("client", client)],
            ),
            crate::i18n::gettext("_Open"),
        ),
    };
    let dialog = adw::AlertDialog::new(Some(&heading), Some(&body));
    dialog.set_heading_use_markup(false);
    dialog.set_body_use_markup(false);
    dialog.add_response(CANCEL, &crate::i18n::gettext("_Cancel"));
    dialog.add_response(OPEN, &open);
    dialog.set_response_appearance(OPEN, adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some(CANCEL));
    dialog.set_close_response(CANCEL);
    dialog
}

pub(super) fn failed_state(error: &SessionError, client: Option<&str>) -> TerminalState {
    if matches!(error.cause_code(), Some("pty.host_unavailable")) {
        return TerminalState::NoHostAccess;
    }
    let title = match client {
        Some(client) => crate::i18n::gettext_f("Could Not Open {client}", &[("client", client)]),
        None => crate::i18n::gettext("Could Not Start the Shell"),
    };
    let description = match error {
        SessionError::LaunchRefused => crate::i18n::gettext(
            "The connection went offline or closed, or its Safe Mode level changed, before the client started.",
        ),
        SessionError::NoShell(_) => crate::i18n::gettext("No login shell was found for your account."),
        other => crate::i18n::gettext_f(
            "The program did not start ({code}).",
            &[("code", other.cause_code().unwrap_or(other.code()))],
        ),
    };
    TerminalState::Refused { title, description }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launch_the_session_refused_says_why() {
        let TerminalState::Refused { title, description } = failed_state(&SessionError::LaunchRefused, Some("psql"))
        else {
            panic!("a refusal");
        };

        assert_eq!(title, "Could Not Open psql");
        assert!(description.contains("offline"), "{description}");
    }

    #[gtk4::test]
    fn the_safe_mode_question_names_the_client_and_asks_once() {
        let dialog = confirm_dialog("psql", "prod", false);

        assert_eq!(dialog.heading().as_deref(), Some("Open psql?"));
        assert!(dialog.body().contains("prod"));
        assert_eq!(dialog.close_response(), CANCEL);
        assert_eq!(dialog.default_response().as_deref(), Some(CANCEL));
    }

    #[gtk4::test]
    fn the_safe_mode_question_for_a_file_says_its_statements_are_not_asked_about() {
        let dialog = confirm_dialog("psql", "prod", true);

        assert_eq!(dialog.heading().as_deref(), Some("Run File in psql?"));
        assert!(dialog.body().contains("without asking about each statement"));
        assert_eq!(dialog.response_label(OPEN), "_Run");
        assert_eq!(dialog.default_response().as_deref(), Some(CANCEL));
    }
}
