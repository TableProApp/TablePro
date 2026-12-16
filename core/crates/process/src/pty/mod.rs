// A terminal's shell on a pseudo-terminal, started at the launch boundary with the same environment policy as
// `command` (core ADR 0131). Unix builds it on pty-process from `command`; Windows has its own ConPTY spawn, since
// std cannot start a child on a pseudo console.

use std::any::Any;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use thiserror::Error;

use crate::launch::{Inherit, Program, ProgramError};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as platform;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

// How long a closed shell gets to end on its own before its group or job is killed.
pub(crate) const CLOSE_GRACE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PtySize {
    pub cols: u16,
    pub rows: u16,
    pub pixel_width: u16,
    pub pixel_height: u16,
}

#[derive(Clone)]
pub struct PtyCommand {
    pub program: Program,
    pub args: Vec<OsString>,
    // A login shell's `-zsh`; the program's path when unset.
    pub arg0: Option<OsString>,
    pub cwd: Option<PathBuf>,
    pub inherit: Inherit,
    // Applied after the policy and PATH, then `env_remove`.
    pub env: Vec<(OsString, OsString)>,
    pub env_remove: Vec<OsString>,
    // What the program uses, such as the port it dials. A launch given up on while the host could still start it keeps
    // this until that program exited or was never started.
    pub held: Option<Arc<dyn Any + Send + Sync>>,
}

impl PtyCommand {
    pub fn new(program: Program) -> Self {
        Self {
            program,
            args: Vec::new(),
            arg0: None,
            cwd: None,
            inherit: Inherit::All,
            env: Vec::new(),
            env_remove: Vec::new(),
            held: None,
        }
    }
}

// A CLI's credentials can travel in its environment, so only the names are printed.
impl fmt::Debug for PtyCommand {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PtyCommand")
            .field("program", &self.program)
            .field("args", &self.args.len())
            .field("arg0", &self.arg0)
            .field("cwd", &self.cwd)
            .field("inherit", &self.inherit)
            .field("env", &self.env.iter().map(|(name, _)| name).collect::<Vec<_>>())
            .field("env_remove", &self.env_remove)
            .field("held", &self.held.is_some())
            .finish()
    }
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

    pub(crate) fn open(error: &io::Error) -> Self {
        Self::Open {
            io_kind: error.kind(),
            os_code: error.raw_os_error(),
        }
    }

    pub(crate) fn spawn(program: &Path, error: &io::Error) -> Self {
        Self::Spawn {
            program: program.to_path_buf(),
            io_kind: error.kind(),
            os_code: error.raw_os_error(),
        }
    }

    fn resize(error: &io::Error) -> Self {
        Self::Resize {
            io_kind: error.kind(),
            os_code: error.raw_os_error(),
        }
    }

    fn io(error: &io::Error) -> Self {
        Self::Io {
            io_kind: error.kind(),
            os_code: error.raw_os_error(),
        }
    }
}

// The terminal hangs up once both the reader and the writer are gone.
pub struct PtyChild {
    pub reader: PtyReader,
    pub writer: PtyWriter,
    pub control: Arc<PtyControl>,
}

pub struct PtyReader(platform::Reader);

pub struct PtyWriter(platform::Writer);

pub struct PtyControl(platform::Control);

impl PtyReader {
    // Blocks. Ok(0) once the output has ended, or once close() woke it while a process outside the shell's group or
    // job still holds the terminal open.
    pub fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

impl io::Read for PtyReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

// Blocks while the terminal's input queue is full; fails once close() ran.
impl io::Write for PtyWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl PtyControl {
    pub fn resize(&self, size: PtySize) -> Result<(), PtyError> {
        self.0.resize(size)
    }

    pub fn pid(&self) -> u32 {
        self.0.pid()
    }

    // The job the program and every process it starts run in, which tells its processes from any other.
    #[cfg(windows)]
    pub fn job(&self) -> std::os::windows::io::BorrowedHandle<'_> {
        self.0.job()
    }

    // The processes left in the job, which can outlive the program: one it started on a console of its own.
    #[cfg(windows)]
    pub fn job_processes(&self) -> io::Result<u32> {
        self.0.job_processes()
    }

    // Asks the pseudo-terminal to clear the copy of the screen it keeps, all but the cursor's row, which moves to the
    // top. Only the bundled ConPTY host keeps one; true when it took the request.
    pub fn clear(&self) -> bool {
        self.0.clear()
    }

    // Returns at once and runs the hangup, the grace and the kill on a thread of its own. A second call does nothing.
    // A Unix shell that already exited is reaped only then, so the jobs it left in its group still go with it.
    pub fn close(&self) {
        self.0.close();
    }

    pub fn exit(&self) -> Option<PtyExit> {
        self.0.exit()
    }

    pub fn wait_exit(&self, timeout: Duration) -> Option<PtyExit> {
        self.0.wait_exit(timeout)
    }
}

impl Drop for PtyControl {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl fmt::Debug for PtyControl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PtyControl")
            .field("pid", &self.pid())
            .field("exit", &self.exit())
            .finish_non_exhaustive()
    }
}

pub fn spawn(command: PtyCommand, size: PtySize) -> Result<PtyChild, PtyError> {
    let (reader, writer, control) = platform::spawn(command, size)?;
    Ok(PtyChild {
        reader: PtyReader(reader),
        writer: PtyWriter(writer),
        control: Arc::new(PtyControl(control)),
    })
}

// The shell a new terminal starts, and the argv[0] that makes it a login shell where the platform has one.
pub fn default_shell() -> Result<(Program, Option<OsString>), ProgramError> {
    platform::default_shell()
}

#[cfg(test)]
mod tests;
