//! What a Typesense server answers when it refuses, as the app's errors.

use http::StatusCode;
use serde::Deserialize;
use tablepro_core::{DriverError, ReadOnlyRefusal, ServerDiagnostics};

/// Typesense writes every refusal as `{"message": "..."}`.
#[derive(Debug, Default, Deserialize)]
struct Refusal {
    message: Option<String>,
}

/// An answer whose status is not success.
pub(crate) fn refused(status: StatusCode, body: &[u8]) -> DriverError {
    let message = message_of(status, body);
    let diagnostics = ServerDiagnostics::new(None, message);
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => DriverError::auth(Some(diagnostics)),
        _ => DriverError::reported(diagnostics),
    }
}

/// A write the connection refused because it is held read-only, worded as
/// the client guard so the app shows its own remedy.
pub(crate) fn read_only() -> DriverError {
    DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard)
}

fn message_of(status: StatusCode, body: &[u8]) -> String {
    match serde_json::from_slice::<Refusal>(body) {
        Ok(Refusal { message: Some(message) }) if !message.trim().is_empty() => message.trim().to_owned(),
        _ => match String::from_utf8_lossy(body).trim() {
            "" => status.to_string(),
            text => text.to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;

    #[test]
    fn a_refused_key_is_an_authentication_failure() {
        let error = refused(
            StatusCode::UNAUTHORIZED,
            br#"{"message": "Forbidden - a valid `x-typesense-api-key` header must be sent."}"#,
        );

        assert_eq!(error.category(), ErrorCategory::Authentication);
    }

    #[test]
    fn a_refusal_keeps_the_servers_words() {
        let error = refused(StatusCode::NOT_FOUND, br#"{"message": "Not Found"}"#);

        let DriverError::Server(diagnostics) = &error else {
            panic!("not a server error: {error:?}");
        };
        assert_eq!(diagnostics.message, "Not Found");
    }

    #[test]
    fn a_refusal_without_a_body_shows_its_status() {
        let error = refused(StatusCode::SERVICE_UNAVAILABLE, b"");

        let DriverError::Server(diagnostics) = &error else {
            panic!("not a server error: {error:?}");
        };
        assert!(diagnostics.message.contains("503"));
    }
}
