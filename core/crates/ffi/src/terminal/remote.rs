use std::sync::Arc;

use tablepro_core::{DriverError, SafeModeLevel};
use tablepro_session::{Session as DbSession, SessionShellError, SshShell};
use tablepro_ssh::SshShellError;
use tablepro_terminal::{SessionCommand, SessionError, TermSize, VtError, cli_gate};
use tokio_util::sync::CancellationToken;

use super::live::{self, Live, Setup};
use super::{TerminalListener, TerminalSshShellOffer, TerminalSshShellOpen};
use crate::error::CoreError;
use crate::masking::off_the_caller;

pub(crate) fn ssh_shell_offer(session: &DbSession) -> Result<Option<TerminalSshShellOffer>, CoreError> {
    Ok(session.ssh_shell_host().map(|destination| TerminalSshShellOffer {
        destination,
        gate: cli_gate(session.safe_mode()).into(),
    }))
}

// The gate is asked first, so a refusal reaches no server; right before the shell starts; and before the terminal
// takes the shell, since the level, the session and the call can all change while a slow server answers.
pub(crate) async fn open_ssh_shell(
    session: Arc<DbSession>,
    open: TerminalSshShellOpen,
    listener: Box<dyn TerminalListener>,
    abandoned: CancellationToken,
) -> Result<Live, CoreError> {
    let TerminalSshShellOpen {
        size,
        scrollback_lines,
        theme,
        option_as_alt,
        confirmed,
    } = open;
    // The server starts the login shell, its startup files included, once asked, so a size the terminal refuses never
    // gets that far.
    let TermSize { cols, rows, .. } = TermSize::from(size);
    if cols == 0 || rows == 0 {
        return Err(live::session_error(SessionError::from(VtError::InvalidSize {
            cols,
            rows,
        })));
    }
    may_open(&session, &abandoned, confirmed)?;
    let tasks = crate::runtime::tasks()?;
    let mut config = live::shell_config(Setup {
        size,
        scrollback_lines,
        theme,
        option_as_alt,
        cwd: None,
        env: Vec::new(),
        env_remove: Vec::new(),
        app_version: String::new(),
    })?;
    let permit = {
        let (session, abandoned) = (Arc::downgrade(&session), abandoned.clone());
        move || {
            session
                .upgrade()
                .is_some_and(|session| may_open(&session, &abandoned, confirmed).is_ok())
        }
    };
    let opened = tokio::select! {
        biased;
        () = abandoned.cancelled() => return Err(CoreError::Cancelled),
        opened = session.open_ssh_shell(TermSize::from(size).pty(), permit) => opened,
    };
    let SshShell { channel, hold, end } = match opened {
        Ok(shell) => shell,
        // What changed meanwhile, when that is why it was refused.
        Err(refused) => {
            return Err(may_open(&session, &abandoned, confirmed)
                .err()
                .unwrap_or_else(|| failed(refused)));
        }
    };
    config.command = SessionCommand::Remote(channel);
    config.hold_until_exit(hold);
    off_the_caller(move || {
        let mut live = live::guarded_start(config, listener, tasks, move || {
            may_open(&session, &abandoned, confirmed)
        })?;
        live.end = Some(end);
        Ok(live)
    })
    .await
}

fn may_open(session: &DbSession, abandoned: &CancellationToken, confirmed: bool) -> Result<(), CoreError> {
    if abandoned.is_cancelled() {
        return Err(CoreError::Cancelled);
    }
    if session.is_shut_down() {
        return Err(live::session_closed());
    }
    live::pass_gate(session.safe_mode(), confirmed)
}

fn failed(error: SessionShellError) -> CoreError {
    match error {
        SessionShellError::Closed => live::session_closed(),
        SessionShellError::ReadOnly => live::pass_gate(SafeModeLevel::ReadOnly, false)
            .err()
            .unwrap_or_else(live::session_closed),
        SessionShellError::Shell(SshShellError::Transport(error)) => DriverError::Transport(error).into(),
        refused => CoreError::failed(refused.code(), refused.to_string()),
    }
}

impl Live {
    pub(crate) async fn connection_lost(&self) -> bool {
        match self.end.clone() {
            Some(end) => end.lost().await,
            None => false,
        }
    }
}
