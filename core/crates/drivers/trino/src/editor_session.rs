use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState, ResultSink,
    RunOptions, RunSummary, TransactionState, UserSql,
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::dialect::TrinoDialect;
use crate::editor_run::EditorRun;
use crate::endpoint::TrinoEndpoint;

/// One editor tab's own view of the coordinator.
///
/// Trino keeps no per-connection state the REST protocol exposes: each
/// run is an independent query. The tab still gets a session of its own,
/// so its runs are serialised and its shutdown stops the query in flight.
pub(crate) struct TrinoEditorSession {
    id: EditorSessionId,
    endpoint: Arc<TrinoEndpoint>,
    dialect: Arc<TrinoDialect>,
    statement_timeout: Option<Duration>,
    shutdown: CancellationToken,
    running: Mutex<()>,
    lost: AtomicBool,
}

impl TrinoEditorSession {
    pub(crate) fn open(
        endpoint: Arc<TrinoEndpoint>,
        dialect: Arc<TrinoDialect>,
        options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Arc<Self> {
        Arc::new(Self {
            id: EditorSessionId::new(),
            endpoint,
            dialect,
            statement_timeout: options.statement_timeout,
            shutdown: cancel,
            running: Mutex::new(()),
            lost: AtomicBool::new(false),
        })
    }
}

#[async_trait]
impl EditorSession for TrinoEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn state(&self) -> EditorSessionState {
        if self.lost.load(Ordering::SeqCst) {
            return EditorSessionState::Lost;
        }
        match self.running.try_lock() {
            Ok(_) => EditorSessionState::Ready,
            Err(_) => EditorSessionState::Running,
        }
    }

    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        let Ok(_guard) = self.running.try_lock() else {
            return Err(DriverError::EditorSessionBusy);
        };
        let run = EditorRun {
            client: self.endpoint.client(),
            dialect: self.dialect.clone(),
            statement_timeout: self.statement_timeout,
            grace: self.endpoint.liveness().cancel_grace,
            shutdown: self.shutdown.clone(),
        };
        let outcome = run.run(sql, options, sink).await;
        if let Err(error) = &outcome
            && error.means_link_lost()
        {
            self.lost.store(true, Ordering::SeqCst);
        }
        outcome
    }

    async fn transaction_state(&self, _options: CallOptions) -> Result<TransactionState, DriverError> {
        Ok(TransactionState::Idle)
    }

    async fn close(&self) {
        self.shutdown.cancel();
    }
}
