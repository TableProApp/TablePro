//! What an InfluxDB server answers when it refuses, as the app's errors.
//!
//! The HTTP API numbers nothing: a failure is a status and a message, so
//! the status is what sorts a bad token from a bad statement, and the
//! message is kept whole. A dedicated `ServerCode` for the status is left
//! to a later change in core.

use http::StatusCode;
use serde::Deserialize;
use tablepro_core::{DriverError, ServerDiagnostics};

#[derive(Debug, Default, Deserialize)]
struct ErrorBody {
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

/// A statement the server ran and then failed, named in the `error` of
/// its result.
pub(crate) fn statement_error(message: &str) -> DriverError {
    DriverError::reported(ServerDiagnostics::new(None, message.trim()))
}

/// An answer that is not 200. A `401` or `403` is a failed login; the
/// rest keep the server's own words.
pub(crate) fn refused(status: StatusCode, body: &[u8]) -> DriverError {
    let message = message(body).unwrap_or_else(|| status.to_string());
    let diagnostics = ServerDiagnostics::new(None, message.trim());
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => DriverError::auth(Some(diagnostics)),
        _ => DriverError::reported(diagnostics),
    }
}

fn message(body: &[u8]) -> Option<String> {
    match serde_json::from_slice::<ErrorBody>(body) {
        Ok(ErrorBody { error: Some(text), .. })
        | Ok(ErrorBody {
            message: Some(text), ..
        }) if !text.is_empty() => Some(text),
        _ => {
            let text = String::from_utf8_lossy(body).trim().to_owned();
            (!text.is_empty()).then_some(text)
        }
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;

    fn words(error: &DriverError) -> String {
        match error {
            DriverError::Server(diagnostics)
            | DriverError::Auth {
                diagnostics: Some(diagnostics),
            } => diagnostics.message.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_refused_token_is_a_failed_login() {
        let error = refused(
            StatusCode::UNAUTHORIZED,
            br#"{"error":"unable to parse authentication credentials"}"#,
        );

        assert_eq!(error.category(), ErrorCategory::Authentication);
        assert_eq!(words(&error), "unable to parse authentication credentials");
    }

    #[test]
    fn a_refused_statement_keeps_its_message() {
        let error = refused(
            StatusCode::BAD_REQUEST,
            br#"{"error":"error parsing query: found EOF"}"#,
        );

        assert_eq!(words(&error), "error parsing query: found EOF");
    }

    #[test]
    fn an_empty_answer_still_says_what_it_was() {
        assert_eq!(words(&refused(StatusCode::NOT_FOUND, b"")), "404 Not Found");
    }
}
