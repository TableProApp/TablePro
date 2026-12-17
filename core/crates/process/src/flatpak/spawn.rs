// A terminal's program on the host: the PTY is the sandbox's, the session helper makes its slave the controlling
// terminal there (it is fd 0), and the sandbox never calls TIOCSCTTY. The app knows only the pid HostCommand gave,
// so a job that leaves the group and ignores SIGHUP outlives its tab (core ADR 0134, Consequences).

use std::ffi::OsString;
use std::os::fd::{AsFd, OwnedFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use super::FlatpakError;
use super::host::{exit_code, host_path};
use super::link::{HostLink, Spawn};
use crate::pty::{PtyCommand, PtyError, PtyExit};

pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

pub(crate) struct HostChild {
    pid: u32,
    shared: Arc<Shared>,
    closing: AtomicBool,
}

struct Shared {
    exit: Mutex<Option<PtyExit>>,
    changed: Condvar,
    wake: Wake,
}

impl Shared {
    fn exit(&self) -> MutexGuard<'_, Option<PtyExit>> {
        self.exit.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn exited(&self, status: u32) {
        let (code, signal) = exit_code(status);
        *self.exit() = Some(PtyExit { code, signal });
        self.changed.notify_all();
    }
}

pub(crate) fn start(command: PtyCommand, slave: &impl AsFd, wake: Wake) -> Result<HostChild, PtyError> {
    let program = command.program.path().to_path_buf();
    let spawn_failed = |error: &std::io::Error| PtyError::spawn(&program, error);
    let dup = || {
        slave
            .as_fd()
            .try_clone_to_owned()
            .map_err(|error| PtyError::open(&error))
    };
    // Three handles, since the helper moves each one onto its target and closes the original.
    let fds: Vec<(u32, OwnedFd)> = vec![(0, dup()?), (1, dup()?), (2, dup()?)];
    let link = HostLink::shared().map_err(|error| refused(&program, &error))?;
    let shared = Arc::new(Shared {
        exit: Mutex::new(None),
        changed: Condvar::new(),
        wake,
    });
    let reported = Arc::clone(&shared);
    let pid = link
        .spawn(Spawn {
            abandoned: Arc::default(),
            cwd: cwd(&command),
            argv: argv(&command),
            fds,
            env: environment(&command),
            held: command.held.clone(),
            exited: Box::new(move |status| reported.exited(status)),
        })
        .map_err(|error| match error {
            FlatpakError::HostUnavailable => PtyError::HostUnavailable,
            _ => spawn_failed(&std::io::Error::other(error.code())),
        })?;
    Ok(HostChild {
        pid,
        shared,
        closing: AtomicBool::new(false),
    })
}

fn refused(program: &std::path::Path, error: &FlatpakError) -> PtyError {
    match error {
        FlatpakError::HostUnavailable => PtyError::HostUnavailable,
        other => PtyError::spawn(program, &std::io::Error::other(other.code())),
    }
}

// HostCommand runs argv[0] as both the file and its name, so a login shell's `-bash` becomes the option `-l`.
pub(crate) fn argv(command: &PtyCommand) -> Vec<PathBuf> {
    let mut argv = vec![command.program.path().to_path_buf()];
    if command
        .arg0
        .as_ref()
        .is_some_and(|arg0| arg0.as_encoded_bytes().starts_with(b"-"))
    {
        argv.push(PathBuf::from("-l"));
    }
    argv.extend(command.args.iter().map(PathBuf::from));
    argv
}

fn cwd(command: &PtyCommand) -> PathBuf {
    command
        .cwd
        .clone()
        .filter(|cwd| cwd.is_absolute())
        .or_else(std::env::home_dir)
        .unwrap_or_else(|| PathBuf::from("/"))
}

// The host account's login environment, then what the terminal sets, then its removals; the sandbox's own variables,
// FLATPAK_ID among them, never cross. A value that is not UTF-8 cannot travel in HostCommand's a{ss}.
fn environment(command: &PtyCommand) -> Vec<(String, String)> {
    let snapshot = super::host_environment();
    let base = snapshot
        .environment
        .as_ref()
        .ok()
        .map(|environment| environment.variables());
    merged(base, command, &host_path())
}

// In PtyCommand's order: what the policy keeps of the host's environment, the host PATH, the caller's variables,
// then its removals.
pub(crate) fn merged(base: Option<&[(OsString, OsString)]>, command: &PtyCommand, path: &str) -> Vec<(String, String)> {
    let mut variables: Vec<(OsString, OsString)> = base
        .map(<[_]>::to_vec)
        .unwrap_or_default()
        .into_iter()
        .filter(|(name, _)| match command.inherit {
            crate::launch::Inherit::All => true,
            crate::launch::Inherit::Minimal(names) => crate::launch::kept(name.to_str(), names),
        })
        .filter(|(name, _)| name != "PATH")
        .collect();
    variables.push((OsString::from("PATH"), OsString::from(path)));
    for (name, value) in &command.env {
        variables.retain(|(existing, _)| existing != name);
        variables.push((name.clone(), value.clone()));
    }
    variables.retain(|(name, _)| !command.env_remove.contains(name));
    variables
        .into_iter()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

impl HostChild {
    pub(crate) fn pid(&self) -> u32 {
        self.pid
    }

    pub(crate) fn exit(&self) -> Option<PtyExit> {
        *self.shared.exit()
    }

    pub(crate) fn wait_exit(&self, timeout: Duration) -> Option<PtyExit> {
        let exit = self.shared.exit();
        *self
            .shared
            .changed
            .wait_timeout_while(exit, timeout, |exit| exit.is_none())
            .map_or_else(|poisoned| poisoned.into_inner().0, |(exit, _)| exit)
    }

    // As the local close: a hangup to the group, the grace, then a kill, all on a thread of its own.
    pub(crate) fn close(&self) {
        if self.closing.swap(true, Ordering::AcqRel) {
            return;
        }
        let (pid, shared) = (self.pid, Arc::clone(&self.shared));
        let closing = thread::Builder::new()
            .name("tablepro-pty-close".to_owned())
            .spawn(move || hang_up(pid, &shared));
        if closing.is_err() {
            if let Ok(link) = HostLink::shared() {
                let _ = link.signal(self.pid, libc::SIGKILL, true);
            }
            (self.shared.wake)();
        }
    }
}

// The kill goes even when the leader ended in the grace, for a job it left in its group. Once the helper reaped the
// leader it refuses the pid, so a job in that group that ignores SIGHUP can outlive the tab (core ADR 0134).
fn hang_up(pid: u32, shared: &Shared) {
    if let Ok(link) = HostLink::shared() {
        if shared.exit().is_none() {
            let _ = link.signal(pid, libc::SIGHUP, true);
            let _ = link.signal(pid, libc::SIGCONT, true);
            let exit = shared.exit();
            drop(
                shared
                    .changed
                    .wait_timeout_while(exit, crate::pty::CLOSE_GRACE, |exit| exit.is_none())
                    .map_or_else(|poisoned| poisoned.into_inner().0, |(exit, _)| exit),
            );
        }
        let _ = link.signal(pid, libc::SIGKILL, true);
    }
    (shared.wake)();
}
