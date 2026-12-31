use std::error::Error as StdError;

use tablepro_core::{BusyReason, DriverError, ServerDiagnostics, TimeoutPhase};
use tablepro_net::http::{RequestStage, network_error};

/// A transport, TLS or connection failure from sending a request, read
/// the way every HTTP driver reads one.
pub(crate) fn send_error(error: &(dyn StdError + 'static), stage: RequestStage) -> DriverError {
    network_error(error, stage)
}

/// A non-2xx answer. Qdrant answers with a JSON body whose `status` is
/// the error text; an answer without one keeps its status line.
pub(crate) fn status_error(status: u16, body: &[u8], stage: RequestStage) -> DriverError {
    let message = error_message(body).unwrap_or_else(|| format!("Qdrant answered HTTP {status}"));
    let diagnostics = ServerDiagnostics::new(None, message);
    let login = matches!(stage, RequestStage::Login { .. });
    match status {
        // The API key was wrong or missing. At the first request this is
        // the login being refused.
        401 | 403 => DriverError::auth(Some(diagnostics)),
        // Too many requests: the server is busy, not broken.
        429 => DriverError::Busy(BusyReason::NoFreeConnection),
        // The server timed the request out itself.
        408 | 504 => DriverError::Timeout {
            phase: match login {
                true => TimeoutPhase::Login,
                false => TimeoutPhase::Statement,
            },
            server_cancelled: true,
        },
        _ => DriverError::reported(diagnostics),
    }
}

/// The error text a Qdrant answer carries, from either the string
/// `status` of an error answer or the `status.error` of a richer one.
fn error_message(body: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(body).ok()?;
    let status = value.get("status")?;
    if let Some(text) = status.as_str() {
        return Some(text.to_owned());
    }
    status
        .get("error")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;

    fn statement(status: u16, body: &str) -> DriverError {
        status_error(status, body.as_bytes(), RequestStage::Statement)
    }

    #[test]
    fn a_wrong_api_key_is_an_auth_error() {
        let error = statement(403, r#"{"status":"Forbidden"}"#);

        assert!(matches!(error, DriverError::Auth { .. }), "{error:?}");
    }

    #[test]
    fn too_many_requests_is_a_busy_server() {
        assert_eq!(
            statement(429, r#"{"status":"Too many requests"}"#),
            DriverError::Busy(BusyReason::NoFreeConnection)
        );
    }

    #[test]
    fn a_rich_error_answer_keeps_its_text() {
        let error = statement(
            400,
            r#"{"status":{"error":"Wrong input: Not existing vector name"},"time":0.0}"#,
        );

        let DriverError::Server(diagnostics) = &error else {
            panic!("got {error:?}");
        };
        assert!(diagnostics.message.contains("Not existing vector name"));
        assert_eq!(error.category(), ErrorCategory::Server);
    }

    #[test]
    fn an_answer_without_a_body_keeps_its_status() {
        let error = statement(500, "");

        let DriverError::Server(diagnostics) = &error else {
            panic!("got {error:?}");
        };
        assert!(diagnostics.message.contains("500"));
    }
}
