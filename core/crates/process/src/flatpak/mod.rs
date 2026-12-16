// The Flatpak build's way to the host (core ADR 0134): HostCommand, HostCommandSignal and HostCommandExited on
// org.freedesktop.Flatpak.Development, called over D-Bus as the session helper documents them. The terminal's PTY
// stays in the sandbox and the host process gets its slave as fds 0, 1 and 2. This is the only place the core
// starts a process outside the launch boundary (core ADR 0131), and only the terminal reaches it.

#[cfg(target_os = "linux")]
mod host;
#[cfg(target_os = "linux")]
mod link;
#[cfg(target_os = "linux")]
pub(crate) mod spawn;

#[cfg(all(test, target_os = "linux"))]
mod tests;

use std::ffi::OsString;
use std::sync::Arc;
use std::time::Duration;

use thiserror::Error;

use crate::host::Snapshot;
use crate::launch::Program;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FlatpakError {
    #[error("not running in a Flatpak")]
    NotFlatpak,

    #[error("the sandbox may not run programs on the host")]
    HostUnavailable,

    #[error("the session bus refused the host call: {code}")]
    Bus { code: &'static str },

    #[error("the host program failed")]
    Failed { exit: Option<i32> },

    #[error("the host program did not finish in time")]
    TimedOut,

    #[error("{name} is not a program name the host is asked about")]
    BadName { name: String },
}

impl FlatpakError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFlatpak => "flatpak.not_flatpak",
            Self::HostUnavailable => "flatpak.host_unavailable",
            Self::Bus { code } => code,
            Self::Failed { .. } => "flatpak.host_failed",
            Self::TimedOut => "flatpak.timed_out",
            Self::BadName { .. } => "flatpak.bad_name",
        }
    }
}

const INFO: &str = "/.flatpak-info";

// An info file that cannot be read still says the process is sandboxed.
pub fn is_flatpak() -> bool {
    if !cfg!(target_os = "linux") {
        return false;
    }
    match std::fs::metadata(INFO) {
        Ok(_) => true,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

pub fn host_access() -> bool {
    #[cfg(target_os = "linux")]
    {
        is_flatpak() && std::fs::read_to_string(INFO).is_ok_and(|info| crate::environment::grants_host_access(&info))
    }
    #[cfg(not(target_os = "linux"))]
    false
}

// Whether a host process reaches the app's 127.0.0.1: always outside a Flatpak, and in one only while its sandbox shares
// the network. An info file that cannot be read says no.
pub fn shares_network() -> bool {
    #[cfg(target_os = "linux")]
    {
        !is_flatpak() || std::fs::read_to_string(INFO).is_ok_and(|info| crate::environment::shares_network(&info))
    }
    #[cfg(not(target_os = "linux"))]
    true
}

#[cfg(target_os = "linux")]
pub fn host_environment() -> Arc<Snapshot> {
    host::environment()
}

#[cfg(not(target_os = "linux"))]
pub fn host_environment() -> Arc<Snapshot> {
    crate::HostEnvironment::shared().current()
}

pub fn host_shell() -> Result<(Program, OsString), FlatpakError> {
    #[cfg(target_os = "linux")]
    {
        host::shell()
    }
    #[cfg(not(target_os = "linux"))]
    Err(FlatpakError::NotFlatpak)
}

pub fn locate_on_host(names: &[&str]) -> Result<Vec<(String, Program)>, FlatpakError> {
    #[cfg(target_os = "linux")]
    {
        host::locate(names)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = names;
        Err(FlatpakError::NotFlatpak)
    }
}

pub fn host_output(program: &Program, args: &[&str], timeout: Duration) -> Result<Vec<u8>, FlatpakError> {
    #[cfg(target_os = "linux")]
    {
        host::output(program, args, timeout)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (program, args, timeout);
        Err(FlatpakError::NotFlatpak)
    }
}

// A name the fixed lookup script passes as an argument, never as script text; still only plain program names.
#[cfg(target_os = "linux")]
pub(crate) fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-'))
}
