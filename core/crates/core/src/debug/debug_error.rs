use thiserror::Error;

use super::ConnectBackFailure;
use crate::DriverError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugPrivilege {
    ConnectSession { user: Option<String> },
    OnUnit { schema: String, name: String, user: String },
}

// The text of a case is for the log. The apps word each one from its fields.
#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum DebugError {
    #[error("the unit {name} cannot be read")]
    UnitUnreadable { name: String },
    #[error("{name} has nothing to start from")]
    NoEntryPoints { name: String },
    // The unit is not the one the plan describes any more, so only a new plan says what a start would run.
    #[error("{name} changed after its plan was read")]
    PlanOutdated { name: String },
    // The routine is held at its first line or its work is not kept.
    #[error("{name} did not stop at its first line, so nothing it did was kept")]
    EntryMissed { name: String },
    #[error("not a range of ports: {text}")]
    InvalidPorts { text: String },
    // `message` is the server's, when it was the server that refused.
    #[error("a debugging privilege is missing: {privilege:?}")]
    PrivilegeMissing {
        privilege: DebugPrivilege,
        message: Option<String>,
    },
    #[error("the server refused to start the debugger: {message}")]
    StartRefused { number: u32, message: String },
    #[error("the server did not connect back: {0:?}")]
    ConnectBack(ConnectBackFailure),
    #[error("the debug session is not paused")]
    NotPaused,
    #[error("the debug session has ended")]
    Ended,
    // Text cannot become a value of this type. NULL or the default still can be passed.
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
    // The connection the debugger ran on is closed with it.
    #[error("the server's debugger sent what cannot be read")]
    MalformedReply,
    #[error("the server answered the debugger with what cannot be read")]
    UnreadableAnswer,
    #[error(transparent)]
    Driver(#[from] DriverError),
}

impl DebugError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnitUnreadable { .. } => "debug.unit_unreadable",
            Self::NoEntryPoints { .. } => "debug.no_entry_points",
            Self::PlanOutdated { .. } => "debug.plan_outdated",
            Self::EntryMissed { .. } => "debug.entry_missed",
            Self::InvalidPorts { .. } => "debug.invalid_ports",
            Self::PrivilegeMissing { privilege, .. } => match privilege {
                DebugPrivilege::ConnectSession { .. } => "debug.privilege_connect_session",
                DebugPrivilege::OnUnit { .. } => "debug.privilege_on_unit",
            },
            Self::StartRefused { .. } => "debug.start_refused",
            Self::ConnectBack(failure) => failure.code(),
            Self::NotPaused => "debug.not_paused",
            Self::Ended => "debug.ended",
            Self::ArgumentTakesNoText { .. } => "debug.argument_takes_no_text",
            Self::ArgumentInvalid { .. } => "debug.argument_invalid",
            Self::ArgumentUndeclarable { .. } => "debug.argument_undeclarable",
            Self::AmbiguousDefaults { .. } => "debug.ambiguous_defaults",
            Self::AmbiguousCall { .. } => "debug.ambiguous_call",
            Self::SourceUnavailable => "debug.source_unavailable",
            Self::DebuggerRefused { .. } => "debug.debugger_refused",
            Self::DebuggerSilent => "debug.debugger_silent",
            Self::MalformedReply => "debug.malformed_reply",
            Self::UnreadableAnswer => "debug.unreadable_answer",
            Self::Driver(_) => "debug.driver",
        }
    }
}
