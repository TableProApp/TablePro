use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState,
    EditorSessionStatus, LossPhase, ResultSink, RunOptions, RunSummary, TransactionState, UserSql,
};
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::editor_run;
use crate::endpoint::SnowflakeEndpoint;

/// One editor tab's session. Each run is an independent autocommit
/// request, so the session holds no server state between runs.
pub(crate) struct SnowflakeEditorSession {
    id: EditorSessionId,
    endpoint: Arc<SnowflakeEndpoint>,
    status: Arc<EditorSessionStatus>,
    read_only: bool,
    statement_timeout: Option<Duration>,
}

impl SnowflakeEditorSession {
    /// Asks the server one trivial question, so a server that will not
    /// answer fails here rather than on the first run.
    pub(crate) async fn open(
        endpoint: Arc<SnowflakeEndpoint>,
        options: EditorSessionOptions,
        read_only: bool,
        cancel: CancellationToken,
    ) -> Result<Self, DriverError> {
        let bound = endpoint.liveness().connect_timeout + endpoint.liveness().login_timeout;
        let opened = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            opened = endpoint.check(bound) => opened,
        };
        if let Err(error) = opened {
            return Err(endpoint.explain(error).await);
        }
        Ok(Self {
            id: EditorSessionId::new(),
            endpoint,
            status: Arc::new(EditorSessionStatus::new()),
            read_only,
            statement_timeout: options.statement_timeout,
        })
    }
}

#[async_trait]
impl EditorSession for SnowflakeEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn state(&self) -> EditorSessionState {
        self.status.state()
    }

    fn lost(&self) -> WaitForCancellationFutureOwned {
        self.status.lost()
    }

    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.status.begin()?;
        let guard = options.cancel.clone().drop_guard();
        let endpoint = self.endpoint.clone();
        let status = self.status.clone();
        let read_only = self.read_only;
        let statement_timeout = self.statement_timeout;
        let running = tokio::spawn(async move {
            let started = Instant::now();
            let mut sink = sink;
            let end = editor_run::run(&endpoint, read_only, statement_timeout, &sql, &options, sink.as_mut()).await;
            status.finish();
            RunSummary {
                elapsed: started.elapsed(),
                end,
                transaction_state: TransactionState::Idle,
            }
        });
        let outcome = running.await.map_err(|_| {
            self.status.lose();
            DriverError::ConnectionLost {
                during: LossPhase::Statement,
            }
        });
        drop(guard.disarm());
        outcome
    }

    async fn transaction_state(&self, _options: CallOptions) -> Result<TransactionState, DriverError> {
        // Each statement runs in its own autocommit request, so the
        // session is never mid-transaction between runs.
        Ok(TransactionState::Idle)
    }

    async fn close(&self) {
        self.status.lose();
    }
}
