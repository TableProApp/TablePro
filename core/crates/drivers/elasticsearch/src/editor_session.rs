use std::sync::Arc;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use http::StatusCode;
use hyper::body::Bytes;
use serde_json::value::RawValue;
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

/// The JSON answer, indented for reading. The raw text is laid out rather
/// than reparsed, so the server's digits (a wide integer, a long decimal)
/// and its object key order stand. A body that is not JSON is shown as it
/// came.
fn pretty(body: &[u8]) -> String {
    match std::str::from_utf8(body) {
        Ok(text) if serde_json::from_slice::<&RawValue>(body).is_ok() => {
            indent(text).unwrap_or_else(|| text.trim().to_owned())
        }
        Ok(text) => text.trim().to_owned(),
        Err(_) => String::from_utf8_lossy(body).trim().to_owned(),
    }
}

/// Lay out valid JSON from its own bytes: two spaces a level, a space
/// after `:`, a line per element, empty `{}` and `[]` left closed. Bytes
/// inside a string, escapes included, are copied untouched, so numbers
/// and key order never change. `None` if the braces do not balance.
fn indent(text: &str) -> Option<String> {
    let bytes = text.trim().as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len() + bytes.len() / 4);
    let mut depth: usize = 0;
    let mut in_string = false;
    let mut escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if in_string {
            out.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match byte {
            b' ' | b'\t' | b'\n' | b'\r' => {}
            b'"' => {
                in_string = true;
                out.push(byte);
            }
            b'{' | b'[' => {
                let close = if byte == b'{' { b'}' } else { b']' };
                if let Some((next, close_byte)) = next_significant(bytes, i + 1)
                    && close_byte == close
                {
                    out.push(byte);
                    out.push(close);
                    i = next + 1;
                    continue;
                }
                out.push(byte);
                depth += 1;
                newline(&mut out, depth);
            }
            b'}' | b']' => {
                depth = depth.checked_sub(1)?;
                newline(&mut out, depth);
                out.push(byte);
            }
            b',' => {
                out.push(byte);
                newline(&mut out, depth);
            }
            b':' => out.extend_from_slice(b": "),
            _ => out.push(byte),
        }
        i += 1;
    }
    (!in_string && depth == 0)
        .then(|| String::from_utf8(out).ok())
        .flatten()
}

fn newline(out: &mut Vec<u8>, depth: usize) {
    out.push(b'\n');
    out.extend(std::iter::repeat_n(b' ', depth * 2));
}

/// The next non-whitespace byte from `from`, with its index.
fn next_significant(bytes: &[u8], from: usize) -> Option<(usize, u8)> {
    (from..bytes.len())
        .map(|index| (index, bytes[index]))
        .find(|(_, byte)| !byte.is_ascii_whitespace())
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
    fn key_order_and_wide_numbers_are_shown_as_the_server_sent_them() {
        let body = br#"{"zebra":9007199254740993,"alpha":0.1000000000000000055}"#;
        assert_eq!(
            pretty(body),
            "{\n  \"zebra\": 9007199254740993,\n  \"alpha\": 0.1000000000000000055\n}"
        );
    }

    #[test]
    fn braces_and_quotes_inside_a_string_are_left_alone() {
        let body = br#"{"q":"a {b} [c] \"d\": e"}"#;
        assert_eq!(pretty(body), "{\n  \"q\": \"a {b} [c] \\\"d\\\": e\"\n}");
    }

    #[test]
    fn empty_objects_and_arrays_stay_closed() {
        assert_eq!(pretty(br#"{"a":[],"b":{}}"#), "{\n  \"a\": [],\n  \"b\": {}\n}");
        assert_eq!(pretty(b"[]"), "[]");
        assert_eq!(pretty(b"{}"), "{}");
    }

    #[test]
    fn a_deadline_is_the_sooner_of_the_run_and_the_statement() {
        assert!(bound(None, None).is_none());
        assert!(bound(Some(Duration::from_secs(5)), None).is_some());
        let sooner = bound(Some(Duration::from_secs(30)), Some(Duration::from_secs(5))).expect("a deadline");
        assert!(sooner <= Instant::now() + Duration::from_secs(5));
    }
}
