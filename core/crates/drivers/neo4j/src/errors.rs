use tablepro_core::{DriverError, LossPhase, ServerDiagnostics, TimeoutPhase};

/// How a Neo4j status code (the `Neo.<kind>.<category>.<title>` string a
/// Bolt FAILURE carries) maps to a `DriverError`.
///
/// The status string is kept in the message. A `ServerCode::Neo4j { status }`
/// variant in the core would let it survive as a typed code the way every
/// other engine's does; adding one is a prerequisite (see the crate doc).
pub(crate) fn from_status(status: &str, message: &str) -> DriverError {
    let diagnostics = diagnostics(status, message);
    match classify(status) {
        StatusClass::Unauthorized => DriverError::auth(Some(diagnostics)),
        StatusClass::Forbidden => DriverError::LoginRefused(Box::new(diagnostics)),
        StatusClass::Other => DriverError::reported(diagnostics),
    }
}

enum StatusClass {
    Unauthorized,
    Forbidden,
    Other,
}

fn classify(status: &str) -> StatusClass {
    match status {
        "Neo.ClientError.Security.Unauthorized" | "Neo.ClientError.Security.AuthenticationRateLimit" => {
            StatusClass::Unauthorized
        }
        // A login the server turns away for a reason the password cannot
        // change: a user that may not log in, a host rule, an expired
        // credential it will not take again here.
        "Neo.ClientError.Security.Forbidden" | "Neo.ClientError.Security.CredentialsExpired" => StatusClass::Forbidden,
        _ => StatusClass::Other,
    }
}

fn diagnostics(status: &str, message: &str) -> ServerDiagnostics {
    let message = match message.trim() {
        "" => status.to_owned(),
        message => message.to_owned(),
    };
    // code stays None until the core has a `ServerCode::Neo4j`; the status
    // is prepended so it is not lost from the sentence the app shows.
    ServerDiagnostics::new(None, format!("{status}: {message}"))
}

/// A failure neo4rs reported, from the phase the link was in. The real
/// match on `neo4rs::Error` lands with the connection code; this is the
/// shape it maps into.
pub(crate) fn connection_lost(phase: LossPhase) -> DriverError {
    DriverError::ConnectionLost { during: phase }
}

pub(crate) fn timed_out(phase: LossPhase, server_cancelled: bool) -> DriverError {
    DriverError::Timeout {
        phase: match phase {
            LossPhase::Connect => TimeoutPhase::Login,
            _ => TimeoutPhase::Statement,
        },
        server_cancelled,
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;

    #[test]
    fn a_refused_login_is_an_authentication_failure() {
        let error = from_status(
            "Neo.ClientError.Security.Unauthorized",
            "The client is unauthorized due to authentication failure.",
        );

        assert_eq!(error.category(), ErrorCategory::Authentication);
    }

    #[test]
    fn a_forbidden_user_cannot_retry_the_password() {
        let error = from_status("Neo.ClientError.Security.Forbidden", "permission denied");

        assert!(matches!(error, DriverError::LoginRefused(_)), "{error:?}");
    }

    #[test]
    fn any_other_status_keeps_its_words() {
        let DriverError::Server(diagnostics) = from_status(
            "Neo.ClientError.Statement.SyntaxError",
            "Invalid input 'X': expected a Cypher query",
        ) else {
            panic!("a server error");
        };

        assert!(
            diagnostics
                .message
                .starts_with("Neo.ClientError.Statement.SyntaxError: ")
        );
        assert!(diagnostics.code.is_none(), "no ServerCode::Neo4j yet");
    }

    #[test]
    fn a_status_without_words_shows_the_status() {
        let DriverError::Server(diagnostics) = from_status("Neo.TransientError.Transaction.Terminated", "") else {
            panic!("a server error");
        };

        assert_eq!(
            diagnostics.message,
            "Neo.TransientError.Transaction.Terminated: Neo.TransientError.Transaction.Terminated"
        );
    }
}
