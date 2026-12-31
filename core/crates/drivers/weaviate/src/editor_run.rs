//! One editor run: send the request and show what came back. A read or a
//! write answers with JSON, which the first pass shows in one cell; a
//! delete answers 204, shown as `deleted`.

use std::sync::Arc;

use http::{Method, StatusCode};
use hyper::body::Bytes;
use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::value::Value;
use tablepro_core::{DriverError, ReadEmitter, ResultSink, RunEnd, deadline_elapsed};
use tablepro_net::http::RequestStage;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::client::WeaviateClient;
use crate::errors::refused;
use crate::object;
use crate::read_write::Request;

/// Run one request on a task that outlives the caller, stopping it when
/// the caller drops, the session closes or the deadline passes. Weaviate
/// has no way to stop the request on the server, so a stop abandons it.
pub(crate) async fn run_request(
    client: &WeaviateClient,
    request: Request,
    sink: &mut dyn ResultSink,
    cancel: &CancellationToken,
    shutdown: &CancellationToken,
    deadline: Option<Instant>,
) -> RunEnd {
    let outcome = tokio::select! {
        biased;
        () = cancel.cancelled() => return RunEnd::Cancelled,
        () = shutdown.cancelled() => return RunEnd::Cancelled,
        () = deadline_elapsed(deadline) => return RunEnd::TimedOut { server_cancelled: false },
        outcome = execute(client, &request) => outcome,
    };
    let (column, text) = match outcome {
        Ok(rendered) => rendered,
        Err(error) => return RunEnd::Failed(error),
    };
    match emit(sink, column, text).await {
        Ok(()) => RunEnd::Completed,
        // The grid went away; the rows would go nowhere.
        Err(_) => RunEnd::Cancelled,
    }
}

async fn execute(client: &WeaviateClient, request: &Request) -> Result<(&'static str, String), DriverError> {
    match request {
        Request::GraphQl(query) => {
            let data = object::graphql(client, query).await?;
            Ok(("response", pretty(&data)))
        }
        Request::Console { method, path, body } => {
            let bytes = body.as_ref().map(|body| Bytes::from(body.clone()));
            let answer = client
                .send(RequestStage::Statement, method.clone(), path, bytes)
                .await?;
            if answer.status == StatusCode::NO_CONTENT {
                return Ok(("result", "deleted".to_owned()));
            }
            if !answer.status.is_success() {
                return Err(refused(answer.status, &answer.body));
            }
            let column = if matches!(*method, Method::GET | Method::HEAD) {
                "response"
            } else {
                "result"
            };
            Ok((column, pretty_bytes(&answer.body)))
        }
    }
}

async fn emit(sink: &mut dyn ResultSink, column: &str, text: String) -> Result<(), DriverError> {
    let columns: Arc<[ResultColumn]> = vec![ResultColumn::new(column, ColumnType::untyped_text("json"))].into();
    let mut emitter = ReadEmitter::new(sink);
    emitter.start(columns).await?;
    emitter.row(vec![Value::Text(text)]).await?;
    emitter.finish().await
}

fn pretty(value: &serde_json::Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

fn pretty_bytes(body: &[u8]) -> String {
    match serde_json::from_slice::<serde_json::Value>(body) {
        Ok(value) => pretty(&value),
        Err(_) => String::from_utf8_lossy(body).into_owned(),
    }
}
