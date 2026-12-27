use deadpool::managed::{PoolError, TimeoutType};
use oracledb::{DbError, Error, ErrorKind};
use tablepro_core::{
    BusyReason, ConnectionWarning, DriverError, LossPhase, ReadOnlyRefusal, ServerCode, ServerDiagnostics,
    TimeoutPhase, UnsupportedFeature,
};

const CANCELLED_BY_USER: usize = 1013;
const RECURSIVE_SQL: usize = 604;

const OLDEST_SERVER: &str = "Oracle Database 11.2";

const LOST: DriverError = DriverError::ConnectionLost {
    during: LossPhase::Statement,
};

pub(crate) fn map_error(error: &Error) -> DriverError {
    match error.kind() {
        ErrorKind::DbError(error) => server_error(error, None),
        ErrorKind::DeadConnection | ErrorKind::NotConnected | ErrorKind::UnableToRecover => LOST,
        ErrorKind::StreamOperation | ErrorKind::TlsOperation | ErrorKind::OutOfData => LOST,
        // The connection is in step: only a value, or the statement's text, is beyond the crate.
        ErrorKind::UnsupportedDbType(db_type) => DriverError::Decode {
            column: format!("{db_type:?}"),
            detail: error.to_string(),
        },
        ErrorKind::ColumnTruncated(..)
        | ErrorKind::InvalidEncodedString
        | ErrorKind::InvalidEncodedVector
        | ErrorKind::InvalidOsonEncodedBytes
        | ErrorKind::NumericConversion
        | ErrorKind::UnsupportedConversion(..)
        | ErrorKind::UnsupportedOsonNodeType(..)
        | ErrorKind::UnsupportedOsonVersion(..)
        | ErrorKind::UnsupportedVectorFormat(..)
        | ErrorKind::UnsupportedVectorVersion(..) => DriverError::Decode {
            column: String::new(),
            detail: error.to_string(),
        },
        ErrorKind::MissingBindValue(..) | ErrorKind::WrongNumPositionalBinds(..) | ErrorKind::InvalidBindName(..) => {
            DriverError::Unsupported {
                feature: UnsupportedFeature::EditorCommand { command: ":name" },
            }
        }
        // An open quote or comment, found before anything was sent.
        ErrorKind::ParseError(..) => DriverError::reported(ServerDiagnostics::new(None, error.to_string())),
        _ => DriverError::Protocol(error.to_string()),
    }
}

// The statement gives the error its place, which the server counts in bytes of UTF-8.
pub(crate) fn map_statement_error(error: &Error, sql: &str) -> DriverError {
    match error.kind() {
        ErrorKind::DbError(error) => server_error(error, position(error.offset(), sql)),
        _ => map_error(error),
    }
}

pub(crate) fn map_login_error(error: &Error, database: &str) -> DriverError {
    let mapped = match error.kind() {
        ErrorKind::DbError(error) => match error.code() {
            // SYS without a role, a missing SYSDBA grant, a restricted database, no CREATE SESSION, and an account locked or its password
            // expired: typing the password again changes none of them.
            1031 | 1035 | 1045 | 28000 | 28001 | 28009 => DriverError::LoginRefused(Box::new(diagnostics(error, None))),
            1005 | 1017 | 28040 => DriverError::auth(Some(diagnostics(error, None))),
            _ => server_error(error, None),
        },
        ErrorKind::InvalidServiceName(..) | ErrorKind::InvalidSid(..) => DriverError::DatabaseNotFound {
            database: database.to_owned(),
        },
        ErrorKind::ListenerRefusedConnection(.., number) => listener_refused(*number, error.to_string()),
        kind => match beyond_the_client(kind) {
            Some(feature) => DriverError::Unsupported { feature },
            None => map_error(error),
        },
    };
    match mapped {
        DriverError::ConnectionLost { .. } => DriverError::ConnectionLost {
            during: LossPhase::Connect,
        },
        other => other,
    }
}

fn beyond_the_client(kind: &ErrorKind) -> Option<UnsupportedFeature> {
    match kind {
        ErrorKind::ServerVersionNotSupported => Some(UnsupportedFeature::MinimumVersion {
            required: OLDEST_SERVER,
        }),
        // The crate has one kind for all it leaves out, and only its text says which.
        ErrorKind::NotImplemented(what) if what.starts_with("password verifier") => {
            Some(UnsupportedFeature::PasswordVerifier)
        }
        _ => None,
    }
}

// The number is the listener's own: no handler (12516, 12519, 12520), blocked (12528) and the like.
fn listener_refused(number: usize, detail: String) -> DriverError {
    let code = u32::try_from(number).ok().filter(|number| *number != 0);
    let code = code.map(|number| ServerCode::Oracle { number });
    DriverError::LoginRefused(Box::new(ServerDiagnostics::new(code, detail)))
}

// ORA-28002 names the days left, which 23ai says as ORA-28098, and the number is in every language's text. ORA-28011 is
// for a password that has expired and has no last day.
pub(crate) fn password_expiry(warning: &str) -> Option<ConnectionWarning> {
    if warning.contains("ORA-28011") {
        return Some(ConnectionWarning::PasswordExpires { days: None });
    }
    let (_, rest) = ["ORA-28002", "ORA-28098"]
        .into_iter()
        .find_map(|code| warning.split_once(code))?;
    let digits: String = rest
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    Some(ConnectionWarning::PasswordExpires {
        days: digits.parse().ok(),
    })
}

fn server_error(error: &DbError, position: Option<u32>) -> DriverError {
    let diagnostics = diagnostics(error, position);
    match error.code() {
        code if is_cancel(code, &diagnostics.message) => DriverError::Cancelled,
        // The session or the instance is gone.
        28 | 1012 | 1033 | 1034 | 1089 | 1090 | 1092 | 2396 | 3113 | 3114 | 3135 => LOST,
        // The transaction, the database or the tablespace takes no writes.
        1456 | 16000 | 372 => DriverError::ReadOnly(ReadOnlyRefusal::server(diagnostics)),
        54 | 30006 => DriverError::Timeout {
            phase: TimeoutPhase::LockWait,
            server_cancelled: true,
        },
        // The server's session or process limit.
        18 | 20 => DriverError::Busy(BusyReason::NoFreeConnection),
        _ => DriverError::reported(diagnostics),
    }
}

// A break that lands in a query of the server's own is reported as that query's failure.
fn is_cancel(code: usize, message: &str) -> bool {
    match code {
        CANCELLED_BY_USER => true,
        RECURSIVE_SQL => message.lines().any(|line| line.starts_with("ORA-01013:")),
        _ => false,
    }
}

fn diagnostics(error: &DbError, position: Option<u32>) -> ServerDiagnostics {
    let number = u32::try_from(error.code()).unwrap_or_default();
    let message = error.to_string();
    // The crate adds a link to Oracle's error help below the server's text.
    let message = message.split("\nHelp: ").next().unwrap_or_default().trim_end();
    let prefix = format!("ORA-{number:05}: ");
    ServerDiagnostics {
        position,
        ..ServerDiagnostics::new(
            Some(ServerCode::Oracle { number }),
            message.strip_prefix(&prefix).unwrap_or(message),
        )
    }
}

// Zero is also what a server sends for an error with no place in the text.
fn position(offset: usize, sql: &str) -> Option<u32> {
    let before = sql.get(..offset).filter(|_| offset > 0)?;
    u32::try_from(before.chars().count() + 1).ok()
}

pub(crate) fn oracle_number(error: &DriverError) -> Option<u32> {
    let diagnostics = match error {
        DriverError::Server(diagnostics) | DriverError::LoginRefused(diagnostics) => diagnostics,
        _ => return None,
    };
    match diagnostics.code {
        Some(ServerCode::Oracle { number }) => Some(number),
        _ => None,
    }
}

// The profile's SESSIONS_PER_USER, the instance's sessions or processes, and a listener that has no process to give.
pub(crate) fn has_no_room_for_a_session(error: &DriverError) -> bool {
    matches!(error, DriverError::Busy(BusyReason::NoFreeConnection))
        || matches!(oracle_number(error), Some(2391 | 12516 | 12518 | 12519 | 12520))
}

// The connection is gone or out of step with the server, so it must not run anything else.
pub(crate) fn ends_connection(error: &DriverError) -> bool {
    matches!(
        error,
        DriverError::ConnectionLost { .. }
            | DriverError::Transport(_)
            | DriverError::Protocol(_)
            | DriverError::Tls { .. }
            | DriverError::CommitOutcomeUnknown { .. }
    )
}

pub(crate) fn map_pool_error(error: PoolError<DriverError>) -> DriverError {
    match error {
        PoolError::Timeout(TimeoutType::Wait) => DriverError::Busy(BusyReason::NoFreeConnection),
        PoolError::Timeout(TimeoutType::Create) => DriverError::Timeout {
            phase: TimeoutPhase::Login,
            server_cancelled: false,
        },
        PoolError::Timeout(TimeoutType::Recycle) => DriverError::Timeout {
            phase: TimeoutPhase::Probe,
            server_cancelled: false,
        },
        PoolError::Backend(error) => error,
        PoolError::Closed => DriverError::ConnectionLost {
            during: LossPhase::Idle,
        },
        other => DriverError::Protocol(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_is_placed_by_character_and_only_inside_the_statement() {
        let sql = "SELECT 'é' FROM missing";

        assert_eq!(position(17, sql), Some(17));
        assert_eq!(position(0, sql), None);
        assert_eq!(position(9, sql), None, "inside a character");
        assert_eq!(position(900, sql), None);
    }

    #[test]
    fn only_a_limit_on_sessions_leaves_the_editor_to_share_one() {
        let server = |number| {
            DriverError::reported(ServerDiagnostics::new(
                Some(ServerCode::Oracle { number }),
                "refused".to_owned(),
            ))
        };

        assert!(has_no_room_for_a_session(&server(2391)));
        assert!(has_no_room_for_a_session(&listener_refused(
            12519,
            "refused".to_owned()
        )));
        assert!(has_no_room_for_a_session(&DriverError::Busy(
            BusyReason::NoFreeConnection
        )));
        for other in [
            server(1045),
            server(942),
            listener_refused(12514, "refused".to_owned()),
            LOST,
        ] {
            assert!(!has_no_room_for_a_session(&other), "{other:?}");
        }
    }

    #[test]
    fn a_stop_inside_the_servers_own_query_is_still_a_stop() {
        let stopped =
            "Error occurred at recursive SQL level 1. Check subsequent errors.\nORA-01013: User requested cancel";
        let failed =
            "Error occurred at recursive SQL level 1. Check subsequent errors.\nORA-01031: insufficient privileges";

        assert!(is_cancel(CANCELLED_BY_USER, ""));
        assert!(is_cancel(RECURSIVE_SQL, stopped));
        assert!(!is_cancel(RECURSIVE_SQL, failed));
        assert!(!is_cancel(20001, stopped));
    }

    #[test]
    fn a_server_or_an_account_beyond_the_client_is_named() {
        let named = |kind: ErrorKind| beyond_the_client(&kind).map(|feature| feature.code());

        assert_eq!(
            named(ErrorKind::ServerVersionNotSupported),
            Some("unsupported.minimum_version")
        );
        assert_eq!(
            named(ErrorKind::NotImplemented("password verifier type 0x0".to_owned())),
            Some("unsupported.password_verifier")
        );
        assert_eq!(
            named(ErrorKind::NotImplemented("named database time zone".to_owned())),
            None
        );
    }

    #[test]
    fn a_listener_s_refusal_keeps_its_number() {
        for number in [12516, 12519, 12520, 12528] {
            let refused = listener_refused(number, "the listener refused".to_owned());
            assert_eq!(oracle_number(&refused).map(|number| number as usize), Some(number));
        }
        assert_eq!(oracle_number(&listener_refused(0, String::new())), None);
    }

    #[test]
    fn a_password_in_its_last_days_or_past_them_is_a_warning() {
        let days = |text| password_expiry(text);
        assert_eq!(
            days("ORA-28002: the password will expire within 7 days"),
            Some(ConnectionWarning::PasswordExpires { days: Some(7) })
        );
        assert_eq!(
            days(
                "ORA-28098: Profile limits PASSWORD_LIFE_TIME and PASSWORD_GRACE_TIME are not unlimited, password will \
                 expire within 7 days."
            ),
            Some(ConnectionWarning::PasswordExpires { days: Some(7) })
        );
        for expired in [
            "ORA-28011: the account will expire soon; change your password now",
            "ORA-28011: The password has expired. Change the password now.\nHelp: https://docs.oracle.com/error-help/db/ora-28011/",
        ] {
            assert_eq!(days(expired), Some(ConnectionWarning::PasswordExpires { days: None }));
        }
        assert_eq!(days("ORA-24344: success with compilation error"), None);
    }

    #[test]
    fn a_pool_with_no_free_connection_is_busy_and_not_lost() {
        assert_eq!(
            map_pool_error(PoolError::Timeout(TimeoutType::Wait)),
            DriverError::Busy(BusyReason::NoFreeConnection)
        );
        assert!(ends_connection(&map_pool_error(PoolError::Closed)));
    }
}
