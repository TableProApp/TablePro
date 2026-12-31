//! One editor run: send the request and show what came back. A read or a
//! write answers with JSON, which the first pass shows in one cell; a
//! delete answers 204, shown as `deleted`.

use std::sync::Arc;

use http::{Method, StatusCode};
use hyper::body::Bytes;
use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::value::{JsonText, Value};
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
    let (column, value) = match outcome {
        Ok(rendered) => rendered,
        Err(error) => return RunEnd::Failed(error),
    };
    match emit(sink, column, value).await {
        Ok(()) => RunEnd::Completed,
        // The grid went away; the rows would go nowhere.
        Err(_) => RunEnd::Cancelled,
    }
}

async fn execute(client: &WeaviateClient, request: &Request) -> Result<(&'static str, Value), DriverError> {
    match request {
        Request::GraphQl(query) => {
            let data = object::graphql_data(client, query).await?;
            Ok(("response", json_cell(&data)))
        }
        Request::Console { method, path, body } => {
            let bytes = body.as_ref().map(|body| Bytes::from(body.clone()));
            let answer = client
                .send(RequestStage::Statement, method.clone(), path, bytes)
                .await?;
            if answer.status == StatusCode::NO_CONTENT {
                return Ok(("result", Value::Text("deleted".to_owned())));
            }
            if !answer.status.is_success() {
                return Err(refused(answer.status, &answer.body));
            }
            let column = if matches!(*method, Method::GET | Method::HEAD) {
                "response"
            } else {
                "result"
            };
            Ok((column, body_cell(&answer.body)))
        }
    }
}

async fn emit(sink: &mut dyn ResultSink, column: &str, value: Value) -> Result<(), DriverError> {
    let columns: Arc<[ResultColumn]> = vec![ResultColumn::new(column, ColumnType::untyped_text("json"))].into();
    let mut emitter = ReadEmitter::new(sink);
    emitter.start(columns).await?;
    emitter.row(vec![value]).await?;
    emitter.finish().await
}

/// The server's answer as the cell holds it: its JSON kept byte for byte,
/// so the digits and key order the server sent survive. A body that is not
/// JSON, or not UTF-8, falls back to its text.
fn body_cell(body: &[u8]) -> Value {
    match std::str::from_utf8(body) {
        Ok(text) => json_cell(text),
        Err(_) => Value::Text(String::from_utf8_lossy(body).into_owned()),
    }
}

fn json_cell(text: &str) -> Value {
    match JsonText::parse(text.to_owned()) {
        Ok(json) => Value::Json(json),
        Err(_) => Value::Text(text.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_json_cell_keeps_the_servers_digits_and_key_order() {
        // 2^53 + 1, an f64 cannot hold; a long float; keys out of order.
        let body = br#"{"zeta":1,"id":9007199254740993,"ratio":0.12345678901234567890,"alpha":2}"#;
        let Value::Json(json) = body_cell(body) else {
            panic!("expected a JSON cell");
        };
        assert_eq!(
            json.as_str(),
            r#"{"zeta":1,"id":9007199254740993,"ratio":0.12345678901234567890,"alpha":2}"#
        );
    }

    #[test]
    fn a_body_that_is_not_json_stays_as_text() {
        let Value::Text(text) = body_cell(b"<html>502</html>") else {
            panic!("expected text");
        };
        assert_eq!(text, "<html>502</html>");
    }
}
