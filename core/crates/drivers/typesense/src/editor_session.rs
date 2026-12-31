//! One editor tab's request console.
//!
//! Typesense keeps no state on a connection, so a session is a thin thing
//! over the shared client: it runs one request at a time, in order, and
//! shows the server's JSON answer. A request that is not a read is
//! refused before it is sent on a read-only connection.
//!
//! GAP (core, shared-file): highlighting, history tokenizing and a
//! script's statement split come from a `sql_syntax::typesense` grammar
//! module that does not exist yet. `run` reads the verb itself so the
//! read-only guard works without it, but the lead adds the grammar on the
//! group branch for the editor's own parsing.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use http::Method;
use tablepro_core::column::{ColumnKind, ColumnType, ReadForm, ResultColumn};
use tablepro_core::value::{JsonText, Value};
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState,
    EditorSessionStatus, LossPhase, ResultBatch, ResultEvent, ResultSink, RunEnd, RunOptions, RunSummary, SinkFlow,
    TransactionState, Truncation, UserSql, deadline_elapsed,
};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::api::METADATA_LIMIT;
use crate::endpoint::TypesenseEndpoint;
use crate::errors::read_only;

pub(crate) struct TypesenseEditorSession {
    id: EditorSessionId,
    endpoint: Arc<TypesenseEndpoint>,
    status: Arc<EditorSessionStatus>,
    read_only: bool,
    statement_timeout: Option<Duration>,
    shutdown: CancellationToken,
}

impl TypesenseEditorSession {
    pub(crate) async fn open(
        endpoint: Arc<TypesenseEndpoint>,
        read_only: bool,
        options: EditorSessionOptions,
        _cancel: CancellationToken,
    ) -> Result<Arc<Self>, DriverError> {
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
impl EditorSession for TypesenseEditorSession {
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
        mut sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.status.begin()?;
        let started = Instant::now();
        let summary = |end| RunSummary {
            elapsed: started.elapsed(),
            end,
            transaction_state: TransactionState::Idle,
        };

        let request = match ConsoleRequest::parse(sql.as_str()) {
            Ok(request) => request,
            Err(error) => {
                self.status.finish();
                return Ok(summary(RunEnd::Failed(error)));
            }
        };
        if self.read_only && !request.is_read() {
            self.status.finish();
            return Ok(summary(RunEnd::Failed(read_only())));
        }

        let deadline = run_deadline(options.deadline, self.statement_timeout);
        let answering = self
            .endpoint
            .api()
            .request(request.method, &request.path, request.body, METADATA_LIMIT);
        let answered = tokio::select! {
            biased;
            () = options.cancel.cancelled() => Err(Interrupt::Cancelled),
            () = self.shutdown.cancelled() => Err(Interrupt::Cancelled),
            () = deadline_elapsed(deadline) => Err(Interrupt::TimedOut),
            answer = answering => Ok(answer),
        };
        let end = match answered {
            Ok(Ok(body)) => deliver(sink.as_mut(), &body).await,
            Ok(Err(error)) => RunEnd::Failed(error),
            Err(Interrupt::Cancelled) => RunEnd::Cancelled,
            Err(Interrupt::TimedOut) => RunEnd::TimedOut {
                server_cancelled: false,
            },
        };
        self.status.finish();
        Ok(summary(end))
    }

    /// Typesense has no transactions.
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

/// Why a run stopped before the request answered.
enum Interrupt {
    Cancelled,
    TimedOut,
}

/// One console request: an HTTP verb, a path and an optional JSON body
/// the person typed under the first line.
struct ConsoleRequest {
    method: Method,
    path: String,
    body: Option<Vec<u8>>,
}

impl ConsoleRequest {
    fn parse(text: &str) -> Result<Self, DriverError> {
        let trimmed = text.trim_start();
        let (head, rest) = match trimmed.split_once('\n') {
            Some((head, rest)) => (head, rest.trim()),
            None => (trimmed, ""),
        };
        let mut words = head.split_whitespace();
        let verb = words.next().unwrap_or_default();
        let path = words.next().unwrap_or_default();
        if verb.is_empty() || path.is_empty() {
            return Err(malformed("a request is a verb and a path, as `GET /collections`"));
        }
        let method = Method::from_bytes(verb.to_ascii_uppercase().as_bytes())
            .map_err(|_| malformed("the verb is not an HTTP method"))?;
        if !path.starts_with('/') {
            return Err(malformed("the path starts with `/`, as `/collections`"));
        }
        let body = (!rest.is_empty()).then(|| rest.as_bytes().to_vec());
        Ok(Self {
            method,
            path: path.to_owned(),
            body,
        })
    }

    /// A read never changes the server: a GET or HEAD, or a search, which
    /// Typesense takes as a POST to keep a long query out of the URL.
    fn is_read(&self) -> bool {
        if matches!(self.method, Method::GET | Method::HEAD) {
            return true;
        }
        let path = self.path.split('?').next().unwrap_or(&self.path);
        self.method == Method::POST && (path == "/multi_search" || path.ends_with("/documents/search"))
    }
}

fn run_deadline(run: Option<Duration>, statement: Option<Duration>) -> Option<Instant> {
    let now = Instant::now();
    match (run, statement) {
        (Some(run), Some(statement)) => Some(now + run.min(statement)),
        (Some(bound), None) | (None, Some(bound)) => Some(now + bound),
        (None, None) => None,
    }
}

/// Show the server's answer as one JSON cell.
async fn deliver(sink: &mut dyn ResultSink, body: &[u8]) -> RunEnd {
    let text = String::from_utf8_lossy(body).into_owned();
    let cell = match JsonText::parse(text.clone()) {
        Ok(json) => Value::Json(json),
        Err(_) => Value::Text(text),
    };
    let columns: Arc<[ResultColumn]> = Arc::from([response_column()]);
    if sink.accept(ResultEvent::ResultSetStarted { columns }).await == SinkFlow::ConsumerGone {
        return RunEnd::Cancelled;
    }
    let mut batch = ResultBatch::new(1);
    batch.push_row(vec![cell]);
    if !batch.is_empty() && sink.accept(ResultEvent::Rows(batch)).await == SinkFlow::ConsumerGone {
        return RunEnd::Cancelled;
    }
    match sink
        .accept(ResultEvent::ResultSetFinished {
            retained: 1,
            total_rows: Some(1),
            truncation: Truncation::Complete,
        })
        .await
    {
        SinkFlow::ConsumerGone => RunEnd::Cancelled,
        SinkFlow::Continue => RunEnd::Completed,
    }
}

fn response_column() -> ResultColumn {
    ResultColumn::new(
        "response",
        ColumnType {
            name: "json".to_owned(),
            kind: ColumnKind::Json { binary: false },
            catalog: None,
            dynamic_storage: true,
            read_form: ReadForm::Native,
        },
    )
}

/// A line the console cannot turn into a request, refused before it is
/// sent in the editor's own words for it.
fn malformed(reason: &'static str) -> DriverError {
    DriverError::server(reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(text: &str) -> ConsoleRequest {
        ConsoleRequest::parse(text).expect("a request")
    }

    #[test]
    fn a_request_splits_into_verb_path_and_body() {
        let search = request("POST /collections/books/documents/search?q=*\n{\"per_page\": 5}");
        assert_eq!(search.method, Method::POST);
        assert_eq!(search.path, "/collections/books/documents/search?q=*");
        assert!(search.body.is_some());

        let list = request("GET /collections");
        assert!(list.body.is_none());
    }

    #[test]
    fn a_search_is_a_read_though_it_is_a_post() {
        assert!(request("GET /collections").is_read());
        assert!(request("POST /multi_search\n{}").is_read());
        assert!(request("POST /collections/books/documents/search?q=*").is_read());
        assert!(!request("POST /collections/books/documents\n{\"id\":\"1\"}").is_read());
        assert!(!request("DELETE /collections/books/documents/1").is_read());
    }

    #[test]
    fn a_line_without_a_path_is_refused() {
        assert!(ConsoleRequest::parse("GET").is_err());
        assert!(ConsoleRequest::parse("GET collections").is_err());
    }
}
