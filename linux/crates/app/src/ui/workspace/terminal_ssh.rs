use std::sync::Arc;

use gtk4::glib;
use libadwaita as adw;
use libadwaita::prelude::*;
use tablepro_session::SessionShellError;
use tablepro_ssh::SshShellError;
use tablepro_terminal::{CliGate, SessionError};
use uuid::Uuid;

use super::tab_spec::TerminalOpen;
use super::terminal::{CANCEL, OPEN, TerminalInput, failed_state};
use super::{WorkspaceInput, WorkspaceModel};
use crate::runtime::DeliverInput;
use crate::services::terminal::{OpenedShell, open_ssh_shell, ssh_shell_offer, ssh_shell_refusal};
use crate::ui::terminal::TerminalState;

// A shell on the SSH server of the connection's tunnel (core ADR 0144).
#[derive(Debug)]
pub(crate) enum SshShellInput {
    Confirmed {
        into: Option<Uuid>,
    },
    Opened {
        tab: Uuid,
        launch: u64,
        host: String,
        opened: Result<Box<OpenedShell>, SessionShellError>,
    },
}

impl WorkspaceModel {
    pub(super) fn on_ssh_shell_input(&mut self, input: SshShellInput) {
        match input {
            // The module may have turned off while the question was open.
            SshShellInput::Confirmed { into } => {
                if self.settings.terminal_enabled() {
                    self.launch_ssh_shell(into, true);
                }
            }
            SshShellInput::Opened {
                tab,
                launch,
                host,
                opened,
            } => self.on_ssh_shell_opened(tab, launch, host, opened),
        }
    }

    // `into` is the tab a Reopen came from; without one a refusal opens no tab.
    pub(super) fn open_ssh_shell(&mut self, into: Option<Uuid>) {
        let Some(session) = self.context.active.get() else {
            return;
        };
        match ssh_shell_offer(&session) {
            Err(refused) => self.refuse_ssh_shell(into, &refused),
            Ok(offer) => match offer.gate {
                CliGate::Confirm { .. } => self.confirm_ssh_shell(&offer.host, into),
                CliGate::Run | CliGate::Refuse => self.launch_ssh_shell(into, false),
            },
        }
    }

    fn refuse_ssh_shell(&self, into: Option<Uuid>, refused: &SessionShellError) {
        tracing::info!(code = refused.code(), "the SSH shell did not open");
        let (title, description) = ssh_shell_refusal(refused);
        match into.and_then(|id| self.terminal_slot(id)) {
            Some(slot) => slot.tab.show_state(TerminalState::Refused { title, description }),
            None => self.show_error_alert(&title, &description),
        }
    }

    fn confirm_ssh_shell(&self, host: &str, into: Option<Uuid>) {
        let Some(parent) = self.dialog_parent() else {
            return;
        };
        let dialog = confirm_dialog(host, &self.label.name());
        let input = self.input.clone();
        glib::spawn_future_local(async move {
            if crate::workspace::respond(&dialog, &parent).await == OPEN {
                input.deliver(WorkspaceInput::Terminal(TerminalInput::SshShell(
                    SshShellInput::Confirmed { into },
                )));
            }
        });
    }

    fn launch_ssh_shell(&mut self, into: Option<Uuid>, confirmed: bool) {
        let Some(session) = self.context.active.get() else {
            return;
        };
        let host = session.ssh_shell_host().unwrap_or_default();
        let Some(id) = into.or_else(|| self.new_terminal_tab(TerminalOpen::SshShell)) else {
            return;
        };
        let Some(slot) = self.terminal_slot(id) else {
            return;
        };
        let Some(launch) = slot.tab.begin_preparing() else {
            return;
        };
        let input = self.input.clone();
        let closed = Arc::clone(&slot.closed);
        let size = slot.tab.view().term_size();
        let task = self
            .tasks
            .spawn_task(async move { open_ssh_shell(session, size, confirmed, closed).await });
        glib::spawn_future_local(async move {
            let opened = task.await.unwrap_or(Err(SessionShellError::Closed)).map(Box::new);
            input.deliver(WorkspaceInput::Terminal(TerminalInput::SshShell(
                SshShellInput::Opened {
                    tab: id,
                    launch,
                    host,
                    opened,
                },
            )));
        });
    }

    // A shell that opened for a tab closed or reopened meanwhile goes with its config, which closes it.
    fn on_ssh_shell_opened(
        &self,
        id: Uuid,
        launch: u64,
        host: String,
        opened: Result<Box<OpenedShell>, SessionShellError>,
    ) {
        let Some(slot) = self.terminal_slot(id) else {
            return;
        };
        if !slot.tab.finish_preparing(launch) {
            return;
        }
        let OpenedShell { config, end } = match opened {
            Ok(opened) => *opened,
            Err(refused) => {
                self.refuse_ssh_shell(Some(id), &refused);
                return;
            }
        };
        // Until the shell sets a title, the tab names the server.
        self.name_terminal(id, host);
        let shown = slot.tab.clone();
        slot.tab.start(config, None, move |started| match started {
            Ok(()) => shown.end_with_ssh_session(launch, end),
            Err(SessionError::LaunchRefused) => {
                let (title, description) = ssh_shell_refusal(&SshShellError::NotPermitted.into());
                shown.show_state(TerminalState::Refused { title, description });
            }
            Err(error) => shown.show_state(failed_state(&error, None)),
        });
    }
}

fn confirm_dialog(host: &str, connection: &str) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(
        Some(&crate::i18n::gettext_f("Open a shell on {host}?", &[("host", host)])),
        Some(&crate::i18n::gettext_f(
            "Safe Mode asks before changes to {connection}, and a shell on its SSH server can change anything there.",
            &[("connection", connection)],
        )),
    );
    dialog.set_heading_use_markup(false);
    dialog.set_body_use_markup(false);
    dialog.add_response(CANCEL, &crate::i18n::gettext("_Cancel"));
    dialog.add_response(OPEN, &crate::i18n::gettext("_Open"));
    dialog.set_response_appearance(OPEN, adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some(CANCEL));
    dialog.set_close_response(CANCEL);
    dialog
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gtk4::test]
    fn the_safe_mode_question_names_the_server_and_the_connection() {
        let dialog = confirm_dialog("deploy@bastion", "prod");

        assert_eq!(dialog.heading().as_deref(), Some("Open a shell on deploy@bastion?"));
        assert!(dialog.body().contains("prod"));
        assert_eq!(dialog.default_response().as_deref(), Some(CANCEL));
    }
}
