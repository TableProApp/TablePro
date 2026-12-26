//! What an administrator reads and changes on a server: its sessions, its users and roles, and what those may do.

mod principals;
mod processes;

pub use principals::{
    Grant, GrantsOf, NewPrincipal, PrincipalInfo, PrincipalKind, PrincipalManagement, PrincipalRef, PrincipalRefusal,
    PrincipalStatement, PrivilegeCatalog, PrivilegeCategory, PrivilegeDescriptor, PrivilegeScope, RoleMembership,
};
pub use processes::{
    ActivityDialect, ProcessAction, ProcessActivity, ProcessColumn, ProcessList, ProcessUnsupported, QUERY_TEXT_LIMIT,
    ServerProcess,
};
