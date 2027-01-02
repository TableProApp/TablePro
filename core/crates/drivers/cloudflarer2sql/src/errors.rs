//! What the R2 SQL API answers when it refuses, as the app's errors.

use http::StatusCode;
use tablepro_core::{DriverError, ServerDiagnostics};

use crate::http_client::ACCOUNTS_PATH;
use crate::wire::ApiError;

/// The Cloudflare account scopes an R2 SQL token needs, named in the
/// hint when the token is refused.
const TOKEN_SCOPES: &str = "The API token needs the Basin SQL (formerly R2 SQL), Basin Catalog \
     (formerly R2 Data Catalog) and R2 Storage permissions for this account.";

/// A refusal the API sent as a decoded envelope: 401 and 403 are the
/// token's, everything else is the server's own answer.
///
/// The Cloudflare error code is folded into the message, because the core
/// has no `ServerCode` for this engine yet.
pub(crate) fn api_error(status: StatusCode, errors: &[ApiError]) -> DriverError {
    let message = joined(status, errors).unwrap_or_else(|| format!("R2 SQL returned HTTP {}", status.as_u16()));
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            let diagnostics = ServerDiagnostics {
                hint: Some(TOKEN_SCOPES.to_owned()),
                ..ServerDiagnostics::new(None, message)
            };
            DriverError::auth(Some(diagnostics))
        }
        _ => DriverError::reported(ServerDiagnostics::new(None, message)),
    }
}

/// A body the driver could not read as an R2 SQL answer.
pub(crate) fn malformed(status: StatusCode, body: &[u8]) -> DriverError {
    let snippet = String::from_utf8_lossy(&body[..body.len().min(300)]);
    let detail = match snippet.trim() {
        "" => "empty body",
        // A slash can be written in many ways here, so the word alone counts.
        _ if String::from_utf8_lossy(body).contains("accounts") => "a body that may repeat the address",
        text => text,
    };
    DriverError::Protocol(format!(
        "R2 SQL returned a response TablePro could not read (HTTP {}): {detail}",
        status.as_u16()
    ))
}

/// An answer that repeats the request's path holds the account, and a
/// token typed as the account would be in it.
fn names_the_path(text: &str) -> bool {
    text.contains(ACCOUNTS_PATH)
}

fn joined(status: StatusCode, errors: &[ApiError]) -> Option<String> {
    let messages: Vec<String> = errors
        .iter()
        .map(|error| match (error.code, error.message.trim()) {
            (_, "") => String::new(),
            (code, message) if names_the_path(message) => match status {
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                    format!("Cloudflare refused the API token (code {code})")
                }
                _ => format!("Cloudflare knows no such account ID or bucket (code {code})"),
            },
            (0, message) => message.to_owned(),
            (code, message) => format!("{message} (code {code})"),
        })
        .filter(|message| !message.is_empty())
        .collect();
    (!messages.is_empty()).then(|| messages.join("\n"))
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;

    fn error(code: i64, message: &str) -> ApiError {
        ApiError {
            code,
            message: message.to_owned(),
        }
    }

    fn message(error: &DriverError) -> String {
        match error {
            DriverError::Server(diagnostics)
            | DriverError::Auth {
                diagnostics: Some(diagnostics),
            } => diagnostics.message.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_refused_token_is_an_authentication_error_with_the_scope_hint() {
        let error = api_error(StatusCode::FORBIDDEN, &[error(10000, "Authentication error")]);

        assert_eq!(error.category(), ErrorCategory::Authentication);
        assert_eq!(message(&error), "Authentication error (code 10000)");
    }

    #[test]
    fn a_server_refusal_keeps_its_message() {
        let error = api_error(StatusCode::BAD_REQUEST, &[error(0, "no such table: orders")]);

        assert!(matches!(error, DriverError::Server(_)));
        assert_eq!(message(&error), "no such table: orders");
    }

    #[test]
    fn an_empty_error_list_still_says_the_status() {
        let error = api_error(StatusCode::INTERNAL_SERVER_ERROR, &[]);

        assert_eq!(message(&error), "R2 SQL returned HTTP 500");
    }

    #[test]
    fn an_answer_that_repeats_the_address_is_not_shown() {
        let path = "/api/v1/accounts/Bearer%20abc/basin-sql/query/logs";
        let long = format!("{}{path}", "x".repeat(280));
        for failure in [
            api_error(
                StatusCode::NOT_FOUND,
                &[error(7003, &format!("Could not route to {path}"))],
            ),
            malformed(StatusCode::NOT_FOUND, path.as_bytes()),
            malformed(StatusCode::NOT_FOUND, path.replace('/', "\\/").as_bytes()),
            malformed(StatusCode::NOT_FOUND, path.replace('/', "\\u002f").as_bytes()),
            malformed(StatusCode::NOT_FOUND, path.replace('/', "%2F").as_bytes()),
            malformed(StatusCode::NOT_FOUND, long.as_bytes()),
        ] {
            for text in [failure.to_string(), format!("{failure:?}")] {
                assert!(!text.contains("Bearer") && !text.contains("accounts"), "{text}");
            }
        }
        let refused = api_error(StatusCode::FORBIDDEN, &[error(10000, &format!("No access to {path}"))]);
        assert_eq!(message(&refused), "Cloudflare refused the API token (code 10000)");
        let own = api_error(StatusCode::BAD_REQUEST, &[error(0, "no table /accounts/x")]);
        assert_eq!(message(&own), "no table /accounts/x");
    }

    #[test]
    fn a_body_that_is_not_json_is_a_protocol_error() {
        let error = malformed(StatusCode::BAD_GATEWAY, b"<html>bad gateway</html>");

        assert!(matches!(error, DriverError::Protocol(detail) if detail.contains("502")));
    }
}
