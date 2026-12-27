use async_trait::async_trait;
use secrecy::SecretString;

use crate::call_options::CallOptions;
use crate::error::DriverError;

use super::{
    Grant, GrantsOf, NewPrincipal, PrincipalInfo, PrincipalRef, PrincipalRefusal, PrincipalStatement, PrivilegeCatalog,
    PrivilegeScope,
};

type Planned = Result<Vec<PrincipalStatement>, PrincipalRefusal>;

// Users, roles and what they may do. Reads run on the connection. Changes are planned as SQL, in the order to run it,
// and nothing here runs one.
#[async_trait]
pub trait PrincipalManagement: Send + Sync {
    async fn list_principals(&self, options: CallOptions) -> Result<Vec<PrincipalInfo>, DriverError>;

    async fn fetch_privilege_catalog(&self, options: CallOptions) -> Result<PrivilegeCatalog, DriverError>;

    async fn fetch_grants(&self, principal: &PrincipalRef, options: CallOptions) -> Result<Vec<Grant>, DriverError>;

    // The scopes right below a schema or a table that privileges are granted on.
    async fn list_grantable_children(
        &self,
        scope: &PrivilegeScope,
        options: CallOptions,
    ) -> Result<Vec<PrivilegeScope>, DriverError>;

    async fn search_grantable_scopes(
        &self,
        text: &str,
        limit: u32,
        options: CallOptions,
    ) -> Result<Vec<PrivilegeScope>, DriverError>;

    async fn current_principal(&self, options: CallOptions) -> Result<Option<PrincipalRef>, DriverError>;

    // The database the principals belong to, or None where they belong to the server.
    async fn principal_database(&self, options: CallOptions) -> Result<Option<String>, DriverError>;

    async fn fetch_grant_statements(&self, of: &GrantsOf, options: CallOptions) -> Result<Vec<String>, DriverError>;

    // Whether a privilege held on `from` also covers `to` under the same name.
    fn privilege_cascades(&self, from: &PrivilegeScope, to: &PrivilegeScope) -> bool;

    fn plan_create(&self, new: &NewPrincipal) -> Planned;

    // Locks or unlocks the account and changes the roles it is a member of.
    fn plan_alter(&self, old: &PrincipalInfo, new: &PrincipalInfo) -> Planned;

    fn plan_password(&self, principal: &PrincipalRef, password: &SecretString) -> Planned;

    fn plan_drop(&self, principal: &PrincipalRef) -> Planned;

    fn plan_grant(&self, grants: &[Grant], to: &PrincipalRef) -> Planned;

    fn plan_revoke(&self, grants: &[Grant], from: &PrincipalRef) -> Planned;
}
