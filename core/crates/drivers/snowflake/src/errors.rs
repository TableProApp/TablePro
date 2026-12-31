//! What Snowflake answers when it refuses, as the app's errors.
//!
//! The REST API carries a SQLSTATE and a message. The SQLSTATE is what
//! tells a missing table apart from a bad token, so it becomes the error
//! code; the message is passed through.

use http::StatusCode;
use tablepro_core::{DriverError, ServerCode, ServerDiagnostics};

use crate::rest::ErrorResponse;

/// An answer whose status is not 200 or 202.
pub(crate) fn refused(status: StatusCode, body: &[u8]) -> DriverError {
    let parsed: ErrorResponse = serde_json::from_slice(body).unwrap_or_default();
    let message = parsed
        .message
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| status.to_string());
    let diagnostics = diagnostics(parsed.sql_state.as_deref(), &message, parsed.code.as_deref());
    match is_auth(Some(status), parsed.sql_state.as_deref()) {
        true => DriverError::auth(Some(diagnostics)),
        false => DriverError::reported(diagnostics),
    }
}

/// Whether a failure is the token being refused. Snowflake answers 401
/// or 403, or a SQLSTATE in the invalid-authorization (28) or
/// connection (08) classes.
fn is_auth(status: Option<StatusCode>, sql_state: Option<&str>) -> bool {
    if matches!(status, Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)) {
        return true;
    }
    matches!(sql_state, Some(state) if state.starts_with("28") || state == "08001")
}

fn diagnostics(sql_state: Option<&str>, message: &str, code: Option<&str>) -> ServerDiagnostics {
    // The SQLSTATE is the stable code the app acts on. Snowflake's own
    // numeric `code` (such as 002003) is kept in the message's tail where
    // there is no SQLSTATE, so nothing that tells errors apart is lost.
    let server_code = sql_state
        .filter(|state| !state.is_empty() && *state != "00000")
        .map(|state| ServerCode::SqlState(state.to_owned()));
    let message = match (server_code.is_none(), code) {
        (true, Some(code)) if !code.is_empty() => format!("{message} (Snowflake {code})"),
        _ => message.to_owned(),
    };
    ServerDiagnostics::new(server_code, message.trim())
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;

    #[test]
    fn a_missing_object_keeps_its_sqlstate() {
        let error = refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            br#"{"code":"002003","message":"Object 'T' does not exist","sqlState":"42S02"}"#,
        );
        let DriverError::Server(diagnostics) = &error else {
            panic!("got {error:?}");
        };
        assert_eq!(diagnostics.code, Some(ServerCode::SqlState("42S02".to_owned())));
        assert_eq!(diagnostics.message, "Object 'T' does not exist");
    }

    #[test]
    fn a_refused_token_is_a_failed_login() {
        let error = refused(StatusCode::UNAUTHORIZED, br#"{"message":"invalid token"}"#);
        assert_eq!(error.category(), ErrorCategory::Authentication);

        let by_state = refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            br#"{"message":"Incorrect username or password","sqlState":"28000"}"#,
        );
        assert_eq!(by_state.category(), ErrorCategory::Authentication);
    }

    #[test]
    fn a_numeric_code_without_a_sqlstate_stays_in_the_message() {
        let error = refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            br#"{"code":"000606","message":"No active warehouse selected"}"#,
        );
        let DriverError::Server(diagnostics) = &error else {
            panic!("got {error:?}");
        };
        assert_eq!(diagnostics.code, None);
        assert!(
            diagnostics.message.contains("Snowflake 000606"),
            "{}",
            diagnostics.message
        );
    }

    #[test]
    fn an_empty_body_still_says_what_the_status_was() {
        let error = refused(StatusCode::BAD_GATEWAY, b"");
        let DriverError::Server(diagnostics) = &error else {
            panic!("got {error:?}");
        };
        assert!(diagnostics.message.contains("502"), "{}", diagnostics.message);
    }
}
