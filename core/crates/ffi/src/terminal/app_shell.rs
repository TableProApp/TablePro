// A shell the app runs itself, in a terminal that draws and types as any other: the macOS app holds its tunnels' SSH
// sessions, so it opens the shell's channel and hands its bytes over (core ADR 0144). The app asks Safe Mode.

#[cfg(all(feature = "terminal", any(target_os = "macos", target_os = "linux")))]
#[path = "app_shell_live.rs"]
mod engine;
#[cfg(not(all(feature = "terminal", any(target_os = "macos", target_os = "linux"))))]
#[path = "app_shell_off.rs"]
mod engine;

use std::sync::Arc;

use super::client::until_dropped;
use super::{TerminalListener, TerminalOptionAsAlt, TerminalSession, TerminalSize, TerminalTheme};
use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;

// Told on the thread that resizes or closes the terminal, so each call returns at once.
#[uniffi::export(callback_interface)]
pub trait TerminalAppShellDevice: Send + Sync {
    fn resize(&self, cols: u16, rows: u16, pixel_width: u16, pixel_height: u16);

    // Once, when the terminal closes the shell or never takes it.
    fn close(&self);
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TerminalAppShellOpen {
    pub size: TerminalSize,
    pub scrollback_lines: u32,
    pub theme: TerminalTheme,
    pub option_as_alt: TerminalOptionAsAlt,
}

#[derive(uniffi::Object)]
pub struct TerminalAppShell {
    shell: engine::AppShell,
}

#[uniffi::export]
impl TerminalAppShell {
    // Fails with ssh_shell.unsupported where the core takes no shell from the app.
    #[uniffi::constructor]
    pub fn new(device: Box<dyn TerminalAppShellDevice>) -> Result<Arc<Self>, CoreError> {
        Ok(Arc::new(Self {
            shell: engine::AppShell::new(device)?,
        }))
    }

    // A connected stream socket that carries the shell's output in and its input out. The caller owns it from here on,
    // and closing it ends the terminal's output. None once taken.
    pub fn take_descriptor(&self) -> Option<i32> {
        self.shell.take_descriptor()
    }

    // The shell ended; the first report stands. The terminal says so once its output has ended too.
    pub fn exited(&self, exit_code: Option<i32>, exit_signal: Option<i32>) {
        self.shell.exited(exit_code, exit_signal);
    }

    // Once. A failure or a cancel closes the shell.
    pub async fn open_terminal(
        &self,
        open: TerminalAppShellOpen,
        listener: Box<dyn TerminalListener>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<TerminalSession>, CoreError> {
        let tasks = crate::runtime::tasks()?;
        let source = self.shell.take_source();
        until_dropped(&tasks, token(cancel), move |abandoned| async move {
            let live = engine::open(source?, open, listener, abandoned).await?;
            Ok(Arc::new(TerminalSession { live }))
        })
        .await
    }
}
