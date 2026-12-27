//! Running a stored routine under the server's own debugger.
//!
//! The types say what happened and carry the names, numbers and server messages. The apps word them.

mod connect_back_failure;
mod debug_error;
mod debug_notice;
mod debug_plan;
mod debug_request;
mod debug_session;
mod debug_stop;
mod debug_unit;
mod debug_variable;
mod routine_debugger;

pub use connect_back_failure::ConnectBackFailure;
pub use debug_error::{DebugError, DebugPrivilege};
pub use debug_notice::{DebugMechanism, DebugNotice, MechanismReason};
pub use debug_plan::{
    DebugEntryPoint, DebugOption, DebugOptionKind, DebugOptionRule, DebugParameter, DebugParameterMode, DebugPlan,
    DebugPreparation, DebugPreparationReason,
};
pub use debug_request::{DebugArgument, DebugArgumentValue, DebugRequest};
pub use debug_session::DebugSession;
pub use debug_stop::{DebugCommand, DebugFailure, DebugResultValue, DebugServerSession, DebugStop, DebugStopOutcome};
pub use debug_unit::{DebugBreakpoint, DebugLocation, DebugTarget, DebugUnit, DebugUnitKind};
pub use debug_variable::{DebugFrame, DebugMember, DebugValue, DebugVariable, DebugVariableKind};
pub use routine_debugger::RoutineDebugger;
