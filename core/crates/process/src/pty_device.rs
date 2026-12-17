// What a terminal session drives: a pseudo-terminal of this machine, or one a server opened for an SSH channel (core
// ADR 0144). Built on iOS too, which has no pseudo-terminal of its own.

use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PtySize {
    pub cols: u16,
    pub rows: u16,
    pub pixel_width: u16,
    pub pixel_height: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PtyExit {
    pub code: Option<i32>,
    pub signal: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PtyError {
    #[error("no pseudo-terminal could be opened: {io_kind}")]
    Open {
        io_kind: io::ErrorKind,
        os_code: Option<i32>,
    },

    #[error("{} could not start on the pseudo-terminal: {io_kind}", .program.display())]
    Spawn {
        program: PathBuf,
        io_kind: io::ErrorKind,
        os_code: Option<i32>,
    },

    #[error("the pseudo-terminal could not be resized: {io_kind}")]
    Resize {
        io_kind: io::ErrorKind,
        os_code: Option<i32>,
    },

    #[error("the pseudo-terminal's pipe, thread or job could not be made: {io_kind}")]
    Io {
        io_kind: io::ErrorKind,
        os_code: Option<i32>,
    },

    // A Flatpak without the org.freedesktop.Flatpak talk-name, or a host with no session helper.
    #[error("the sandbox may not start programs on the host")]
    HostUnavailable,
}

impl PtyError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Open { .. } => "pty.open_failed",
            Self::Spawn { .. } => "pty.spawn_failed",
            Self::Resize { .. } => "pty.resize_failed",
            Self::Io { .. } => "pty.io_failed",
            Self::HostUnavailable => "pty.host_unavailable",
        }
    }
}

// Every call returns at once but wait_exit.
pub trait PtyDevice: Send + Sync {
    fn resize(&self, size: PtySize) -> Result<(), PtyError>;

    // As PtyControl::clear: true when a host that keeps its own copy of the screen took the request.
    fn clear(&self) -> bool {
        false
    }

    // Ends the program and, soon after, the reader. A second call does nothing.
    fn close(&self);

    fn exit(&self) -> Option<PtyExit>;

    fn wait_exit(&self, timeout: Duration) -> Option<PtyExit>;
}

// A shell on another machine. The reader gives Ok(0) at the end of its output; the writer blocks while the shell does
// not read and fails once the device closed. The shell ends when the device does.
pub struct PtyChannel {
    pub reader: Box<dyn io::Read + Send>,
    pub writer: Box<dyn io::Write + Send>,
    pub device: Arc<dyn PtyDevice>,
}

impl fmt::Debug for PtyChannel {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PtyChannel")
            .field("exit", &self.device.exit())
            .finish_non_exhaustive()
    }
}
