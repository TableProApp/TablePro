// The one place in core/ and linux/ a process is built: an absolute, checked program, an environment the caller names,
// PATH from the login shell and stdin closed. pty/ starts a terminal's shell from here, and on Windows builds the same
// environment for CreateProcessW. Clippy's disallowed-methods holds every other file to it.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use thiserror::Error;

use crate::host::{self, HostEnvironment};
use crate::locate::{self, LocateError, ToolFamily, ToolQuery};

const MINIMAL: &[&str] = &["HOME", "USER", "LOGNAME", "LANG", "TMPDIR"];

// A Windows program without these cannot find its own system folders or a temporary one.
#[cfg(windows)]
const MINIMAL_PLATFORM: &[&str] = &[
    "SystemRoot",
    "windir",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "PATHEXT",
    "ComSpec",
    "USERNAME",
];
#[cfg(not(windows))]
const MINIMAL_PLATFORM: &[&str] = &[];

// A host program's path is the host's, found by `flatpak::locate_on_host` and never checked in the sandbox, where the
// same path can name another file.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Program {
    path: PathBuf,
    host: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProgramError {
    #[error("{} is not an absolute path", .path.display())]
    NotAbsolute { path: PathBuf },

    #[error("{} is not an executable file", .path.display())]
    NotExecutable { path: PathBuf },

    #[error(transparent)]
    NotFound(LocateError),
}

impl ProgramError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotAbsolute { .. } => "launch.not_absolute",
            Self::NotExecutable { .. } => "launch.not_executable",
            Self::NotFound(error) => error.code(),
        }
    }
}

impl Program {
    // A NUL cannot be in a file name, so a path holding one names no file that could run.
    pub fn absolute(path: impl Into<PathBuf>) -> Result<Self, ProgramError> {
        let path = path.into();
        if !path.is_absolute() {
            return Err(ProgramError::NotAbsolute { path });
        }
        if has_nul(&path) || !is_executable_file(&path) {
            return Err(ProgramError::NotExecutable { path });
        }
        Ok(Self { path, host: false })
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn host(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            host: true,
        }
    }

    pub fn is_host(&self) -> bool {
        self.host
    }

    // Reads the shell's environment once per process; a miss reads it again when the last reading is old enough.
    pub fn find(names: &[&str], family: ToolFamily) -> Result<Self, ProgramError> {
        let host = HostEnvironment::shared();
        let query = ToolQuery {
            names,
            family,
            override_path: None,
        };
        let located = match locate::locate(&query, &host.current().environment) {
            Err(LocateError::NotFound { .. }) => locate::locate(&query, &host.refresh_after_miss().environment),
            found => found,
        }
        .map_err(ProgramError::NotFound)?;
        Self::absolute(located.path)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

// The caller names what its child gets: the app's whole environment, or only the variables it lists beside the few
// every program needs. Either way PATH is the one the login shell gave, with no empty or relative entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inherit {
    All,
    Minimal(&'static [&'static str]),
}

pub fn command(program: &Program, inherit: Inherit) -> std::process::Command {
    // A host program starts only through HostCommand; an empty path is one no exec takes, so the sandbox's file of the
    // same name never runs in its place.
    let path = if program.is_host() {
        Path::new("")
    } else {
        program.path()
    };
    let mut command = new_std_command(path);
    if let Inherit::Minimal(names) = inherit {
        command.env_clear();
        command.envs(std::env::vars_os().filter(|(name, _)| kept(name.to_str(), names)));
    }
    command.env("PATH", host::effective_path_now()).stdin(Stdio::null());
    command
}

// What `command` gives its child, as a list, for the ConPTY spawn that std cannot make.
#[cfg(windows)]
pub(crate) fn environment(inherit: Inherit) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let mut variables: Vec<_> = std::env::vars_os()
        .filter(|(name, _)| match inherit {
            Inherit::All => true,
            Inherit::Minimal(names) => kept(name.to_str(), names),
        })
        .filter(|(name, _)| !name.to_str().is_some_and(|name| same_name(name, "PATH")))
        .collect();
    variables.push(("PATH".into(), host::effective_path_now()));
    variables
}

#[cfg(feature = "tokio")]
pub fn tokio_command(program: &Program, inherit: Inherit) -> tokio::process::Command {
    tokio::process::Command::from(command(program, inherit))
}

// The login-shell probe: a session of its own, so the shell has no terminal to take and its group can be stopped whole.
#[cfg(all(unix, not(any(target_os = "ios", target_os = "android"))))]
pub(crate) fn session_command(program: &Program, arg0: Option<&std::ffi::OsStr>) -> std::process::Command {
    use std::os::unix::process::CommandExt;

    let mut command = new_std_command(program.path());
    command.env_clear().stdin(Stdio::null());
    if let Some(arg0) = arg0 {
        command.arg0(arg0);
    }
    // SAFETY: the hook runs in the child between fork and exec, and setsid is async-signal-safe and allocates nothing.
    unsafe {
        command.pre_exec(start_session);
    }
    command
}

#[cfg(all(unix, not(any(target_os = "ios", target_os = "android"))))]
fn start_session() -> std::io::Result<()> {
    rustix::process::setsid().map(drop).map_err(std::io::Error::from)
}

#[expect(
    clippy::disallowed_methods,
    reason = "the launch boundary: every process the core and the Linux app start is built here"
)]
fn new_std_command(program: &Path) -> std::process::Command {
    std::process::Command::new(program)
}

pub(crate) fn is_executable_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|metadata| metadata.is_file()) && may_execute(path)
}

#[cfg(unix)]
fn may_execute(path: &Path) -> bool {
    rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
}

#[cfg(not(unix))]
fn may_execute(_path: &Path) -> bool {
    true
}

#[cfg(unix)]
fn has_nul(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().contains(&0)
}

#[cfg(windows)]
fn has_nul(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().any(|unit| unit == 0)
}

#[cfg(not(any(unix, windows)))]
fn has_nul(path: &Path) -> bool {
    path.to_string_lossy().contains('\0')
}

pub(crate) fn kept(name: Option<&str>, named: &[&str]) -> bool {
    let Some(name) = name else {
        return false;
    };
    name.starts_with("LC_")
        || MINIMAL
            .iter()
            .chain(MINIMAL_PLATFORM)
            .chain(named)
            .any(|kept| same_name(name, kept))
}

fn same_name(name: &str, kept: &str) -> bool {
    match cfg!(windows) {
        true => name.eq_ignore_ascii_case(kept),
        false => name == kept,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relative_program_is_refused() {
        let refused = Program::absolute("bin/sh");

        assert_eq!(
            refused,
            Err(ProgramError::NotAbsolute {
                path: PathBuf::from("bin/sh")
            })
        );
        assert_eq!(refused.map_err(|error| error.code()), Err("launch.not_absolute"));
    }

    #[test]
    fn minimal_keeps_the_basics_and_the_named_variables_only() {
        let named: &[&str] = &["AWS_PROFILE"];

        assert!(kept(Some("HOME"), named));
        assert!(kept(Some("LC_ALL"), named));
        assert!(kept(Some("AWS_PROFILE"), named));
        assert!(!kept(Some("AWS_SECRET_ACCESS_KEY"), named));
        assert!(!kept(Some("DYLD_INSERT_LIBRARIES"), named));
        assert!(!kept(None, named));
    }

    #[cfg(unix)]
    #[test]
    fn a_path_holding_a_nul_is_refused() {
        let refused = Program::absolute("/bin/s\0h").map_err(|error| error.code());

        assert_eq!(refused, Err("launch.not_executable"));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_run_is_refused() {
        let folder = tempfile::tempdir().expect("a temp folder");
        let file = folder.path().join("notes.txt");
        std::fs::write(&file, "text").expect("the file");

        assert_eq!(
            Program::absolute(&file).map_err(|error| error.code()),
            Err("launch.not_executable")
        );
        assert_eq!(
            Program::absolute(folder.path()).map_err(|error| error.code()),
            Err("launch.not_executable")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_command_carries_an_absolute_path_and_only_what_minimal_keeps() {
        let program = Program::absolute("/bin/sh").expect("a shell");

        let command = command(&program, Inherit::Minimal(&[]));
        let path = command
            .get_envs()
            .find(|(name, _)| *name == "PATH")
            .and_then(|(_, value)| value)
            .expect("a PATH");

        assert_eq!(command.get_program(), "/bin/sh");
        assert!(std::env::split_paths(path).all(|dir| dir.is_absolute()));
        assert!(
            command
                .get_envs()
                .all(|(name, _)| kept(name.to_str(), &[]) || name == "PATH")
        );
    }
}
