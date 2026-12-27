use tablepro_core::debug::{ConnectBackFailure, DebugError, DebugPrivilege};

use crate::error::{BoxedErrorInfo, CoreError};

// Why the server did not connect back to the debugger that waits for it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineConnectBackFailure {
    // The server's network access list does not let this user connect out to the debugger.
    NotAllowedByServer,
    Unreachable { server_message: String },
    // The server does not have the package that connects back.
    NotProvided,
    TimedOut,
    NoFreePort,
    HandshakeFailed,
    NoDebuggerHost,
    // Connections came only from these addresses, and none is the server's.
    UnexpectedPeer { addresses: Vec<String> },
    PrivilegeMissing,
    Other { server_message: String },
}

// What a call to the debugger failed with. The text of a case is for the log.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum EngineDebugError {
    #[error("cancelled")]
    Cancelled,
    // The connection's own failures, as every other call of the session has them.
    #[error("{}", info.message)]
    Failed { info: BoxedErrorInfo },
    #[error("the unit {name} cannot be read")]
    UnitUnreadable { name: String },
    #[error("{name} has nothing to start from")]
    NoEntryPoints { name: String },
    // Only a new plan says what a start would run.
    #[error("{name} changed after its plan was read")]
    PlanOutdated { name: String },
    #[error("{name} did not stop at its first line, so nothing it did was kept")]
    EntryMissed { name: String },
    #[error("not a range of ports: {text}")]
    InvalidPorts { text: String },
    // `server_message` is set when it was the server that refused.
    #[error("{user:?} may not debug a session")]
    SessionPrivilegeMissing {
        user: Option<String>,
        server_message: Option<String>,
    },
    #[error("{user} may not debug {schema}.{name}")]
    UnitPrivilegeMissing {
        schema: String,
        name: String,
        user: String,
        server_message: Option<String>,
    },
    #[error("the server refused to start the debugger: {server_message}")]
    StartRefused { number: u32, server_message: String },
    #[error("the server did not connect back: {failure:?}")]
    ConnectBack { failure: EngineConnectBackFailure },
    #[error("the debug session is not paused")]
    NotPaused,
    #[error("the debug session has ended")]
    Ended,
    // NULL or the default still can be passed.
    #[error("{name} takes no text as {type_name}")]
    ArgumentTakesNoText { name: String, type_name: String },
    #[error("{text} is no {type_name} for {name}")]
    ArgumentInvalid {
        name: String,
        type_name: String,
        text: String,
    },
    #[error("no value of {type_name} can be passed for {name}")]
    ArgumentUndeclarable { name: String, type_name: String },
    // Left at their defaults, these parameters make the call match another overload too.
    #[error("the call matches another overload of {subprogram}")]
    AmbiguousDefaults {
        subprogram: String,
        parameters: Vec<String>,
    },
    #[error("the call matches more than one overload of {subprogram}")]
    AmbiguousCall { subprogram: String },
    #[error("the unit's source cannot be read")]
    SourceUnavailable,
    #[error("the server's debugger refused the request with {number}")]
    DebuggerRefused { number: u16 },
    #[error("the server's debugger stopped answering")]
    DebuggerSilent,
    #[error("the server's debugger sent what cannot be read")]
    UnreadableReply,
}

impl From<CoreError> for EngineDebugError {
    fn from(error: CoreError) -> Self {
        match error {
            CoreError::Cancelled => Self::Cancelled,
            CoreError::Failed { info } => Self::Failed { info },
        }
    }
}

impl From<DebugError> for EngineDebugError {
    fn from(error: DebugError) -> Self {
        match error {
            DebugError::Driver(error) => CoreError::from(error).into(),
            DebugError::UnitUnreadable { name } => Self::UnitUnreadable { name },
            DebugError::NoEntryPoints { name } => Self::NoEntryPoints { name },
            DebugError::PlanOutdated { name } => Self::PlanOutdated { name },
            DebugError::EntryMissed { name } => Self::EntryMissed { name },
            DebugError::InvalidPorts { text } => Self::InvalidPorts { text },
            DebugError::PrivilegeMissing {
                privilege: DebugPrivilege::ConnectSession { user },
                message,
            } => Self::SessionPrivilegeMissing {
                user,
                server_message: message,
            },
            DebugError::PrivilegeMissing {
                privilege: DebugPrivilege::OnUnit { schema, name, user },
                message,
            } => Self::UnitPrivilegeMissing {
                schema,
                name,
                user,
                server_message: message,
            },
            DebugError::StartRefused { number, message } => Self::StartRefused {
                number,
                server_message: message,
            },
            DebugError::ConnectBack(failure) => Self::ConnectBack {
                failure: failure.into(),
            },
            DebugError::NotPaused => Self::NotPaused,
            DebugError::Ended => Self::Ended,
            DebugError::ArgumentTakesNoText { name, type_name } => Self::ArgumentTakesNoText { name, type_name },
            DebugError::ArgumentInvalid { name, type_name, text } => Self::ArgumentInvalid { name, type_name, text },
            DebugError::ArgumentUndeclarable { name, type_name } => Self::ArgumentUndeclarable { name, type_name },
            DebugError::AmbiguousDefaults { subprogram, parameters } => {
                Self::AmbiguousDefaults { subprogram, parameters }
            }
            DebugError::AmbiguousCall { subprogram } => Self::AmbiguousCall { subprogram },
            DebugError::SourceUnavailable => Self::SourceUnavailable,
            DebugError::DebuggerRefused { number } => Self::DebuggerRefused { number },
            DebugError::DebuggerSilent => Self::DebuggerSilent,
            DebugError::MalformedReply | DebugError::UnreadableAnswer => Self::UnreadableReply,
            other => CoreError::failed(other.code(), other.to_string()).into(),
        }
    }
}

impl From<ConnectBackFailure> for EngineConnectBackFailure {
    fn from(failure: ConnectBackFailure) -> Self {
        match failure {
            ConnectBackFailure::NotAllowedByServer => Self::NotAllowedByServer,
            ConnectBackFailure::Unreachable { message } => Self::Unreachable {
                server_message: message,
            },
            ConnectBackFailure::NotProvided => Self::NotProvided,
            ConnectBackFailure::TimedOut => Self::TimedOut,
            ConnectBackFailure::NoFreePort => Self::NoFreePort,
            ConnectBackFailure::HandshakeFailed => Self::HandshakeFailed,
            ConnectBackFailure::NoDebuggerHost => Self::NoDebuggerHost,
            ConnectBackFailure::UnexpectedPeer { addresses } => Self::UnexpectedPeer { addresses },
            ConnectBackFailure::PrivilegeMissing => Self::PrivilegeMissing,
            ConnectBackFailure::Other { message } => Self::Other {
                server_message: message,
            },
        }
    }
}
