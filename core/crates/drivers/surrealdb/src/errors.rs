//! What SurrealDB answers when it refuses, as the app's errors.
//!
//! SurrealDB words its failures in free text, not by a stable numeric
//! code, so a server error carries its message and no `ServerCode`. A
//! `ServerCode::Surreal` variant in core would let the app classify a
//! duplicate record or a type mismatch; see `docs/drivers/surrealdb.md`.

use http::StatusCode;
use serde::Deserialize;
use serde_json::Value;
use tablepro_core::{DriverError, ServerDiagnostics};

use crate::rpc::{RpcError, StatementResult};

/// A statement inside a `query` reply that ended with `ERR`.
pub(crate) fn statement_error(result: &StatementResult) -> DriverError {
    let message = match serde_json::from_str::<Value>(result.result.get()) {
        Ok(Value::String(text)) => text,
        _ => result.result.get().to_owned(),
    };
    reported(&message)
}

/// The RPC call itself failed, before any statement ran: a parse error, a
/// scope the login may not reach.
pub(crate) fn call_error(error: RpcError) -> DriverError {
    let message = if error.message.is_empty() {
        format!("the server refused the request ({})", error.code)
    } else {
        error.message
    };
    reported(&message)
}

/// An answer that is not 2xx. 401 and 403 are a failed login.
pub(crate) fn refused(status: StatusCode, body: &[u8]) -> DriverError {
    let message = refusal_message(body).unwrap_or_else(|| status.to_string());
    let diagnostics = ServerDiagnostics::new(None, message);
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => DriverError::auth(Some(diagnostics)),
        _ => DriverError::reported(diagnostics),
    }
}

/// A statement's failure leaves the connection standing: another request
/// runs on it.
pub(crate) fn is_statement_failure(error: &DriverError) -> bool {
    matches!(error, DriverError::Server(_) | DriverError::ReadOnly(_))
}

/// What SurrealDB puts in a refusal body, which is JSON on the HTTP
/// routes and plain text on a proxy's page.
#[derive(Debug, Deserialize)]
struct Refusal {
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    information: Option<String>,
    #[serde(default)]
    details: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

fn refusal_message(body: &[u8]) -> Option<String> {
    if let Ok(refusal) = serde_json::from_slice::<Refusal>(body) {
        let message = refusal
            .information
            .or(refusal.details)
            .or(refusal.description)
            .or(refusal.message)
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty());
        if message.is_some() {
            return message;
        }
    }
    let text = String::from_utf8_lossy(body).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn reported(message: &str) -> DriverError {
    DriverError::reported(ServerDiagnostics::new(None, message.trim()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tablepro_core::ErrorCategory;

    use super::*;

    #[test]
    fn a_statement_error_keeps_the_servers_words() {
        let result = StatementResult {
            status: "ERR".to_owned(),
            result: crate::rpc::to_raw(&json!("There was a problem: the table does not exist")),
        };

        let DriverError::Server(diagnostics) = statement_error(&result) else {
            panic!("not a server error");
        };
        assert_eq!(diagnostics.message, "There was a problem: the table does not exist");
    }

    #[test]
    fn a_refused_login_is_an_authentication_failure() {
        let error = refused(
            StatusCode::UNAUTHORIZED,
            br#"{"description":"There was a problem with authentication"}"#,
        );

        assert_eq!(error.category(), ErrorCategory::Authentication);
    }

    #[test]
    fn an_empty_answer_still_says_its_status() {
        let error = refused(StatusCode::NOT_FOUND, b"");
        let DriverError::Server(diagnostics) = error else {
            panic!("not a server error");
        };
        assert_eq!(diagnostics.message, "404 Not Found");
    }
}
