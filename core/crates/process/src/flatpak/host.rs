use std::ffi::{OsStr, OsString};
use std::io::{self, PipeReader};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, mpsc};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

use super::FlatpakError;
use super::link::{HostLink, Spawn};
use crate::environment::{EnvironmentError, HostProbe, ResolvedEnvironment};
use crate::host::{HostEnvironment, HostPolicy, Snapshot};
use crate::launch::Program;

const PROBE_DEADLINE: Duration = Duration::from_secs(10);
const PROBE_LIMIT: usize = 8 * 1024 * 1024;
const SMALL_LIMIT: usize = 64 * 1024;
const LOOKUP_DEADLINE: Duration = Duration::from_secs(5);
// What a host process starts from when the host's own environment is not read yet: the session helper clears its own.
const BASE_PATH: &str = "/usr/local/bin:/usr/bin:/bin";
const PASSWD: &str = "getent passwd \"$(id -u)\"";
// Each name is an argument, never script text; only an absolute path printed for it counts.
const LOOKUP: &str = "for name do found=$(command -v -- \"$name\") && case $found in /*) printf '%s\\t%s\\n' \
                      \"$name\" \"$found\";; esac; done";

pub(super) struct Ran {
    pub(super) output: Vec<u8>,
    // None for a probe whose output was complete while something it started kept running, past the grace.
    pub(super) status: Option<u32>,
}

const EXIT_GRACE: Duration = Duration::from_secs(1);

// stdin and stderr are /dev/null and stdout a pipe; past the deadline the process's group is killed.
pub(super) fn run(
    argv: Vec<PathBuf>,
    env: Vec<(String, String)>,
    cwd: PathBuf,
    deadline: Duration,
    limit: usize,
    done: Option<&[u8]>,
) -> Result<Ran, FlatpakError> {
    let ends_at = Instant::now() + deadline;
    let link = HostLink::shared()?;
    let (reader, writer) = io::pipe().map_err(|_| io_failed())?;
    let null = |write: bool| {
        std::fs::OpenOptions::new()
            .read(!write)
            .write(write)
            .open("/dev/null")
            .map(OwnedFd::from)
            .map_err(|_| io_failed())
    };
    let (exit, exited) = mpsc::channel();
    let pid = link.spawn(Spawn {
        abandoned: Arc::default(),
        cwd,
        argv,
        fds: vec![(0, null(false)?), (1, OwnedFd::from(writer)), (2, null(true)?)],
        env,
        exited: Box::new(move |status| {
            let _ = exit.send(status);
        }),
    })?;
    let (output, complete) = match read_until(reader, ends_at, limit, done) {
        Ok(read) => read,
        Err(error) => {
            let _ = link.signal(pid, libc::SIGKILL, true);
            return Err(error);
        }
    };
    // A probe's output is whole once its end marker came; a job its startup files left behind gets only the grace.
    let left = ends_at.saturating_duration_since(Instant::now());
    let wait = if complete { left.min(EXIT_GRACE) } else { left };
    let status = exited.recv_timeout(wait).ok();
    if status.is_none() {
        let _ = link.signal(pid, libc::SIGKILL, true);
        if !complete {
            return Err(FlatpakError::TimedOut);
        }
    }
    Ok(Ran { output, status })
}

fn io_failed() -> FlatpakError {
    FlatpakError::Bus {
        code: "flatpak.io_failed",
    }
}

// The output, and whether it stopped at `done` rather than at the end of the pipe.
fn read_until(
    reader: PipeReader,
    ends_at: Instant,
    limit: usize,
    done: Option<&[u8]>,
) -> Result<(Vec<u8>, bool), FlatpakError> {
    let mut output = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let left = ends_at.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(FlatpakError::TimedOut);
        }
        let timeout = Timespec::try_from(left).unwrap_or(Timespec { tv_sec: 1, tv_nsec: 0 });
        let mut descriptors = [PollFd::new(&reader, PollFlags::IN)];
        match poll(&mut descriptors, Some(&timeout)) {
            Ok(0) => return Err(FlatpakError::TimedOut),
            Ok(_) => {}
            Err(Errno::INTR) => continue,
            Err(_) => return Err(io_failed()),
        }
        match rustix::io::read(&reader, &mut chunk) {
            Ok(0) => return Ok((output, false)),
            Ok(read) => {
                let before = output.len();
                output.extend_from_slice(chunk.get(..read).unwrap_or_default());
                if output.len() > limit {
                    return Err(FlatpakError::TimedOut);
                }
                if let Some(done) = done {
                    let from = before.saturating_sub(done.len());
                    if output
                        .get(from..)
                        .is_some_and(|tail| tail.windows(done.len()).any(|window| window == done))
                    {
                        return Ok((output, true));
                    }
                }
            }
            Err(Errno::INTR | Errno::AGAIN) => {}
            Err(_) => return Err(io_failed()),
        }
    }
}

pub(crate) fn exit_code(status: u32) -> (Option<i32>, Option<i32>) {
    let status = i32::try_from(status).unwrap_or(-1);
    if status < 0 {
        return (None, None);
    }
    if libc::WIFEXITED(status) {
        (Some(libc::WEXITSTATUS(status)), None)
    } else if libc::WIFSIGNALED(status) {
        (None, Some(libc::WTERMSIG(status)))
    } else {
        (None, None)
    }
}

fn utf8_pairs(variables: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<(String, String)> {
    variables
        .into_iter()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

fn sh(script: &str, args: &[&str]) -> Vec<PathBuf> {
    let mut argv = vec![
        PathBuf::from("/bin/sh"),
        PathBuf::from("-c"),
        PathBuf::from(script),
        PathBuf::from("sh"),
    ];
    argv.extend(args.iter().map(PathBuf::from));
    argv
}

// The host account's passwd line: its home and its login shell, as the host's user database has them.
pub(super) struct Passwd {
    pub(super) home: Option<PathBuf>,
    pub(super) shell: Option<PathBuf>,
}

pub(super) fn parse_passwd(line: &[u8]) -> Passwd {
    let fields: Vec<&[u8]> = line.trim_ascii_end().split(|byte| *byte == b':').collect();
    let field = |index: usize| {
        fields
            .get(index)
            .filter(|value| value.starts_with(b"/"))
            .map(|value| PathBuf::from(OsStr::from_bytes(value)))
    };
    Passwd {
        home: field(5),
        shell: field(6),
    }
}

fn passwd() -> Result<Passwd, FlatpakError> {
    let ran = run(
        sh(PASSWD, &[]),
        vec![("PATH".to_owned(), BASE_PATH.to_owned())],
        PathBuf::from("/"),
        LOOKUP_DEADLINE,
        SMALL_LIMIT,
        None,
    )?;
    match ran.status.map(exit_code) {
        Some((Some(0), _)) => Ok(parse_passwd(&ran.output)),
        other => Err(FlatpakError::Failed {
            exit: other.and_then(|(code, _)| code),
        }),
    }
}

pub(super) fn shell() -> Result<(Program, OsString), FlatpakError> {
    let shell = passwd()?
        .shell
        .filter(|shell| !matches!(shell.file_name().and_then(OsStr::to_str), Some("false" | "nologin")))
        .unwrap_or_else(|| PathBuf::from("/bin/sh"));
    let mut arg0 = OsString::from("-");
    arg0.push(shell.file_name().unwrap_or(shell.as_os_str()));
    Ok((Program::host(shell), arg0))
}

fn cache() -> &'static HostEnvironment {
    static HOST: OnceLock<HostEnvironment> = OnceLock::new();
    HOST.get_or_init(|| HostEnvironment::with_resolver(HostPolicy::default(), resolve))
}

pub(super) fn environment() -> Arc<Snapshot> {
    cache().current()
}

// The same fixed probe the app runs where it has a login shell, run on the host through HostCommand.
fn resolve() -> Result<ResolvedEnvironment, EnvironmentError> {
    let started = Instant::now();
    let passwd = passwd().map_err(|_| EnvironmentError::Sandboxed)?;
    let shell = passwd.shell.unwrap_or_else(|| PathBuf::from("/bin/sh"));
    let home = passwd.home;
    let mut base = vec![(OsString::from("PATH"), OsString::from(BASE_PATH))];
    // The graphical session's own variables come from the login, not from startup files, and these name the same
    // display and runtime folder on the host. The sandbox's bus address is its proxy's, so the host's is derived.
    for name in [
        "USER",
        "LOGNAME",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "XDG_RUNTIME_DIR",
        "WAYLAND_DISPLAY",
        "DISPLAY",
        "XDG_SESSION_TYPE",
        "XDG_CURRENT_DESKTOP",
    ] {
        if let Some(value) = std::env::var_os(name) {
            base.push((OsString::from(name), value));
        }
    }
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        let mut bus = OsString::from("unix:path=");
        bus.push(runtime);
        bus.push("/bus");
        base.push((OsString::from("DBUS_SESSION_BUS_ADDRESS"), bus));
    }
    let probe = HostProbe::new(&shell, home.clone(), base)?;
    let argv = probe.argv.iter().map(PathBuf::from).collect();
    let env = utf8_pairs(probe.env.clone());
    let cwd = home
        .filter(|home| home.is_absolute())
        .unwrap_or_else(|| PathBuf::from("/"));
    let ran =
        run(argv, env, cwd, PROBE_DEADLINE, PROBE_LIMIT, Some(probe.end_marker())).map_err(|error| match error {
            FlatpakError::TimedOut => EnvironmentError::TimedOut {
                shell: shell.clone(),
                after: PROBE_DEADLINE,
            },
            _ => EnvironmentError::Sandboxed,
        })?;
    let code = ran.status.and_then(|status| exit_code(status).0);
    probe.read(&ran.output, code, started.elapsed())
}

// The host's PATH as its login shell sets it, else the base one.
pub(super) fn host_path() -> String {
    path_of(&environment())
}

// The directories as the resolver reads them, a bash `~` expanded and empty or relative entries gone, since the
// lookup's /bin/sh may be another shell.
fn path_of(snapshot: &Snapshot) -> String {
    if snapshot.environment.is_err() {
        return BASE_PATH.to_owned();
    }
    snapshot
        .effective_path_value()
        .into_string()
        .ok()
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| BASE_PATH.to_owned())
}

pub(super) fn locate(names: &[&str]) -> Result<Vec<(String, Program)>, FlatpakError> {
    if let Some(bad) = names.iter().find(|name| !super::plain_name(name)) {
        return Err(FlatpakError::BadName {
            name: (*bad).to_owned(),
        });
    }
    let found = lookup(names, host_path())?;
    if !found.is_empty() {
        return Ok(found);
    }
    // A folder added to a startup file since the last reading is found once the reading is old enough, as the
    // local lookup does.
    lookup(names, path_of(&cache().refresh_after_miss()))
}

fn lookup(names: &[&str], path: String) -> Result<Vec<(String, Program)>, FlatpakError> {
    let ran = run(
        sh(LOOKUP, names),
        vec![("PATH".to_owned(), path)],
        PathBuf::from("/"),
        LOOKUP_DEADLINE,
        SMALL_LIMIT,
        None,
    )?;
    Ok(parse_lookup(&ran.output, names))
}

pub(super) fn parse_lookup(output: &[u8], names: &[&str]) -> Vec<(String, Program)> {
    output
        .split(|byte| *byte == b'\n')
        .filter_map(|line| {
            let tab = line.iter().position(|byte| *byte == b'\t')?;
            let (name, path) = (line.get(..tab)?, line.get(tab + 1..)?);
            let name = std::str::from_utf8(name).ok()?;
            let path = Path::new(OsStr::from_bytes(path));
            (names.contains(&name) && path.is_absolute()).then(|| (name.to_owned(), Program::host(path)))
        })
        .collect()
}

pub(super) fn output(program: &Program, args: &[&str], timeout: Duration) -> Result<Vec<u8>, FlatpakError> {
    if !program.is_host() {
        return Err(FlatpakError::NotFlatpak);
    }
    let mut argv = vec![program.path().to_path_buf()];
    argv.extend(args.iter().map(PathBuf::from));
    let mut env = vec![("PATH".to_owned(), host_path())];
    if let Ok(lang) = std::env::var("LANG") {
        env.push(("LANG".to_owned(), lang));
    }
    let ran = run(argv, env, PathBuf::from("/"), timeout, SMALL_LIMIT, None)?;
    match ran.status.map(exit_code) {
        Some((Some(0), _)) => Ok(ran.output),
        other => Err(FlatpakError::Failed {
            exit: other.and_then(|(code, _)| code),
        }),
    }
}
