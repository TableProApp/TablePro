use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState,
    EditorSessionStatus, LossPhase, ResultSink, RunOptions, RunSummary, TransactionState, UserSql,
};
use tokio_util::sync::CancellationToken;

use crate::editor_run;
use crate::endpoint::Neo4jEndpoint;

/// One editor tab's own Bolt session.
///
/// A tab's explicit transaction lives on this session and nowhere else. A
/// session that is lost is never reopened behind the tab's back.
pub(crate) struct Neo4jEditorSession {
    id: EditorSessionId,
    endpoint: Arc<Neo4jEndpoint>,
    status: Arc<EditorSessionStatus>,
    read_only: bool,
    statement_timeout: Option<Duration>,
    in_transaction: AtomicBool,
    shutdown: CancellationToken,
}

impl Neo4jEditorSession {
    pub(crate) async fn open(
        endpoint: Arc<Neo4jEndpoint>,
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
            in_transaction: AtomicBool::new(false),
            shutdown: CancellationToken::new(),
        }))
    }
}

#[async_trait]
impl EditorSession for Neo4jEditorSession {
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
        let outcome = editor_run::run(
            self.endpoint.graph(),
            self.endpoint.database(),
            self.read_only,
            self.statement_timeout,
            &self.shutdown,
            &self.in_transaction,
            sql,
            options,
            sink,
        )
        .await;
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
            EditorSessionState::Ready | EditorSessionState::Running => {
                Ok(match self.in_transaction.load(Ordering::SeqCst) {
                    true => TransactionState::InTransaction,
                    false => TransactionState::Idle,
                })
            }
        }
    }

    async fn close(&self) {
        self.shutdown.cancel();
        self.status.lose();
    }
}
