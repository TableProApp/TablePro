use std::collections::{BTreeMap, BTreeSet};

use tablepro_core::admin::{Grant, PrincipalInfo, PrincipalRef, PrivilegeScope, RoleMembership};
use tablepro_core::meta::TableRef;
use tablepro_core::{DriverError, Value};

use crate::catalog::{Cells, dictionary_sql};
use crate::encode::{Bind, text};
use crate::errors::oracle_number;
use crate::server::Server;
use crate::session::Session;

// What a login without a right on a view gets: no right at all, another right than reading, and the latter on 23ai.
const VIEW_NOT_READABLE: [u32; 3] = [942, 1031, 41900];

const OWNED_BY: &str = "p.{owner} = :1";
const ONE_OBJECT: &str = "p.{owner} = :1 AND p.table_name = :2";
const TABLES_AND_VIEWS: &str = "'TABLE', 'VIEW'";
// What the statement `GRANT ... ON owner.name` can name. A directory, an edition or a user takes a word of its own.
const NAMED_OBJECTS: &str = "'TABLE', 'VIEW', 'MATERIALIZED VIEW', 'SEQUENCE', 'PROCEDURE', 'FUNCTION', 'PACKAGE', \
    'TYPE', 'OPERATOR', 'INDEXTYPE', 'LIBRARY'";

// The DBA_ views need SELECT_CATALOG_ROLE or SELECT ANY DICTIONARY. The others show what the login can see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Access {
    Dba,
    Session,
}

const DBA_PROBE: &str = "SELECT 1 FROM sys.dba_users WHERE 1 = 0 \
    UNION ALL SELECT 1 FROM sys.dba_roles WHERE 1 = 0 \
    UNION ALL SELECT 1 FROM sys.dba_role_privs WHERE 1 = 0 \
    UNION ALL SELECT 1 FROM sys.dba_sys_privs WHERE 1 = 0 \
    UNION ALL SELECT 1 FROM sys.dba_tab_privs WHERE 1 = 0 \
    UNION ALL SELECT 1 FROM sys.dba_col_privs WHERE 1 = 0 \
    UNION ALL SELECT 1 FROM sys.dba_objects WHERE 1 = 0";

impl Access {
    // A login may be granted one of the views and not the others.
    pub(super) fn read(session: &Session<'_>) -> Result<Self, DriverError> {
        match session.rows(DBA_PROBE, &[]) {
            Ok(_) => Ok(Self::Dba),
            Err(error) if is_not_readable(&error) => Ok(Self::Session),
            Err(error) => Err(error),
        }
    }

    // Oracle's own accounts are left out. Its roles stay, since CONNECT, RESOURCE and DBA are what gets granted.
    fn users_sql(self) -> &'static str {
        match self {
            Self::Dba => {
                "SELECT d.username, d.account_status FROM sys.dba_users d JOIN {users} u ON u.username = d.username \
                 WHERE u.oracle_maintained = 'N' ORDER BY d.username"
            }
            Self::Session => "SELECT username, NULL FROM {users} WHERE oracle_maintained = 'N' ORDER BY username",
        }
    }

    fn roles_sql(self) -> &'static str {
        match self {
            Self::Dba => "SELECT role FROM sys.dba_roles ORDER BY role",
            Self::Session => {
                "SELECT granted_role FROM sys.user_role_privs \
                 UNION SELECT granted_role FROM sys.role_role_privs \
                 UNION SELECT role FROM sys.role_role_privs ORDER BY 1"
            }
        }
    }

    fn memberships_sql(self) -> &'static str {
        match self {
            Self::Dba => "SELECT grantee, granted_role, admin_option, default_role FROM sys.dba_role_privs",
            Self::Session => {
                "SELECT username AS grantee, granted_role, admin_option, default_role FROM sys.user_role_privs \
                 WHERE username <> 'PUBLIC' \
                 UNION ALL SELECT role, granted_role, admin_option, 'YES' FROM sys.role_role_privs"
            }
        }
    }

    fn system_privileges_sql(self) -> &'static str {
        match self {
            Self::Dba => {
                "SELECT DISTINCT privilege, admin_option FROM sys.dba_sys_privs WHERE grantee = :1 ORDER BY privilege"
            }
            Self::Session => {
                "SELECT privilege, admin_option FROM sys.user_sys_privs WHERE username = :1 \
                 UNION SELECT privilege, admin_option FROM sys.role_sys_privs WHERE role = :1 ORDER BY 1"
            }
        }
    }

    // `kinds` keeps out what the statement or the caller has no place for. A package's EXECUTE would show as a table's.
    fn object_privileges_sql(self, condition: &str, kinds: &str) -> String {
        self.named(&format!(
            "SELECT DISTINCT p.grantee, p.{{owner}}, p.table_name, p.privilege, p.grantable \
             FROM sys.{{view}}_tab_privs p WHERE {condition} AND EXISTS ( \
                 SELECT 1 FROM sys.{{view}}_objects o WHERE o.owner = p.{{owner}} AND o.object_name = p.table_name \
                 AND o.object_type IN ({kinds})) \
             ORDER BY 2, 3, 1, 4"
        ))
    }

    fn column_privileges_sql(self, condition: &str) -> String {
        self.named(&format!(
            "SELECT DISTINCT p.grantee, p.{{owner}}, p.table_name, p.privilege, p.grantable, p.column_name \
             FROM sys.{{view}}_col_privs p WHERE {condition} ORDER BY 2, 3, 1, 6, 4"
        ))
    }

    fn named(self, sql: &str) -> String {
        let (view, owner) = match self {
            Self::Dba => ("dba", "owner"),
            Self::Session => ("all", "table_schema"),
        };
        sql.replace("{view}", view).replace("{owner}", owner)
    }
}

fn is_not_readable(error: &DriverError) -> bool {
    oracle_number(error).is_some_and(|number| VIEW_NOT_READABLE.contains(&number))
}

pub(super) fn principals(session: &Session<'_>, server: &Server) -> Result<Vec<PrincipalInfo>, DriverError> {
    let access = Access::read(session)?;
    let users = session.rows(&dictionary_sql(access.users_sql(), server.info.major), &[])?;
    let roles: BTreeSet<String> = names(session, access.roles_sql(), &[], "DBA_ROLES")?
        .into_iter()
        .collect();
    let mut members = Memberships::default();
    for row in session.rows(access.memberships_sql(), &[])? {
        let cells = Cells::new(&row, "DBA_ROLE_PRIVS");
        let role = cells.required_text(1)?;
        if roles.contains(&role) {
            members.add(cells.required_text(0)?, role, cells.yes(2));
        }
    }
    let mut listed = Vec::with_capacity(users.len() + roles.len());
    for row in &users {
        let cells = Cells::new(row, "DBA_USERS");
        let name = cells.required_text(0)?;
        listed.push(PrincipalInfo {
            can_login: !is_locked(cells.text(1).as_deref()),
            member_of: members.take(&name),
            principal: PrincipalRef::user(name),
        });
    }
    listed.extend(roles.into_iter().map(|name| PrincipalInfo {
        can_login: false,
        member_of: members.take(&name),
        principal: PrincipalRef::role(name),
    }));
    Ok(listed)
}

// LOCKED, LOCKED(TIMED) or EXPIRED & LOCKED. ALL_USERS has no status.
fn is_locked(status: Option<&str>) -> bool {
    status.is_some_and(|status| status.contains("LOCKED"))
}

#[derive(Default)]
struct Memberships(BTreeMap<String, BTreeMap<String, bool>>);

impl Memberships {
    fn add(&mut self, member: String, role: String, admin_option: bool) {
        *self.0.entry(member).or_default().entry(role).or_default() |= admin_option;
    }

    fn take(&mut self, member: &str) -> Vec<RoleMembership> {
        self.0
            .remove(member)
            .unwrap_or_default()
            .into_iter()
            .map(|(role, admin_option)| RoleMembership { role, admin_option })
            .collect()
    }
}

// SYSDBA and the like are granted through the password file and never appear in DBA_SYS_PRIVS.
const SYSTEM_PRIVILEGES_SQL: &str = "SELECT name FROM sys.system_privilege_map \
    WHERE name NOT IN ('SYSDBA', 'SYSOPER', 'SYSASM', 'SYSBACKUP', 'SYSDG', 'SYSKM', 'SYSRAC') ORDER BY name";

pub(super) fn system_privilege_names(session: &Session<'_>) -> Result<Vec<String>, DriverError> {
    names(session, SYSTEM_PRIVILEGES_SQL, &[], "SYSTEM_PRIVILEGE_MAP")
}

// A person edits the privileges on tables and views. An export has those on every object a GRANT can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Held {
    OnTablesAndViews,
    OnNamedObjects,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct HeldRoles {
    pub(super) members: Vec<RoleMembership>,
    // Which of them a login has from the start.
    pub(super) at_login: BTreeSet<String>,
}

pub(super) fn held_roles(session: &Session<'_>, principal: &PrincipalRef) -> Result<HeldRoles, DriverError> {
    let access = Access::read(session)?;
    let sql = format!("SELECT * FROM ({}) WHERE grantee = :1", access.memberships_sql());
    let mut members = Memberships::default();
    let mut at_login = BTreeSet::new();
    for row in session.rows(&sql, &[text(&principal.name)])? {
        let cells = Cells::new(&row, "DBA_ROLE_PRIVS");
        let role = cells.required_text(1)?;
        if cells.yes(3) {
            at_login.insert(role.clone());
        }
        members.add(cells.required_text(0)?, role, cells.yes(2));
    }
    Ok(HeldRoles {
        members: members.take(&principal.name),
        at_login,
    })
}

pub(super) fn grants(session: &Session<'_>, principal: &PrincipalRef, held: Held) -> Result<Vec<Grant>, DriverError> {
    const GRANTEE: &str = "p.grantee = :1";
    let kinds = match held {
        Held::OnTablesAndViews => TABLES_AND_VIEWS,
        Held::OnNamedObjects => NAMED_OBJECTS,
    };
    let access = Access::read(session)?;
    let name = [text(&principal.name)];
    let mut grants = session
        .rows(access.system_privileges_sql(), &name)?
        .iter()
        .map(|row| {
            let cells = Cells::new(row, "DBA_SYS_PRIVS");
            Ok(Grant {
                privilege: cells.required_text(0)?,
                scope: PrivilegeScope::Server,
                grantable: cells.yes(1),
            })
        })
        .collect::<Result<Vec<_>, DriverError>>()?;
    let objects = session.rows(&access.object_privileges_sql(GRANTEE, kinds), &name)?;
    let columns = session.rows(&access.column_privileges_sql(GRANTEE), &name)?;
    for row in objects.iter().chain(&columns) {
        grants.push(ObjectGrant::read(row)?.grant);
    }
    Ok(grants)
}

// Who holds what on an object, or on every object of a schema: object by object, each grantee's together.
pub(super) fn grants_on(
    session: &Session<'_>,
    owner: &str,
    object: Option<&str>,
) -> Result<Vec<(String, Vec<Grant>)>, DriverError> {
    let access = Access::read(session)?;
    let condition = if object.is_some() { ONE_OBJECT } else { OWNED_BY };
    let binds: Vec<_> = std::iter::once(owner).chain(object).map(text).collect();
    let objects = session.rows(&access.object_privileges_sql(condition, NAMED_OBJECTS), &binds)?;
    let columns = session.rows(&access.column_privileges_sql(condition), &binds)?;
    let mut held: BTreeMap<(String, String), Vec<Grant>> = BTreeMap::new();
    for row in objects.iter().chain(&columns) {
        let read = ObjectGrant::read(row)?;
        held.entry((read.object, read.grantee)).or_default().push(read.grant);
    }
    Ok(held
        .into_iter()
        .map(|((_, grantee), grants)| (grantee, grants))
        .collect())
}

struct ObjectGrant {
    grantee: String,
    object: String,
    grant: Grant,
}

impl ObjectGrant {
    // A row of a column's grants has the column at the end.
    fn read(row: &[Value]) -> Result<Self, DriverError> {
        let cells = Cells::new(row, "DBA_TAB_PRIVS");
        let object = cells.required_text(2)?;
        let table = TableRef::new(Some(cells.required_text(1)?), object.clone());
        Ok(Self {
            grantee: cells.required_text(0)?,
            object,
            grant: Grant {
                privilege: cells.required_text(3)?,
                scope: match cells.text(5) {
                    Some(column) => PrivilegeScope::Column { table, column },
                    None => PrivilegeScope::Table(table),
                },
                grantable: cells.yes(4),
            },
        })
    }
}

const OBJECTS_SQL: &str = "SELECT table_name FROM sys.all_tables WHERE owner = :1 \
    UNION SELECT view_name FROM sys.all_views WHERE owner = :1 ORDER BY 1";

const COLUMNS_SQL: &str = "SELECT column_name FROM sys.all_tab_columns WHERE owner = :1 AND table_name = :2 \
    ORDER BY column_id";

pub(super) fn children(
    session: &Session<'_>,
    server: &Server,
    scope: &PrivilegeScope,
) -> Result<Vec<PrivilegeScope>, DriverError> {
    match scope {
        PrivilegeScope::Schema(owner) => {
            let names = names(session, OBJECTS_SQL, &[text(owner)], "ALL_TABLES")?;
            Ok(names.into_iter().map(|name| table_scope(owner, name)).collect())
        }
        PrivilegeScope::Table(table) => {
            let relation = server.relation(table);
            let binds = [text(&relation.owner), text(&relation.name)];
            let columns = names(session, COLUMNS_SQL, &binds, "ALL_TAB_COLUMNS")?;
            let table = TableRef::new(Some(relation.owner), relation.name);
            Ok(columns
                .into_iter()
                .map(|column| PrivilegeScope::Column {
                    table: table.clone(),
                    column,
                })
                .collect())
        }
        PrivilegeScope::Server | PrivilegeScope::Column { .. } => Ok(Vec::new()),
    }
}

// ROWNUM, since 11.2 has no FETCH FIRST.
fn search_sql(limit: u32) -> String {
    format!(
        "SELECT owner, object_name FROM ( \
             SELECT DISTINCT o.owner, o.object_name FROM sys.all_objects o \
             WHERE o.object_type IN ({TABLES_AND_VIEWS}) \
             AND UPPER(o.object_name) LIKE UPPER(:1) ESCAPE '\\' \
             AND o.owner IN (SELECT username FROM {{users}} WHERE oracle_maintained = 'N') \
             ORDER BY o.owner, o.object_name \
         ) WHERE ROWNUM <= {}",
        limit.max(1)
    )
}

fn search_pattern(query: &str) -> String {
    let escaped = query.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    format!("%{escaped}%")
}

pub(super) fn search(
    session: &Session<'_>,
    server: &Server,
    query: &str,
    limit: u32,
) -> Result<Vec<PrivilegeScope>, DriverError> {
    session
        .rows(
            &dictionary_sql(&search_sql(limit), server.info.major),
            &[text(&search_pattern(query))],
        )?
        .iter()
        .map(|row| {
            let cells = Cells::new(row, "ALL_OBJECTS");
            Ok(table_scope(&cells.required_text(0)?, cells.required_text(1)?))
        })
        .collect()
}

fn table_scope(owner: &str, name: String) -> PrivilegeScope {
    PrivilegeScope::Table(TableRef::new(Some(owner.to_owned()), name))
}

// Users and roles of a container database belong to one of its databases.
pub(crate) fn container(session: &Session<'_>) -> Result<Option<String>, DriverError> {
    let sql = dictionary_sql("SELECT {container} FROM sys.dual", session.version()?.major);
    let rows = session.rows(&sql, &[])?;
    Ok(rows.first().and_then(|row| Cells::new(row, "USERENV").text(0)))
}

fn names(session: &Session<'_>, sql: &str, binds: &[Bind], view: &'static str) -> Result<Vec<String>, DriverError> {
    session
        .rows(sql, binds)?
        .iter()
        .map(|row| Cells::new(row, view).required_text(0))
        .collect()
}

#[cfg(test)]
mod tests {
    use tablepro_core::{ServerCode, ServerDiagnostics};

    use super::*;

    fn refused(number: u32) -> DriverError {
        DriverError::reported(ServerDiagnostics::new(
            Some(ServerCode::Oracle { number }),
            String::new(),
        ))
    }

    #[test]
    fn a_view_the_login_cannot_read_is_told_from_another_failure() {
        for number in [942, 1031, 41900] {
            assert!(is_not_readable(&refused(number)), "{number}");
        }
        assert!(!is_not_readable(&refused(1555)));
        assert!(!is_not_readable(&DriverError::Cancelled));
    }

    #[test]
    fn a_login_without_the_dba_views_reads_the_ones_every_login_can() {
        for access in [Access::Dba, Access::Session] {
            let all = [
                access.users_sql().to_owned(),
                access.roles_sql().to_owned(),
                access.memberships_sql().to_owned(),
                access.system_privileges_sql().to_owned(),
                access.object_privileges_sql(OWNED_BY, TABLES_AND_VIEWS),
                access.column_privileges_sql(ONE_OBJECT),
            ];
            for sql in all {
                assert_eq!(sql.contains("sys.dba_"), access == Access::Dba, "{sql}");
                assert!(!sql.contains("{owner}") && !sql.contains("{view}"), "{sql}");
            }
        }
        let sql = Access::Session.object_privileges_sql(ONE_OBJECT, TABLES_AND_VIEWS);
        assert!(sql.contains("p.table_schema = :1 AND p.table_name = :2"), "{sql}");
    }

    #[test]
    fn a_search_takes_the_text_as_it_is_typed_and_at_least_one_row() {
        assert_eq!(search_pattern("emp_%\\"), "%emp\\_\\%\\\\%");
        assert!(search_sql(0).ends_with("ROWNUM <= 1"));
    }

    #[test]
    fn the_status_of_an_account_says_whether_it_is_locked() {
        let locked =
            ["OPEN", "EXPIRED", "EXPIRED & LOCKED", "LOCKED(TIMED)", "LOCKED"].map(|status| is_locked(Some(status)));

        assert_eq!(locked, [false, false, true, true, true]);
        assert!(!is_locked(None));
    }

    #[test]
    fn a_role_granted_twice_keeps_the_admin_option() {
        let mut members = Memberships::default();
        members.add("SCOTT".to_owned(), "DBA".to_owned(), true);
        members.add("SCOTT".to_owned(), "DBA".to_owned(), false);
        members.add("SCOTT".to_owned(), "CONNECT".to_owned(), false);

        assert_eq!(
            members.take("SCOTT"),
            [RoleMembership::new("CONNECT"), RoleMembership::with_admin_option("DBA")]
        );
        assert_eq!(members.take("OTHER"), []);
    }

    #[test]
    fn a_grant_on_a_column_and_on_its_table_are_read_apart() {
        let cells =
            |texts: &[&str]| -> Vec<Value> { texts.iter().map(|text| Value::Text((*text).to_owned())).collect() };
        let employees = TableRef::new(Some("HR".to_owned()), "EMPLOYEES");

        let table = ObjectGrant::read(&cells(&["SCOTT", "HR", "EMPLOYEES", "SELECT", "NO"])).expect("a grant");
        let column =
            ObjectGrant::read(&cells(&["SCOTT", "HR", "EMPLOYEES", "UPDATE", "YES", "SALARY"])).expect("a grant");

        assert_eq!(
            table.grant,
            Grant::new("SELECT", PrivilegeScope::Table(employees.clone()))
        );
        assert_eq!(
            column.grant,
            Grant::new(
                "UPDATE",
                PrivilegeScope::Column {
                    table: employees,
                    column: "SALARY".to_owned(),
                }
            )
            .grantable()
        );
    }
}
