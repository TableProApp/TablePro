// A shell on the SSH host of a database session's tunnel (core ADR 0144), in a terminal that draws and types as any
// other. It runs on the SSH session the connection already has, so the app hands over no credential for it.

use std::sync::Arc;

use super::client::until_dropped;
use super::{
    TerminalCliGate, TerminalListener, TerminalOptionAsAlt, TerminalSession, TerminalSize, TerminalTheme, engine,
};
use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;
use crate::session::DatabaseSession;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalSshShellOffer {
    // As the tunnel names it: user@host.
    pub destination: String,
    // At the session's Safe Mode level now.
    pub gate: TerminalCliGate,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TerminalSshShellOpen {
    pub size: TerminalSize,
    pub scrollback_lines: u32,
    pub theme: TerminalTheme,
    pub option_as_alt: TerminalOptionAsAlt,
    // The user's yes to the offer's Confirm gate.
    pub confirmed: bool,
}

#[uniffi::export]
impl DatabaseSession {
    // None when the connection goes through no SSH tunnel, or is closed. A connection that is reconnecting still
    // offers one: the shell needs its SSH session, not the database.
    pub fn terminal_ssh_shell(&self) -> Result<Option<TerminalSshShellOffer>, CoreError> {
        engine::ssh_shell_offer(self.session())
    }

    // Refused at Read-Only, and at Confirm unless `confirmed`. Closing the session ends the shell, as does the end of
    // its SSH session; TerminalSession::connection_lost tells that from a shell that exited.
    // `cancel` stops an open before its shell starts, as a dropped call does; UniFFI cannot cancel the call itself.
    pub async fn open_ssh_shell_terminal(
        &self,
        open: TerminalSshShellOpen,
        listener: Box<dyn TerminalListener>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<TerminalSession>, CoreError> {
        let session = self.session().clone();
        until_dropped(self.tasks(), token(cancel), move |abandoned| async move {
            let live = engine::open_ssh_shell(session, open, listener, abandoned).await?;
            Ok(Arc::new(TerminalSession { live }))
        })
        .await
    }
}
