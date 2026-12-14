// A database session's own client in a terminal (core ADR 0133). The core reads the session's request and its stored
// secret, so no secret crosses the FFI.

use std::sync::Arc;

use super::{
    TerminalCliEngine, TerminalCliGate, TerminalCliRoute, TerminalEnvVar, TerminalListener, TerminalOptionAsAlt,
    TerminalSession, TerminalSize, TerminalTheme, engine,
};
use crate::error::CoreError;
use crate::host_env::ToolFamilyKind;
use crate::runtime::on_runtime;
use crate::session::DatabaseSession;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalCliOffer {
    pub engine: TerminalCliEngine,
    // For locate_tool, first choice first.
    pub names: Vec<String>,
    pub family: ToolFamilyKind,
    pub route: TerminalCliRoute,
    // At the session's Safe Mode level now.
    pub gate: TerminalCliGate,
}

#[derive(Debug, uniffi::Record)]
pub struct TerminalCliOpen {
    pub size: TerminalSize,
    pub scrollback_lines: u32,
    pub theme: TerminalTheme,
    pub option_as_alt: TerminalOptionAsAlt,
    // The home folder when None.
    pub cwd: Option<String>,
    pub env: Vec<TerminalEnvVar>,
    pub env_remove: Vec<String>,
    pub app_version: String,
    // Absolute, as locate_tool found it from the offer's names.
    pub tool_path: String,
    // An absolute folder only this account can open, which holds one folder per running client.
    pub credential_root: String,
    // The user's yes to the offer's Confirm gate.
    pub confirmed: bool,
}

#[uniffi::export]
impl DatabaseSession {
    // None when the engine has no client the terminal opens. Reads no secret.
    pub fn terminal_client(&self) -> Result<Option<TerminalCliOffer>, CoreError> {
        engine::cli_offer(self.session())
    }

    // Refused at Read-Only, and at Confirm unless `confirmed`. The client gets the secret the keyring holds for the
    // connection, as a reconnect reads it, else the one in use. With neither the session logged in without one, so the
    // client gets none and no flag that would make it ask.
    pub async fn open_cli_terminal(
        &self,
        open: TerminalCliOpen,
        listener: Box<dyn TerminalListener>,
    ) -> Result<Arc<TerminalSession>, CoreError> {
        let session = self.session().clone();
        on_runtime(self.tasks(), async move {
            let live = engine::open_cli(session, open, listener).await?;
            Ok(Arc::new(TerminalSession { live }))
        })
        .await
    }
}
