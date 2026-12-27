use std::sync::Arc;

use secrecy::SecretString;
use tablepro_core::Connection;
use tablepro_core::admin::{
    Grant, GrantsOf, NewPrincipal, PrincipalInfo, PrincipalKind, PrincipalManagement, PrincipalRef, PrincipalRefusal,
    PrincipalStatement, PrivilegeCatalog, PrivilegeCategory, PrivilegeDescriptor, PrivilegeScope, RoleMembership,
};

use super::session::EngineSession;
use crate::cancel_token::CancelToken;
use crate::catalog::TableName;
use crate::error::CoreError;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EnginePrincipalRef {
    // As the server stores it, case included.
    pub name: String,
    pub is_role: bool,
}

// None in both where users and roles belong to the server.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EnginePrincipalDatabase {
    // Where the lists and grants are read.
    pub listed: Option<String>,
    // Where a statement in the person's session changes them.
    pub changed: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineRoleMembership {
    pub role: String,
    // Whether a member may give the role to others.
    #[uniffi(default = false)]
    pub admin_option: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EnginePrincipal {
    pub principal: EnginePrincipalRef,
    // False for a role and for a locked user.
    pub can_login: bool,
    pub member_of: Vec<EngineRoleMembership>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EnginePrivilegeScope {
    Server,
    Schema { name: String },
    Table { name: TableName },
    Column { of: TableName, name: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineGrant {
    pub privilege: String,
    pub scope: EnginePrivilegeScope,
    // Whether the holder may give it to others.
    pub grantable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EnginePrivilegeCategory {
    Data,
    Structure,
    Administration,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EnginePrivilege {
    pub name: String,
    pub category: EnginePrivilegeCategory,
}

// What can be granted at each scope.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EnginePrivilegeCatalog {
    pub server: Vec<EnginePrivilege>,
    pub schema: Vec<EnginePrivilege>,
    pub table: Vec<EnginePrivilege>,
    pub column: Vec<EnginePrivilege>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineGrantsOf {
    Principal { principal: EnginePrincipalRef },
    Object { object: TableName },
    Schema { name: String },
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum EnginePrincipalChange {
    // A user needs a password. A role takes none.
    Create {
        principal: EnginePrincipalRef,
        password: Option<SecretString>,
        member_of: Vec<EngineRoleMembership>,
    },
    // Locks or unlocks the account and changes its roles. A role in both keeps its admin option when both say the same.
    Alter {
        from: EnginePrincipal,
        to: EnginePrincipal,
    },
    SetPassword {
        principal: EnginePrincipalRef,
        password: SecretString,
    },
    Drop {
        principal: EnginePrincipalRef,
    },
    Grant {
        grants: Vec<EngineGrant>,
        to: EnginePrincipalRef,
    },
    Revoke {
        grants: Vec<EngineGrant>,
        from: EnginePrincipalRef,
    },
}

#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct EnginePrincipalStatement {
    pub sql: String,
    // Then it goes in no history and no log.
    pub holds_password: bool,
}

// The statements to run in order, none where nothing changed, or why the change can't be written.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EnginePrincipalPlan {
    pub statements: Vec<EnginePrincipalStatement>,
    pub refusal: Option<EnginePrincipalRefusal>,
}

// `code` starts with `principal.`. `subject` is the character, the privilege or the schema it is about.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EnginePrincipalRefusal {
    pub code: String,
    pub subject: Option<String>,
    pub column: Option<String>,
}

#[uniffi::export]
impl EngineSession {
    pub fn manages_principals(&self) -> bool {
        self.shared.connection.principals().is_some()
    }

    // Users, then roles, without the server's own.
    pub async fn principals(&self, cancel: Option<Arc<CancelToken>>) -> Result<Vec<EnginePrincipal>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let listed = management(&*connection)?.list_principals(options).await?;
            Ok(listed.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn privilege_catalog(
        &self,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<EnginePrivilegeCatalog, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            Ok(management(&*connection)?.fetch_privilege_catalog(options).await?.into())
        })
        .await
    }

    pub async fn grants(
        &self,
        principal: EnginePrincipalRef,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<EngineGrant>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let grants = management(&*connection)?
                .fetch_grants(&principal.into(), options)
                .await?;
            Ok(grants.into_iter().map(Into::into).collect())
        })
        .await
    }

    // The tables and views of a schema, or the columns of a table.
    pub async fn grantable_children(
        &self,
        scope: EnginePrivilegeScope,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<EnginePrivilegeScope>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let children = management(&*connection)?
                .list_grantable_children(&scope.into(), options)
                .await?;
            Ok(children.into_iter().map(Into::into).collect())
        })
        .await
    }

    // Tables and views whose name holds the text, in any case.
    pub async fn search_grantable_scopes(
        &self,
        text: String,
        limit: u32,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<EnginePrivilegeScope>, CoreError> {
        self.on_catalog(cancel, move |connection, options| async move {
            let found = management(&*connection)?
                .search_grantable_scopes(&text, limit, options)
                .await?;
            Ok(found.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn current_principal(
        &self,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Option<EnginePrincipalRef>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            Ok(management(&*connection)?
                .current_principal(options)
                .await?
                .map(Into::into))
        })
        .await
    }

    pub async fn principal_database(
        &self,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<EnginePrincipalDatabase, CoreError> {
        let read = |connection: Arc<dyn Connection>, options| async move {
            Ok(management(&*connection)?.principal_database(options).await?)
        };
        let listed = self.on_catalog(cancel.clone(), read).await?;
        // Only what the person ran in their session moves it.
        let changed = match (&listed, self.shared.opened_editor()) {
            (Some(_), Some(_)) => {
                self.on_editor(cancel, |editor, options| async move {
                    Ok(editor.principal_database(options).await?)
                })
                .await?
            }
            _ => None,
        };
        Ok(EnginePrincipalDatabase {
            changed: changed.or_else(|| listed.clone()),
            listed,
        })
    }

    // The GRANT statements an export writes.
    pub async fn grant_statements(
        &self,
        of: EngineGrantsOf,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<String>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            Ok(management(&*connection)?
                .fetch_grant_statements(&of.into(), options)
                .await?)
        })
        .await
    }

    // Whether a privilege held on `from` covers `to` too, under the same name.
    pub fn privilege_cascades(&self, from: EnginePrivilegeScope, to: EnginePrivilegeScope) -> bool {
        self.shared
            .connection
            .principals()
            .is_some_and(|principals| principals.privilege_cascades(&from.into(), &to.into()))
    }

    pub fn plan_principal_change(&self, change: EnginePrincipalChange) -> Result<EnginePrincipalPlan, CoreError> {
        let principals = management(&*self.shared.connection)?;
        let grants = |grants: Vec<EngineGrant>| grants.into_iter().map(Grant::from).collect::<Vec<_>>();
        let planned = match change {
            EnginePrincipalChange::Create {
                principal,
                password,
                member_of,
            } => principals.plan_create(&NewPrincipal {
                principal: principal.into(),
                password,
                member_of: member_of.into_iter().map(Into::into).collect(),
            }),
            EnginePrincipalChange::Alter { from, to } => principals.plan_alter(&from.into(), &to.into()),
            EnginePrincipalChange::SetPassword { principal, password } => {
                principals.plan_password(&principal.into(), &password)
            }
            EnginePrincipalChange::Drop { principal } => principals.plan_drop(&principal.into()),
            EnginePrincipalChange::Grant { grants: given, to } => principals.plan_grant(&grants(given), &to.into()),
            EnginePrincipalChange::Revoke { grants: taken, from } => {
                principals.plan_revoke(&grants(taken), &from.into())
            }
        };
        Ok(match planned {
            Ok(statements) => EnginePrincipalPlan {
                statements: statements.into_iter().map(Into::into).collect(),
                refusal: None,
            },
            Err(refusal) => EnginePrincipalPlan {
                statements: Vec::new(),
                refusal: Some((&refusal).into()),
            },
        })
    }
}

fn management(connection: &dyn Connection) -> Result<&dyn PrincipalManagement, CoreError> {
    connection.principals().ok_or_else(|| {
        CoreError::failed(
            "engine.no_principal_management",
            "the engine manages no users, roles or grants",
        )
    })
}

impl std::fmt::Debug for EnginePrincipalStatement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sql = if self.holds_password {
            "with a password"
        } else {
            &self.sql
        };
        f.debug_tuple("EnginePrincipalStatement").field(&sql).finish()
    }
}

impl From<PrincipalStatement> for EnginePrincipalStatement {
    fn from(statement: PrincipalStatement) -> Self {
        Self {
            holds_password: statement.holds_password(),
            sql: statement.into_sql(),
        }
    }
}

impl From<&PrincipalRefusal> for EnginePrincipalRefusal {
    fn from(refusal: &PrincipalRefusal) -> Self {
        let (subject, column) = match refusal {
            PrincipalRefusal::PasswordCharacter { character } => (Some(character.to_string()), None),
            PrincipalRefusal::ColumnRevoke { privilege, column } => (Some(privilege.clone()), Some(column.clone())),
            PrincipalRefusal::SchemaScope { schema } => (Some(schema.clone()), None),
            PrincipalRefusal::RolePrivilege { privilege }
            | PrincipalRefusal::RoleGrantOption { privilege }
            | PrincipalRefusal::PrivilegeName { privilege } => (Some(privilege.clone()), None),
            _ => (None, None),
        };
        Self {
            code: refusal.code().to_owned(),
            subject,
            column,
        }
    }
}

impl From<EnginePrincipalRef> for PrincipalRef {
    fn from(principal: EnginePrincipalRef) -> Self {
        match principal.is_role {
            true => Self::role(principal.name),
            false => Self::user(principal.name),
        }
    }
}

impl From<PrincipalRef> for EnginePrincipalRef {
    fn from(principal: PrincipalRef) -> Self {
        Self {
            is_role: principal.kind == PrincipalKind::Role,
            name: principal.name,
        }
    }
}

impl From<EngineRoleMembership> for RoleMembership {
    fn from(membership: EngineRoleMembership) -> Self {
        Self {
            role: membership.role,
            admin_option: membership.admin_option,
        }
    }
}

impl From<RoleMembership> for EngineRoleMembership {
    fn from(membership: RoleMembership) -> Self {
        Self {
            role: membership.role,
            admin_option: membership.admin_option,
        }
    }
}

impl From<EnginePrincipal> for PrincipalInfo {
    fn from(principal: EnginePrincipal) -> Self {
        Self {
            principal: principal.principal.into(),
            can_login: principal.can_login,
            member_of: principal.member_of.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<PrincipalInfo> for EnginePrincipal {
    fn from(principal: PrincipalInfo) -> Self {
        Self {
            principal: principal.principal.into(),
            can_login: principal.can_login,
            member_of: principal.member_of.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<EnginePrivilegeScope> for PrivilegeScope {
    fn from(scope: EnginePrivilegeScope) -> Self {
        match scope {
            EnginePrivilegeScope::Server => Self::Server,
            EnginePrivilegeScope::Schema { name } => Self::Schema(name),
            EnginePrivilegeScope::Table { name } => Self::Table(name.into()),
            EnginePrivilegeScope::Column { of, name } => Self::Column {
                table: of.into(),
                column: name,
            },
        }
    }
}

impl From<PrivilegeScope> for EnginePrivilegeScope {
    fn from(scope: PrivilegeScope) -> Self {
        match scope {
            PrivilegeScope::Server => Self::Server,
            PrivilegeScope::Schema(name) => Self::Schema { name },
            PrivilegeScope::Table(table) => Self::Table { name: table.into() },
            PrivilegeScope::Column { table, column } => Self::Column {
                of: table.into(),
                name: column,
            },
        }
    }
}

impl From<EngineGrant> for Grant {
    fn from(grant: EngineGrant) -> Self {
        Self {
            privilege: grant.privilege,
            scope: grant.scope.into(),
            grantable: grant.grantable,
        }
    }
}

impl From<Grant> for EngineGrant {
    fn from(grant: Grant) -> Self {
        Self {
            privilege: grant.privilege,
            scope: grant.scope.into(),
            grantable: grant.grantable,
        }
    }
}

impl From<PrivilegeCatalog> for EnginePrivilegeCatalog {
    fn from(catalog: PrivilegeCatalog) -> Self {
        let listed = |privileges: Vec<PrivilegeDescriptor>| privileges.into_iter().map(Into::into).collect();
        Self {
            server: listed(catalog.server),
            schema: listed(catalog.schema),
            table: listed(catalog.table),
            column: listed(catalog.column),
        }
    }
}

impl From<PrivilegeDescriptor> for EnginePrivilege {
    fn from(privilege: PrivilegeDescriptor) -> Self {
        Self {
            name: privilege.name,
            category: match privilege.category {
                PrivilegeCategory::Data => EnginePrivilegeCategory::Data,
                PrivilegeCategory::Structure => EnginePrivilegeCategory::Structure,
                PrivilegeCategory::Administration => EnginePrivilegeCategory::Administration,
            },
        }
    }
}

impl From<EngineGrantsOf> for GrantsOf {
    fn from(of: EngineGrantsOf) -> Self {
        match of {
            EngineGrantsOf::Principal { principal } => Self::Principal(principal.into()),
            EngineGrantsOf::Object { object } => Self::Object(object.into()),
            EngineGrantsOf::Schema { name } => Self::Schema(name),
        }
    }
}
