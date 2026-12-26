use async_trait::async_trait;
use tablepro_core::debug::{
    DebugCommand, DebugError, DebugFrame, DebugMechanism, DebugStop, DebugStopOutcome, DebugVariable,
};

use super::notices::Notices;
use super::unit::Unit;

// One way to debug a routine. `RoutineSession` turns it into the core's session.
#[async_trait]
pub(super) trait Engine: Send + Sync {
    fn mechanism(&self) -> DebugMechanism;
    fn supported_commands(&self) -> &'static [DebugCommand];
    fn notices(&self) -> &Notices;
    // True once nothing is left to stop.
    fn has_ended(&self) -> bool;

    async fn first_stop(&self) -> Result<DebugStop, DebugError>;
    async fn perform(&self, command: DebugCommand) -> Result<DebugStop, DebugError>;
    async fn source(&self, unit: &Unit) -> Result<String, DebugError>;
    async fn stack(&self) -> Result<Vec<DebugFrame>, DebugError>;
    async fn variables(&self, level: u32) -> Result<Vec<DebugVariable>, DebugError>;
    // The line the breakpoint landed on, or none when the unit has no code from there on.
    async fn set_breakpoint(&self, unit: &Unit, line: u32) -> Result<Option<u32>, DebugError>;
    async fn remove_breakpoint(&self, unit: &Unit, line: u32) -> Result<(), DebugError>;
    async fn stop(&self) -> DebugStopOutcome;
}
