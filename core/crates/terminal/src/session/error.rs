use std::io;

use tablepro_process::ProgramError;
use tablepro_process::pty::PtyError;
use thiserror::Error;

use crate::credentials::CredentialError;
use crate::vt::{PasteRefusal, VtError};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SessionError {
    #[error("no shell to start: {0}")]
    NoShell(ProgramError),

    #[error("the terminal's program did not start: {0}")]
    SpawnFailed(PtyError),

    #[error("the pseudo-terminal could not be resized: {0}")]
    ResizeFailed(PtyError),

    #[error("the session's {what} thread could not start: {io_kind}")]
    ThreadFailed { what: &'static str, io_kind: io::ErrorKind },

    #[error("the client's credential files could not be written: {0}")]
    CredentialsFailed(CredentialError),

    #[error("the session is closed")]
    Closed,

    #[error("the owner refused the launch just before the program started")]
    LaunchRefused,

    #[error("a paste of {len} bytes is over the {limit} byte limit")]
    PasteTooLarge { len: usize, limit: usize },

    #[error(
        "a paste of {len} bytes does not fit beside the {queued} bytes the program has not read yet ({limit} at most)"
    )]
    InputFull { len: usize, queued: usize, limit: usize },

    #[error(transparent)]
    Paste(PasteRefusal),

    #[error(transparent)]
    Vt(#[from] VtError),
}

impl SessionError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoShell(_) => "terminal.no_shell",
            Self::SpawnFailed(_) => "terminal.spawn_failed",
            Self::ResizeFailed(_) => "terminal.resize_failed",
            Self::ThreadFailed { .. } => "terminal.thread_failed",
            Self::CredentialsFailed(_) => "terminal.credentials_failed",
            Self::Closed => "terminal.closed",
            Self::LaunchRefused => "terminal.launch_refused",
            Self::PasteTooLarge { .. } => "terminal.paste_too_large",
            Self::InputFull { .. } => "terminal.input_full",
            Self::Paste(refusal) => refusal.code(),
            Self::Vt(error) => error.code(),
        }
    }

    // The code of the error underneath, for a log or a detail line: `pty.spawn_failed`, `launch.not_executable`, ...
    pub fn cause_code(&self) -> Option<&'static str> {
        match self {
            Self::NoShell(error) => Some(error.code()),
            Self::SpawnFailed(error) | Self::ResizeFailed(error) => Some(error.code()),
            Self::CredentialsFailed(error) => Some(error.code()),
            _ => None,
        }
    }
}

impl From<PasteRefusal> for SessionError {
    fn from(refusal: PasteRefusal) -> Self {
        match refusal {
            PasteRefusal::Failed(error) => Self::Vt(error),
            unsafe_text @ PasteRefusal::Unsafe => Self::Paste(unsafe_text),
        }
    }
}
