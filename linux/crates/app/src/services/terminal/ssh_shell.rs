use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tablepro_session::{Session, SessionShellError, SshShell, SshShellEnd};
use tablepro_ssh::SshShellError;
use tablepro_terminal::{CliGate, LaunchRefused, SessionCommand, SessionConfig, TermSize};

use super::launch::{passes, shell_config};
use super::offer::gate_of;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SshShellOffer {
    // user@host, as the tunnel names it.
    pub host: String,
    pub gate: CliGate,
}

// Reads no secret and asks no server, so it runs on the GTK thread. It holds while the database is away too: the shell
// needs the SSH session alone (core ADR 0144).
pub(crate) fn ssh_shell_offer(session: &Session) -> Result<SshShellOffer, SessionShellError> {
    if session.is_shut_down() {
        return Err(SessionShellError::Closed);
    }
    let gate = gate_of(session.safe_mode());
    let host = session.ssh_shell_host().ok_or(SessionShellError::NoTunnel)?;
    match gate {
        CliGate::Refuse => Err(SessionShellError::ReadOnly),
        CliGate::Run | CliGate::Confirm { .. } => Ok(SshShellOffer { host, gate }),
    }
}

#[derive(Debug)]
pub(crate) struct OpenedShell {
    pub config: SessionConfig,
    pub end: SshShellEnd,
}

// Asked again right before the shell starts and before the tab takes it: a tab closed or a level saved while a slow
// server answered opens nothing.
pub(crate) async fn open_ssh_shell(
    session: Arc<Session>,
    size: TermSize,
    confirmed: bool,
    tab_closed: Arc<AtomicBool>,
) -> Result<OpenedShell, SessionShellError> {
    let allowed = {
        let session = Arc::downgrade(&session);
        move || {
            !tab_closed.load(Ordering::Acquire)
                && session
                    .upgrade()
                    .is_some_and(|session| !session.is_shut_down() && passes(gate_of(session.safe_mode()), confirmed))
        }
    };
    let SshShell { channel, hold, end } = session.open_ssh_shell(size.pty(), allowed.clone()).await?;
    let mut config = shell_config();
    config.command = SessionCommand::Remote(channel);
    config.size = size;
    config.hold_until_exit(hold);
    config.guard_launch(move || if allowed() { Ok(()) } else { Err(LaunchRefused) });
    Ok(OpenedShell { config, end })
}

pub(crate) fn ssh_shell_refusal(error: &SessionShellError) -> (String, String) {
    let text = match error {
        SessionShellError::Closed => crate::i18n::gettext("The connection was closed."),
        SessionShellError::ReadOnly => crate::i18n::gettext(
            "The connection is read-only, and a shell on its SSH server can change data. Change its Safe Mode level \
             to open one.",
        ),
        SessionShellError::NoTunnel => crate::i18n::gettext("The connection does not go through an SSH tunnel."),
        SessionShellError::Shell(SshShellError::NotPermitted) => {
            crate::i18n::gettext("The connection was closed, or its Safe Mode level changed, before the shell opened.")
        }
        SessionShellError::Shell(SshShellError::TerminalRefused | SshShellError::ShellRefused) => {
            crate::i18n::gettext("The SSH server does not let this account open a shell.")
        }
        SessionShellError::Shell(SshShellError::Transport(_)) => crate::i18n::gettext(
            "The SSH tunnel is not connected or did not answer. Open the shell again once the connection is back.",
        ),
        SessionShellError::Shell(SshShellError::Pty(_) | SshShellError::Unsupported) => {
            crate::i18n::gettext_f("The shell did not start ({code}).", &[("code", error.code())])
        }
    };
    (crate::i18n::gettext("Could Not Open the SSH Shell"), text)
}

#[cfg(test)]
mod tests {
    use tablepro_core::SafeModeLevel;
    use tablepro_session::fakes::FakeShellTunnel;

    use super::*;
    use crate::test_support::session_through;

    const SIZE: TermSize = TermSize {
        cols: 100,
        rows: 30,
        cell_width_px: 8,
        cell_height_px: 16,
    };

    async fn refused(session: &Arc<Session>, confirmed: bool, tab_closed: bool) -> SessionShellError {
        open_ssh_shell(
            Arc::clone(session),
            SIZE,
            confirmed,
            Arc::new(AtomicBool::new(tab_closed)),
        )
        .await
        .unwrap_err()
    }

    #[tokio::test]
    async fn only_a_tunnelled_session_offers_one_and_at_its_own_level() {
        let direct = session_through(None, false);
        assert_eq!(ssh_shell_offer(&direct), Err(SessionShellError::NoTunnel));

        let read_only = session_through(Some(FakeShellTunnel::new()), true);
        assert_eq!(ssh_shell_offer(&read_only), Err(SessionShellError::ReadOnly));

        let session = session_through(Some(FakeShellTunnel::new()), false);
        session.set_safe_mode(SafeModeLevel::Alert);
        let offer = ssh_shell_offer(&session).unwrap();
        assert_eq!(offer.host, "deploy@bastion");
        assert!(matches!(offer.gate, CliGate::Confirm { .. }));

        session.begin_shutdown().await.unwrap();
        assert_eq!(ssh_shell_offer(&session), Err(SessionShellError::Closed));
    }

    #[tokio::test]
    async fn an_unanswered_level_and_a_closed_tab_open_nothing() {
        let tunnel = FakeShellTunnel::new();
        let session = session_through(Some(tunnel.clone()), false);
        let not_permitted = SessionShellError::Shell(SshShellError::NotPermitted);

        assert_eq!(refused(&session, true, true).await, not_permitted);
        session.set_safe_mode(SafeModeLevel::Alert);
        assert_eq!(refused(&session, false, false).await, not_permitted);
        assert!(tunnel.shells().is_empty());

        let opened = open_ssh_shell(session, SIZE, true, Arc::default()).await.unwrap();
        let shells = tunnel.shells();
        assert_eq!((shells[0].0.cols, shells[0].0.rows), (100, 30));
        assert!(matches!(opened.config.command, SessionCommand::Remote(_)));
    }

    #[test]
    fn a_refusal_names_the_shell_and_why() {
        let (title, text) = ssh_shell_refusal(&SessionShellError::ReadOnly);

        assert_eq!(title, "Could Not Open the SSH Shell");
        assert!(text.contains("read-only"), "{text}");
        let (_, text) = ssh_shell_refusal(&SessionShellError::Shell(SshShellError::Unsupported));
        assert!(text.contains("ssh_shell.unsupported"), "{text}");
    }
}
