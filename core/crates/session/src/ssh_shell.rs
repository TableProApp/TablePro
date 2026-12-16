// A shell on the SSH host of a session's tunnel, for a terminal (core ADR 0144). It runs on the SSH session the
// connection already has, so nothing logs in again and no host key is asked about twice.

use std::sync::{Arc, Weak};
use std::time::Duration;

use tablepro_core::LivenessPolicy;
use tablepro_process::{PtyChannel, PtyDevice, PtyExit, PtySize};
use tablepro_ssh::SshShellError;
use tokio::sync::watch;
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::connect::SshTunnel;
use crate::session::Session;

// ssh reports a lost session as its own exit, 255, a moment before the session says it closed; russh reports none.
const LOSS_WAIT: Duration = Duration::from_secs(1);
const SSH_LOST: i32 = 255;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionShellError {
    #[error("the session is closed")]
    Closed,

    #[error("the session is Read-Only")]
    ReadOnly,

    #[error("the session has no SSH tunnel")]
    NoTunnel,

    #[error(transparent)]
    Shell(#[from] SshShellError),
}

impl SessionShellError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Closed => "ssh_shell.session_closed",
            Self::ReadOnly => "ssh_shell.read_only",
            Self::NoTunnel => "ssh_shell.no_tunnel",
            Self::Shell(error) => error.code(),
        }
    }
}

#[derive(Debug)]
pub struct SshShell {
    pub channel: PtyChannel,
    // The terminal keeps it until the shell exits; then the tunnel's SSH session is free to end.
    pub hold: SshShellHold,
    pub end: SshShellEnd,
}

#[derive(Debug)]
pub struct SshShellHold {
    _finished: DropGuard,
}

#[derive(Debug, Clone)]
pub struct SshShellEnd(watch::Receiver<End>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Running,
    Finished,
    Lost,
}

impl SshShellEnd {
    // Waits for the shell's end: true when the session shut down or its SSH session ended under the shell, false when
    // the shell exited by itself.
    pub async fn lost(mut self) -> bool {
        // A runtime that went away while the shell ran took the SSH session with it.
        self.0
            .wait_for(|end| *end != End::Running)
            .await
            .map_or(true, |end| *end == End::Lost)
    }
}

impl Session {
    // Where open_ssh_shell would open one, user@host; None for a direct connection and once the session shut down.
    pub fn ssh_shell_host(&self) -> Option<String> {
        if self.is_shut_down() {
            return None;
        }
        Some(self.shell_tunnel()?.destination().to_owned())
    }

    // On the SSH session of the current connection, even while the database is away or reconnecting: that is when a
    // user wants the server's shell. `permit` is asked right before the shell starts, after the session's own checks.
    pub async fn open_ssh_shell(
        self: &Arc<Self>,
        size: PtySize,
        permit: impl FnOnce() -> bool + Send + 'static,
    ) -> Result<SshShell, SessionShellError> {
        self.may_open_shell()?;
        let tunnel = self.shell_tunnel().ok_or(SessionShellError::NoTunnel)?;
        let liveness = match self.current_request().connect_timeout {
            Some(budget) => LivenessPolicy::DESKTOP.within_connect_budget(budget),
            None => LivenessPolicy::DESKTOP,
        };
        let asked = Arc::downgrade(self);
        let opening = Arc::clone(&tunnel).open_shell(
            size,
            liveness,
            Box::new(move || asked.upgrade().is_some_and(|session| session.may_open_shell().is_ok()) && permit()),
        );
        let shutdown = self.shutdown_signal();
        let opened = tokio::select! {
            biased;
            () = shutdown.cancelled() => return Err(SessionShellError::Closed),
            opened = opening => opened,
        };
        let channel = match opened {
            Ok(channel) => channel,
            // The session's own reason, when it was the one that said no.
            Err(refused) => return Err(self.may_open_shell().err().unwrap_or_else(|| refused.into())),
        };
        let finished = CancellationToken::new();
        let (ending, end) = watch::channel(End::Running);
        drop(self.tasks().spawn_task(keep(
            tunnel,
            Arc::downgrade(&channel.device),
            shutdown,
            finished.clone(),
            ending,
        )));
        Ok(SshShell {
            channel,
            hold: SshShellHold {
                _finished: finished.drop_guard(),
            },
            end: SshShellEnd(end),
        })
    }

    // Read-Only gives no path to the server's machine, and a session never leaves it in place.
    fn may_open_shell(&self) -> Result<(), SessionShellError> {
        if self.is_shut_down() {
            return Err(SessionShellError::Closed);
        }
        match self.safe_mode().blocks_writes() {
            true => Err(SessionShellError::ReadOnly),
            false => Ok(()),
        }
    }
}

// Holds the SSH session up for the shell, past a reconnect that replaced the connection, and ends the shell with it. A
// shell that reported how it ended has ended by itself, whatever the session does next.
async fn keep(
    tunnel: Arc<dyn SshTunnel>,
    device: Weak<dyn PtyDevice>,
    shutdown: CancellationToken,
    finished: CancellationToken,
    ending: watch::Sender<End>,
) {
    let mut closed = std::pin::pin!(tunnel.closed());
    let lost = tokio::select! {
        biased;
        () = shutdown.cancelled() => true,
        () = finished.cancelled() => match device.upgrade().and_then(|device| device.exit()) {
            Some(exit) if reported(exit) => false,
            _ => tokio::time::timeout(LOSS_WAIT, &mut closed).await.is_ok(),
        },
        () = &mut closed => true,
    };
    if lost && let Some(device) = device.upgrade() {
        tracing::info!("the SSH session behind a shell ended, so the shell does");
        device.close();
    }
    ending.send_replace(match lost {
        true => End::Lost,
        false => End::Finished,
    });
}

fn reported(exit: PtyExit) -> bool {
    exit.signal.is_some() || exit.code.is_some_and(|code| code != SSH_LOST)
}

#[cfg(test)]
#[path = "ssh_shell_tests.rs"]
mod tests;
