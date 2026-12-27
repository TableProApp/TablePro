// The environment the user's login shell builds, read once through a fixed probe. Values never reach a log or Debug.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use thiserror::Error;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
const MIN_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_TIMEOUT: Duration = Duration::from_secs(120);

#[cfg(windows)]
const HOME_VARIABLE: &str = "USERPROFILE";
#[cfg(not(windows))]
const HOME_VARIABLE: &str = "HOME";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShellKind {
    Posix,
    Bash,
    Zsh,
    Fish,
    Csh,
    Nu,
    Xonsh,
    Pwsh,
}

impl ShellKind {
    // From the file name, as login(1) passes it with a leading `-`; an unknown shell is read as POSIX.
    pub fn of(shell: &Path) -> Self {
        let Some(name) = shell.file_name().and_then(OsStr::to_str) else {
            return Self::Posix;
        };
        let name = name.trim_start_matches('-');
        let name = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
        match name {
            "bash" => Self::Bash,
            "zsh" => Self::Zsh,
            "fish" => Self::Fish,
            "csh" | "tcsh" => Self::Csh,
            "nu" => Self::Nu,
            "xonsh" => Self::Xonsh,
            "pwsh" | "pwsh-preview" | "powershell" => Self::Pwsh,
            _ => Self::Posix,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShellSource {
    Override,
    Passwd,
    ShellVariable,
    Default,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginShell {
    pub path: PathBuf,
    pub kind: ShellKind,
    pub source: ShellSource,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnvironmentOrigin {
    LoginShell(LoginShell),
    Inherited,
}

#[derive(Clone)]
pub struct ResolveOptions {
    pub timeout: Duration,
    pub shell_override: Option<PathBuf>,
    // The passwd home when unset. The probe starts there, and HOME names it.
    pub home: Option<PathBuf>,
    // The process's own environment when unset.
    pub base_environment: Option<Vec<(OsString, OsString)>>,
}

impl Default for ResolveOptions {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            shell_override: None,
            home: None,
            base_environment: None,
        }
    }
}

impl ResolveOptions {
    pub fn deadline(&self) -> Duration {
        self.timeout.clamp(MIN_TIMEOUT, MAX_TIMEOUT)
    }
}

impl fmt::Debug for ResolveOptions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ResolveOptions")
            .field("timeout", &self.timeout)
            .field("shell_override", &self.shell_override)
            .field("home", &self.home)
            .field("base_variables", &self.base_environment.as_ref().map(Vec::len))
            .finish()
    }
}

#[derive(Clone)]
pub struct ResolvedEnvironment {
    variables: Vec<(OsString, OsString)>,
    pub origin: EnvironmentOrigin,
    pub home: Option<PathBuf>,
    pub resolved_at: Instant,
    pub elapsed: Duration,
    pub exit_code: Option<i32>,
}

impl ResolvedEnvironment {
    pub fn from_variables(
        variables: impl IntoIterator<Item = (OsString, OsString)>,
        origin: EnvironmentOrigin,
        home: Option<PathBuf>,
    ) -> Self {
        Self {
            variables: variables.into_iter().collect(),
            origin,
            home,
            resolved_at: Instant::now(),
            elapsed: Duration::ZERO,
            exit_code: None,
        }
    }

    pub fn inherited() -> Self {
        Self::from_variables(std::env::vars_os(), EnvironmentOrigin::Inherited, user_home())
    }

    pub fn get(&self, name: impl AsRef<OsStr>) -> Option<&OsStr> {
        let name = name.as_ref();
        self.variables
            .iter()
            .find(|(candidate, _)| same_name(candidate, name))
            .map(|(_, value)| value.as_os_str())
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn variables(&self) -> &[(OsString, OsString)] {
        &self.variables
    }

    pub fn variable_count(&self) -> usize {
        self.variables.len()
    }

    pub fn shell_kind(&self) -> Option<ShellKind> {
        match &self.origin {
            EnvironmentOrigin::LoginShell(shell) => Some(shell.kind),
            EnvironmentOrigin::Inherited => None,
        }
    }

    // Absolute folders, in order, each once. Only bash reads a leading `~` in PATH as the home folder.
    pub fn path_dirs(&self) -> Vec<PathBuf> {
        let Some(path) = self.get("PATH") else {
            return Vec::new();
        };
        let home = match self.shell_kind() {
            Some(ShellKind::Bash) => self.home.as_deref(),
            _ => None,
        };
        absolute_dirs(std::env::split_paths(path), home)
    }
}

impl fmt::Debug for ResolvedEnvironment {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ResolvedEnvironment")
            .field("origin", &self.origin)
            .field("variables", &self.variables.len())
            .field("elapsed", &self.elapsed)
            .field("exit_code", &self.exit_code)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EnvironmentError {
    #[error("no usable login shell among {} candidates", .tried.len())]
    NoShell { tried: Vec<PathBuf> },

    #[error("{} could not start: {io_kind}", .shell.display())]
    Spawn { shell: PathBuf, io_kind: io::ErrorKind },

    #[error("{} did not print its environment within {after:?}", .shell.display())]
    TimedOut { shell: PathBuf, after: Duration },

    #[error("{} ended without printing its environment", .shell.display())]
    NoOutput {
        shell: PathBuf,
        exit_code: Option<i32>,
        signal: Option<i32>,
    },

    #[error("{} printed an environment with no variables", .shell.display())]
    Malformed { shell: PathBuf },

    #[error("{} printed more than {limit} bytes", .shell.display())]
    OutputTooLarge { shell: PathBuf, limit: usize },

    #[error("{} set no PATH", .shell.display())]
    NoPath { shell: PathBuf },

    #[error("the sandbox cannot run the host's login shell")]
    Sandboxed,

    #[error("this platform has no login shell")]
    Unsupported,

    #[error("the login shell's environment was still being read after {after:?}")]
    StillResolving { after: Duration },
}

impl EnvironmentError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoShell { .. } => "shell_env.no_shell",
            Self::Spawn { .. } => "shell_env.spawn_failed",
            Self::TimedOut { .. } => "shell_env.timed_out",
            Self::NoOutput { .. } => "shell_env.no_output",
            Self::Malformed { .. } => "shell_env.malformed",
            Self::OutputTooLarge { .. } => "shell_env.output_too_large",
            Self::NoPath { .. } => "shell_env.no_path",
            Self::Sandboxed => "shell_env.sandboxed",
            Self::Unsupported => "shell_env.unsupported",
            Self::StillResolving { .. } => "shell_env.still_resolving",
        }
    }
}

#[cfg(target_os = "linux")]
pub(crate) use probe::HostProbe;

// Blocking for up to the deadline plus a second's kill grace; run it off any UI thread.
#[cfg(all(unix, not(any(target_os = "ios", target_os = "android"))))]
pub fn resolve(options: &ResolveOptions) -> Result<ResolvedEnvironment, EnvironmentError> {
    probe::resolve(options)
}

// The shell a login starts, picked from the same candidates as `resolve`'s.
#[cfg(all(unix, not(any(target_os = "ios", target_os = "android"))))]
pub(crate) fn login_shell() -> Result<LoginShell, EnvironmentError> {
    probe::login_shell()
}

#[cfg(any(target_os = "ios", target_os = "android"))]
pub fn resolve(_options: &ResolveOptions) -> Result<ResolvedEnvironment, EnvironmentError> {
    Err(EnvironmentError::Unsupported)
}

// Windows keeps the process's environment until the registry is read the way a new terminal reads it.
#[cfg(not(unix))]
pub fn resolve(_options: &ResolveOptions) -> Result<ResolvedEnvironment, EnvironmentError> {
    Ok(ResolvedEnvironment::inherited())
}

pub(crate) fn user_home() -> Option<PathBuf> {
    passwd_home()
        .or_else(|| std::env::var_os(HOME_VARIABLE).map(PathBuf::from))
        .filter(|home| home.is_absolute())
}

#[cfg(all(unix, not(any(target_os = "ios", target_os = "android"))))]
fn passwd_home() -> Option<PathBuf> {
    probe::passwd_entry().and_then(|entry| entry.home)
}

#[cfg(not(all(unix, not(any(target_os = "ios", target_os = "android")))))]
fn passwd_home() -> Option<PathBuf> {
    None
}

// A shell a terminal started already passed its environment down; reading it again would only run the rc files twice.
pub(crate) fn started_from_terminal() -> bool {
    use std::io::IsTerminal;
    std::env::var_os("TERM_PROGRAM").is_some()
        || (std::io::stdin().is_terminal() && std::env::var_os("SHLVL").is_some())
}

pub(crate) fn absolute_dirs(entries: impl IntoIterator<Item = PathBuf>, tilde_home: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for entry in entries {
        let expanded = tilde_home.and_then(|home| expand_tilde(&entry, home));
        let dir = expanded.unwrap_or(entry);
        if dir.is_absolute() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

pub(crate) fn expand_tilde(entry: &Path, home: &Path) -> Option<PathBuf> {
    let rest = entry.strip_prefix("~").ok()?;
    if rest.as_os_str().is_empty() {
        return Some(home.to_path_buf());
    }
    Some(home.join(rest))
}

#[cfg(windows)]
fn same_name(candidate: &OsStr, name: &OsStr) -> bool {
    candidate.eq_ignore_ascii_case(name)
}

#[cfg(not(windows))]
fn same_name(candidate: &OsStr, name: &OsStr) -> bool {
    candidate == name
}

// A Flatpak's own record of its permissions. Without this talk-name, HostCommand cannot reach the host.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn grants_host_access(info: &str) -> bool {
    let mut in_bus_policy = false;
    for line in info.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            in_bus_policy = section == "Session Bus Policy";
            continue;
        }
        if !in_bus_policy {
            continue;
        }
        if let Some((name, policy)) = line.split_once('=')
            && name.trim() == "org.freedesktop.Flatpak"
            && matches!(policy.trim(), "talk" | "own")
        {
            return true;
        }
    }
    false
}

// Only a sandbox that shares the network is in the host's network namespace, where a host process reaches its
// 127.0.0.1; one with its own namespace has a loopback of its own.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn shares_network(info: &str) -> bool {
    let mut in_context = false;
    for line in info.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) {
            in_context = section == "Context";
            continue;
        }
        if in_context
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "shared"
        {
            return value.split(';').any(|item| item.trim() == "network");
        }
    }
    false
}

#[cfg(all(unix, not(any(target_os = "ios", target_os = "android"))))]
mod probe {
    use std::ffi::{CStr, OsStr, OsString};
    use std::io::{self, Read};
    use std::ops::Range;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::os::unix::process::ExitStatusExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, ChildStderr, ChildStdout, ExitStatus, Stdio};
    use std::thread;
    use std::time::{Duration, Instant};

    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::io::Errno;
    use rustix::process::{Pid, Signal, kill_process_group};

    use super::{
        EnvironmentError, EnvironmentOrigin, LoginShell, ResolveOptions, ResolvedEnvironment, ShellKind, ShellSource,
    };
    use crate::launch::{self, Program};

    const RESOLVING_FLAG: &str = "TABLEPRO_RESOLVING_ENVIRONMENT";
    const AUTO_UPDATE_FLAG: &str = "DISABLE_AUTO_UPDATE";
    const STRIPPED: [&str; 5] = [RESOLVING_FLAG, "SHLVL", "_", "PWD", "OLDPWD"];
    const STDOUT_LIMIT: usize = 8 * 1024 * 1024;
    const READ_CHUNK: usize = 64 * 1024;
    const KILL_GRACE: Duration = Duration::from_secs(1);
    const EXIT_POLL: Duration = Duration::from_millis(5);
    const MAX_PASSWD_BUFFER: usize = 1 << 20;

    #[cfg(target_os = "macos")]
    const DEFAULT_SHELL: &str = "/bin/zsh";
    #[cfg(not(target_os = "macos"))]
    const DEFAULT_SHELL: &str = "/bin/sh";

    #[derive(Default)]
    pub(super) struct PasswdEntry {
        pub(super) home: Option<PathBuf>,
        pub(super) shell: Option<PathBuf>,
    }

    pub(super) struct Markers {
        pub(super) start: String,
        pub(super) end: String,
    }

    impl Markers {
        fn new() -> Result<Self, getrandom::Error> {
            let mut bytes = [0u8; 16];
            getrandom::fill(&mut bytes)?;
            let (start, end) = bytes.split_at(8);
            Ok(Self {
                start: format!("S{}", hex(start)),
                end: format!("E{}", hex(end)),
            })
        }
    }

    enum Output {
        Marked(Vec<u8>),
        Closed,
        TooLarge,
        TimedOut,
        Failed(io::ErrorKind),
    }

    pub(super) fn resolve(options: &ResolveOptions) -> Result<ResolvedEnvironment, EnvironmentError> {
        if sandboxed() {
            return Err(EnvironmentError::Sandboxed);
        }
        let base: Vec<(OsString, OsString)> = options
            .base_environment
            .clone()
            .unwrap_or_else(|| std::env::vars_os().collect());
        let passwd = passwd_entry().unwrap_or_default();
        let shell_variable = base
            .iter()
            .find(|(name, _)| named(name, "SHELL"))
            .map(|(_, value)| PathBuf::from(value));
        let shell = pick_shell(
            options.shell_override.as_deref(),
            passwd.shell.as_deref(),
            shell_variable.as_deref(),
        )?;
        let home = options.home.clone().or(passwd.home).filter(|home| home.is_absolute());
        run(&shell, home, base, options.deadline())
    }

    pub(super) fn login_shell() -> Result<LoginShell, EnvironmentError> {
        let passwd = passwd_entry().unwrap_or_default();
        let variable = std::env::var_os("SHELL").map(PathBuf::from);
        pick_shell(None, passwd.shell.as_deref(), variable.as_deref())
    }

    pub(super) fn pick_shell(
        chosen: Option<&Path>,
        passwd: Option<&Path>,
        variable: Option<&Path>,
    ) -> Result<LoginShell, EnvironmentError> {
        let candidates = [
            (chosen, ShellSource::Override),
            (passwd, ShellSource::Passwd),
            (variable, ShellSource::ShellVariable),
            (Some(Path::new(DEFAULT_SHELL)), ShellSource::Default),
        ];
        let mut tried = Vec::new();
        for (candidate, source) in candidates {
            let Some(path) = candidate else {
                continue;
            };
            if usable_shell(path) {
                return Ok(LoginShell {
                    path: path.to_path_buf(),
                    kind: ShellKind::of(path),
                    source,
                });
            }
            tried.push(path.to_path_buf());
        }
        Err(EnvironmentError::NoShell { tried })
    }

    fn usable_shell(shell: &Path) -> bool {
        let refused = matches!(shell.file_name().and_then(OsStr::to_str), Some("false" | "nologin"));
        !refused && Program::absolute(shell).is_ok()
    }

    fn run(
        shell: &LoginShell,
        home: Option<PathBuf>,
        base: Vec<(OsString, OsString)>,
        deadline: Duration,
    ) -> Result<ResolvedEnvironment, EnvironmentError> {
        let started = Instant::now();
        let ends_at = started + deadline;
        let spawn_failed = |io_kind| EnvironmentError::Spawn {
            shell: shell.path.clone(),
            io_kind,
        };
        let markers = Markers::new().map_err(|_| spawn_failed(io::ErrorKind::Other))?;
        let program = Program::absolute(&shell.path).map_err(|_| spawn_failed(io::ErrorKind::NotFound))?;
        let (arg0, argv) = arguments(shell, &markers);
        let (variables, sets_auto_update) = probe_variables(base, shell, home.as_deref());
        let directory = home.as_deref().filter(|home| home.is_dir()).unwrap_or(Path::new("/"));
        let mut command = launch::session_command(&program, arg0.as_deref());
        command
            .args(&argv)
            .envs(variables)
            .current_dir(directory)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|error| spawn_failed(error.kind()))?;
        let (output, stderr_bytes) = read_output(&mut child, &markers, ends_at);
        let read = settle(&mut child, output, shell, deadline, ends_at);
        let result = read.and_then(|(body, status)| {
            let variables = finish(parse_variables(&body), sets_auto_update, &shell.path)?;
            Ok(ResolvedEnvironment {
                variables,
                origin: EnvironmentOrigin::LoginShell(shell.clone()),
                home,
                resolved_at: Instant::now(),
                elapsed: started.elapsed(),
                exit_code: status.and_then(|status| status.code()),
            })
        });
        log(shell, &result, started.elapsed(), stderr_bytes);
        result
    }

    fn settle(
        child: &mut Child,
        output: Output,
        shell: &LoginShell,
        deadline: Duration,
        ends_at: Instant,
    ) -> Result<(Vec<u8>, Option<ExitStatus>), EnvironmentError> {
        let path = || shell.path.clone();
        match output {
            // A non-zero exit after both markers still printed the whole environment, as an EXIT trap does. The
            // environment is read, so a shell that lingers gets only the grace, not the rest of the deadline.
            Output::Marked(body) => Ok((body, wait_for_exit(child, ends_at.min(Instant::now() + KILL_GRACE)))),
            // No environment was read, so a shell still running at the deadline takes its whole group with it.
            Output::Closed => match exited_by(child, ends_at) {
                Some(status) => Err(EnvironmentError::NoOutput {
                    shell: path(),
                    exit_code: status.code(),
                    signal: status.signal(),
                }),
                None => {
                    stop_group(child);
                    Err(EnvironmentError::TimedOut {
                        shell: path(),
                        after: deadline,
                    })
                }
            },
            Output::TooLarge => {
                stop_group(child);
                Err(EnvironmentError::OutputTooLarge {
                    shell: path(),
                    limit: STDOUT_LIMIT,
                })
            }
            Output::TimedOut => {
                stop_group(child);
                Err(EnvironmentError::TimedOut {
                    shell: path(),
                    after: deadline,
                })
            }
            Output::Failed(io_kind) => {
                stop_group(child);
                Err(EnvironmentError::Spawn { shell: path(), io_kind })
            }
        }
    }

    // The shell path, kind and counts only: stderr and every value can hold a secret an rc file exports or traces.
    fn log(
        shell: &LoginShell,
        result: &Result<ResolvedEnvironment, EnvironmentError>,
        elapsed: Duration,
        stderr_bytes: usize,
    ) {
        let elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
        match result {
            Ok(environment) => tracing::debug!(
                shell = %shell.path.display(),
                kind = ?shell.kind,
                source = ?shell.source,
                elapsed_ms,
                count = environment.variable_count(),
                exit_code = ?environment.exit_code,
                stderr_bytes,
                "read the login shell's environment"
            ),
            Err(error) => tracing::warn!(
                code = error.code(),
                shell = %shell.path.display(),
                kind = ?shell.kind,
                elapsed_ms,
                stderr_bytes,
                "could not read the login shell's environment"
            ),
        }
    }

    // Fixed text per shell; only the two hex markers go in, so nothing in it ever needs quoting.
    pub(super) fn arguments(shell: &LoginShell, markers: &Markers) -> (Option<OsString>, Vec<String>) {
        let Markers { start, end } = markers;
        let posix = format!("printf '%s' {start}; /usr/bin/env -0; printf '%s' {end}");
        let login = |script: String| (None, vec!["-l".to_owned(), "-i".to_owned(), "-c".to_owned(), script]);
        match shell.kind {
            ShellKind::Posix | ShellKind::Bash | ShellKind::Zsh => login(posix),
            // The prompt event runs the hooks that version managers set PATH from.
            ShellKind::Fish => login(format!("emit fish_prompt; {posix}")),
            // csh refuses -l beside other options; a leading `-` in argv[0] makes it a login shell.
            ShellKind::Csh => {
                let mut arg0 = OsString::from("-");
                arg0.push(shell.path.file_name().unwrap_or(OsStr::new("csh")));
                (Some(arg0), vec!["-i".to_owned(), "-c".to_owned(), posix])
            }
            ShellKind::Nu => login(format!("print -n '{start}'; ^/usr/bin/env -0; print -n '{end}'")),
            // An rc file sets xonsh's own environment, not os.environ, so a child it starts prints what it exports.
            ShellKind::Xonsh => login(format!(
                "![printf '%s' {start}]; ![/usr/bin/env -0]; ![printf '%s' {end}]"
            )),
            ShellKind::Pwsh => (
                None,
                vec![
                    "-Login".to_owned(),
                    "-NoLogo".to_owned(),
                    "-NonInteractive".to_owned(),
                    "-Command".to_owned(),
                    format!(
                        "[Console]::Out.Write('{start}'); foreach ($e in [Environment]::GetEnvironmentVariables().GetEnumerator()) {{ [Console]::Out.Write($e.Key + '=' + $e.Value + [char]0) }}; [Console]::Out.Write('{end}')"
                    ),
                ],
            ),
        }
    }

    pub(super) fn probe_variables(
        base: Vec<(OsString, OsString)>,
        shell: &LoginShell,
        home: Option<&Path>,
    ) -> (Vec<(OsString, OsString)>, bool) {
        let mut variables: Vec<(OsString, OsString)> = base.into_iter().filter(|(name, _)| !dropped(name)).collect();
        set(&mut variables, "SHELL", shell.path.as_os_str());
        // Lets an rc file skip slow work while the app reads it.
        set(&mut variables, RESOLVING_FLAG, OsStr::new("1"));
        if let Some(home) = home {
            set(&mut variables, "HOME", home.as_os_str());
        }
        // A zsh framework checks for its own update at startup and waits for an answer nobody can give.
        let sets_auto_update =
            shell.kind == ShellKind::Zsh && !variables.iter().any(|(name, _)| named(name, AUTO_UPDATE_FLAG));
        if sets_auto_update {
            set(&mut variables, AUTO_UPDATE_FLAG, OsStr::new("true"));
        }
        (variables, sets_auto_update)
    }

    // The loader's injection variables would reach every program an rc file starts, and with TERM a shell draws for a
    // terminal it does not have.
    fn dropped(name: &OsStr) -> bool {
        let name = name.as_bytes();
        name == b"TERM"
            || name.starts_with(b"DYLD_")
            || name.starts_with(b"__XPC_DYLD_")
            || name.starts_with(b"MallocStackLogging")
    }

    fn set(variables: &mut Vec<(OsString, OsString)>, name: &str, value: &OsStr) {
        variables.retain(|(existing, _)| !named(existing, name));
        variables.push((OsString::from(name), value.to_owned()));
    }

    fn named(name: &OsStr, expected: &str) -> bool {
        name == OsStr::new(expected)
    }

    fn read_output(child: &mut Child, markers: &Markers, ends_at: Instant) -> (Output, usize) {
        let (Some(mut stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
            return (Output::Failed(io::ErrorKind::BrokenPipe), 0);
        };
        let mut output = Vec::new();
        let mut scan = MarkerScan::default();
        let mut stderr_bytes = 0usize;
        let mut stderr_open = true;
        let mut chunk = vec![0u8; READ_CHUNK];
        loop {
            let Some(left) = ends_at
                .checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())
            else {
                return (Output::TimedOut, stderr_bytes);
            };
            let (stdout_ready, stderr_ready) = match readable(&stdout, stderr_open.then_some(&stderr), left) {
                Ok(ready) => ready,
                Err(kind) => return (Output::Failed(kind), stderr_bytes),
            };
            // Drained so a chatty rc file never blocks on a full pipe; only the count is kept.
            if stderr_ready {
                match stderr.read(&mut chunk) {
                    Ok(0) => stderr_open = false,
                    Ok(read) => stderr_bytes += read,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => stderr_open = false,
                }
            }
            if !stdout_ready {
                continue;
            }
            match stdout.read(&mut chunk) {
                Ok(0) => return (Output::Closed, stderr_bytes),
                Ok(read) => {
                    let before = output.len();
                    output.extend_from_slice(&chunk[..read]);
                    if output.len() > STDOUT_LIMIT {
                        return (Output::TooLarge, stderr_bytes);
                    }
                    // Never read to the end: a job an rc file put in the background keeps the pipe open.
                    if let Some(body) = scan.feed(&output, before, markers) {
                        return (Output::Marked(output[body].to_vec()), stderr_bytes);
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return (Output::Failed(error.kind()), stderr_bytes),
            }
        }
    }

    fn readable(
        stdout: &ChildStdout,
        stderr: Option<&ChildStderr>,
        left: Duration,
    ) -> Result<(bool, bool), io::ErrorKind> {
        let timeout = Timespec::try_from(left).unwrap_or(Timespec { tv_sec: 1, tv_nsec: 0 });
        let mut descriptors = Vec::with_capacity(2);
        descriptors.push(PollFd::new(stdout, PollFlags::IN));
        if let Some(stderr) = stderr {
            descriptors.push(PollFd::new(stderr, PollFlags::IN));
        }
        match poll(&mut descriptors, Some(&timeout)) {
            Ok(_) => {}
            Err(error) if error == Errno::INTR => return Ok((false, false)),
            Err(error) => return Err(io::Error::from(error).kind()),
        }
        let ready = |descriptor: &PollFd<'_>| !descriptor.revents().is_empty();
        Ok((
            descriptors.first().is_some_and(ready),
            descriptors.get(1).is_some_and(ready),
        ))
    }

    #[derive(Default)]
    pub(super) struct MarkerScan {
        body: Option<usize>,
    }

    impl MarkerScan {
        // Each chunk searches only what it added, plus a marker's length back for one split across two reads.
        pub(super) fn feed(&mut self, output: &[u8], before: usize, markers: &Markers) -> Option<Range<usize>> {
            let start = markers.start.as_bytes();
            let end = markers.end.as_bytes();
            if self.body.is_none() {
                self.body = find(output, start, before.saturating_sub(start.len())).map(|at| at + start.len());
            }
            let body = self.body?;
            let from = before.saturating_sub(end.len()).max(body);
            find(output, end, from).map(|at| body..at)
        }
    }

    // The login probe as HostCommand runs it on the host: argv[0] is both the file and its name there, so csh's login
    // form is lost and it reads only its rc file.
    #[cfg(target_os = "linux")]
    pub(crate) struct HostProbe {
        pub(crate) argv: Vec<OsString>,
        pub(crate) env: Vec<(OsString, OsString)>,
        markers: Markers,
        sets_auto_update: bool,
        shell: LoginShell,
        home: Option<PathBuf>,
    }

    #[cfg(target_os = "linux")]
    impl HostProbe {
        pub(crate) fn new(
            shell: &Path,
            home: Option<PathBuf>,
            base: Vec<(OsString, OsString)>,
        ) -> Result<Self, EnvironmentError> {
            let login = LoginShell {
                path: shell.to_path_buf(),
                kind: ShellKind::of(shell),
                source: ShellSource::Passwd,
            };
            let markers = Markers::new().map_err(|_| EnvironmentError::Spawn {
                shell: shell.to_path_buf(),
                io_kind: io::ErrorKind::Other,
            })?;
            let (_, args) = arguments(&login, &markers);
            let mut argv = vec![shell.as_os_str().to_owned()];
            argv.extend(args.into_iter().map(OsString::from));
            let (env, sets_auto_update) = probe_variables(base, &login, home.as_deref());
            Ok(Self {
                argv,
                env,
                markers,
                sets_auto_update,
                shell: login,
                home,
            })
        }

        // Whether the output so far holds the whole snapshot: the end marker after the start, as the local read takes it.
        pub(crate) fn complete(&self) -> impl FnMut(&[u8], usize) -> bool + '_ {
            let mut scan = MarkerScan::default();
            move |output, before| scan.feed(output, before, &self.markers).is_some()
        }

        pub(crate) fn read(
            self,
            output: &[u8],
            exit_code: Option<i32>,
            elapsed: Duration,
        ) -> Result<ResolvedEnvironment, EnvironmentError> {
            let (start, end) = (self.markers.start.as_bytes(), self.markers.end.as_bytes());
            let body = find(output, start, 0)
                .map(|at| at + start.len())
                .and_then(|from| find(output, end, from).map(|to| (from, to)))
                .and_then(|(from, to)| output.get(from..to));
            let Some(body) = body else {
                return Err(EnvironmentError::NoOutput {
                    shell: self.shell.path,
                    exit_code,
                    signal: None,
                });
            };
            let variables = finish(parse_variables(body), self.sets_auto_update, &self.shell.path)?;
            Ok(ResolvedEnvironment {
                variables,
                origin: EnvironmentOrigin::LoginShell(self.shell),
                home: self.home,
                resolved_at: Instant::now(),
                elapsed,
                exit_code,
            })
        }
    }

    fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
        haystack
            .get(from..)?
            .windows(needle.len())
            .position(|window| window == needle)
            .map(|at| at + from)
    }

    fn exited_by(child: &mut Child, ends_at: Instant) -> Option<ExitStatus> {
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) if Instant::now() < ends_at => thread::sleep(EXIT_POLL),
                Ok(None) | Err(_) => return None,
            }
        }
    }

    fn wait_for_exit(child: &mut Child, ends_at: Instant) -> Option<ExitStatus> {
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return Some(status),
                Ok(None) if Instant::now() < ends_at => thread::sleep(EXIT_POLL),
                // The environment is read by now; only the shell stops, never a job its rc files started.
                Ok(None) => {
                    let _ = child.kill();
                    return child.wait().ok();
                }
                Err(_) => return None,
            }
        }
    }

    // The shell leads its own session, so its group holds every process an rc file started in the foreground.
    fn stop_group(child: &mut Child) {
        let group = i32::try_from(child.id()).ok().and_then(Pid::from_raw);
        if let Some(group) = group {
            let _ = kill_process_group(group, Signal::TERM);
        }
        let grace_ends = Instant::now() + KILL_GRACE;
        let mut exited = false;
        while Instant::now() < grace_ends {
            if let Ok(Some(_)) = child.try_wait() {
                exited = true;
                break;
            }
            thread::sleep(EXIT_POLL);
        }
        if let Some(group) = group {
            let _ = kill_process_group(group, Signal::KILL);
        }
        if !exited {
            let _ = child.wait();
        }
    }

    pub(super) fn parse_variables(body: &[u8]) -> Vec<(OsString, OsString)> {
        body.split(|byte| *byte == 0)
            .filter_map(|item| {
                let at = item.iter().position(|byte| *byte == b'=')?;
                let (name, value) = (item.get(..at)?, item.get(at + 1..)?);
                (!name.is_empty()).then(|| (OsString::from_vec(name.to_vec()), OsString::from_vec(value.to_vec())))
            })
            .collect()
    }

    pub(super) fn finish(
        mut variables: Vec<(OsString, OsString)>,
        sets_auto_update: bool,
        shell: &Path,
    ) -> Result<Vec<(OsString, OsString)>, EnvironmentError> {
        if variables.is_empty() {
            return Err(EnvironmentError::Malformed {
                shell: shell.to_path_buf(),
            });
        }
        variables.retain(|(name, _)| {
            let ours = sets_auto_update && named(name, AUTO_UPDATE_FLAG);
            !ours && !STRIPPED.iter().any(|stripped| named(name, stripped))
        });
        if !variables
            .iter()
            .any(|(name, value)| named(name, "PATH") && !value.is_empty())
        {
            return Err(EnvironmentError::NoPath {
                shell: shell.to_path_buf(),
            });
        }
        Ok(variables)
    }

    // The app's own children run in the sandbox, talk-name or not, so the sandbox's PATH is the one they search;
    // the terminal reads the host's environment through HostCommand instead (core ADR 0134).
    #[cfg(target_os = "linux")]
    fn sandboxed() -> bool {
        crate::flatpak::is_flatpak()
    }

    #[cfg(not(target_os = "linux"))]
    fn sandboxed() -> bool {
        false
    }

    pub(super) fn passwd_entry() -> Option<PasswdEntry> {
        let uid = rustix::process::getuid().as_raw();
        let mut size = 1024;
        loop {
            let mut buffer: Vec<libc::c_char> = vec![0; size];
            // SAFETY: a passwd is integers and pointers, for which all zeroes is a valid value.
            let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
            let mut found: *mut libc::passwd = std::ptr::null_mut();
            // SAFETY: every pointer is to a live local, and the length passed is the buffer's own.
            let code = unsafe { libc::getpwuid_r(uid, &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut found) };
            if code == libc::ERANGE && size < MAX_PASSWD_BUFFER {
                size *= 4;
                continue;
            }
            if code != 0 || found.is_null() {
                return None;
            }
            // SAFETY: the entry's strings point into the buffer, which lives until this iteration ends.
            return Some(unsafe {
                PasswdEntry {
                    home: c_path(entry.pw_dir),
                    shell: c_path(entry.pw_shell),
                }
            });
        }
    }

    // SAFETY: the caller passes null or a NUL-terminated string that outlives the call.
    unsafe fn c_path(text: *const libc::c_char) -> Option<PathBuf> {
        if text.is_null() {
            return None;
        }
        // SAFETY: as the caller promises.
        let bytes = unsafe { CStr::from_ptr(text) }.to_bytes();
        (!bytes.is_empty()).then(|| PathBuf::from(OsStr::from_bytes(bytes)))
    }

    fn hex(bytes: &[u8]) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut text = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            text.push(char::from(DIGITS[usize::from(byte >> 4)]));
            text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
        }
        text
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn markers() -> Markers {
            Markers {
                start: "S00112233aabbccdd".to_owned(),
                end: "E44556677eeff0011".to_owned(),
            }
        }

        fn variable(name: &str, value: &str) -> (OsString, OsString) {
            (OsString::from(name), OsString::from(value))
        }

        fn shell(path: &str) -> LoginShell {
            LoginShell {
                path: PathBuf::from(path),
                kind: ShellKind::of(Path::new(path)),
                source: ShellSource::Override,
            }
        }

        fn body(output: &[u8]) -> Option<Vec<u8>> {
            let range = MarkerScan::default().feed(output, 0, &markers())?;
            output.get(range).map(<[u8]>::to_vec)
        }

        #[test]
        fn the_markers_are_two_different_hex_words() {
            let markers = Markers::new().expect("random bytes");

            assert_eq!(markers.start.len(), 17);
            assert!(markers.start.starts_with('S') && markers.end.starts_with('E'));
            assert!(markers.start[1..].bytes().all(|byte| byte.is_ascii_hexdigit()));
            assert_ne!(markers.start[1..], markers.end[1..]);
        }

        #[test]
        fn only_the_bytes_between_the_markers_are_read() {
            let output = b"rc noise\x1b]0;title\x07S00112233aabbccddA=1\0B=two\nlines\0E44556677eeff0011after";

            let variables = parse_variables(&body(output).expect("both markers"));

            assert_eq!(variables, vec![variable("A", "1"), variable("B", "two\nlines")]);
        }

        #[test]
        fn markers_split_across_reads_are_found() {
            let output = b"S00112233aabbccddPATH=/bin\0E44556677eeff0011";
            let mut scan = MarkerScan::default();

            assert_eq!(scan.feed(&output[..10], 0, &markers()), None);
            assert_eq!(scan.feed(&output[..30], 10, &markers()), None);
            let range = scan.feed(output, 30, &markers()).expect("the end marker");

            assert_eq!(&output[range], b"PATH=/bin\0");
        }

        #[test]
        fn an_end_marker_before_the_start_does_not_count() {
            assert_eq!(body(b"E44556677eeff0011S00112233aabbccddPATH=/bin\0"), None);
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn a_host_probe_is_whole_only_once_its_end_follows_its_start() {
            let probe = HostProbe::new(Path::new("/bin/bash"), None, Vec::new()).expect("a probe");
            let (start, end) = (probe.markers.start.clone(), probe.markers.end.clone());
            let early = format!("{end}\n");
            let whole = format!("{early}{start}PATH=/bin\0{end}");
            let mut complete = probe.complete();

            assert!(!complete(early.as_bytes(), 0), "an rc file echoing the end marker");
            assert!(complete(whole.as_bytes(), early.len()));
        }

        #[test]
        fn items_without_a_name_or_an_equals_sign_are_dropped() {
            let variables = parse_variables(b"=hidden\0NOEQUALS\0\0A=b=c\0EMPTY=\0");

            assert_eq!(variables, vec![variable("A", "b=c"), variable("EMPTY", "")]);
        }

        #[test]
        fn the_probe_s_own_variables_are_stripped() {
            let variables = vec![
                variable("PATH", "/bin"),
                variable(RESOLVING_FLAG, "1"),
                variable("SHLVL", "1"),
                variable("_", "/usr/bin/env"),
                variable("PWD", "/Users/me"),
                variable("OLDPWD", "/"),
                variable(AUTO_UPDATE_FLAG, "true"),
                variable("KEEP", "yes"),
            ];

            let ours = finish(variables.clone(), true, Path::new("/bin/zsh")).expect("a PATH");
            let users = finish(variables, false, Path::new("/bin/zsh")).expect("a PATH");

            assert_eq!(ours, vec![variable("PATH", "/bin"), variable("KEEP", "yes")]);
            assert!(users.contains(&variable(AUTO_UPDATE_FLAG, "true")));
        }

        #[test]
        fn no_variables_is_malformed_and_no_path_is_refused() {
            let shell = Path::new("/bin/sh");

            assert_eq!(
                finish(Vec::new(), false, shell).map_err(|error| error.code()),
                Err("shell_env.malformed")
            );
            assert_eq!(
                finish(vec![variable("PATH", "")], false, shell).map_err(|error| error.code()),
                Err("shell_env.no_path")
            );
        }

        #[test]
        fn each_kind_gets_its_fixed_text_with_the_markers() {
            let markers = markers();
            let (arg0, posix) = arguments(&shell("/bin/zsh"), &markers);
            let (csh_arg0, csh) = arguments(&shell("/bin/tcsh"), &markers);
            let (_, fish) = arguments(&shell("/opt/homebrew/bin/fish"), &markers);
            let (_, pwsh) = arguments(&shell("/usr/local/bin/pwsh"), &markers);

            assert_eq!(arg0, None);
            assert_eq!(
                posix,
                vec![
                    "-l",
                    "-i",
                    "-c",
                    "printf '%s' S00112233aabbccdd; /usr/bin/env -0; printf '%s' E44556677eeff0011"
                ]
            );
            assert_eq!(csh_arg0, Some(OsString::from("-tcsh")));
            assert_eq!(csh.first().map(String::as_str), Some("-i"));
            assert!(
                fish.last()
                    .is_some_and(|script| script.starts_with("emit fish_prompt; "))
            );
            assert_eq!(pwsh.first().map(String::as_str), Some("-Login"));
            assert!(pwsh.last().is_some_and(|script| script.contains(&markers.end)));
        }

        #[test]
        fn the_probe_drops_loader_and_terminal_variables_and_names_itself() {
            let base = vec![
                variable("DYLD_INSERT_LIBRARIES", "/tmp/x.dylib"),
                variable("__XPC_DYLD_LIBRARY_PATH", "/tmp"),
                variable("MallocStackLogging", "1"),
                variable("TERM", "xterm"),
                variable("SHELL", "/bin/bash"),
                variable("LANG", "en_US.UTF-8"),
            ];

            let (variables, sets_auto_update) = probe_variables(base, &shell("/bin/zsh"), Some(Path::new("/Users/me")));

            assert!(sets_auto_update);
            let names: Vec<&OsStr> = variables.iter().map(|(name, _)| name.as_os_str()).collect();
            assert_eq!(names, ["LANG", "SHELL", RESOLVING_FLAG, "HOME", AUTO_UPDATE_FLAG]);
            assert!(variables.contains(&variable("SHELL", "/bin/zsh")));
        }

        #[test]
        fn a_user_s_own_auto_update_setting_is_kept() {
            let (_, sets_auto_update) =
                probe_variables(vec![variable(AUTO_UPDATE_FLAG, "false")], &shell("/bin/zsh"), None);

            assert!(!sets_auto_update);
        }

        #[test]
        fn a_shell_that_refuses_logins_is_passed_over() {
            let picked = pick_shell(Some(Path::new("/usr/bin/false")), Some(Path::new("/bin/sh")), None)
                .expect("the passwd shell");

            assert_eq!(picked.path, Path::new("/bin/sh"));
            assert_eq!(picked.source, ShellSource::Passwd);
        }

        #[test]
        fn a_relative_or_missing_shell_is_passed_over() {
            let picked = pick_shell(
                Some(Path::new("sh")),
                Some(Path::new("/no/such/shell")),
                Some(Path::new("/bin/sh")),
            )
            .expect("the SHELL variable");

            assert_eq!(picked.source, ShellSource::ShellVariable);
        }

        #[test]
        fn the_user_database_names_a_shell_and_a_home() {
            let entry = passwd_entry().expect("this user's entry");

            assert!(entry.home.is_some_and(|home| home.is_absolute()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variable(name: &str, value: &str) -> (OsString, OsString) {
        (OsString::from(name), OsString::from(value))
    }

    #[cfg(unix)]
    fn login(kind_path: &str) -> EnvironmentOrigin {
        EnvironmentOrigin::LoginShell(LoginShell {
            path: PathBuf::from(kind_path),
            kind: ShellKind::of(Path::new(kind_path)),
            source: ShellSource::Passwd,
        })
    }

    #[test]
    fn the_kind_comes_from_the_shell_s_name() {
        let kinds = [
            ("/bin/sh", ShellKind::Posix),
            ("/bin/dash", ShellKind::Posix),
            ("/bin/ksh", ShellKind::Posix),
            ("/bin/bash", ShellKind::Bash),
            ("/bin/zsh", ShellKind::Zsh),
            ("-zsh", ShellKind::Zsh),
            ("/opt/homebrew/bin/fish", ShellKind::Fish),
            ("/bin/tcsh", ShellKind::Csh),
            ("-csh", ShellKind::Csh),
            ("/usr/local/bin/nu", ShellKind::Nu),
            ("/usr/bin/xonsh", ShellKind::Xonsh),
            ("/usr/local/bin/pwsh", ShellKind::Pwsh),
            ("/usr/bin/pwsh-preview", ShellKind::Pwsh),
            ("powershell.exe", ShellKind::Pwsh),
            ("/opt/unknown/elvish", ShellKind::Posix),
        ];

        for (path, kind) in kinds {
            assert_eq!(ShellKind::of(Path::new(path)), kind, "{path}");
        }
    }

    #[test]
    fn the_timeout_stays_between_one_second_and_two_minutes() {
        let with = |timeout| ResolveOptions {
            timeout,
            ..ResolveOptions::default()
        };

        assert_eq!(with(Duration::ZERO).deadline(), Duration::from_secs(1));
        assert_eq!(with(Duration::from_secs(600)).deadline(), Duration::from_secs(120));
        assert_eq!(ResolveOptions::default().deadline(), Duration::from_secs(10));
    }

    #[cfg(unix)]
    #[test]
    fn path_folders_are_absolute_and_kept_once_in_order() {
        let environment = ResolvedEnvironment::from_variables(
            [variable(
                "PATH",
                "/opt/homebrew/bin::.:relative:/usr/bin:/opt/homebrew/bin:~/bin",
            )],
            login("/bin/zsh"),
            Some(PathBuf::from("/Users/me")),
        );

        assert_eq!(
            environment.path_dirs(),
            vec![PathBuf::from("/opt/homebrew/bin"), PathBuf::from("/usr/bin")]
        );
    }

    #[cfg(unix)]
    #[test]
    fn only_bash_reads_a_leading_tilde_as_home() {
        let path = [variable("PATH", "~/sqlpackage:~:/usr/bin")];
        let home = Some(PathBuf::from("/Users/me"));
        let bash = ResolvedEnvironment::from_variables(path.clone(), login("/bin/bash"), home.clone());
        let zsh = ResolvedEnvironment::from_variables(path, login("/bin/zsh"), home);

        assert_eq!(
            bash.path_dirs(),
            vec![
                PathBuf::from("/Users/me/sqlpackage"),
                PathBuf::from("/Users/me"),
                PathBuf::from("/usr/bin")
            ]
        );
        assert_eq!(zsh.path_dirs(), vec![PathBuf::from("/usr/bin")]);
    }

    #[test]
    fn debug_never_prints_a_value() {
        let environment = ResolvedEnvironment::from_variables(
            [variable("PATH", "/usr/bin"), variable("API_TOKEN", "sentinel-3f1c")],
            EnvironmentOrigin::Inherited,
            None,
        );
        let options = ResolveOptions {
            base_environment: Some(vec![variable("API_TOKEN", "sentinel-3f1c")]),
            ..ResolveOptions::default()
        };

        assert!(!format!("{environment:?}").contains("sentinel"));
        assert!(!format!("{options:?}").contains("sentinel"));
        assert_eq!(environment.get("API_TOKEN"), Some(OsStr::new("sentinel-3f1c")));
    }

    #[test]
    fn every_error_has_a_dotted_code() {
        let shell = PathBuf::from("/bin/zsh");
        let errors = [
            EnvironmentError::NoShell { tried: Vec::new() },
            EnvironmentError::Spawn {
                shell: shell.clone(),
                io_kind: io::ErrorKind::NotFound,
            },
            EnvironmentError::TimedOut {
                shell: shell.clone(),
                after: Duration::from_secs(10),
            },
            EnvironmentError::NoOutput {
                shell: shell.clone(),
                exit_code: Some(3),
                signal: None,
            },
            EnvironmentError::Malformed { shell: shell.clone() },
            EnvironmentError::OutputTooLarge {
                shell: shell.clone(),
                limit: 8,
            },
            EnvironmentError::NoPath { shell },
            EnvironmentError::Sandboxed,
            EnvironmentError::Unsupported,
            EnvironmentError::StillResolving {
                after: Duration::from_secs(11),
            },
        ];

        for error in errors {
            assert!(error.code().starts_with("shell_env."), "{error:?}");
        }
    }

    #[test]
    fn host_access_needs_the_flatpak_talk_name_in_the_session_bus_policy() {
        let granted =
            "[Application]\nname=app.tablepro.TablePro\n\n[Session Bus Policy]\norg.freedesktop.Flatpak=talk\n";
        let elsewhere = "[System Bus Policy]\norg.freedesktop.Flatpak=talk\n";
        let other_name = "[Session Bus Policy]\norg.freedesktop.secrets=talk\n";

        assert!(grants_host_access(granted));
        assert!(!grants_host_access(elsewhere));
        assert!(!grants_host_access(other_name));
        assert!(!grants_host_access(""));
    }

    // As flatpak 1.16 writes it for `--share=network --share=ipc`, and for `--unshare=network`.
    #[test]
    fn only_a_context_that_shares_the_network_shares_it() {
        let shared = "[Application]\nname=app.tablepro.TablePro\n\n[Context]\nshared=network;ipc;\nsockets=wayland;\n";
        let unshared = "[Context]\nshared=ipc;\n";
        let elsewhere = "[Application]\nshared=network;\n[Context]\nsockets=wayland;\n";

        assert!(shares_network(shared));
        assert!(!shares_network(unshared));
        assert!(!shares_network(elsewhere));
        assert!(!shares_network(""));
    }
}
