mod queries;
mod statements;

pub(crate) use queries::container;

use async_trait::async_trait;
use secrecy::SecretString;
use tablepro_core::admin::{
    Grant, GrantsOf, NewPrincipal, PrincipalInfo, PrincipalManagement, PrincipalRef, PrincipalRefusal,
    PrincipalStatement, PrivilegeCatalog, PrivilegeCategory, PrivilegeDescriptor, PrivilegeScope,
};
use tablepro_core::{CallOptions, DriverError};

use crate::connection::OracleConnection;
use crate::server::Server;
use crate::session::Session;
use queries::Held;

// READ lets a login query a table without locking its rows, as SELECT can with FOR UPDATE.
const FIRST_WITH_READ: u32 = 12;

type Planned = Result<Vec<PrincipalStatement>, PrincipalRefusal>;

#[async_trait]
impl PrincipalManagement for OracleConnection {
    async fn list_principals(&self, options: CallOptions) -> Result<Vec<PrincipalInfo>, DriverError> {
        self.read(options, queries::principals).await
    }

    async fn fetch_privilege_catalog(&self, options: CallOptions) -> Result<PrivilegeCatalog, DriverError> {
        self.read(options, |session, server| {
            let system = queries::system_privilege_names(session)?;
            Ok(catalog(system, server.info.major))
        })
        .await
    }

    async fn fetch_grants(&self, principal: &PrincipalRef, options: CallOptions) -> Result<Vec<Grant>, DriverError> {
        let principal = principal.clone();
        self.read(options, move |session, _| {
            queries::grants(session, &principal, Held::OnTablesAndViews)
        })
        .await
    }

    async fn list_grantable_children(
        &self,
        scope: &PrivilegeScope,
        options: CallOptions,
    ) -> Result<Vec<PrivilegeScope>, DriverError> {
        let scope = scope.clone();
        self.read(options, move |session, server| {
            queries::children(session, server, &scope)
        })
        .await
    }

    async fn search_grantable_scopes(
        &self,
        text: &str,
        limit: u32,
        options: CallOptions,
    ) -> Result<Vec<PrivilegeScope>, DriverError> {
        let text = text.to_owned();
        self.read(options, move |session, server| {
            queries::search(session, server, &text, limit)
        })
        .await
    }

    // The login read it, and a session keeps its user.
    async fn current_principal(&self, _options: CallOptions) -> Result<Option<PrincipalRef>, DriverError> {
        Ok(Some(PrincipalRef::user(&self.server().user)))
    }

    async fn principal_database(&self, options: CallOptions) -> Result<Option<String>, DriverError> {
        self.read(options, |session, _| container(session)).await
    }

    async fn fetch_grant_statements(&self, of: &GrantsOf, options: CallOptions) -> Result<Vec<String>, DriverError> {
        let of = of.clone();
        self.read(options, move |session, server| grant_statements(session, server, &of))
            .await
    }

    // A table's privilege covers its columns. A system privilege such as SELECT ANY TABLE has a name of its own.
    fn privilege_cascades(&self, from: &PrivilegeScope, to: &PrivilegeScope) -> bool {
        matches!(from, PrivilegeScope::Table(_)) && from.contains(to)
    }

    fn plan_create(&self, new: &NewPrincipal) -> Planned {
        statements::create(new)
    }

    fn plan_alter(&self, old: &PrincipalInfo, new: &PrincipalInfo) -> Planned {
        statements::alter(old, new)
    }

    fn plan_password(&self, principal: &PrincipalRef, password: &SecretString) -> Planned {
        statements::password(principal, password)
    }

    fn plan_drop(&self, principal: &PrincipalRef) -> Planned {
        Ok(statements::drop(principal))
    }

    fn plan_grant(&self, grants: &[Grant], to: &PrincipalRef) -> Planned {
        statements::check_grants(grants, to.kind)?;
        statements::grant(grants, &to.name, self.server()).map(planned)
    }

    fn plan_revoke(&self, grants: &[Grant], from: &PrincipalRef) -> Planned {
        statements::revoke(grants, &from.name, self.server()).map(planned)
    }
}

fn planned(statements: Vec<String>) -> Vec<PrincipalStatement> {
    statements.into_iter().map(PrincipalStatement::new).collect()
}

fn grant_statements(session: &Session<'_>, server: &Server, of: &GrantsOf) -> Result<Vec<String>, DriverError> {
    let held = match of {
        GrantsOf::Principal(principal) => {
            let grants = queries::grants(session, principal, Held::OnNamedObjects)?;
            vec![(principal.name.clone(), grants)]
        }
        GrantsOf::Object(object) => {
            let relation = server.relation(object);
            queries::grants_on(session, &relation.owner, Some(&relation.name))?
        }
        GrantsOf::Schema(schema) => queries::grants_on(session, schema, None)?,
    };
    let mut written = Vec::new();
    for (grantee, grants) in held {
        written.extend(
            statements::grant(&grants, &grantee, server).map_err(|refusal| DriverError::Decode {
                column: "DBA_TAB_PRIVS privilege".to_owned(),
                detail: refusal.to_string(),
            })?,
        );
    }
    if let GrantsOf::Principal(principal) = of {
        let roles = queries::held_roles(session, principal)?;
        written.extend(statements::grant_roles(&roles.members, &principal.name));
        if !principal.is_role() {
            written.extend(statements::roles_at_login(&roles, &principal.name));
        }
    }
    Ok(written)
}

fn catalog(system: Vec<String>, major_version: u32) -> PrivilegeCatalog {
    use PrivilegeCategory::{Administration, Data, Structure};
    let named = |names: &[(&str, PrivilegeCategory)]| -> Vec<PrivilegeDescriptor> {
        names
            .iter()
            .map(|&(name, category)| PrivilegeDescriptor::new(name, category))
            .collect()
    };
    let mut table = named(&[("SELECT", Data), ("INSERT", Data), ("UPDATE", Data), ("DELETE", Data)]);
    if major_version >= FIRST_WITH_READ {
        table.push(PrivilegeDescriptor::new("READ", Data));
    }
    table.extend(named(&[
        ("ALTER", Structure),
        ("INDEX", Structure),
        ("REFERENCES", Structure),
        ("FLASHBACK", Administration),
        ("DEBUG", Administration),
    ]));
    PrivilegeCatalog {
        server: system
            .into_iter()
            .map(|name| {
                let category = system_category(&name);
                PrivilegeDescriptor { name, category }
            })
            .collect(),
        schema: Vec::new(),
        table,
        // Oracle takes only these on a column. SELECT is granted on the whole table or through a view.
        column: named(&[("INSERT", Data), ("UPDATE", Data), ("REFERENCES", Structure)]),
    }
}

fn system_category(name: &str) -> PrivilegeCategory {
    const STRUCTURE: [&str; 3] = ["CREATE ", "ALTER ", "DROP "];
    const DATA: [&str; 6] = [
        "SELECT ANY",
        "INSERT ANY",
        "UPDATE ANY",
        "DELETE ANY",
        "EXECUTE ANY",
        "READ ANY",
    ];
    let starts_with = |words: &[&str]| words.iter().any(|word| name.starts_with(word));
    match name {
        "CREATE SESSION" => PrivilegeCategory::Administration,
        _ if starts_with(&STRUCTURE) => PrivilegeCategory::Structure,
        _ if starts_with(&DATA) => PrivilegeCategory::Data,
        _ => PrivilegeCategory::Administration,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_privilege_is_sorted_by_what_it_lets_a_login_do() {
        let categories = ["CREATE SESSION", "CREATE TABLE", "SELECT ANY TABLE", "AUDIT SYSTEM"].map(system_category);

        assert_eq!(
            categories,
            [
                PrivilegeCategory::Administration,
                PrivilegeCategory::Structure,
                PrivilegeCategory::Data,
                PrivilegeCategory::Administration,
            ]
        );
    }

    #[test]
    fn read_is_offered_on_a_table_from_12_on_and_never_on_a_column() {
        let offers = |privileges: &[PrivilegeDescriptor], name: &str| privileges.iter().any(|one| one.name == name);
        let (older, current) = (catalog(Vec::new(), 11), catalog(Vec::new(), 12));

        assert!(!offers(&older.table, "READ") && offers(&current.table, "READ"));
        assert!(!offers(&current.column, "READ") && !offers(&current.column, "SELECT"));
        assert!(current.schema.is_empty());
    }
}
