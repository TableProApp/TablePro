// The user's login-shell environment, the tools it finds, and the one place the core starts a process (core ADR 0131).

mod environment;
mod host;
mod launch;
mod locate;

pub use environment::{
    EnvironmentError, EnvironmentOrigin, LoginShell, ResolveOptions, ResolvedEnvironment, ShellKind, ShellSource,
    resolve,
};
pub use host::{HostEnvironment, HostPolicy, Snapshot};
#[cfg(feature = "tokio")]
pub use launch::tokio_command;
pub use launch::{Inherit, Program, ProgramError, command};
pub use locate::{LocateError, Located, LocatedSet, LocatedVia, ToolFamily, ToolQuery, locate, locate_all};
