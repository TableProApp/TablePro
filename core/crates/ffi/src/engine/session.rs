use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tablepro_core::{
    CallOptions, Connection, DatabaseDriver, DriverError, EditorSession, EditorSessionOptions, EditorSessionState,
    LinkState,
};
use tablepro_session::runtime::Tasks;
use tokio::sync::{OnceCell, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::cancel_token::{CancelToken, token};
use crate::catalog::TableName;
use crate::error::CoreError;
use crate::runtime::on_runtime;
use crate::session::{ConnectionWarningTag, ServerIdentity};

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineHeldState {
    pub temporary_tables: Vec<TableName>,
}

// One signed-in session, as an app that shows one session per connection sees it. What the person runs goes to one
// session on the server, which keeps their transaction and settings; the catalog is read on a connection beside it.
#[derive(uniffi::Object)]
pub struct EngineSession {
    pub(super) shared: Arc<Shared>,
    pub(super) tasks: Tasks,
}

pub(super) struct Shared {
    pub(super) driver: Arc<dyn DatabaseDriver>,
    pub(super) connection: Arc<dyn Connection>,
    editor: OnceCell<Arc<dyn EditorSession>>,
    // The pool would open more for calls that overlap, and a server counts its sessions.
    catalog: Semaphore,
    statement_timeout: Mutex<Option<Duration>>,
    streams: Mutex<Vec<Streaming>>,
}

// A stream of rows. One that was stopped or let go of holds the session until its statement has ended.
#[derive(Clone)]
pub(super) struct Streaming {
    pub(super) cancel: CancellationToken,
    pub(super) ended: CancellationToken,
}

impl Streaming {
    pub(super) async fn let_go(&self, cancel: &CancellationToken) -> Result<(), DriverError> {
        if !self.cancel.is_cancelled() {
            return Ok(());
        }
        cancel
            .run_until_cancelled(self.ended.cancelled())
            .await
            .ok_or(DriverError::Cancelled)
    }
}

impl EngineSession {
    pub(super) fn new(
        driver: Arc<dyn DatabaseDriver>,
        connection: Arc<dyn Connection>,
        tasks: Tasks,
        statement_timeout: Option<Duration>,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                driver,
                connection,
                editor: OnceCell::new(),
                catalog: Semaphore::new(1),
                statement_timeout: Mutex::new(statement_timeout),
                streams: Mutex::new(Vec::new()),
            }),
            tasks,
        }
    }

    pub(super) async fn on_catalog<T, Work, Running>(
        &self,
        cancel: Option<Arc<CancelToken>>,
        work: Work,
    ) -> Result<T, CoreError>
    where
        T: Send + 'static,
        Work: FnOnce(Arc<dyn Connection>, CallOptions) -> Running + Send + 'static,
        Running: Future<Output = Result<T, CoreError>> + Send + 'static,
    {
        let shared = self.shared.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let turn = tokio::select! {
                biased;
                () = cancel.cancelled() => return Err(CoreError::Cancelled),
                turn = shared.catalog.acquire() => turn,
            };
            let _turn = turn.map_err(|_| CoreError::Cancelled)?;
            work(shared.connection.clone(), CallOptions::new(None, cancel)).await
        })
        .await
    }
}

impl EngineSession {
    pub(super) async fn on_editor<T, Work, Running>(
        &self,
        cancel: Option<Arc<CancelToken>>,
        work: Work,
    ) -> Result<T, CoreError>
    where
        T: Send + 'static,
        Work: FnOnce(Arc<dyn EditorSession>, CallOptions) -> Running + Send + 'static,
        Running: Future<Output = Result<T, CoreError>> + Send + 'static,
    {
        let shared = self.shared.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            let editor = shared.editor(&cancel).await?;
            work(editor, CallOptions::new(None, cancel)).await
        })
        .await
    }
}

// The app has no other tab here that would miss the driver's connection.
fn person_session() -> EditorSessionOptions {
    EditorSessionOptions {
        may_share_connection: true,
        ..EditorSessionOptions::default()
    }
}

// Before anything is sent: a session the server closed while it held nothing is opened again. Where it held something, or
// the server can't be reached, the call itself says that the connection is lost.
async fn still_there(editor: &dyn EditorSession, cancel: &CancellationToken) -> Result<(), DriverError> {
    if editor.state() == EditorSessionState::Running {
        return Ok(());
    }
    match editor.reopen(CallOptions::new(None, cancel.clone())).await {
        Err(DriverError::Cancelled) => Err(DriverError::Cancelled),
        Err(error) => {
            tracing::debug!(%error, "the lost session could not be opened again");
            Ok(())
        }
        Ok(_) => Ok(()),
    }
}

impl Shared {
    pub(super) async fn editor(&self, cancel: &CancellationToken) -> Result<Arc<dyn EditorSession>, DriverError> {
        self.streams_let_go(cancel).await?;
        let opened = self
            .editor
            .get_or_try_init(|| self.connection.open_editor_session(person_session(), cancel.clone()))
            .await?;
        still_there(&**opened, cancel).await?;
        Ok(opened.clone())
    }

    pub(super) async fn streams_let_go(&self, cancel: &CancellationToken) -> Result<(), DriverError> {
        let streams = self.streams.lock().unwrap_or_else(PoisonError::into_inner).clone();
        for stream in streams {
            stream.let_go(cancel).await?;
        }
        Ok(())
    }

    pub(super) fn starts_streaming(&self, stream: Streaming) {
        let mut streams = self.streams.lock().unwrap_or_else(PoisonError::into_inner);
        streams.retain(|stream| !stream.ended.is_cancelled());
        streams.push(stream);
    }

    pub(super) fn opened_editor(&self) -> Option<&Arc<dyn EditorSession>> {
        self.editor.get()
    }

    pub(super) fn statement_timeout(&self) -> Option<Duration> {
        *self.statement_timeout.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn set_statement_timeout(&self, limit: Option<Duration>) {
        *self.statement_timeout.lock().unwrap_or_else(PoisonError::into_inner) = limit;
    }

    // A call that is still running waits for its own answer, so it is not what says the server is gone.
    async fn ping(&self, options: CallOptions) -> Result<(), DriverError> {
        if let Some(editor) = self.editor.get()
            && let Some(control) = editor.control()
        {
            return match control.probe(options).await {
                Err(DriverError::EditorSessionBusy) => Ok(()),
                answer => answer,
            };
        }
        match self.catalog.try_acquire() {
            Ok(_turn) => self.connection.probe(options).await,
            Err(_) => Ok(()),
        }
    }
}

#[uniffi::export]
impl EngineSession {
    pub fn server(&self) -> ServerIdentity {
        ServerIdentity::from(self.shared.connection.server_info())
    }

    pub fn warnings(&self) -> Vec<ConnectionWarningTag> {
        self.shared.connection.warnings().into_iter().map(Into::into).collect()
    }

    // It is never opened again by itself: `reopen` says whether that lost anything.
    pub fn is_lost(&self) -> bool {
        match self.shared.editor.get() {
            Some(editor) => editor.state() == EditorSessionState::Lost,
            None => self.shared.connection.link_state() == LinkState::Lost,
        }
    }

    pub async fn ping(&self, cancel: Option<Arc<CancelToken>>) -> Result<(), CoreError> {
        let shared = self.shared.clone();
        let cancel = token(cancel);
        on_runtime(&self.tasks, async move {
            Ok(shared.ping(CallOptions::new(None, cancel)).await?)
        })
        .await
    }

    // Where an unqualified name resolves for the person's statements. None before the first of them opened their session.
    pub fn current_schema(&self) -> Option<String> {
        self.shared.opened_editor()?.schema()
    }

    pub async fn use_schema(&self, schema: String, cancel: Option<Arc<CancelToken>>) -> Result<(), CoreError> {
        self.on_editor(cancel, |editor, options| async move {
            Ok(editor.use_schema(&schema, options).await?)
        })
        .await
    }

    // What ends with the session and no transaction holds: temporary tables with rows in them.
    pub async fn held_state(&self, cancel: Option<Arc<CancelToken>>) -> Result<EngineHeldState, CoreError> {
        self.on_editor(cancel, |editor, options| async move {
            let held = editor.held_state(options).await?;
            Ok(EngineHeldState {
                temporary_tables: held.temporary_tables.into_iter().map(Into::into).collect(),
            })
        })
        .await
    }

    // Opens the lost session again when it held nothing, and says whether it did. False means a new connect, which
    // the person has to know of: their transaction, settings or package state is gone.
    pub async fn reopen(&self, cancel: Option<Arc<CancelToken>>) -> Result<bool, CoreError> {
        self.on_editor(
            cancel,
            |editor, options| async move { Ok(editor.reopen(options).await?) },
        )
        .await
    }

    // Stops what runs, and rolls back a transaction left open.
    pub async fn close(&self) -> Result<(), CoreError> {
        let shared = self.shared.clone();
        on_runtime(&self.tasks, async move {
            if let Some(editor) = shared.editor.get() {
                editor.close().await;
            }
            Ok(shared.connection.close().await?)
        })
        .await
    }
}

impl std::fmt::Debug for EngineSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineSession")
            .field("driver", &self.shared.driver.id())
            .finish_non_exhaustive()
    }
}
