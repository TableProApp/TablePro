// The user's login-shell environment, the tools it finds, and the one place the core starts a process (core ADR 0131).

#[cfg(all(unix, not(any(target_os = "ios", target_os = "android"))))]
mod app_channel;
mod environment;
pub mod flatpak;
mod host;
mod launch;
mod locate;
#[cfg(any(all(unix, not(any(target_os = "ios", target_os = "android"))), windows))]
pub mod pty;
mod pty_device;

#[cfg(all(unix, not(any(target_os = "ios", target_os = "android"))))]
pub use app_channel::{AppShell, AppShellExit, app_channel};
pub use environment::{
    EnvironmentError, EnvironmentOrigin, LoginShell, ResolveOptions, ResolvedEnvironment, ShellKind, ShellSource,
    resolve,
};
pub use host::{HostEnvironment, HostPolicy, Snapshot};
#[cfg(feature = "tokio")]
pub use launch::tokio_command;
pub use launch::{Inherit, Program, ProgramError, command};
pub use locate::{LocateError, Located, LocatedSet, LocatedVia, ToolFamily, ToolQuery, locate, locate_all};
pub use pty_device::{PtyChannel, PtyDevice, PtyError, PtyExit, PtySize};
