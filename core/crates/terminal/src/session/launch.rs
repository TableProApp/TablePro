use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::PathBuf;

use tablepro_process::pty::{self, PtyCommand, PtySize};
use tablepro_process::{Inherit, Program};

use super::SessionError;
use crate::cli::{CliEnvValue, CliPlan};
use crate::credentials::SessionDir;
use crate::vt::{KeyOptions, Theme};

#[cfg(unix)]
const LOCALE_NAMES: [&str; 3] = ["LC_ALL", "LC_CTYPE", "LANG"];
// An app started from the Dock gets no locale, and a shell without one garbles UTF-8.
#[cfg(unix)]
const FALLBACK_LANG: &str = "en_US.UTF-8";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TermSize {
    pub cols: u16,
    pub rows: u16,
    pub cell_width_px: u32,
    pub cell_height_px: u32,
}

impl TermSize {
    pub(super) fn pty(self) -> PtySize {
        let pixels = |cells: u16, cell: u32| u16::try_from(u32::from(cells).saturating_mul(cell)).unwrap_or(u16::MAX);
        PtySize {
            cols: self.cols,
            rows: self.rows,
            pixel_width: pixels(self.cols, self.cell_width_px),
            pixel_height: pixels(self.rows, self.cell_height_px),
        }
    }
}

#[derive(Debug)]
pub enum SessionCommand {
    // The account's shell from `pty::default_shell`, as a login shell where the platform has one.
    LoginShell,
    Program {
        program: Program,
        args: Vec<OsString>,
        // Removed as soon as the program exits.
        credentials: Option<SessionDir>,
    },
}

// What the owner asks right before the program starts, with the terminal and the environment ready; a refusal starts
// nothing and comes back as SessionError::LaunchRefused.
pub type LaunchGuard = Box<dyn FnOnce() -> Result<(), LaunchRefused> + Send>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaunchRefused;

pub(super) type Held = Box<dyn Send>;

pub struct SessionConfig {
    pub command: SessionCommand,
    pub size: TermSize,
    pub scrollback_lines: usize,
    pub theme: Theme,
    pub key_options: KeyOptions,
    // The home folder when unset.
    pub cwd: Option<PathBuf>,
    // Applied after the terminal's own variables, then `env_remove`.
    pub env: Vec<(OsString, OsString)>,
    pub env_remove: Vec<OsString>,
    pub app_version: String,
    pub(super) held: Vec<Held>,
    pub(super) guard: Option<LaunchGuard>,
}

impl SessionConfig {
    pub fn new(command: SessionCommand, size: TermSize) -> Self {
        Self {
            command,
            size,
            scrollback_lines: 10_000,
            theme: Theme::default(),
            key_options: KeyOptions::default(),
            cwd: None,
            env: Vec::new(),
            env_remove: Vec::new(),
            app_version: String::new(),
            held: Vec::new(),
            guard: None,
        }
    }

    pub fn guard_launch(&mut self, guard: impl FnOnce() -> Result<(), LaunchRefused> + Send + 'static) {
        self.guard = Some(Box::new(guard));
    }

    // What the client uses only while it runs, such as its copy of the trusted roots or its relay: dropped with its
    // credentials when the program exits, not when the terminal closes.
    pub fn hold_until_exit(&mut self, held: impl Send + 'static) {
        self.held.push(Box::new(held));
    }

    // The plan must come from `plan_cli` with `credentials.path()` as its folder, since its argv and environment
    // already name the files written here.
    pub fn apply_cli(&mut self, plan: &CliPlan, credentials: SessionDir) -> Result<(), SessionError> {
        for file in &plan.files {
            credentials
                .write(file.name, &file.contents)
                .map_err(SessionError::CredentialsFailed)?;
        }
        self.env.extend(plan.env.iter().map(|variable| {
            let value = match &variable.value {
                CliEnvValue::Plain(value) => value.clone(),
                CliEnvValue::Secret(secret) => OsString::from(secret.as_str()),
            };
            (OsString::from(variable.name), value)
        }));
        // Removals apply last, so the caller's removal of a variable the plan sets would take the plan's value away.
        self.env_remove
            .retain(|name| plan.env.iter().all(|variable| !same_variable(name, variable.name)));
        self.env_remove.extend(plan.env_remove.iter().map(OsString::from));
        self.command = SessionCommand::Program {
            program: plan.program.clone(),
            args: plan.args.clone(),
            credentials: Some(credentials),
        };
        Ok(())
    }
}

// A client's secret can travel in `env`, so only the names are printed.
impl fmt::Debug for SessionConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SessionConfig")
            .field("command", &self.command)
            .field("size", &self.size)
            .field("scrollback_lines", &self.scrollback_lines)
            .field("cwd", &self.cwd)
            .field("env", &self.env.iter().map(|(name, _)| name).collect::<Vec<_>>())
            .field("env_remove", &self.env_remove)
            .field("app_version", &self.app_version)
            .finish_non_exhaustive()
    }
}

// Windows reads variable names without regard to case.
fn same_variable(name: &OsStr, other: &str) -> bool {
    if cfg!(windows) {
        name.eq_ignore_ascii_case(other)
    } else {
        name == other
    }
}

pub(super) struct Launch {
    pub(super) command: PtyCommand,
    pub(super) credentials: Option<SessionDir>,
}

pub(super) fn launch(
    command: SessionCommand,
    cwd: Option<PathBuf>,
    env: Vec<(OsString, OsString)>,
    env_remove: Vec<OsString>,
    app_version: &str,
) -> Result<Launch, SessionError> {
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
    };
    let mut command = PtyCommand::new(program);
    command.args = args;
    command.arg0 = arg0;
    command.cwd = cwd.or_else(std::env::home_dir);
    command.inherit = Inherit::All;
    command.env = environment(env, &env_remove, app_version, |name| std::env::var_os(name));
    command.env_remove = env_remove;
    Ok(Launch { command, credentials })
}

// What the child gets on top of the app's own environment; `inherited` reads that environment.
pub(super) fn environment(
    env: Vec<(OsString, OsString)>,
    env_remove: &[OsString],
    app_version: &str,
    inherited: impl Fn(&OsStr) -> Option<OsString>,
) -> Vec<(OsString, OsString)> {
    let mut variables: Vec<(OsString, OsString)> = vec![
        ("TERM".into(), "xterm-256color".into()),
        ("COLORTERM".into(), "truecolor".into()),
        ("TERM_PROGRAM".into(), "TablePro".into()),
    ];
    if !app_version.is_empty() {
        variables.push(("TERM_PROGRAM_VERSION".into(), app_version.into()));
    }
    #[cfg(unix)]
    {
        let set = |name: &str| {
            let given = env.iter().any(|(key, value)| key == name && !value.is_empty());
            let removed = env_remove.iter().any(|key| key == name);
            given || (!removed && inherited(OsStr::new(name)).is_some_and(|value| !value.is_empty()))
        };
        if !LOCALE_NAMES.iter().any(|name| set(name)) {
            variables.push(("LANG".into(), FALLBACK_LANG.into()));
        }
    }
    #[cfg(not(unix))]
    let _ = (env_remove, inherited);
    variables.extend(env);
    variables
}
