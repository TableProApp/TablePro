use async_trait::async_trait;

use super::{
    DebugBreakpoint, DebugCommand, DebugError, DebugFrame, DebugMechanism, DebugNotice, DebugStop, DebugStopOutcome,
    DebugVariable,
};

// The caller never overlaps two calls, except `stop` and `next_notice`. A call that `stop` overlaps ends promptly: a step
// returns `Finished` or `Failed`, never `Paused`, and a read fails with `Ended`. A step whose future is dropped ends the
// session as `stop` does, and so does dropping the session.
#[async_trait]
pub trait DebugSession: Send + Sync {
    fn mechanism(&self) -> DebugMechanism;

    fn supported_commands(&self) -> &'static [DebugCommand];

    // None once the session has ended and every notice is read.
    async fn next_notice(&self) -> Option<DebugNotice>;

    // Starts the routine and waits for its first line. Called once.
    async fn first_stop(&self) -> Result<DebugStop, DebugError>;

    async fn perform(&self, command: DebugCommand) -> Result<DebugStop, DebugError>;

    async fn source(&self, unit_identity: &str) -> Result<String, DebugError>;

    async fn stack(&self) -> Result<Vec<DebugFrame>, DebugError>;

    async fn variables(&self, frame_level: u32) -> Result<Vec<DebugVariable>, DebugError>;

    // Where the server placed it, which may be a later line, or none when the unit has no code from that line on.
    async fn set_breakpoint(&self, breakpoint: &DebugBreakpoint) -> Result<Option<DebugBreakpoint>, DebugError>;

    async fn remove_breakpoint(&self, breakpoint: &DebugBreakpoint) -> Result<(), DebugError>;

    // Ends the routine in any state and rolls its open transaction back. Returns within 3 seconds.
    async fn stop(&self) -> DebugStopOutcome;
}
