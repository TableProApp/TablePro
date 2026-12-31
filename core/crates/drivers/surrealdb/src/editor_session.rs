use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState,
    EditorSessionStatus, LossPhase, ResultSink, RunOptions, RunSummary, TransactionState, UserSql,
};
use tokio_util::sync::CancellationToken;

use crate::editor_run::EditorRun;
use crate::endpoint::SurrealEndpoint;
use crate::scope::Scope;

/// One editor tab's SurrealQL session. SurrealDB over HTTP keeps no
/// connection state between requests, so the session is the scope the
/// tab runs in and a one-run-at-a-time guard.
pub(crate) struct SurrealEditorSession {
    id: EditorSessionId,
    endpoint: Arc<SurrealEndpoint>,
    scope: Scope,
    read_only: bool,
    statement_timeout: Option<Duration>,
    status: Arc<EditorSessionStatus>,
    shutdown: CancellationToken,
}

impl SurrealEditorSession {
    pub(crate) async fn open(
        endpoint: Arc<SurrealEndpoint>,
        scope: Scope,
        read_only: bool,
        options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<dyn EditorSession>, DriverError> {
        if cancel.is_cancelled() {
            return Err(DriverError::Cancelled);
        }
        let scope = match options.database {
            Some(database) => scope.with_database(Some(database)),
            None => scope,
        };
        Ok(Arc::new(Self {
            id: EditorSessionId::new(),
            endpoint,
            scope,
            read_only,
            statement_timeout: options.statement_timeout,
            status: Arc::new(EditorSessionStatus::new()),
            shutdown: CancellationToken::new(),
        }))
    }
}

#[async_trait]
impl EditorSession for SurrealEditorSession {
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
        let run = EditorRun {
            endpoint: self.endpoint.clone(),
            scope: self.scope.clone(),
            read_only: self.read_only,
            statement_timeout: self.statement_timeout,
            shutdown: self.shutdown.clone(),
        };
        let (outcome, kept) = run.run(sql, options, sink).await;
        match kept && outcome.is_ok() {
            true => self.status.finish(),
            false => self.status.lose(),
        }
        outcome
    }

    /// SurrealDB over HTTP runs no multi-request transaction.
    async fn transaction_state(&self, _options: CallOptions) -> Result<TransactionState, DriverError> {
        match self.status.state() {
            EditorSessionState::Lost => Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            }),
            EditorSessionState::Ready | EditorSessionState::Running => Ok(TransactionState::Idle),
        }
    }

    fn database(&self) -> Option<String> {
        self.scope.database.clone()
    }

    async fn close(&self) {
        self.shutdown.cancel();
        self.status.lose();
    }
}
