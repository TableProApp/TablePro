//! What an administrator reads and changes on a server: its sessions and what they wait for, its users and roles, and
//! what those may do.

mod locks;
mod principals;
mod processes;

pub use locks::{LockWait, uptime_seconds};
pub use principals::{
    Grant, GrantsOf, NewPrincipal, PrincipalInfo, PrincipalKind, PrincipalManagement, PrincipalRef, PrincipalRefusal,
    PrincipalStatement, PrivilegeCatalog, PrivilegeCategory, PrivilegeDescriptor, PrivilegeScope, RoleMembership,
};
pub use processes::{
    ActivityDialect, ProcessAction, ProcessActivity, ProcessColumn, ProcessList, ProcessUnsupported, QUERY_TEXT_LIMIT,
    ServerProcess,
};
