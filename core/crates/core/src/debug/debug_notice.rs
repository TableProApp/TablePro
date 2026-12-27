use super::{ConnectBackFailure, DebugUnit};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DebugMechanism {
    // A second session drives the first through the server.
    ServerSessions,
    // The server connects back to a port of this computer.
    ConnectBack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MechanismReason {
    Chosen,
    NoDebuggerHost,
}

// What a person should read in the debugger's output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugNotice {
    ConnectedBack {
        host: String,
        port: u16,
    },
    FellBack {
        failure: ConnectBackFailure,
        host: String,
        port: Option<u16>,
    },
    UsingServerSessions {
        reason: MechanismReason,
    },
    BreakpointHasNoCode {
        unit: DebugUnit,
        line: u32,
    },
    BreakpointMoved {
        unit: DebugUnit,
        from: u32,
        to: u32,
    },
    ServerOutput {
        text: String,
    },
}
