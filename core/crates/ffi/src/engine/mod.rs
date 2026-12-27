// For an app that keeps its own library, sessions, safe mode, history and tunnels, and runs one engine on the core
// (docs/decisions/0010-macos-on-the-core.md). It takes values, never a saved row, and writes nothing to a store.

mod browse;
mod catalog;
mod catalog_details;
mod connect;
mod debug_error;
mod debug_session;
mod debugger;
mod principals;
mod row_stream;
mod rows;
mod run;
mod session;
#[cfg(test)]
#[cfg(feature = "engines")]
mod session_tests;
mod structure;
mod tunnel;
mod turns;
mod value;

pub use browse::{EngineBrowse, EngineColumnKind, EngineFilterOp, EngineFilterRule, EngineScript, EngineSort};
pub use catalog::{EngineScriptStatement, EngineTableScript};
pub use catalog_details::{
    EnginePartition, EngineRoutineSummary, EngineSchemaSummary, EngineTableColumns, EngineTableForeignKeys,
    EngineTableSummary, EngineTriggerScope, EngineTriggerSummary, EngineTriggerTarget, EngineTriggerTiming,
};
pub use connect::{EngineOptions, connect_engine};
pub use debug_error::{EngineConnectBackFailure, EngineDebugError};
pub use debug_session::{
    EngineDebugFailure, EngineDebugFrame, EngineDebugLocation, EngineDebugMechanism, EngineDebugMechanismReason,
    EngineDebugMember, EngineDebugNotice, EngineDebugResultValue, EngineDebugServerSession, EngineDebugSession,
    EngineDebugStop, EngineDebugStopOutcome, EngineDebugValue, EngineDebugVariable, EngineDebugVariableKind,
};
pub use debugger::{
    EngineDebugArgument, EngineDebugArgumentValue, EngineDebugBreakpoint, EngineDebugCommand, EngineDebugEntryPoint,
    EngineDebugOption, EngineDebugOptionRule, EngineDebugParameter, EngineDebugParameterMode, EngineDebugPlan,
    EngineDebugPreparation, EngineDebugPreparationReason, EngineDebugRequest, EngineDebugUnit, EngineDebugUnitKind,
};
pub use principals::{
    EngineGrant, EngineGrantsOf, EnginePrincipal, EnginePrincipalChange, EnginePrincipalDatabase, EnginePrincipalPlan,
    EnginePrincipalRef, EnginePrincipalRefusal, EnginePrincipalStatement, EnginePrivilege, EnginePrivilegeCatalog,
    EnginePrivilegeCategory, EnginePrivilegeScope, EngineRoleMembership,
};
pub use row_stream::{EngineRowStream, EngineStreamPart};
pub use rows::{EngineCell, EngineCellEdit, EngineColumn, EngineRowChange, EngineRowRefusal, EngineRowWrite};
pub use session::{EngineHeldState, EngineSession};
pub use structure::{
    EngineColumnDefinition, EngineColumnReorder, EngineDefaultOnNull, EngineIdentity, EngineIndex, EnginePlan,
    EngineProgramKind, EngineRelationKind, EngineTableChange,
};
pub use tunnel::{EngineForwardReply, EngineForwarder};
pub use value::{EngineParameter, EngineValue, EngineValueKind};
