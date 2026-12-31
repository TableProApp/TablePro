//! What a Trino coordinator answers when it refuses, as the app's errors.
//!
//! Trino names an error by `errorName` (`TABLE_NOT_FOUND`) and an
//! `errorCode`, neither of which `ServerCode` has a case for yet, so the
//! code travels only in the message for now and the few names the driver
//! acts on are read before the error is mapped.

use http::StatusCode;
use tablepro_core::{DriverError, ServerDiagnostics};

use crate::protocol::QueryError;

/// The name the coordinator gives a query a DELETE stopped.
#[cfg_attr(not(test), expect(dead_code, reason = "stop classification wired in a follow-up"))]
const USER_CANCELED: &str = "USER_CANCELED";

/// An error a query ended with, as reported in a `QueryResults`.
pub(crate) fn query_error(error: &QueryError) -> DriverError {
    DriverError::reported(ServerDiagnostics::new(None, error.message.trim()))
}

/// Whether the coordinator reports a query the driver's DELETE stopped.
#[cfg_attr(not(test), expect(dead_code, reason = "stop classification wired in a follow-up"))]
pub(crate) fn is_canceled(error: &QueryError) -> bool {
    error.error_name.as_deref() == Some(USER_CANCELED)
}

/// Whether a mapped error is the coordinator acknowledging a stop.
pub(crate) fn acknowledges_stop(error: &DriverError) -> bool {
    match error {
        DriverError::Server(diagnostics) => diagnostics.message.contains("was canceled"),
        _ => false,
    }
}

/// An HTTP answer that is not 200.
pub(crate) fn refused(status: StatusCode, body: &[u8]) -> DriverError {
    let message = String::from_utf8_lossy(body);
    let message = message.trim();
    let message = if message.is_empty() { status.as_str() } else { message };
    let diagnostics = ServerDiagnostics::new(None, message);
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => DriverError::auth(Some(diagnostics)),
        _ => DriverError::reported(diagnostics),
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;

    fn error(name: &str, message: &str) -> QueryError {
        QueryError {
            message: message.to_owned(),
            error_code: Some(1),
            error_name: Some(name.to_owned()),
            error_type: Some("USER_ERROR".to_owned()),
        }
    }

    #[test]
    fn a_query_error_keeps_its_message() {
        let mapped = query_error(&error("TABLE_NOT_FOUND", "line 1:8: Table x does not exist"));

        assert!(matches!(&mapped, DriverError::Server(diagnostics) if diagnostics.message.contains("Table x")));
    }

    #[test]
    fn only_a_user_cancel_is_a_stop() {
        assert!(is_canceled(&error(USER_CANCELED, "Query was canceled")));
        assert!(!is_canceled(&error("TABLE_NOT_FOUND", "x")));
        assert!(acknowledges_stop(&query_error(&error(
            USER_CANCELED,
            "Query 123 was canceled"
        ))));
    }

    #[test]
    fn an_unauthorized_answer_is_a_failed_login() {
        let mapped = refused(StatusCode::UNAUTHORIZED, b"Authentication failed");

        assert_eq!(mapped.category(), ErrorCategory::Authentication);
    }
}
