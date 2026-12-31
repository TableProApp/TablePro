use std::io;

use tablepro_core::{DriverError, LossPhase, ServerDiagnostics, TimeoutPhase};

use crate::command::{CommandError, CommandSyntaxError};
use crate::protocol::{ProtocolError, ServerError};

/// An error reply as a driver error. `CLIENT_ERROR unauthenticated` is
/// the server refusing a login it has not had; every other reply keeps
/// its words.
///
/// Memcached has no structured error code in core's `ServerCode` yet, so
/// the reply's kind leads the message rather than filling a code field.
pub(crate) fn server_error(error: &ServerError) -> DriverError {
    if error.needs_authentication() {
        return DriverError::auth(Some(diagnostics(error)));
    }
    DriverError::reported(diagnostics(error))
}

fn diagnostics(error: &ServerError) -> ServerDiagnostics {
    let message = if error.message.is_empty() {
        error.kind.code().to_owned()
    } else {
        format!("{}: {}", error.kind.code(), error.message)
    };
    ServerDiagnostics::new(None, message)
}

/// A protocol failure from the phase the link was in.
pub(crate) fn protocol_error(error: ProtocolError) -> DriverError {
    match error {
        ProtocolError::Server(error) => server_error(&error),
        ProtocolError::MalformedLine(line) => DriverError::Protocol(format!("a malformed reply line: {line}")),
        ProtocolError::LineTooLong => DriverError::Protocol("a reply line past its length limit".to_owned()),
        ProtocolError::ValueTooLong => DriverError::Protocol("a value past the item size limit".to_owned()),
    }
}

/// A socket error, read as a lost link or a timeout by the phase it
/// happened in.
pub(crate) fn io_error(error: &io::Error, phase: LossPhase) -> DriverError {
    if error.kind() == io::ErrorKind::TimedOut {
        return DriverError::Timeout {
            phase: match phase {
                LossPhase::Connect => TimeoutPhase::Login,
                _ => TimeoutPhase::Statement,
            },
            server_cancelled: false,
        };
    }
    DriverError::ConnectionLost { during: phase }
}

/// A line the console cannot split into arguments, refused before it is
/// sent in the server's own words for it.
pub(crate) fn invalid_arguments(_error: CommandSyntaxError) -> DriverError {
    DriverError::server("bad command line format")
}

/// A command the console could not build, refused before it is sent.
pub(crate) fn command_error(error: CommandError) -> DriverError {
    let message = match error {
        CommandError::Empty => "enter a command".to_owned(),
        CommandError::Unknown(name) => format!("unsupported command: {name}"),
        CommandError::WrongArguments { usage } => format!("usage: {usage}"),
        CommandError::InvalidKey(key) => {
            format!("\"{key}\" is not a valid key: 1 to 250 bytes with no spaces or control characters")
        }
        CommandError::InvalidNumber(text) => format!("\"{text}\" is not a valid number here"),
    };
    DriverError::server(message)
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;
    use crate::protocol::ServerErrorKind;

    #[test]
    fn an_unauthenticated_reply_is_an_authentication_failure() {
        let error = server_error(&ServerError {
            kind: ServerErrorKind::ClientError,
            message: "unauthenticated".to_owned(),
        });

        assert_eq!(error.category(), ErrorCategory::Authentication);
    }

    #[test]
    fn another_reply_keeps_its_kind_and_words() {
        let error = server_error(&ServerError {
            kind: ServerErrorKind::ServerError,
            message: "out of memory storing object".to_owned(),
        });

        let DriverError::Server(diagnostics) = &error else {
            panic!("not a server error: {error:?}");
        };
        assert_eq!(diagnostics.message, "SERVER_ERROR: out of memory storing object");
    }

    #[test]
    fn a_bare_error_shows_its_code() {
        let error = server_error(&ServerError {
            kind: ServerErrorKind::Error,
            message: String::new(),
        });

        let DriverError::Server(diagnostics) = &error else {
            panic!("not a server error");
        };
        assert_eq!(diagnostics.message, "ERROR");
    }

    #[test]
    fn a_timeout_is_told_from_a_lost_link() {
        let timed_out = io_error(&io::Error::from(io::ErrorKind::TimedOut), LossPhase::Statement);
        assert!(matches!(timed_out, DriverError::Timeout { .. }));
        let lost = io_error(&io::Error::from(io::ErrorKind::UnexpectedEof), LossPhase::Statement);
        assert!(matches!(lost, DriverError::ConnectionLost { .. }));
    }
}
