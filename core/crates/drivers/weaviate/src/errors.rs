//! What Weaviate answers when it refuses, as the app's errors.
//!
//! Weaviate has no error code of its own in `ServerCode`: a dedicated
//! variant is a shared-core change the lead makes when the engine lands,
//! so for now a refusal carries its message without a code.

use http::StatusCode;
use serde::Deserialize;
use tablepro_core::{DriverError, ServerDiagnostics};

/// A REST or GraphQL answer that is not a success. The caller has already
/// decided it is a refusal, not a 404 it tolerates.
pub(crate) fn refused(status: StatusCode, body: &[u8]) -> DriverError {
    let message = match message_of(body) {
        Some(message) if !message.trim().is_empty() => message,
        _ => status.to_string(),
    };
    let diagnostics = ServerDiagnostics::new(None, message.trim());
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => DriverError::auth(Some(diagnostics)),
        _ => DriverError::reported(diagnostics),
    }
}

/// The errors a GraphQL answer carries under `errors`, which arrive with a
/// 200 status. `None` when the answer named none.
pub(crate) fn graphql_errors(errors: &[GraphQlError]) -> Option<DriverError> {
    let joined: Vec<&str> = errors
        .iter()
        .map(|error| error.message.trim())
        .filter(|message| !message.is_empty())
        .collect();
    if joined.is_empty() {
        return None;
    }
    Some(DriverError::reported(ServerDiagnostics::new(None, joined.join("; "))))
}

#[derive(Debug, Deserialize)]
pub(crate) struct GraphQlError {
    #[serde(default)]
    pub(crate) message: String,
}

/// Weaviate words a REST refusal as `{"error":[{"message":"..."}]}` or
/// `{"message":"..."}`. A proxy in front may answer plain text.
fn message_of(body: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Refusal {
        #[serde(default)]
        error: Vec<RefusalItem>,
        #[serde(default)]
        message: Option<String>,
    }
    #[derive(Deserialize)]
    struct RefusalItem {
        #[serde(default)]
        message: String,
    }
    if let Ok(refusal) = serde_json::from_slice::<Refusal>(body) {
        let joined: Vec<String> = refusal
            .error
            .into_iter()
            .map(|item| item.message)
            .filter(|message| !message.trim().is_empty())
            .collect();
        if !joined.is_empty() {
            return Some(joined.join("; "));
        }
        if let Some(message) = refusal.message
            && !message.trim().is_empty()
        {
            return Some(message);
        }
    }
    let text = String::from_utf8_lossy(body).trim().to_owned();
    (!text.is_empty()).then_some(text)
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
    fn a_refused_key_is_a_failed_login() {
        let error = refused(
            StatusCode::UNAUTHORIZED,
            br#"{"error":[{"message":"invalid api key"}]}"#,
        );

        assert_eq!(error.category(), ErrorCategory::Authentication);
        assert_eq!(message(&error), "invalid api key");
    }

    #[test]
    fn a_refusal_reads_the_error_array_then_the_message() {
        assert_eq!(
            message(&refused(
                StatusCode::UNPROCESSABLE_ENTITY,
                br#"{"error":[{"message":"class not found"}]}"#
            )),
            "class not found"
        );
        assert_eq!(
            message(&refused(StatusCode::BAD_REQUEST, br#"{"message":"bad request"}"#)),
            "bad request"
        );
    }

    #[test]
    fn an_empty_answer_still_says_what_it_was() {
        assert_eq!(message(&refused(StatusCode::NOT_FOUND, b"")), "404 Not Found");
    }

    #[test]
    fn graphql_errors_join_and_an_empty_list_is_none() {
        assert!(graphql_errors(&[]).is_none());
        let errors = [
            GraphQlError {
                message: "no such class".to_owned(),
            },
            GraphQlError {
                message: "bad field".to_owned(),
            },
        ];
        assert_eq!(message(&graphql_errors(&errors).unwrap()), "no such class; bad field");
    }
}
