use std::sync::Arc;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use http::StatusCode;
use hyper::body::Bytes;
use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState,
    EditorSessionStatus, LossPhase, ResultBatch, ResultEvent, ResultSink, RunEnd, RunOptions, RunSummary, SinkFlow,
    TransactionState, Truncation, UserSql, Value, deadline_elapsed,
};
use tablepro_net::http::RequestStage;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::catalog::DEFAULT_SCHEMA;
use crate::client::RawResponse;
use crate::console;
use crate::endpoint::ElasticsearchEndpoint;
use crate::errors::refused;

/// One editor tab's console. Each run sends one request. HTTP keeps no
/// per-session state, so there is no connection to lose quietly and no
/// transaction to carry.
pub(crate) struct ElasticsearchEditorSession {
    id: EditorSessionId,
    endpoint: Arc<ElasticsearchEndpoint>,
    database: Mutex<String>,
    status: EditorSessionStatus,
    read_only: bool,
    statement_timeout: Option<Duration>,
    shutdown: CancellationToken,
}

impl ElasticsearchEditorSession {
    pub(crate) async fn open(
        endpoint: Arc<ElasticsearchEndpoint>,
        read_only: bool,
        options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<Self>, DriverError> {
        if cancel.is_cancelled() {
            return Err(DriverError::Cancelled);
        }
        let database = options.database.unwrap_or_else(|| DEFAULT_SCHEMA.to_owned());
        Ok(Arc::new(Self {
            id: EditorSessionId::new(),
            endpoint,
            database: Mutex::new(database),
            status: EditorSessionStatus::new(),
            read_only,
            statement_timeout: options.statement_timeout,
            shutdown: CancellationToken::new(),
        }))
    }

    async fn execute(&self, sql: UserSql, options: &RunOptions, sink: &mut dyn ResultSink) -> RunEnd {
        let request = match console::parse(sql.as_str()) {
            Ok(request) => request,
            Err(error) => return RunEnd::Failed(error),
        };
        if self.read_only && !console::is_read(&request.method, &request.path) {
            return RunEnd::Failed(DriverError::ReadOnly(tablepro_core::ReadOnlyRefusal::ClientGuard));
        }
        let deadline = bound(options.deadline, self.statement_timeout);
        let body = request.body.map(|body| Bytes::from(body.into_bytes()));
        let sending = self
            .endpoint
            .client()
            .raw(RequestStage::Statement, request.method, &request.path, body);
        tokio::select! {
            biased;
            answered = sending => match answered {
                Ok(response) => deliver(response, sink).await,
                Err(error) => RunEnd::Failed(self.endpoint.explain(error).await),
            },
            () = options.cancel.cancelled() => RunEnd::Cancelled,
            () = self.shutdown.cancelled() => RunEnd::Cancelled,
            () = deadline_elapsed(deadline) => RunEnd::TimedOut { server_cancelled: true },
        }
    }
}

#[async_trait]
impl EditorSession for ElasticsearchEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn database(&self) -> Option<String> {
        Some(self.database.lock().unwrap_or_else(PoisonError::into_inner).clone())
    }

    /// There is one database, so this only remembers what the tab shows.
    async fn use_database(&self, database: &str, _options: CallOptions) -> Result<(), DriverError> {
        *self.database.lock().unwrap_or_else(PoisonError::into_inner) = database.to_owned();
        Ok(())
    }

    fn state(&self) -> EditorSessionState {
        self.status.state()
    }

    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        mut sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.status.begin()?;
        let started = Instant::now();
        let end = self.execute(sql, &options, sink.as_mut()).await;
        self.status.finish();
        Ok(RunSummary {
            elapsed: started.elapsed(),
            end,
            transaction_state: TransactionState::Idle,
        })
    }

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

/// Show the answer's body in one cell, as the console does. A refusal's
/// status ends the run as failed and its body says why.
async fn deliver(response: RawResponse, sink: &mut dyn ResultSink) -> RunEnd {
    if !response.status.is_success() {
        let status = StatusCode::from_u16(response.status.as_u16()).unwrap_or(StatusCode::BAD_REQUEST);
        return RunEnd::Failed(refused(status, &response.body));
    }
    match emit(sink, &response.body).await {
        SinkFlow::Continue => RunEnd::Completed,
        SinkFlow::ConsumerGone => RunEnd::Cancelled,
    }
}

async fn emit(sink: &mut dyn ResultSink, body: &[u8]) -> SinkFlow {
    let columns: Arc<[ResultColumn]> = Arc::from([ResultColumn::new("response", ColumnType::untyped_text("json"))]);
    if let SinkFlow::ConsumerGone = sink.accept(ResultEvent::ResultSetStarted { columns }).await {
        return SinkFlow::ConsumerGone;
    }
    let batch = ResultBatch::from_rows(vec![vec![Value::Text(pretty(body))]]);
    if let SinkFlow::ConsumerGone = sink.accept(ResultEvent::Rows(batch)).await {
        return SinkFlow::ConsumerGone;
    }
    sink.accept(ResultEvent::ResultSetFinished {
        retained: 1,
        total_rows: Some(1),
        truncation: Truncation::Complete,
    })
    .await
}

/// The JSON answer, pretty-printed. A body that is not JSON is shown as it
/// came.
fn pretty(body: &[u8]) -> String {
    match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(value) => {
            serde_json::to_string_pretty(&value).unwrap_or_else(|_| String::from_utf8_lossy(body).into_owned())
        }
        Err(_) => String::from_utf8_lossy(body).trim().to_owned(),
    }
}

fn bound(run: Option<Duration>, statement: Option<Duration>) -> Option<Instant> {
    let now = Instant::now();
    match (run, statement) {
        (Some(run), Some(statement)) => Some(now + run.min(statement)),
        (Some(only), None) | (None, Some(only)) => Some(now + only),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_json_body_is_pretty_printed_and_other_text_is_kept() {
        assert_eq!(pretty(br#"{"ok":true}"#), "{\n  \"ok\": true\n}");
        assert_eq!(pretty(b"not json"), "not json");
    }

    #[test]
    fn a_deadline_is_the_sooner_of_the_run_and_the_statement() {
        assert!(bound(None, None).is_none());
        assert!(bound(Some(Duration::from_secs(5)), None).is_some());
        let sooner = bound(Some(Duration::from_secs(30)), Some(Duration::from_secs(5))).expect("a deadline");
        assert!(sooner <= Instant::now() + Duration::from_secs(5));
    }
}
