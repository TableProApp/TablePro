// A database session's own client in a terminal (core ADR 0133). The core reads the session's request and its stored
// secret, so no secret crosses the FFI.

use std::ffi::OsString;
use std::fmt;
use std::sync::Arc;

use tablepro_session::runtime::Tasks;
use tokio_util::sync::CancellationToken;

use super::{
    TerminalCliEngine, TerminalCliGate, TerminalCliRoute, TerminalEnvVar, TerminalListener, TerminalOptionAsAlt,
    TerminalSession, TerminalSize, TerminalTheme, engine,
};
use crate::cancel_token::{CancelToken, token};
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
    // Whether the client takes a script to run as a file.
    pub runs_files: bool,
    // The client dials a relay of the app's own in place of the route (core ADR 0143), so the route opens it. Last, as
    // a field with a default comes last in the C# record.
    #[uniffi(default = false)]
    pub relayed: bool,
}

// SQL the client runs from a file in its credential folder, then exits (core ADR 0145).
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct TerminalCliScript {
    pub sql: String,
    // The tab's own database and schema; None is the connection's.
    pub database: Option<String>,
    pub schema: Option<String>,
}

impl fmt::Debug for TerminalCliScript {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TerminalCliScript")
            .field("bytes", &self.sql.len())
            .field("database", &self.database)
            .field("schema", &self.schema)
            .finish()
    }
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
    // None opens the client's prompt.
    pub script: Option<TerminalCliScript>,
}

#[uniffi::export]
impl DatabaseSession {
    // None when the engine has no client the terminal opens, or the plan of each of its clients refuses the session's
    // target, such as its TLS mode or a server name it cannot send. Reads no secret.
    pub fn terminal_client(&self) -> Result<Option<TerminalCliOffer>, CoreError> {
        engine::cli_offer(self.session(), engine::RELAYING)
    }

    // Refused at Read-Only, and at Confirm unless `confirmed`. The client gets the secret the keyring holds for the
    // connection, as a reconnect reads it, else the one in use. With neither the session logged in without one, so the
    // client gets none and no flag that would make it ask.
    // `cancel` stops a launch before its client starts, as a dropped call does; UniFFI cannot cancel the call itself.
    pub async fn open_cli_terminal(
        &self,
        open: TerminalCliOpen,
        listener: Box<dyn TerminalListener>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<TerminalSession>, CoreError> {
        self.open_cli_with(open, listener, cancel, engine::process_env, engine::RELAYING)
            .await
    }
}

impl DatabaseSession {
    // `env` gives SSL_CERT_FILE and SSL_CERT_DIR, which decide whether the client's roots can stand for the store; a
    // test passes one that leaves the machine's own out, and a relaying of its own.
    pub(crate) async fn open_cli_with(
        &self,
        open: TerminalCliOpen,
        listener: Box<dyn TerminalListener>,
        cancel: Option<Arc<CancelToken>>,
        env: fn(&str) -> Option<OsString>,
        relaying: engine::Relaying,
    ) -> Result<Arc<TerminalSession>, CoreError> {
        let session = self.session().clone();
        until_dropped(self.tasks(), token(cancel), move |abandoned| async move {
            let live = engine::open_cli(session, open, listener, abandoned, env, relaying).await?;
            Ok(Arc::new(TerminalSession { live }))
        })
        .await
    }
}

// The token goes off the moment this future drops, as when the app drops the call. A guard inside the task on_runtime
// spawns would go only once the runtime came to drop it, which a busy runtime can leave until the launch passed its
// check.
pub(super) async fn until_dropped<T, F, Fut>(tasks: &Tasks, cancel: CancellationToken, work: F) -> Result<T, CoreError>
where
    T: Send + 'static,
    F: FnOnce(CancellationToken) -> Fut,
    Fut: Future<Output = Result<T, CoreError>> + Send + 'static,
{
    // A child, so the app's cancel reaches it and this call's own drop leaves the app's token alone.
    let abandoned = cancel.child_token();
    let _abandon_on_drop = abandoned.clone().drop_guard();
    on_runtime(tasks, work(abandoned)).await
}

#[cfg(test)]
mod tests {
    use std::pin::pin;
    use std::sync::Mutex;
    use std::task::{Context, Waker};

    use super::*;

    // Nothing drives this runtime, so the task on_runtime spawns never runs: only a guard in the call's own future goes
    // off when the call drops.
    #[test]
    fn dropping_the_call_cancels_its_token_at_once() {
        let idle = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let tasks = Tasks::new(idle.handle().clone());
        let seen = Arc::new(Mutex::new(None));
        let kept = Arc::clone(&seen);
        {
            let mut call = pin!(until_dropped(&tasks, CancellationToken::new(), move |abandoned| {
                *kept.lock().unwrap() = Some(abandoned);
                std::future::pending::<Result<(), CoreError>>()
            }));
            assert!(call.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending());
        }

        let token = seen.lock().unwrap().clone().expect("the call handed its work a token");
        assert!(token.is_cancelled());
    }
}
