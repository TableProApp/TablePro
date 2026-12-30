use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState,
    EditorSessionStatus, LossPhase, ResultSink, RunOptions, RunSummary, TransactionState,
};
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::editor_run;
use crate::endpoint::QdrantEndpoint;

/// One REST console tab. Qdrant keeps nothing between requests, so a tab
/// holds no link: it runs one request at a time, and the session breaks
/// only when a request's transport itself fails.
pub(crate) struct QdrantEditorSession {
    id: EditorSessionId,
    endpoint: Arc<QdrantEndpoint>,
    status: Arc<EditorSessionStatus>,
    read_only: bool,
    statement_timeout: Option<Duration>,
    shutdown: CancellationToken,
}

impl QdrantEditorSession {
    pub(crate) async fn open(
        endpoint: Arc<QdrantEndpoint>,
        read_only: bool,
        options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<Self>, DriverError> {
        let probe = endpoint.probe_timeout();
        tokio::select! {
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            checked = endpoint.check(probe) => checked?,
        }
        Ok(Arc::new(Self {
            id: EditorSessionId::new(),
            endpoint,
            status: Arc::new(EditorSessionStatus::new()),
            read_only,
            statement_timeout: options.statement_timeout,
            shutdown: CancellationToken::new(),
        }))
    }
}

#[async_trait]
impl EditorSession for QdrantEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn state(&self) -> EditorSessionState {
        self.status.state()
    }

    fn lost(&self) -> WaitForCancellationFutureOwned {
        self.status.lost()
    }

    /// The run goes on a task of its own, so a dropped caller cancels the
    /// request instead of leaving it waiting on the server.
    async fn run(
        &self,
        sql: tablepro_core::UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.status.begin()?;
        let guard = options.cancel.clone().drop_guard();
        let endpoint = self.endpoint.clone();
        let status = self.status.clone();
        let (read_only, statement_timeout, shutdown) =
            (self.read_only, self.statement_timeout, self.shutdown.clone());
        let running = tokio::spawn(async move {
            let outcome =
                editor_run::run(&endpoint, read_only, statement_timeout, &shutdown, sql, options, sink).await;
            match &outcome {
                Ok(_) => status.finish(),
                Err(_) => status.lose(),
            }
            outcome
        });
        let outcome = running.await.unwrap_or_else(|_| {
            self.status.lose();
            Err(DriverError::ConnectionLost {
                during: LossPhase::Statement,
            })
        });
        drop(guard.disarm());
        outcome
    }

    /// Qdrant has no transaction, so a live session is always idle.
    async fn transaction_state(&self, _options: CallOptions) -> Result<TransactionState, DriverError> {
        match self.status.state() {
            EditorSessionState::Lost => Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            }),
            EditorSessionState::Ready | EditorSessionState::Running => Ok(TransactionState::Idle),
        }
    }

    async fn close(&self) {
        self.shutdown.cancel();
        self.status.lose();
    }
}
