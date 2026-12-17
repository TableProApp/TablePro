// A login shell on the SSH destination, on a pseudo-terminal the server opens through the session the tunnel already
// authenticated (core ADR 0144). Neither transport logs in again.

use tablepro_core::TransportError;
use tablepro_process::PtyError;

// The server's terminal type, which the app's terminal emulates; its terminfo is on any host that has one at all.
pub(crate) const TERM: &str = "xterm-256color";

// Asked once, right before the shell starts with everything it needs ready; false starts none.
pub type ShellPermit = Box<dyn FnOnce() -> bool + Send>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SshShellError {
    // The caller's own permit, such as a Safe Mode level saved meanwhile.
    #[error("the shell was refused before it started")]
    NotPermitted,

    #[error("the SSH server refused a terminal")]
    TerminalRefused,

    #[error("the SSH server refused a shell")]
    ShellRefused,

    // The system ssh got no pseudo-terminal of this machine.
    #[error(transparent)]
    Pty(#[from] PtyError),

    #[error("this SSH transport opens no shell")]
    Unsupported,

    #[error(transparent)]
    Transport(#[from] TransportError),
}

impl SshShellError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotPermitted => "ssh_shell.not_permitted",
            Self::TerminalRefused => "ssh_shell.terminal_refused",
            Self::ShellRefused => "ssh_shell.refused",
            Self::Pty(error) => error.code(),
            Self::Unsupported => "ssh_shell.unsupported",
            Self::Transport(error) => error.code(),
        }
    }
}
