use super::DebugLocation;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DebugCommand {
    Continue,
    StepOver,
    StepInto,
    StepOut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugStop {
    Paused(DebugLocation),
    // The function's result first, then each output parameter whose value reads as text.
    Finished(Vec<DebugResultValue>),
    Failed(DebugFailure),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugResultValue {
    pub name: String,
    pub type_name: String,
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugFailure {
    // The routine raised, and its changes are rolled back. The server's own message.
    RoutineFailed { message: String },
    Stopped,
    StillRunning { session: Option<DebugServerSession> },
    ConnectionLost { message: Option<String> },
}

impl DebugFailure {
    pub fn code(&self) -> &'static str {
        match self {
            Self::RoutineFailed { .. } => "debug.routine_failed",
            Self::Stopped => "debug.stopped",
            Self::StillRunning { .. } => "debug.still_running",
            Self::ConnectionLost { .. } => "debug.connection_lost",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugStopOutcome {
    // The routine's call ended and its uncommitted work rolls back. The server may take seconds more to free the locks.
    Ended,
    // Nothing confirmed the end in time. The session may still run and hold locks.
    Unconfirmed { session: Option<DebugServerSession> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugServerSession {
    pub id: i64,
    pub serial: Option<i64>,
    pub instance: Option<i64>,
    // What a user with the right to do so can run to end it.
    pub end_statement: Option<String>,
}
