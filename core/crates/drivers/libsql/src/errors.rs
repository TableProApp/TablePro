//! What a libSQL server answers when it refuses, as the app's errors.

use http::StatusCode;
use tablepro_core::{DriverError, LossPhase, ServerCode, ServerDiagnostics};

use crate::hrana::{RefusalBody, RefusalText, WireError};

const STREAM_EXPIRED: &str = "STREAM_EXPIRED";
const TRANSACTION_TIMEOUT: &str = "TRANSACTION_TIMEOUT";

/// An error a statement ended with.
pub(crate) fn statement_error(error: WireError) -> DriverError {
    // The server puts its own words before SQLite's.
    let message = error.message.strip_prefix("SQLite error: ").unwrap_or(&error.message);
    DriverError::reported(diagnostics(error.code.as_deref(), message))
}

/// The transaction is no longer there though no statement of it failed:
/// the server ends one that holds the write lock while another waits.
pub(crate) fn transaction_ended() -> DriverError {
    DriverError::reported(diagnostics(
        Some(TRANSACTION_TIMEOUT),
        "the server ended the transaction before its last statement",
    ))
}

/// The server broke off a result it could not write, and said why only in
/// its own log. A statement that writes has done so before its first row.
pub(crate) fn result_cut_short() -> DriverError {
    DriverError::reported(ServerDiagnostics {
        hint: Some(
            "Read that column with CAST(name AS BLOB). If the statement changes data, check whether it did.".to_owned(),
        ),
        ..diagnostics(
            None,
            "the server cut the result short, usually at a text value that is not valid UTF-8",
        )
    })
}

/// An answer that is not 200.
pub(crate) fn refused(status: StatusCode, body: &[u8]) -> DriverError {
    let refusal = refusal(body);
    let gone = refusal.code.as_deref() == Some(STREAM_EXPIRED)
        || (status == StatusCode::BAD_REQUEST && refusal.message.contains("baton"));
    if gone {
        return DriverError::ConnectionLost {
            during: LossPhase::Idle,
        };
    }
    let code = refusal.code.unwrap_or_else(|| format!("HTTP_{}", status.as_u16()));
    let message = match refusal.message.is_empty() {
        true => status.to_string(),
        false => refusal.message,
    };
    let diagnostics = diagnostics(Some(&code), &message);
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => DriverError::auth(Some(diagnostics)),
        _ => DriverError::reported(diagnostics),
    }
}

/// A statement's failure, which leaves its stream standing.
pub(crate) fn is_statement_failure(error: &DriverError) -> bool {
    matches!(error, DriverError::Server(_) | DriverError::ReadOnly(_))
}

fn refusal(body: &[u8]) -> WireError {
    let found = match serde_json::from_slice::<RefusalBody>(body) {
        Ok(RefusalBody {
            error: Some(RefusalText::Error(error)),
            ..
        }) => error,
        Ok(RefusalBody { error, message, code }) => WireError {
            message: match error {
                Some(RefusalText::Text(text)) => text,
                _ => message.unwrap_or_default(),
            },
            code,
        },
        Err(_) => WireError {
            message: String::from_utf8_lossy(body).trim().to_owned(),
            code: None,
        },
    };
    WireError {
        message: unwrapped(&found.message).to_owned(),
        ..found
    }
}

/// The server words a refused statement as
/// ``Internal Error: `...` ``, around the message that says why.
fn unwrapped(message: &str) -> &str {
    message
        .strip_prefix("Internal Error: `")
        .and_then(|inner| inner.strip_suffix('`'))
        .unwrap_or(message)
}

fn diagnostics(code: Option<&str>, message: &str) -> ServerDiagnostics {
    ServerDiagnostics::new(
        code.map(|code| ServerCode::LibSql { code: code.to_owned() }),
        message.trim(),
    )
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;

    fn message(error: &DriverError) -> (&str, Option<&ServerCode>) {
        match error {
            DriverError::Server(diagnostics)
            | DriverError::Auth {
                diagnostics: Some(diagnostics),
            } => (&diagnostics.message, diagnostics.code.as_ref()),
            other => panic!("{other:?}"),
        }
    }

    fn code(code: &str) -> ServerCode {
        ServerCode::LibSql { code: code.to_owned() }
    }

    #[test]
    fn a_statement_error_keeps_the_code_and_sqlites_words() {
        let error = statement_error(WireError {
            message: "SQLite error: no such table: t".to_owned(),
            code: Some("SQLITE_UNKNOWN".to_owned()),
        });

        assert_eq!(message(&error), ("no such table: t", Some(&code("SQLITE_UNKNOWN"))));
    }

    #[test]
    fn a_refused_statement_loses_the_wrapping_around_its_message() {
        let error = refused(
            StatusCode::INTERNAL_SERVER_ERROR,
            br#"{"error":"Internal Error: `SQL string could not be parsed: near `SELEC``"}"#,
        );

        assert_eq!(
            message(&error),
            ("SQL string could not be parsed: near `SELEC`", Some(&code("HTTP_500")))
        );
    }

    #[test]
    fn a_refused_token_is_a_failed_login() {
        let error = refused(
            StatusCode::UNAUTHORIZED,
            br#"{"error":"Authentication failed: The JWT is invalid"}"#,
        );

        assert_eq!(error.category(), ErrorCategory::Authentication);
        assert_eq!(message(&error).0, "Authentication failed: The JWT is invalid");
    }

    #[test]
    fn a_stream_the_server_let_go_is_a_lost_connection() {
        let lost = DriverError::ConnectionLost {
            during: LossPhase::Idle,
        };

        assert_eq!(refused(StatusCode::BAD_REQUEST, b"Received an invalid baton"), lost);
        assert_eq!(
            refused(
                StatusCode::BAD_REQUEST,
                br#"{"message":"The stream has expired due to inactivity","code":"STREAM_EXPIRED"}"#
            ),
            lost
        );
    }

    #[test]
    fn an_empty_answer_still_says_what_it_was() {
        assert_eq!(
            message(&refused(StatusCode::NOT_FOUND, b"")),
            ("404 Not Found", Some(&code("HTTP_404")))
        );
    }
}
