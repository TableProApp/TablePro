// Why the server did not connect back to the debugger that waits for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectBackFailure {
    // The server's network access list does not let this user connect out to the debugger.
    NotAllowedByServer,
    Unreachable { message: String },
    // The server does not have the package that connects back.
    NotProvided,
    TimedOut,
    NoFreePort,
    HandshakeFailed,
    NoDebuggerHost,
    // Connections came only from these addresses, and none is the server's.
    UnexpectedPeer { addresses: Vec<String> },
    PrivilegeMissing,
    Other { message: String },
}

impl ConnectBackFailure {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotAllowedByServer => "debug.connect_back_not_allowed",
            Self::Unreachable { .. } => "debug.connect_back_unreachable",
            Self::NotProvided => "debug.connect_back_not_provided",
            Self::TimedOut => "debug.connect_back_timed_out",
            Self::NoFreePort => "debug.connect_back_no_free_port",
            Self::HandshakeFailed => "debug.connect_back_handshake_failed",
            Self::NoDebuggerHost => "debug.connect_back_no_debugger_host",
            Self::UnexpectedPeer { .. } => "debug.connect_back_unexpected_peer",
            Self::PrivilegeMissing => "debug.connect_back_privilege_missing",
            Self::Other { .. } => "debug.connect_back_failed",
        }
    }
}
