//! What the gateway answers when it refuses, as the app's errors.
//!
//! etcd carries a gRPC status code in the JSON body of a failed request.
//! The driver classifies by that code, not by the message words, and
//! keeps the server's own sentence.

use http::StatusCode;
use serde::Deserialize;
use tablepro_core::{DriverError, ServerDiagnostics};

/// gRPC `UNAUTHENTICATED`: a login etcd did not accept, or a token it no
/// longer honours.
const UNAUTHENTICATED: i64 = 16;
/// gRPC `PERMISSION_DENIED`: the user may connect but not run this.
const PERMISSION_DENIED: i64 = 7;

const MESSAGE_LIMIT: usize = 512;

#[derive(Debug, Default, Deserialize)]
struct Envelope {
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    code: Option<i64>,
}

/// A fault below an HTTP answer that was not 200.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GatewayFault {
    pub grpc_code: Option<i64>,
    pub message: String,
}

impl GatewayFault {
    pub(crate) fn decode(status: StatusCode, body: &[u8]) -> Self {
        if let Ok(envelope) = serde_json::from_slice::<Envelope>(body)
            && let Some(message) = envelope.message.or(envelope.error).filter(|text| !text.is_empty())
        {
            return Self {
                grpc_code: envelope.code,
                message: message.chars().take(MESSAGE_LIMIT).collect(),
            };
        }
        let text = String::from_utf8_lossy(body);
        let text = text.trim();
        Self {
            grpc_code: None,
            message: match text.is_empty() {
                true => status.to_string(),
                false => text.chars().take(MESSAGE_LIMIT).collect(),
            },
        }
    }

    /// Whether the fault proves a live etcd session, which a health check
    /// treats as success: a read refused only for want of permission still
    /// means the gateway answered.
    pub(crate) fn proves_live_session(&self) -> bool {
        self.grpc_code == Some(PERMISSION_DENIED)
    }
}

/// An answer that is not 200.
pub(crate) fn refused(status: StatusCode, body: &[u8]) -> DriverError {
    let fault = GatewayFault::decode(status, body);
    let diagnostics = ServerDiagnostics::new(None, fault.message.as_str());
    let authentication = fault.grpc_code == Some(UNAUTHENTICATED)
        || matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN);
    match authentication {
        true => DriverError::auth(Some(diagnostics)),
        false => DriverError::reported(diagnostics),
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;

    #[test]
    fn a_refused_login_is_an_authentication_failure() {
        let error = refused(
            StatusCode::BAD_REQUEST,
            br#"{"code":16,"message":"etcdserver: authentication failed, invalid user ID or password"}"#,
        );

        assert_eq!(error.category(), ErrorCategory::Authentication);
    }

    #[test]
    fn any_other_fault_keeps_its_words() {
        let error = refused(
            StatusCode::INTERNAL_SERVER_ERROR,
            br#"{"code":3,"message":"etcdserver: key is not provided"}"#,
        );

        let DriverError::Server(diagnostics) = &error else {
            panic!("not a server error: {error:?}");
        };
        assert_eq!(diagnostics.message, "etcdserver: key is not provided");
    }

    #[test]
    fn a_permission_denied_read_still_proves_the_session() {
        let fault = GatewayFault::decode(
            StatusCode::FORBIDDEN,
            br#"{"code":7,"message":"etcdserver: permission denied"}"#,
        );

        assert!(fault.proves_live_session());
    }

    #[test]
    fn an_empty_answer_shows_its_status() {
        let error = refused(StatusCode::NOT_FOUND, b"");

        let DriverError::Server(diagnostics) = &error else {
            panic!("not a server error");
        };
        assert_eq!(diagnostics.message, "404 Not Found");
    }
}
