use tokio_util::sync::CancellationToken;

use super::{TerminalAppShellDevice, TerminalAppShellOpen};
use crate::error::CoreError;
use crate::terminal::TerminalListener;
use crate::terminal::engine::Live;

pub(super) enum AppShell {}

pub(super) enum Source {}

impl AppShell {
    pub(super) fn new(_device: Box<dyn TerminalAppShellDevice>) -> Result<Self, CoreError> {
        Err(CoreError::failed(
            "ssh_shell.unsupported",
            "this build of the core takes no shell from the app",
        ))
    }

    pub(super) fn take_descriptor(&self) -> Option<i32> {
        match *self {}
    }

    pub(super) fn exited(&self, _code: Option<i32>, _signal: Option<i32>) {
        match *self {}
    }

    pub(super) fn take_source(&self) -> Result<Source, CoreError> {
        match *self {}
    }
}

pub(super) async fn open(
    source: Source,
    _open: TerminalAppShellOpen,
    _listener: Box<dyn TerminalListener>,
    _abandoned: CancellationToken,
) -> Result<Live, CoreError> {
    match source {}
}
