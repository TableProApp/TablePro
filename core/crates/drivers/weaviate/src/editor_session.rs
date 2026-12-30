use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState,
    EditorSessionStatus, ReadOnlyRefusal, ResultSink, RunEnd, RunOptions, RunSummary, TransactionState,
};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::editor_run::run_request;
use crate::endpoint::WeaviateEndpoint;
use crate::read_write::{self, Request};

/// One editor tab, running GraphQL and REST console lines over HTTP.
///
/// HTTP keeps no state between requests, so the session holds no
/// connection of its own: it is never lost between runs, and there is no
/// transaction to track.
pub(crate) struct WeaviateEditorSession {
    id: EditorSessionId,
    endpoint: Arc<WeaviateEndpoint>,
    read_only: bool,
    statement_timeout: Option<Duration>,
    status: Arc<EditorSessionStatus>,
    shutdown: CancellationToken,
}

impl WeaviateEditorSession {
    pub(crate) fn open(
        endpoint: Arc<WeaviateEndpoint>,
        read_only: bool,
        options: EditorSessionOptions,
    ) -> Arc<Self> {
        Arc::new(Self {
            id: EditorSessionId::new(),
            endpoint,
            read_only,
            statement_timeout: options.statement_timeout,
            status: Arc::new(EditorSessionStatus::new()),
            shutdown: CancellationToken::new(),
        })
    }

    fn refusal(&self, request: &Request) -> Option<DriverError> {
        (self.read_only && !read_write::is_read(request)).then_some(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard))
    }
}

#[async_trait]
impl EditorSession for WeaviateEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn state(&self) -> EditorSessionState {
        self.status.state()
    }

    async fn run(
        &self,
        sql: tablepro_core::UserSql,
        options: RunOptions,
        mut sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.status.begin()?;
        let started = Instant::now();
        let end = self.run_text(sql.as_str(), &options, sink.as_mut(), started).await;
        self.status.finish();
        Ok(RunSummary {
            elapsed: started.elapsed(),
            end,
            transaction_state: TransactionState::Idle,
        })
    }

    async fn transaction_state(&self, _options: CallOptions) -> Result<TransactionState, DriverError> {
        Ok(TransactionState::Idle)
    }

    fn database(&self) -> Option<String> {
        None
    }

    async fn close(&self) {
        self.shutdown.cancel();
        self.status.lose();
    }
}

impl WeaviateEditorSession {
    async fn run_text(&self, text: &str, options: &RunOptions, sink: &mut dyn ResultSink, started: Instant) -> RunEnd {
        let Some(request) = read_write::parse(text) else {
            return RunEnd::Failed(DriverError::Protocol(
                "enter a GraphQL query, or a request like GET /v1/schema".to_owned(),
            ));
        };
        if let Some(refused) = self.refusal(&request) {
            return RunEnd::Failed(refused);
        }
        let run_deadline = options.deadline.map(|bound| started + bound);
        let deadline = match (run_deadline, self.statement_timeout) {
            (Some(run), Some(statement)) => Some(run.min(started + statement)),
            (run, statement) => run.or_else(|| statement.map(|statement| started + statement)),
        };
        run_request(
            self.endpoint.client(),
            request,
            sink,
            &options.cancel,
            &self.shutdown,
            deadline,
        )
        .await
    }
}
