//! What the BigQuery REST API answers when it refuses, as the app's
//! errors. The first pass carries no `ServerCode::Gcp` variant (that is a
//! core change), so a server error is reported with its reason in the
//! message and no typed code.

use http::StatusCode;
use serde::Deserialize;
use tablepro_core::{DriverError, LossPhase, ServerDiagnostics};
use tablepro_gcp_auth::AuthError;

/// The error envelope every BigQuery REST method returns on failure.
#[derive(Debug, Deserialize)]
struct ErrorEnvelope {
    error: Option<ErrorBody>,
}

#[derive(Debug, Deserialize)]
struct ErrorBody {
    #[serde(default)]
    message: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    errors: Vec<ErrorItem>,
}

#[derive(Debug, Deserialize)]
struct ErrorItem {
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    #[expect(dead_code, reason = "wire field, surfaced in a follow-up")]
    message: Option<String>,
}

/// A non-200 answer turned into a `DriverError`. 401 and 403 are an auth
/// failure, since the token is the only credential.
pub(crate) fn refused(status: StatusCode, body: &[u8]) -> DriverError {
    let parsed: Option<ErrorBody> = serde_json::from_slice::<ErrorEnvelope>(body)
        .ok()
        .and_then(|envelope| envelope.error);
    let message = parsed
        .as_ref()
        .map(reason_message)
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| status.to_string());
    let diagnostics = ServerDiagnostics::new(None, message.trim());
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => DriverError::auth(Some(diagnostics)),
        _ => DriverError::reported(diagnostics),
    }
}

fn reason_message(body: &ErrorBody) -> String {
    let reason = body
        .errors
        .first()
        .and_then(|item| item.reason.as_deref())
        .or(body.status.as_deref());
    match reason {
        Some(reason) if !body.message.is_empty() => format!("{} ({reason})", body.message),
        Some(reason) => reason.to_owned(),
        None => body.message.clone(),
    }
}

/// A hyper transport failure before any HTTP answer. The detail is for
/// the log; the error itself is a lost link, which is what a retry acts
/// on.
pub(crate) fn transport(detail: impl std::fmt::Display) -> DriverError {
    tracing::debug!(target: "tablepro_driver_bigquery", %detail, "reaching the BigQuery API failed");
    DriverError::ConnectionLost {
        during: LossPhase::Statement,
    }
}

/// A failure to read a 200 answer's body.
pub(crate) fn protocol(detail: impl std::fmt::Display) -> DriverError {
    DriverError::Protocol(detail.to_string())
}

/// Map the auth layer's failure. A refused token or missing credentials
/// is an auth error; anything else is reported.
pub(crate) fn from_auth(error: AuthError) -> DriverError {
    if error.is_auth() {
        DriverError::auth(Some(ServerDiagnostics::new(None, error.to_string())))
    } else {
        DriverError::reported(ServerDiagnostics::new(None, error.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tablepro_core::ErrorCategory;

    #[test]
    fn a_refused_token_is_an_auth_failure() {
        let error = refused(
            StatusCode::UNAUTHORIZED,
            br#"{"error":{"code":401,"message":"Invalid Credentials","status":"UNAUTHENTICATED"}}"#,
        );
        assert_eq!(error.category(), ErrorCategory::Authentication);
    }

    #[test]
    fn a_query_error_keeps_its_reason() {
        let error = refused(
            StatusCode::BAD_REQUEST,
            br#"{"error":{"message":"Unrecognized name: foo","errors":[{"reason":"invalidQuery"}]}}"#,
        );
        match error {
            DriverError::Server(diagnostics) => {
                assert!(diagnostics.message.contains("Unrecognized name"));
                assert!(diagnostics.message.contains("invalidQuery"));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_empty_body_still_names_the_status() {
        match refused(StatusCode::NOT_FOUND, b"") {
            DriverError::Server(diagnostics) => assert!(diagnostics.message.contains("404")),
            other => panic!("{other:?}"),
        }
    }
}
