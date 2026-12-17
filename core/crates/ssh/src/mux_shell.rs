use std::sync::Arc;

use tablepro_core::TransportError;
use tablepro_process::pty::{self, PtyCommand};
use tablepro_process::{PtyChannel, PtySize};

use crate::argv::shell_args;
use crate::known_hosts::spawn_failure;
use crate::services::program;
use crate::session::SshSession;
use crate::shell::{ShellPermit, SshShellError, TERM};

impl SshSession {
    // The system ssh on a pseudo-terminal of this machine, as one more client of the master that already logged in: it
    // asks for nothing, checks no host key again and cannot open a connection of its own (argv::shell_args). Its
    // window size reaches the server as the channel's window change. The caller keeps the session while the shell runs.
    pub async fn open_shell(self: &Arc<Self>, size: PtySize, permit: ShellPermit) -> Result<PtyChannel, SshShellError> {
        if self.is_closed() {
            return Err(self.master_exited().into());
        }
        let program = program(&self.ssh_program)
            .await
            .map_err(|error| TransportError::from(spawn_failure(&self.ssh_program, &error)))?;
        let mut command = PtyCommand::new(program);
        command.args = shell_args(&self.control);
        command.env = vec![("TERM".into(), TERM.into())];
        let spawned = tokio::task::spawn_blocking(move || match permit() {
            true => pty::spawn(command, size).map_err(SshShellError::from),
            false => Err(SshShellError::NotPermitted),
        })
        .await
        .map_err(|error| TransportError::from(crate::setup_task_failed(&error)))?;
        Ok(spawned?.into())
    }
}
