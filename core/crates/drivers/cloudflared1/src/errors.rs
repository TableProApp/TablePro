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
    let refused_token = matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN);
    let message = match &first {
        Some(error) if names_the_path(error) && refused_token => "Cloudflare refused the API token.".to_owned(),
        Some(error) if names_the_path(error) => "Cloudflare knows no such account or database ID.".to_owned(),
        Some(error) => message(error),
        None => status.to_string(),
    };
    let mut diagnostics = diagnostics(&message);
    if first.is_some_and(|error| names_no_database(&error)) {
        diagnostics.hint = Some("The database is the ID Cloudflare shows for it, not its name.".to_owned());
    }
    if message.contains("LIKE or GLOB pattern too complex") {
        diagnostics.hint = Some(
            "D1 takes a pattern of 50 bytes at most, wildcards included. Contains, Starts with and Ends with take a \
             longer text."
                .to_owned(),
        );
    }
    if refused_token {
        DriverError::auth(Some(diagnostics))
    } else {
        DriverError::reported(diagnostics)
    }
}

/// The answer to a database given by its name, which is no UUID.
fn names_no_database(error: &ApiError) -> bool {
    error.message.contains("databaseId") && error.message.contains("Invalid uuid")
}

/// The answer to an account or database ID Cloudflare can't route, which
/// repeats the whole path. A token typed as the account would be in it.
fn names_the_path(error: &ApiError) -> bool {
    error.message.contains("/client/v4/accounts/")
}

/// SQLite's own message. D1 puts `D1_ERROR: ` before it, or the result
/// code after it, as in
/// `UNIQUE constraint failed: t.id: SQLITE_CONSTRAINT (extended: SQLITE_CONSTRAINT_PRIMARYKEY)`.
fn message(error: &ApiError) -> String {
    let message = error.message.strip_prefix("D1_ERROR: ").unwrap_or(&error.message);
    let message = message
        .rsplit_once(" (extended: SQLITE_")
        .map_or(message, |(before, _)| before);
    match message.rsplit_once(": SQLITE_") {
        Some((before, code)) if code.chars().all(|c| c.is_ascii_uppercase() || c == '_') => before,
        _ => message,
    }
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
    fn a_sql_error_loses_its_result_code() {
        let message = |text: &str| {
            message(&ApiError {
                message: text.to_owned(),
            })
        };

        assert_eq!(message("no such table: t: SQLITE_ERROR"), "no such table: t");
        assert_eq!(
            message("UNIQUE constraint failed: t.id: SQLITE_CONSTRAINT (extended: SQLITE_CONSTRAINT_PRIMARYKEY)"),
            "UNIQUE constraint failed: t.id"
        );
        assert_eq!(message("no such column: SQLITE_x"), "no such column: SQLITE_x");
    }

    #[test]
    fn a_database_given_by_name_is_told_to_use_the_id() {
        let error = api_error(
            StatusCode::BAD_REQUEST,
            body(
                r#"{"success":false,"errors":[{"code":7400,"message":"Invalid property: databaseId => Invalid uuid"}]}"#,
            ),
        );

        let DriverError::Server(diagnostics) = &error else {
            panic!("{error:?}");
        };
        assert!(diagnostics.hint.as_deref().is_some_and(|hint| hint.contains("ID")));
    }

    #[test]
    fn a_pattern_too_long_says_what_takes_a_longer_text() {
        let error = api_error(
            StatusCode::BAD_REQUEST,
            body(
                r#"{"success":false,"errors":[{"code":7500,"message":"LIKE or GLOB pattern too complex: SQLITE_ERROR"}]}"#,
            ),
        );

        let DriverError::Server(diagnostics) = &error else {
            panic!("{error:?}");
        };
        assert_eq!(diagnostics.message, "LIKE or GLOB pattern too complex");
        assert!(
            diagnostics
                .hint
                .as_deref()
                .is_some_and(|hint| hint.contains("50 bytes"))
        );
    }

    #[test]
    fn an_address_cloudflare_cannot_route_is_not_repeated() {
        let error = api_error(
            StatusCode::NOT_FOUND,
            body(
                r#"{"success":false,"errors":[{"code":7003,"message":"Could not route to /client/v4/accounts/Bearer%20abc/d1/database/x/raw, perhaps your object identifier is invalid?"}]}"#,
            ),
        );

        for text in [error.to_string(), format!("{error:?}")] {
            assert!(!text.contains("Bearer") && !text.contains("abc"), "{text}");
        }
        let DriverError::Server(diagnostics) = &error else {
            panic!("{error:?}");
        };
        assert!(diagnostics.message.contains("account"), "{}", diagnostics.message);
    }

    #[test]
    fn a_refused_token_is_not_blamed_on_the_account() {
        let error = api_error(
            StatusCode::FORBIDDEN,
            body(r#"{"success":false,"errors":[{"message":"No access to /client/v4/accounts/abc/d1/database"}]}"#),
        );

        let DriverError::Auth {
            diagnostics: Some(diagnostics),
        } = &error
        else {
            panic!("{error:?}");
        };
        assert_eq!(diagnostics.message, "Cloudflare refused the API token.");
    }

    #[test]
    fn a_text_of_the_users_own_trigger_is_kept() {
        let error = api_error(
            StatusCode::BAD_REQUEST,
            body(
                r#"{"success":false,"errors":[{"code":7500,"message":"no entry in /accounts/ may change: SQLITE_CONSTRAINT"}]}"#,
            ),
        );

        let DriverError::Server(diagnostics) = &error else {
            panic!("{error:?}");
        };
        assert_eq!(diagnostics.message, "no entry in /accounts/ may change");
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
