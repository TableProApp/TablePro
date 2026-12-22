// What a terminal tab starts: the account's shell, or a session's own client planned by the core (core ADR 0133).
// The offer and the open follow the FFI's order in core/crates/ffi/src/terminal/live/cli.rs until it moves into a crate
// both can share; the tests keep its names.

mod credential_root;
mod flatpak_tool;
mod launch;
mod offer;
mod ssh_shell;

pub(crate) use credential_root::{credential_root, sweep, sweep_at_start};
pub(crate) use launch::{OpenRefusal, Prechecked, PreparedClient, precheck, prepare_client, shell_config};
pub(crate) use offer::{openable_client, runs_files};
pub(crate) use ssh_shell::{OpenedShell, open_ssh_shell, ssh_shell_offer, ssh_shell_refusal};
