// For an app that keeps its own library, sessions, safe mode, history and tunnels, and runs one engine on the core
// (docs/decisions/0010-macos-on-the-core.md). It takes values, never a saved row, and writes nothing to a store.
//
// `debugger` waits for the PL/SQL debugger of the Oracle driver and for `core::debug`.

mod browse;
mod catalog;
mod connect;
mod principals;
mod rows;
mod run;
mod session;
mod structure;
mod tunnel;
mod value;

pub use browse::{EngineBrowse, EngineColumnKind, EngineFilterOp, EngineFilterRule, EngineScript, EngineSort};
pub use catalog::{EngineScriptStatement, EngineTableScript};
pub use connect::{EngineOptions, connect_engine};
pub use principals::{
    EngineGrant, EngineGrantsOf, EnginePrincipal, EnginePrincipalChange, EnginePrincipalPlan, EnginePrincipalRef,
    EnginePrincipalRefusal, EnginePrincipalStatement, EnginePrivilege, EnginePrivilegeCatalog, EnginePrivilegeCategory,
    EnginePrivilegeScope, EngineRoleMembership,
};
pub use rows::{EngineCell, EngineCellEdit, EngineColumn, EngineRowChange, EngineRowRefusal, EngineRowWrite};
pub use session::EngineSession;
pub use structure::{EngineColumnDefinition, EngineIdentity, EnginePlan, EngineTableChange};
pub use value::{EngineParameter, EngineValue, EngineValueKind};
