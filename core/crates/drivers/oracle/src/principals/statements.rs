use std::collections::{BTreeMap, HashMap};

use secrecy::{ExposeSecret, SecretString};
use tablepro_core::admin::{
    Grant, NewPrincipal, PrincipalInfo, PrincipalKind, PrincipalRef, PrincipalRefusal, PrincipalStatement,
    PrivilegeScope, RoleMembership,
};

use super::queries::HeldRoles;
use crate::dialect::quote;
use crate::server::{Relation, Server};

type Planned = Result<Vec<PrincipalStatement>, PrincipalRefusal>;

pub(super) fn create(new: &NewPrincipal) -> Planned {
    let name = quote(&new.principal.name);
    let created = match (new.principal.kind, &new.password) {
        (PrincipalKind::User, Some(password)) => {
            PrincipalStatement::with_password(format!("CREATE USER {name} {}", identified_by(password)?))
        }
        (PrincipalKind::User, None) => return Err(PrincipalRefusal::PasswordRequired),
        (PrincipalKind::Role, Some(_)) => return Err(PrincipalRefusal::RolePassword),
        (PrincipalKind::Role, None) => PrincipalStatement::new(format!("CREATE ROLE {name}")),
    };
    let roles = grant_roles(&new.member_of, &new.principal.name);
    Ok(std::iter::once(created)
        .chain(roles.into_iter().map(PrincipalStatement::new))
        .collect())
}

pub(super) fn alter(old: &PrincipalInfo, new: &PrincipalInfo) -> Planned {
    if old.principal != new.principal {
        return Err(PrincipalRefusal::Rename);
    }
    let name = quote(&old.principal.name);
    let mut statements = Vec::new();
    if old.can_login != new.can_login {
        if old.principal.is_role() {
            return Err(PrincipalRefusal::RoleLogin);
        }
        let state = if new.can_login { "UNLOCK" } else { "LOCK" };
        statements.push(PrincipalStatement::new(format!("ALTER USER {name} ACCOUNT {state}")));
    }
    let (before, after) = (by_role(&old.member_of), by_role(&new.member_of));
    // Only a revoke takes the admin option away, and it takes the role with it.
    let revoked = before
        .iter()
        .filter(|&(role, &admin)| after.get(role).is_none_or(|&kept| admin && !kept));
    statements.extend(revoked.map(|(role, _)| PrincipalStatement::new(format!("REVOKE {} FROM {name}", quote(role)))));
    let granted = after.iter().filter(|&(role, admin)| before.get(role) != Some(admin));
    statements.extend(granted.map(|(role, &admin)| PrincipalStatement::new(grant_role(role, admin, &name))));
    Ok(statements)
}

pub(super) fn password(principal: &PrincipalRef, password: &SecretString) -> Planned {
    if principal.is_role() {
        return Err(PrincipalRefusal::RolePassword);
    }
    let name = quote(&principal.name);
    Ok(vec![PrincipalStatement::with_password(format!(
        "ALTER USER {name} {}",
        identified_by(password)?
    ))])
}

// No CASCADE: a user who owns objects fails with ORA-01922 instead of losing them.
pub(super) fn drop(principal: &PrincipalRef) -> Vec<PrincipalStatement> {
    let kind = match principal.kind {
        PrincipalKind::User => "USER",
        PrincipalKind::Role => "ROLE",
    };
    vec![PrincipalStatement::new(format!(
        "DROP {kind} {}",
        quote(&principal.name)
    ))]
}

// What Oracle grants to a user and never to a role. 11.2 answers success, and records only the first.
const ONLY_USERS_HOLD: [&str; 3] = ["UNLIMITED TABLESPACE", "INDEX", "REFERENCES"];

pub(super) fn check_grants(grants: &[Grant], to: PrincipalKind) -> Result<(), PrincipalRefusal> {
    if to == PrincipalKind::User {
        return Ok(());
    }
    for grant in grants {
        let privilege = privilege_name(&grant.privilege)?;
        if ONLY_USERS_HOLD.contains(&privilege.as_str()) {
            return Err(PrincipalRefusal::RolePrivilege { privilege });
        }
        if grant.grantable && grant.scope != PrivilegeScope::Server {
            return Err(PrincipalRefusal::RoleGrantOption { privilege });
        }
    }
    Ok(())
}

pub(super) fn grant(grants: &[Grant], to: &str, server: &Server) -> Result<Vec<String>, PrincipalRefusal> {
    let grantee = quote(to);
    Ok(grouped(grants, server)?
        .iter()
        .flat_map(|group| group.clauses().into_iter().map(|clause| (clause, group.option())))
        .map(|(clause, option)| format!("GRANT {clause} TO {grantee}{option}"))
        .collect())
}

pub(super) fn revoke(grants: &[Grant], from: &str, server: &Server) -> Result<Vec<String>, PrincipalRefusal> {
    // Oracle revokes a column's privilege only from the whole table (ORA-01750), which would hit every other column too.
    let whole = grants
        .iter()
        .map(|grant| match &grant.scope {
            PrivilegeScope::Column { column, .. } => Err(PrincipalRefusal::ColumnRevoke {
                privilege: grant.privilege.clone(),
                column: column.clone(),
            }),
            scope => Ok(Grant::new(grant.privilege.clone(), scope.clone())),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let grantee = quote(from);
    Ok(grouped(&whole, server)?
        .iter()
        .flat_map(Group::clauses)
        .map(|clause| format!("REVOKE {clause} FROM {grantee}"))
        .collect())
}

pub(super) fn grant_roles(roles: &[RoleMembership], to: &str) -> Vec<String> {
    let grantee = quote(to);
    by_role(roles)
        .into_iter()
        .map(|(role, admin)| grant_role(role, admin, &grantee))
        .collect()
}

// A new user has every role it is granted from its login on. `None` where this one has too.
pub(super) fn roles_at_login(roles: &HeldRoles, user: &str) -> Option<String> {
    let is_active = |member: &RoleMembership| roles.at_login.contains(&member.role);
    if roles.members.iter().all(is_active) {
        return None;
    }
    let named: Vec<String> = roles.at_login.iter().map(|role| quote(role)).collect();
    let active = match named.is_empty() {
        true => "NONE".to_owned(),
        false => named.join(", "),
    };
    Some(format!("ALTER USER {} DEFAULT ROLE {active}", quote(user)))
}

fn grant_role(role: &str, admin_option: bool, grantee: &str) -> String {
    let option = if admin_option { " WITH ADMIN OPTION" } else { "" };
    format!("GRANT {} TO {grantee}{option}", quote(role))
}

fn by_role(members: &[RoleMembership]) -> BTreeMap<&str, bool> {
    members
        .iter()
        .map(|member| (member.role.as_str(), member.admin_option))
        .collect()
}

// The password is a quoted identifier, which cannot hold a double quote.
fn identified_by(password: &SecretString) -> Result<String, PrincipalRefusal> {
    match password.expose_secret() {
        "" => Err(PrincipalRefusal::PasswordRequired),
        text if text.contains('"') => Err(PrincipalRefusal::PasswordCharacter { character: '"' }),
        text => Ok(format!("IDENTIFIED BY \"{text}\"")),
    }
}

// The privileges one statement names: on one object or on the server, with the option or without.
struct Group {
    object: Option<(String, String)>,
    grantable: bool,
    whole: Vec<String>,
    columns: BTreeMap<String, Vec<String>>,
}

impl Group {
    fn option(&self) -> &'static str {
        match (self.grantable, &self.object) {
            (false, _) => "",
            (true, None) => " WITH ADMIN OPTION",
            (true, Some(_)) => " WITH GRANT OPTION",
        }
    }

    // Oracle refuses a privilege on the object and on a column of it in one statement (ORA-01711).
    fn clauses(&self) -> Vec<String> {
        let (repeated, apart): (Vec<_>, Vec<_>) = self
            .columns
            .iter()
            .partition(|(privilege, _)| self.whole.contains(privilege));
        let on = match &self.object {
            Some((owner, name)) => format!(" ON {}.{}", quote(owner), quote(name)),
            None => String::new(),
        };
        let on_columns = |(privilege, columns): (&String, &Vec<String>)| {
            let names: Vec<String> = columns.iter().map(|column| quote(column)).collect();
            format!("{privilege} ({})", names.join(", "))
        };
        let first: Vec<String> = self
            .whole
            .iter()
            .cloned()
            .chain(apart.into_iter().map(on_columns))
            .collect();
        let second: Vec<String> = repeated.into_iter().map(on_columns).collect();
        [first, second]
            .into_iter()
            .filter(|parts| !parts.is_empty())
            .map(|parts| format!("{}{on}", parts.join(", ")))
            .collect()
    }
}

fn grouped(grants: &[Grant], server: &Server) -> Result<Vec<Group>, PrincipalRefusal> {
    let mut groups: Vec<Group> = Vec::new();
    let mut places: HashMap<(Option<(String, String)>, bool), usize> = HashMap::new();
    for grant in grants {
        let privilege = privilege_name(&grant.privilege)?;
        let (table, column) = match &grant.scope {
            PrivilegeScope::Server => (None, None),
            PrivilegeScope::Schema(schema) => {
                return Err(PrincipalRefusal::SchemaScope { schema: schema.clone() });
            }
            PrivilegeScope::Table(table) => (Some(table), None),
            PrivilegeScope::Column { table, column } => (Some(table), Some(column)),
        };
        let object = table.map(|table| {
            let Relation { owner, name } = server.relation(table);
            (owner, name)
        });
        let place = *places.entry((object.clone(), grant.grantable)).or_insert_with(|| {
            groups.push(Group {
                object,
                grantable: grant.grantable,
                whole: Vec::new(),
                columns: BTreeMap::new(),
            });
            groups.len() - 1
        });
        let Some(group) = groups.get_mut(place) else { continue };
        let (names, name) = match column {
            Some(column) => (group.columns.entry(privilege).or_default(), column.clone()),
            None => (&mut group.whole, privilege),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(groups)
}

// A privilege goes into the statement as words, so nothing else may.
pub(super) fn privilege_name(raw: &str) -> Result<String, PrincipalRefusal> {
    let name = raw.to_ascii_uppercase();
    let is_word = |character: char| character.is_ascii_uppercase() || matches!(character, ' ' | '_');
    match !name.is_empty() && name.chars().all(is_word) {
        true => Ok(name),
        false => Err(PrincipalRefusal::PrivilegeName {
            privilege: raw.to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::ServerInfo;
    use tablepro_core::meta::TableRef;

    use super::*;

    fn server() -> Server {
        Server {
            info: ServerInfo::new("Oracle Database", "", 19, 0, 0),
            schema: "HR".to_owned(),
            user: "HR".to_owned(),
            names_identity_sequences: true,
            characters: crate::server::CharacterSet::Utf8,
        }
    }

    fn texts(planned: Planned) -> Result<Vec<String>, PrincipalRefusal> {
        planned.map(|statements| statements.into_iter().map(PrincipalStatement::into_sql).collect())
    }

    fn new_user(password: Option<&str>, member_of: Vec<RoleMembership>) -> NewPrincipal {
        NewPrincipal {
            principal: PrincipalRef::user("SCOTT"),
            password: password.map(SecretString::from),
            member_of,
        }
    }

    fn info(principal: PrincipalRef, can_login: bool, member_of: Vec<RoleMembership>) -> PrincipalInfo {
        PrincipalInfo {
            principal,
            can_login,
            member_of,
        }
    }

    #[test]
    fn a_role_that_waits_to_be_turned_on_is_said_to() {
        let held = |at_login: &[&str]| HeldRoles {
            members: ["A", "b", "C"]
                .map(|role| RoleMembership {
                    role: role.to_owned(),
                    admin_option: false,
                })
                .to_vec(),
            at_login: at_login.iter().map(|role| (*role).to_owned()).collect(),
        };

        assert_eq!(roles_at_login(&held(&["A", "b", "C"]), "SCOTT"), None);
        assert_eq!(roles_at_login(&HeldRoles::default(), "SCOTT"), None);
        assert_eq!(
            roles_at_login(&held(&["b", "A"]), "SCOTT").as_deref(),
            Some("ALTER USER \"SCOTT\" DEFAULT ROLE \"A\", \"b\"")
        );
        assert_eq!(
            roles_at_login(&held(&[]), "SCOTT").as_deref(),
            Some("ALTER USER \"SCOTT\" DEFAULT ROLE NONE")
        );
    }

    fn on_employees(privilege: &str) -> Grant {
        Grant::new(privilege, PrivilegeScope::Table(employees()))
    }

    fn on_column(privilege: &str, column: &str) -> Grant {
        let scope = PrivilegeScope::Column {
            table: employees(),
            column: column.to_owned(),
        };
        Grant::new(privilege, scope)
    }

    fn employees() -> TableRef {
        TableRef::new(Some("HR".to_owned()), "EMPLOYEES")
    }

    #[test]
    fn a_user_is_created_with_a_password_and_roles() {
        let new = new_user(
            Some("tiger"),
            vec![
                RoleMembership::with_admin_option("RESOURCE"),
                RoleMembership::new("CONNECT"),
            ],
        );

        let planned = create(&new).expect("a plan");

        assert_eq!(
            planned
                .iter()
                .map(PrincipalStatement::holds_password)
                .collect::<Vec<_>>(),
            [true, false, false]
        );
        assert!(!format!("{planned:?}").contains("tiger"));
        assert_eq!(
            texts(Ok(planned)).expect("statements"),
            [
                "CREATE USER \"SCOTT\" IDENTIFIED BY \"tiger\"",
                "GRANT \"CONNECT\" TO \"SCOTT\"",
                "GRANT \"RESOURCE\" TO \"SCOTT\" WITH ADMIN OPTION",
            ]
        );
    }

    #[test]
    fn a_password_is_there_and_holds_no_double_quote() {
        let scott = PrincipalRef::user("SCOTT");
        let quoted = Err(PrincipalRefusal::PasswordCharacter { character: '"' });

        assert_eq!(
            create(&new_user(None, Vec::new())),
            Err(PrincipalRefusal::PasswordRequired)
        );
        assert_eq!(
            create(&new_user(Some(""), Vec::new())),
            Err(PrincipalRefusal::PasswordRequired)
        );
        for text in ["a\"b", "a\"\u{301}b"] {
            assert_eq!(create(&new_user(Some(text), Vec::new())), quoted);
            assert_eq!(password(&scott, &SecretString::from(text)), quoted);
        }
    }

    #[test]
    fn a_role_is_created_without_a_password() {
        let mut new = NewPrincipal {
            principal: PrincipalRef::role("APP_WRITE"),
            password: None,
            member_of: vec![RoleMembership::new("APP_READ")],
        };

        assert_eq!(
            texts(create(&new)).expect("statements"),
            ["CREATE ROLE \"APP_WRITE\"", "GRANT \"APP_READ\" TO \"APP_WRITE\""]
        );
        new.password = Some(SecretString::from("x"));
        assert_eq!(create(&new), Err(PrincipalRefusal::RolePassword));
    }

    #[test]
    fn signing_in_locks_and_unlocks_the_account_of_a_user_only() {
        let scott = |can_login| info(PrincipalRef::user("SCOTT"), can_login, Vec::new());
        let role = |can_login| info(PrincipalRef::role("APP_READ"), can_login, Vec::new());

        assert_eq!(
            texts(alter(&scott(true), &scott(false))).expect("statements"),
            ["ALTER USER \"SCOTT\" ACCOUNT LOCK"]
        );
        assert_eq!(
            texts(alter(&scott(false), &scott(true))).expect("statements"),
            ["ALTER USER \"SCOTT\" ACCOUNT UNLOCK"]
        );
        assert_eq!(alter(&role(false), &role(true)), Err(PrincipalRefusal::RoleLogin));
        assert_eq!(alter(&scott(true), &role(false)), Err(PrincipalRefusal::Rename));
    }

    #[test]
    fn only_the_roles_that_changed_are_granted_and_revoked() {
        let scott = |member_of| info(PrincipalRef::user("SCOTT"), true, member_of);
        let old = scott(vec![
            RoleMembership::new("CONNECT"),
            RoleMembership::with_admin_option("DBA"),
            RoleMembership::new("KEPT"),
            RoleMembership::new("RESOURCE"),
        ]);
        let new = scott(vec![
            RoleMembership::new("APP_READ"),
            RoleMembership::new("DBA"),
            RoleMembership::new("KEPT"),
            RoleMembership::with_admin_option("RESOURCE"),
        ]);

        assert_eq!(
            texts(alter(&old, &new)).expect("statements"),
            [
                "REVOKE \"CONNECT\" FROM \"SCOTT\"",
                "REVOKE \"DBA\" FROM \"SCOTT\"",
                "GRANT \"APP_READ\" TO \"SCOTT\"",
                "GRANT \"DBA\" TO \"SCOTT\"",
                "GRANT \"RESOURCE\" TO \"SCOTT\" WITH ADMIN OPTION",
            ]
        );
    }

    #[test]
    fn a_password_and_a_drop_follow_the_kind() {
        let (scott, role) = (PrincipalRef::user("SCOTT"), PrincipalRef::role("APP_READ"));
        let secret = SecretString::from("x");

        assert_eq!(
            texts(password(&scott, &secret)).expect("statements"),
            ["ALTER USER \"SCOTT\" IDENTIFIED BY \"x\""]
        );
        assert_eq!(password(&role, &secret), Err(PrincipalRefusal::RolePassword));
        assert_eq!(texts(Ok(drop(&scott))).expect("statements"), ["DROP USER \"SCOTT\""]);
        assert_eq!(texts(Ok(drop(&role))).expect("statements"), ["DROP ROLE \"APP_READ\""]);
    }

    #[test]
    fn a_system_privilege_takes_the_admin_option() {
        let grants = [
            Grant::new("CREATE SESSION", PrivilegeScope::Server),
            Grant::new("create table", PrivilegeScope::Server),
            Grant::new("SELECT ANY TABLE", PrivilegeScope::Server).grantable(),
        ];

        assert_eq!(
            grant(&grants, "SCOTT", &server()).expect("statements"),
            [
                "GRANT CREATE SESSION, CREATE TABLE TO \"SCOTT\"",
                "GRANT SELECT ANY TABLE TO \"SCOTT\" WITH ADMIN OPTION",
            ]
        );
    }

    #[test]
    fn a_role_takes_no_grant_option_and_nothing_only_a_user_holds() {
        let refused = |grants: &[Grant]| check_grants(grants, PrincipalKind::Role).err();
        let option = |privilege: &str| {
            Some(PrincipalRefusal::RoleGrantOption {
                privilege: privilege.to_owned(),
            })
        };
        let only_a_user = |privilege: &str| {
            Some(PrincipalRefusal::RolePrivilege {
                privilege: privilege.to_owned(),
            })
        };

        let taken = [
            on_employees("SELECT"),
            Grant::new("CREATE TABLE", PrivilegeScope::Server).grantable(),
        ];
        assert_eq!(refused(&taken), None);
        assert_eq!(
            refused(&[on_employees("SELECT"), on_employees("select").grantable()]),
            option("SELECT")
        );
        assert_eq!(refused(&[on_column("UPDATE", "SALARY").grantable()]), option("UPDATE"));
        for grant in [
            Grant::new("Unlimited Tablespace", PrivilegeScope::Server),
            on_employees("INDEX"),
            on_column("REFERENCES", "ID"),
        ] {
            let held = grant.privilege.to_ascii_uppercase();
            assert_eq!(refused(std::slice::from_ref(&grant)), only_a_user(&held));
            assert_eq!(check_grants(&[grant.grantable()], PrincipalKind::User), Ok(()));
        }
    }

    #[test]
    fn the_privileges_of_a_table_and_its_columns_share_a_statement() {
        let grants = [
            on_employees("SELECT"),
            on_column("UPDATE", "SALARY"),
            on_column("UPDATE", "BONUS"),
            on_employees("DELETE").grantable(),
        ];

        assert_eq!(
            grant(&grants, "APP_READ", &server()).expect("statements"),
            [
                "GRANT SELECT, UPDATE (\"SALARY\", \"BONUS\") ON \"HR\".\"EMPLOYEES\" TO \"APP_READ\"",
                "GRANT DELETE ON \"HR\".\"EMPLOYEES\" TO \"APP_READ\" WITH GRANT OPTION",
            ]
        );
    }

    #[test]
    fn a_privilege_on_a_table_and_on_its_column_takes_two_statements() {
        let grants = [
            on_employees("UPDATE"),
            on_column("UPDATE", "SALARY"),
            on_column("INSERT", "BONUS"),
        ];

        assert_eq!(
            grant(&grants, "SCOTT", &server()).expect("statements"),
            [
                "GRANT UPDATE, INSERT (\"BONUS\") ON \"HR\".\"EMPLOYEES\" TO \"SCOTT\"",
                "GRANT UPDATE (\"SALARY\") ON \"HR\".\"EMPLOYEES\" TO \"SCOTT\"",
            ]
        );
    }

    #[test]
    fn a_revoke_names_no_option_and_refuses_a_column() {
        let grants = [
            on_employees("SELECT").grantable(),
            on_employees("INSERT"),
            Grant::new("CREATE SESSION", PrivilegeScope::Server).grantable(),
        ];

        assert_eq!(
            revoke(&grants, "SCOTT", &server()).expect("statements"),
            [
                "REVOKE SELECT, INSERT ON \"HR\".\"EMPLOYEES\" FROM \"SCOTT\"",
                "REVOKE CREATE SESSION FROM \"SCOTT\"",
            ]
        );
        assert_eq!(
            revoke(&[on_column("UPDATE", "SALARY")], "SCOTT", &server()),
            Err(PrincipalRefusal::ColumnRevoke {
                privilege: "UPDATE".to_owned(),
                column: "SALARY".to_owned(),
            })
        );
    }

    #[test]
    fn a_name_is_quoted_and_a_privilege_is_only_words() {
        let odd = TableRef::new(Some("o\"wner".to_owned()), "t\"\u{301}");
        let named = Grant::new("SELECT", PrivilegeScope::Table(odd));
        let injected = Grant::new("SELECT; DROP USER X", PrivilegeScope::Server);

        assert_eq!(
            grant(std::slice::from_ref(&named), "we\"ird", &server()).expect("statements"),
            ["GRANT SELECT ON \"o\"\"wner\".\"t\"\"\u{301}\" TO \"we\"\"ird\""]
        );
        assert_eq!(
            grant(&[injected, named], "SCOTT", &server()),
            Err(PrincipalRefusal::PrivilegeName {
                privilege: "SELECT; DROP USER X".to_owned(),
            })
        );
    }

    #[test]
    fn a_table_without_a_schema_is_in_the_sessions_and_a_schema_takes_no_grant() {
        let plain = Grant::new("SELECT", PrivilegeScope::Table(TableRef::unqualified("EMPLOYEES")));
        let whole = Grant::new("SELECT", PrivilegeScope::Schema("HR".to_owned()));

        assert_eq!(
            grant(&[plain], "SCOTT", &server()).expect("statements"),
            ["GRANT SELECT ON \"HR\".\"EMPLOYEES\" TO \"SCOTT\""]
        );
        assert_eq!(
            grant(&[whole], "SCOTT", &server()),
            Err(PrincipalRefusal::SchemaScope {
                schema: "HR".to_owned(),
            })
        );
    }
}
