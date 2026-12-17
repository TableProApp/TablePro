use std::os::fd::{IntoRawFd, OwnedFd};
use std::sync::{Mutex, PoisonError};

use tablepro_process::{AppShell as Device, AppShellExit, PtyChannel, PtyExit, PtySize, app_channel};
use tablepro_terminal::SessionCommand;
use tokio_util::sync::CancellationToken;

use super::{TerminalAppShellDevice, TerminalAppShellOpen};
use crate::error::CoreError;
use crate::masking::off_the_caller;
use crate::terminal::TerminalListener;
use crate::terminal::live::{self, Live, Setup};

pub(super) type Source = PtyChannel;

pub(super) struct AppShell {
    descriptor: Mutex<Option<OwnedFd>>,
    channel: Mutex<Option<PtyChannel>>,
    exit: AppShellExit,
}

struct Told(Box<dyn TerminalAppShellDevice>);

impl Device for Told {
    fn resize(&self, size: PtySize) {
        self.0.resize(size.cols, size.rows, size.pixel_width, size.pixel_height);
    }

    fn close(&self) {
        self.0.close();
    }
}

impl AppShell {
    pub(super) fn new(device: Box<dyn TerminalAppShellDevice>) -> Result<Self, CoreError> {
        let (channel, descriptor, exit) = app_channel(Box::new(Told(device))).map_err(|error| {
            CoreError::failed(
                "pty.io_failed",
                format!("no socket pair for the shell: {}", error.kind()),
            )
        })?;
        Ok(Self {
            descriptor: Mutex::new(Some(descriptor)),
            channel: Mutex::new(Some(channel)),
            exit,
        })
    }

    pub(super) fn take_descriptor(&self) -> Option<i32> {
        taken(&self.descriptor).map(IntoRawFd::into_raw_fd)
    }

    pub(super) fn exited(&self, code: Option<i32>, signal: Option<i32>) {
        self.exit.report(PtyExit { code, signal });
    }

    pub(super) fn take_source(&self) -> Result<Source, CoreError> {
        taken(&self.channel)
            .ok_or_else(|| CoreError::failed("terminal.shell_taken", "this shell already has its terminal"))
    }
}

fn taken<T>(slot: &Mutex<Option<T>>) -> Option<T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

pub(super) async fn open(
    source: Source,
    open: TerminalAppShellOpen,
    listener: Box<dyn TerminalListener>,
    abandoned: CancellationToken,
) -> Result<Live, CoreError> {
    let tasks = crate::runtime::tasks()?;
    let mut config = live::shell_config(Setup {
        size: open.size,
        scrollback_lines: open.scrollback_lines,
        theme: open.theme,
        option_as_alt: open.option_as_alt,
        cwd: None,
        env: Vec::new(),
        env_remove: Vec::new(),
        app_version: String::new(),
    })?;
    config.command = SessionCommand::Remote(source);
    off_the_caller(move || {
        live::guarded_start(config, listener, tasks, move || match abandoned.is_cancelled() {
            true => Err(CoreError::Cancelled),
            false => Ok(()),
        })
    })
    .await
}
