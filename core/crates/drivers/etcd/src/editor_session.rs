use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState,
    EditorSessionStatus, LossPhase, ResultSink, RunOptions, RunSummary, TransactionState, UserSql,
};
use tokio_util::sync::CancellationToken;

use crate::editor_run::EtcdEditorRun;
use crate::endpoint::EtcdEndpoint;

/// One editor tab's session. etcd keeps no per-connection state (no
/// interactive transaction, no session database), so the session holds
/// no connection of its own; each run uses the pooled HTTP client. The
/// one rule it keeps is one run at a time.
pub(crate) struct EtcdEditorSession {
    id: EditorSessionId,
    endpoint: Arc<EtcdEndpoint>,
    status: Arc<EditorSessionStatus>,
    read_only: bool,
    statement_timeout: Option<Duration>,
    shutdown: CancellationToken,
}

impl EtcdEditorSession {
    pub(crate) async fn open(
        endpoint: Arc<EtcdEndpoint>,
        read_only: bool,
        options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, DriverError> {
        if cancel.is_cancelled() {
            return Err(DriverError::Cancelled);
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
impl EditorSession for EtcdEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn state(&self) -> EditorSessionState {
        self.status.state()
    }

    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.status.begin()?;
        let run = EtcdEditorRun {
            endpoint: self.endpoint.clone(),
            read_only: self.read_only,
            statement_timeout: self.statement_timeout,
            shutdown: self.shutdown.clone(),
        };
        let outcome = run.run(sql, options, sink).await;
        // A refused statement ends in a Failed summary and leaves the
        // session ready; only the session itself breaking is an Err.
        match &outcome {
            Ok(_) => self.status.finish(),
            Err(_) => self.status.lose(),
        }
        outcome
    }

    /// etcd has no interactive transaction: a `txn` command is one
    /// request that commits on its own.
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
