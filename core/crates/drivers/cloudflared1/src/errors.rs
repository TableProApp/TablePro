//! What the D1 API answers when it refuses, as the app's errors.

use http::StatusCode;
use tablepro_core::{DriverError, ServerDiagnostics};

use crate::wire::{ApiError, Envelope};

/// A statement's failure, as against the link failing. Only these leave
/// the connection usable for the next statement.
pub(crate) fn is_statement_failure(error: &DriverError) -> bool {
    matches!(error, DriverError::Server(_) | DriverError::ReadOnly(_))
}

/// An answer that did not carry a successful result. A refused token is a
/// failed login; the rest is the server's own refusal. An answer with no
/// error listed still says what its status was.
pub(crate) fn api_error(status: StatusCode, envelope: Envelope) -> DriverError {
    let first = envelope.errors.into_iter().next();
    let message = first.as_ref().map_or_else(|| status.to_string(), message);
    let diagnostics = diagnostics(&message);
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => DriverError::auth(Some(diagnostics)),
        _ => DriverError::reported(diagnostics),
    }
}

/// D1 wraps a SQLite error as ``D1_ERROR: `...` ``.
fn message(error: &ApiError) -> String {
    error
        .message
        .strip_prefix("D1_ERROR: ")
        .unwrap_or(&error.message)
        .trim()
        .to_owned()
}

/// D1's numeric code has no `ServerCode` of its own yet, so the reason is
/// kept in the message.
fn diagnostics(message: &str) -> ServerDiagnostics {
    ServerDiagnostics::new(None, message)
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;

    fn body(json: &str) -> Envelope {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn a_sql_error_keeps_the_reason_without_the_wrapper() {
        let error = api_error(
            StatusCode::BAD_REQUEST,
            body(r#"{"success":false,"errors":[{"code":7500,"message":"D1_ERROR: no such table: t"}]}"#),
        );

        assert_eq!(error.category(), ErrorCategory::Server);
        let DriverError::Server(diagnostics) = &error else {
            panic!("{error:?}");
        };
        assert_eq!(diagnostics.message, "no such table: t");
    }

    #[test]
    fn a_refused_token_is_a_failed_login() {
        let error = api_error(
            StatusCode::UNAUTHORIZED,
            body(r#"{"success":false,"errors":[{"code":10000,"message":"Authentication error"}]}"#),
        );

        assert_eq!(error.category(), ErrorCategory::Authentication);
    }

    #[test]
    fn an_answer_with_no_error_still_says_its_status() {
        let error = api_error(StatusCode::NOT_FOUND, body(r#"{"success":false}"#));

        let DriverError::Server(diagnostics) = &error else {
            panic!("{error:?}");
        };
        assert!(diagnostics.message.contains("404"));
    }
}
