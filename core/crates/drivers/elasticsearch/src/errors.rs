//! What the cluster answers when it refuses, as the app's errors.
//!
//! Elasticsearch names a failure by an exception type, such as
//! `index_not_found_exception`, in the body of a non-2xx answer. That type
//! is what tells a missing index apart from a mapping conflict, so it is
//! kept. A dedicated `ServerCode::Elasticsearch { error_type, status }`
//! belongs in `tablepro-core` so the code travels in its own field rather
//! than inside the message; until then the type leads the message and no
//! code is attached. See `core/docs/drivers/elasticsearch.md`.

use http::StatusCode;
use tablepro_core::{DriverError, ServerDiagnostics};

use crate::wire::{ErrorBody, ErrorText};

/// An answer that is not 2xx. A 401 or 403 is a login the cluster did not
/// accept; anything else is a reported server error.
pub(crate) fn refused(status: StatusCode, body: &[u8]) -> DriverError {
    let (error_type, reason) = read(body);
    let message = match (&error_type, &reason) {
        (Some(kind), Some(reason)) => format!("{kind}: {reason}"),
        (Some(kind), None) => kind.clone(),
        (None, Some(reason)) => reason.clone(),
        (None, None) => status.to_string(),
    };
    let diagnostics = ServerDiagnostics::new(None, message);
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => DriverError::auth(Some(diagnostics)),
        _ => DriverError::reported(diagnostics),
    }
}

/// Whether a failure is one the cluster reported, which leaves the
/// connection standing, as opposed to a lost link.
pub(crate) fn is_statement_failure(error: &DriverError) -> bool {
    matches!(error, DriverError::Server(_) | DriverError::ReadOnly(_))
}

fn read(body: &[u8]) -> (Option<String>, Option<String>) {
    match serde_json::from_slice::<ErrorBody>(body) {
        Ok(ErrorBody {
            error: Some(ErrorText::Structured(cause)),
            ..
        }) => (cause.error_type, cause.reason),
        Ok(ErrorBody {
            error: Some(ErrorText::Plain(text)),
            ..
        }) => (None, Some(text)),
        _ => {
            let text = String::from_utf8_lossy(body).trim().to_owned();
            (None, (!text.is_empty()).then_some(text))
        }
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;

    fn message(error: &DriverError) -> &str {
        match error {
            DriverError::Server(diagnostics)
            | DriverError::Auth {
                diagnostics: Some(diagnostics),
            } => &diagnostics.message,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_missing_index_keeps_its_type_and_reason() {
        let error = refused(
            StatusCode::NOT_FOUND,
            br#"{"error":{"type":"index_not_found_exception","reason":"no such index [books]"},"status":404}"#,
        );

        assert_eq!(message(&error), "index_not_found_exception: no such index [books]");
    }

    #[test]
    fn a_refused_login_is_an_authentication_failure() {
        let error = refused(
            StatusCode::UNAUTHORIZED,
            br#"{"error":{"type":"security_exception","reason":"missing authentication credentials"},"status":401}"#,
        );

        assert_eq!(error.category(), ErrorCategory::Authentication);
        assert_eq!(
            message(&error),
            "security_exception: missing authentication credentials"
        );
    }

    #[test]
    fn a_bare_string_error_still_reads() {
        let error = refused(StatusCode::BAD_REQUEST, br#"{"error":"Incorrect HTTP method"}"#);

        assert_eq!(message(&error), "Incorrect HTTP method");
    }

    #[test]
    fn an_empty_body_falls_back_to_the_status() {
        assert_eq!(message(&refused(StatusCode::BAD_GATEWAY, b"")), "502 Bad Gateway");
    }
}
