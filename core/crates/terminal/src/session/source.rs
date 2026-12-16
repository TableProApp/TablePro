use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tablepro_process::Inherit;
use tablepro_process::pty::{self, PtyChannel, PtyCommand, PtyControl};

use super::SessionError;
use super::launch::{Held, LaunchGuard, LaunchRefused, SessionCommand, TermSize, environment};

// What the session reads, writes and resizes, whether its program runs here or on another machine.
pub(super) struct Source {
    pub(super) channel: PtyChannel,
    // None for a shell on another machine.
    pub(super) program: Option<Arc<PtyControl>>,
    // Also handed to the program, so a launch given up on keeps it until that program has exited.
    pub(super) credentials: Arc<Mutex<Vec<Held>>>,
}

pub(super) struct Surroundings {
    pub(super) cwd: Option<PathBuf>,
    pub(super) env: Vec<(OsString, OsString)>,
    pub(super) env_remove: Vec<OsString>,
    pub(super) app_version: String,
}

// The guard is asked last, right before a program of this machine starts.
pub(super) fn open(
    command: SessionCommand,
    size: TermSize,
    surroundings: Surroundings,
    held: Vec<Held>,
    guard: Option<LaunchGuard>,
) -> Result<Source, SessionError> {
    let (program, args, arg0, credentials) = match command {
        SessionCommand::LoginShell => {
            let (program, arg0) = pty::default_shell().map_err(SessionError::NoShell)?;
            (program, Vec::new(), arg0, None)
        }
        SessionCommand::Program {
            program,
            args,
            credentials,
        } => (program, args, None, credentials),
        SessionCommand::Remote(channel) => return remote(channel, size, held, guard),
    };
    let Surroundings {
        cwd,
        env,
        env_remove,
        app_version,
    } = surroundings;
    let mut command = PtyCommand::new(program);
    command.args = args;
    command.arg0 = arg0;
    command.cwd = cwd.or_else(std::env::home_dir);
    command.inherit = Inherit::All;
    command.env = environment(env, &env_remove, &app_version, |name| std::env::var_os(name));
    command.env_remove = env_remove;
    ask(guard)?;
    let credentials = credentials
        .map(|dir| Box::new(dir) as Held)
        .into_iter()
        .chain(held)
        .collect();
    let credentials = Arc::new(Mutex::new(credentials));
    command.held = Some(Arc::clone(&credentials) as _);
    let child = pty::spawn(command, size.pty()).map_err(SessionError::SpawnFailed)?;
    let program = Arc::clone(&child.control);
    Ok(Source {
        channel: child.into(),
        program: Some(program),
        credentials,
    })
}

// It already runs, so a refusal ends it, and it takes the size the terminal has by now, not the one it was opened at.
fn remote(
    channel: PtyChannel,
    size: TermSize,
    held: Vec<Held>,
    guard: Option<LaunchGuard>,
) -> Result<Source, SessionError> {
    ask(guard)?;
    channel.device.resize(size.pty()).map_err(SessionError::ResizeFailed)?;
    Ok(Source {
        channel,
        program: None,
        credentials: Arc::new(Mutex::new(held)),
    })
}

fn ask(guard: Option<LaunchGuard>) -> Result<(), SessionError> {
    match guard {
        Some(guard) => guard().map_err(|LaunchRefused| SessionError::LaunchRefused),
        None => Ok(()),
    }
}
