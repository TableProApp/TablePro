use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState,
    EditorSessionStatus, LossPhase, ResultSink, RunOptions, RunSummary, TransactionState, UserSql,
};
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::editor_run::EditorRun;
use crate::endpoint::InfluxEndpoint;

/// One editor tab's run of InfluxQL. HTTP keeps no session and no
/// transaction, so nothing lives between runs: the tab's state is only
/// "a run is in flight" or not, and `transaction_state` is always idle.
pub(crate) struct InfluxEditorSession {
    id: EditorSessionId,
    endpoint: Arc<InfluxEndpoint>,
    read_only: bool,
    statement_timeout: Option<Duration>,
    status: Arc<EditorSessionStatus>,
    shutdown: CancellationToken,
}

impl InfluxEditorSession {
    pub(crate) fn open(
        endpoint: Arc<InfluxEndpoint>,
        read_only: bool,
        options: EditorSessionOptions,
        _cancel: CancellationToken,
    ) -> Self {
        Self {
            id: EditorSessionId::new(),
            endpoint,
            read_only,
            statement_timeout: options.statement_timeout,
            status: Arc::new(EditorSessionStatus::new()),
            shutdown: CancellationToken::new(),
        }
    }
}

#[async_trait]
impl EditorSession for InfluxEditorSession {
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
        let run = EditorRun {
            endpoint: self.endpoint.clone(),
            read_only: self.read_only,
            statement_timeout: self.statement_timeout,
            shutdown: self.shutdown.clone(),
        };
        let outcome = run.run(sql, options, sink).await;
        match &outcome {
            Ok(_) => self.status.finish(),
            Err(_) => self.status.lose(),
        }
        outcome
    }

    async fn transaction_state(&self, _options: CallOptions) -> Result<TransactionState, DriverError> {
        match self.status.state() {
            EditorSessionState::Lost => Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            }),
            _ => Ok(TransactionState::Idle),
        }
    }

    async fn close(&self) {
        self.shutdown.cancel();
        self.status.lose();
    }
}
