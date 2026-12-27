use std::sync::Arc;

use secrecy::SecretString;
use tablepro_core::admin::{
    Grant, GrantsOf, NewPrincipal, PrincipalInfo, PrincipalManagement, PrincipalRef, PrincipalRefusal,
    PrincipalStatement, PrivilegeScope, RoleMembership,
};
use tablepro_core::{Connection, DriverError, ServerCode, TableRef, WorkspaceSettings, WriteKind};
use tablepro_test_fixtures::{FixtureCredentials, OracleFixture};

use crate::support::{CALL, OWNER, apply, connect, dial, fixture_options_as, owned, setup, start, within};

const USER: &str = "Lane User";
const ROLE: &str = "LANE_READ";
const OTHER_ROLE: &str = "LANE_WRITE";
// Every character a password can hold that SQL reads as something else outside quotes.
const PASSWORD: &str = "p:1 'é/x;--&?";
const NEXT_PASSWORD: &str = "Second_2";

async fn sign_in(
    fixture: &OracleFixture,
    credentials: &FixtureCredentials,
) -> Result<Arc<dyn Connection>, DriverError> {
    dial(fixture_options_as(
        fixture,
        credentials,
        WorkspaceSettings::workspace(false),
    ))
    .await
}

async fn administrator(fixture: &OracleFixture) -> Arc<dyn Connection> {
    sign_in(fixture, &fixture.admin_credentials())
        .await
        .expect("an administrator's connection")
}

fn managed(connection: &dyn Connection) -> &dyn PrincipalManagement {
    connection.principals().expect("the engine manages its users")
}

async fn carry_out(connection: &dyn Connection, planned: Result<Vec<PrincipalStatement>, PrincipalRefusal>) {
    let planned = planned.expect("a plan");
    let statements: Vec<&str> = planned.iter().map(PrincipalStatement::sql).collect();
    apply(connection, WriteKind::DatabaseChanges, &statements)
        .await
        .expect("the planned statements");
}

async fn listed(connection: &dyn Connection, name: &str) -> Option<PrincipalInfo> {
    managed(connection)
        .list_principals(within(CALL))
        .await
        .expect("the principals")
        .into_iter()
        .find(|info| info.principal.name == name)
}

async fn grants(connection: &dyn Connection, principal: &PrincipalRef) -> Vec<Grant> {
    managed(connection)
        .fetch_grants(principal, within(CALL))
        .await
        .expect("the grants")
}

fn server(privilege: &str) -> Grant {
    Grant::new(privilege, PrivilegeScope::Server)
}

fn on_items(privilege: &str) -> Grant {
    Grant::new(privilege, PrivilegeScope::Table(owned("LANE_ITEMS")))
}

fn on_column(privilege: &str, column: &str) -> Grant {
    let scope = PrivilegeScope::Column {
        table: owned("LANE_ITEMS"),
        column: column.to_owned(),
    };
    Grant::new(privilege, scope)
}

fn sorted(mut grants: Vec<Grant>) -> Vec<Grant> {
    grants.sort_by_key(|grant| format!("{grant:?}"));
    grants
}

async fn create_objects(owner: &dyn Connection) {
    setup(
        owner,
        &[
            "CREATE TABLE lane_items (id NUMBER, price NUMBER, \"Odd Name\" NUMBER)",
            "CREATE VIEW lane_view AS SELECT id FROM lane_items",
            "CREATE SEQUENCE lane_ids",
            "CREATE PROCEDURE lane_work IS BEGIN NULL; END;",
        ],
    )
    .await;
}

fn new_user(name: &str, password: &str, member_of: Vec<RoleMembership>) -> NewPrincipal {
    NewPrincipal {
        principal: PrincipalRef::user(name),
        password: Some(SecretString::from(password)),
        member_of,
    }
}

fn new_role(name: &str) -> NewPrincipal {
    NewPrincipal {
        principal: PrincipalRef::role(name),
        password: None,
        member_of: Vec::new(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_account_is_created_changed_and_dropped() {
    let fixture = start().await;
    let admin = administrator(&fixture).await;
    let admin = admin.as_ref();
    let principals = managed(admin);
    let user = PrincipalRef::user(USER);

    carry_out(admin, principals.plan_create(&new_role(ROLE))).await;
    carry_out(admin, principals.plan_create(&new_role(OTHER_ROLE))).await;
    let member_of = vec![RoleMembership::new("CONNECT"), RoleMembership::with_admin_option(ROLE)];
    carry_out(
        admin,
        principals.plan_create(&new_user(USER, PASSWORD, member_of.clone())),
    )
    .await;

    let created = listed(admin, USER).await.expect("the user");
    assert_eq!(
        created,
        PrincipalInfo {
            principal: user.clone(),
            can_login: true,
            member_of,
        }
    );
    let role = listed(admin, ROLE).await.expect("the role");
    assert!(role.principal.is_role() && !role.can_login);
    for own in ["SYS", "SYSTEM", "XDB"] {
        assert_eq!(listed(admin, own).await, None, "{own} is Oracle's own");
    }
    assert!(listed(admin, "DBA").await.is_some_and(|dba| dba.principal.is_role()));

    // The driver writes the name as it is, and Oracle takes one in lower case only in quotes.
    let quoted = format!("\"{USER}\"");
    let with = |password: &str| FixtureCredentials {
        username: quoted.clone(),
        password: password.to_owned(),
    };
    let (first, second) = (with(PASSWORD), with(NEXT_PASSWORD));
    let signed_in = sign_in(&fixture, &first).await.expect("the new user signs in");
    assert_eq!(
        managed(signed_in.as_ref())
            .current_principal(within(CALL))
            .await
            .expect("the current user"),
        Some(user.clone())
    );
    signed_in.close().await.expect("closed");

    let changed = principals.plan_password(&user, &SecretString::from(NEXT_PASSWORD));
    assert!(!format!("{changed:?}").contains(NEXT_PASSWORD));
    carry_out(admin, changed).await;
    let refused = sign_in(&fixture, &first).await.err().expect("the old password");
    assert!(matches!(refused, DriverError::Auth { .. }), "{refused:?}");
    sign_in(&fixture, &second).await.expect("the new password");

    let changed = PrincipalInfo {
        can_login: false,
        member_of: vec![RoleMembership::new(ROLE), RoleMembership::new(OTHER_ROLE)],
        ..created.clone()
    };
    carry_out(admin, principals.plan_alter(&created, &changed)).await;
    assert_eq!(listed(admin, USER).await.as_ref(), Some(&changed));
    let locked = sign_in(&fixture, &second).await.err().expect("a locked account");
    assert!(matches!(locked, DriverError::LoginRefused(_)), "{locked:?}");

    carry_out(admin, principals.plan_alter(&changed, &created)).await;
    assert_eq!(listed(admin, USER).await.as_ref(), Some(&created));
    sign_in(&fixture, &second).await.expect("an unlocked account");

    carry_out(admin, principals.plan_drop(&user)).await;
    carry_out(admin, principals.plan_drop(&PrincipalRef::role(ROLE))).await;
    assert_eq!(listed(admin, USER).await, None);
    assert_eq!(listed(admin, ROLE).await, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_failed_account_statement_says_nothing_of_the_password() {
    let fixture = start().await;
    let admin = administrator(&fixture).await;
    let principals = managed(admin.as_ref());
    let owner = connect(&fixture, false).await;
    create_objects(owner.as_ref()).await;

    let missing = principals
        .plan_password(&PrincipalRef::user("NOBODY_HERE"), &SecretString::from(PASSWORD))
        .expect("a plan");
    let statements: Vec<&str> = missing.iter().map(PrincipalStatement::sql).collect();
    let error = apply(admin.as_ref(), WriteKind::DatabaseChanges, &statements)
        .await
        .expect_err("no such user");
    assert!(!format!("{error:?} {error}").contains(PASSWORD), "{error:?}");

    let drop = principals.plan_drop(&PrincipalRef::user(OWNER)).expect("a plan");
    let statements: Vec<&str> = drop.iter().map(PrincipalStatement::sql).collect();
    owner.close().await.expect("closed");
    apply(admin.as_ref(), WriteKind::DatabaseChanges, &statements)
        .await
        .expect_err("a user who is signed in or owns objects stays");
    assert!(listed(admin.as_ref(), OWNER).await.is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn privileges_are_granted_read_and_revoked() {
    let fixture = start().await;
    let owner = connect(&fixture, false).await;
    create_objects(owner.as_ref()).await;
    let admin = administrator(&fixture).await;
    let admin = admin.as_ref();
    let principals = managed(admin);
    let (user, role) = (PrincipalRef::user(USER), PrincipalRef::role(ROLE));
    carry_out(admin, principals.plan_create(&new_user(USER, PASSWORD, Vec::new()))).await;
    carry_out(admin, principals.plan_create(&new_role(ROLE))).await;

    let wanted = vec![
        server("CREATE SESSION"),
        server("CREATE TABLE"),
        server("SELECT ANY TABLE").grantable(),
        on_items("SELECT").grantable(),
        on_items("UPDATE"),
        on_items("DELETE"),
        on_column("UPDATE", "PRICE"),
        on_column("INSERT", "Odd Name"),
        on_column("REFERENCES", "ID").grantable(),
    ];
    carry_out(admin, principals.plan_grant(&wanted, &user)).await;
    let read = grants(admin, &user).await;
    assert_eq!(sorted(read.clone()), sorted(wanted.clone()));

    let to_role = vec![server("CREATE VIEW"), on_items("SELECT"), on_column("UPDATE", "PRICE")];
    carry_out(admin, principals.plan_grant(&to_role, &role)).await;
    assert_eq!(sorted(grants(admin, &role).await), sorted(to_role));

    let removed = [
        server("SELECT ANY TABLE").grantable(),
        server("CREATE TABLE"),
        on_items("SELECT").grantable(),
        on_items("DELETE"),
    ];
    carry_out(admin, principals.plan_revoke(&removed, &user)).await;
    let kept: Vec<Grant> = wanted.into_iter().filter(|grant| !removed.contains(grant)).collect();
    assert_eq!(sorted(grants(admin, &user).await), sorted(kept));

    let column = principals.plan_revoke(&[on_column("UPDATE", "PRICE")], &user);
    assert!(
        matches!(column, Err(PrincipalRefusal::ColumnRevoke { .. })),
        "{column:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn exported_grants_bring_back_what_was_there() {
    let fixture = start().await;
    let owner = connect(&fixture, false).await;
    create_objects(owner.as_ref()).await;
    let admin = administrator(&fixture).await;
    let admin = admin.as_ref();
    let principals = managed(admin);
    let user = PrincipalRef::user(USER);
    carry_out(admin, principals.plan_create(&new_user(USER, PASSWORD, Vec::new()))).await;
    let held = vec![
        server("CREATE SESSION").grantable(),
        on_items("UPDATE"),
        on_items("SELECT").grantable(),
        on_column("UPDATE", "PRICE"),
    ];
    carry_out(admin, principals.plan_grant(&held, &user)).await;
    carry_out(admin, principals.plan_create(&new_role(ROLE))).await;
    setup(
        admin,
        &[
            "GRANT lane_read TO \"Lane User\" WITH ADMIN OPTION",
            "ALTER USER \"Lane User\" DEFAULT ROLE NONE",
        ],
    )
    .await;
    setup(
        owner.as_ref(),
        &[
            "GRANT SELECT ON lane_view TO PUBLIC",
            "GRANT SELECT ON lane_ids TO \"Lane User\"",
            "GRANT EXECUTE ON lane_work TO \"Lane User\"",
        ],
    )
    .await;

    let of_object = GrantsOf::Object(owned("LANE_ITEMS"));
    let of_schema = GrantsOf::Schema(OWNER.to_owned());
    let of_user = GrantsOf::Principal(user.clone());
    let export = async |connection: &dyn Connection, of: &GrantsOf| {
        managed(connection)
            .fetch_grant_statements(of, within(CALL))
            .await
            .expect("the grants as SQL")
    };
    let (object, schema, principal) = (
        export(admin, &of_object).await,
        export(admin, &of_schema).await,
        export(admin, &of_user).await,
    );
    assert_eq!(
        object,
        [
            "GRANT SELECT ON \"TABLEPRO\".\"LANE_ITEMS\" TO \"Lane User\" WITH GRANT OPTION",
            "GRANT UPDATE ON \"TABLEPRO\".\"LANE_ITEMS\" TO \"Lane User\"",
            "GRANT UPDATE (\"PRICE\") ON \"TABLEPRO\".\"LANE_ITEMS\" TO \"Lane User\"",
        ]
    );
    for expected in [
        "GRANT SELECT ON \"TABLEPRO\".\"LANE_VIEW\" TO \"PUBLIC\"",
        "GRANT SELECT ON \"TABLEPRO\".\"LANE_IDS\" TO \"Lane User\"",
        "GRANT EXECUTE ON \"TABLEPRO\".\"LANE_WORK\" TO \"Lane User\"",
    ] {
        assert!(schema.iter().any(|sql| sql == expected), "{expected}: {schema:#?}");
    }
    assert!(object.iter().all(|sql| schema.contains(sql)), "{schema:#?}");
    assert_eq!(
        principal.first().map(String::as_str),
        Some("GRANT CREATE SESSION TO \"Lane User\" WITH ADMIN OPTION")
    );
    for expected in [
        "GRANT SELECT ON \"TABLEPRO\".\"LANE_IDS\" TO \"Lane User\"",
        "GRANT EXECUTE ON \"TABLEPRO\".\"LANE_WORK\" TO \"Lane User\"",
        "GRANT \"LANE_READ\" TO \"Lane User\" WITH ADMIN OPTION",
        "ALTER USER \"Lane User\" DEFAULT ROLE NONE",
    ] {
        assert!(
            principal.iter().any(|sql| sql == expected),
            "{expected}: {principal:#?}"
        );
    }
    // The owner sees the grants on its own objects without the DBA views.
    assert_eq!(export(owner.as_ref(), &of_schema).await, schema);

    carry_out(admin, principals.plan_drop(&user)).await;
    setup(admin, &["REVOKE SELECT ON tablepro.lane_view FROM PUBLIC"]).await;
    carry_out(admin, principals.plan_create(&new_user(USER, PASSWORD, Vec::new()))).await;
    for exported in [&principal, &schema] {
        let statements: Vec<&str> = exported.iter().map(String::as_str).collect();
        setup(admin, &statements).await;
    }
    assert_eq!(export(admin, &of_schema).await, schema);
    assert_eq!(export(admin, &of_user).await, principal);
    assert_eq!(sorted(grants(admin, &user).await), sorted(held));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn what_can_be_granted_is_listed_and_found() {
    let fixture = start().await;
    let owner = connect(&fixture, false).await;
    create_objects(owner.as_ref()).await;
    let admin = administrator(&fixture).await;
    let limited = sign_in(&fixture, &fixture.limited_credentials())
        .await
        .expect("a connection");
    let table = |name: &str| PrivilegeScope::Table(owned(name));

    for connection in [admin.as_ref(), limited.as_ref()] {
        let catalog = managed(connection)
            .fetch_privilege_catalog(within(CALL))
            .await
            .expect("the catalog");
        let named = |name: &str| catalog.server.iter().any(|privilege| privilege.name == name);
        assert!(named("CREATE SESSION") && named("SELECT ANY TABLE") && !named("SYSDBA"));
        let reads = catalog.table.iter().any(|privilege| privilege.name == "READ");
        assert_eq!(reads, fixture.version().major() >= 12);
    }

    let principals = managed(owner.as_ref());
    let children = principals
        .list_grantable_children(&PrivilegeScope::Schema(OWNER.to_owned()), within(CALL))
        .await
        .expect("the schema's tables and views");
    assert!(children.contains(&table("LANE_ITEMS")) && children.contains(&table("LANE_VIEW")));
    let columns = principals
        .list_grantable_children(
            &PrivilegeScope::Table(TableRef::unqualified("LANE_ITEMS")),
            within(CALL),
        )
        .await
        .expect("the table's columns");
    let column = |name: &str| PrivilegeScope::Column {
        table: owned("LANE_ITEMS"),
        column: name.to_owned(),
    };
    assert_eq!(columns, [column("ID"), column("PRICE"), column("Odd Name")]);

    let search = async |text: &str, limit: u32| {
        principals
            .search_grantable_scopes(text, limit, within(CALL))
            .await
            .expect("a search")
    };
    assert_eq!(search("ane_", 10).await, [table("LANE_ITEMS"), table("LANE_VIEW")]);
    assert_eq!(search("lane", 1).await, [table("LANE_ITEMS")]);
    assert_eq!(search("lane%items", 10).await, []);
    assert_eq!(search("dba_users", 10).await, []);

    let database = principals.principal_database(within(CALL)).await.expect("the database");
    assert_eq!(database.is_some(), fixture.version().major() >= 12, "{database:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_without_the_dba_views_sees_what_it_may() {
    let fixture = start().await;
    let owner = connect(&fixture, false).await;
    create_objects(owner.as_ref()).await;
    let admin = administrator(&fixture).await;
    let admin = admin.as_ref();
    let credentials = fixture.limited_credentials();
    let (user, role) = (
        PrincipalRef::user(credentials.username.clone()),
        PrincipalRef::role(ROLE),
    );
    let principals = managed(admin);
    carry_out(admin, principals.plan_create(&new_role(ROLE))).await;
    carry_out(admin, principals.plan_create(&new_role(OTHER_ROLE))).await;
    let to_role = vec![server("CREATE VIEW"), on_items("SELECT"), on_column("UPDATE", "PRICE")];
    let to_user = vec![
        on_items("DELETE"),
        on_items("INSERT").grantable(),
        on_column("UPDATE", "ID"),
    ];
    carry_out(admin, principals.plan_grant(&to_role, &role)).await;
    carry_out(admin, principals.plan_grant(&to_user, &user)).await;
    let before = listed(admin, &user.name).await.expect("the user");
    let member = PrincipalInfo {
        member_of: vec![RoleMembership::with_admin_option(ROLE)],
        ..before.clone()
    };
    carry_out(admin, principals.plan_alter(&before, &member)).await;

    let everything = {
        let mut everything = to_user;
        everything.push(server("CREATE SESSION"));
        sorted(everything)
    };
    // The second time the login may read one of the views, as one that watches the accounts does.
    for one_view_only in [false, true] {
        if one_view_only {
            as_sysdba(&fixture, &format!("GRANT SELECT ON sys.dba_users TO {};", user.name)).await;
        }
        let limited = sign_in(&fixture, &credentials).await.expect("a connection");
        let limited = limited.as_ref();

        assert_eq!(listed(limited, &user.name).await.as_ref(), Some(&member));
        assert!(listed(limited, ROLE).await.is_some_and(|info| info.principal.is_role()));
        assert_eq!(listed(limited, OTHER_ROLE).await, None);
        assert!(listed(limited, OWNER).await.is_some());
        assert_eq!(listed(limited, "SYS").await, None);

        let own: Vec<Grant> = grants(limited, &user)
            .await
            .into_iter()
            .filter(
                |grant| !matches!(&grant.scope, PrivilegeScope::Table(table) if table.schema.as_deref() == Some("SYS")),
            )
            .collect();
        assert_eq!(sorted(own), everything);
        assert_eq!(sorted(grants(limited, &role).await), sorted(to_role.clone()));

        let refused = managed(limited).plan_create(&new_role("LANE_NONE")).expect("a plan");
        let statements: Vec<&str> = refused.iter().map(PrincipalStatement::sql).collect();
        let error = apply(limited, WriteKind::DatabaseChanges, &statements)
            .await
            .expect_err("no right to create a role");
        assert!(
            format!("{error:?}").contains(&format!("{:?}", ServerCode::Oracle { number: 1031 })),
            "{error:?}"
        );
    }
}

async fn as_sysdba(fixture: &OracleFixture, sql: &str) {
    let enter = match fixture.version().major() {
        11 => String::new(),
        _ => format!("ALTER SESSION SET CONTAINER = {};\n", fixture.service()),
    };
    let script = format!("sqlplus -s / as sysdba <<'SQL'\nWHENEVER SQLERROR EXIT FAILURE\n{enter}{sql}\nSQL");
    let output = fixture
        .exec(&["bash", "-lc", &script])
        .await
        .expect("a command in the container");
    assert!(output.succeeded(), "{} {}", output.stdout_text(), output.stderr_text());
}
