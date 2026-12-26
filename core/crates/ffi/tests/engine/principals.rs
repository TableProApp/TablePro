use secrecy::SecretString;
use tablepro_ffi::{
    CoreError, EngineGrant, EngineGrantsOf, EnginePrincipal, EnginePrincipalChange, EnginePrincipalRef,
    EnginePrivilegeScope, EngineRoleMembership, EngineSession, TableName, connect_engine,
};
use tablepro_test_fixtures::OracleFixture;

use crate::support::{OWNER, connect, fixture_options, run, start};

async fn as_admin(fixture: &OracleFixture) -> std::sync::Arc<EngineSession> {
    let credentials = fixture.admin_credentials();
    let mut options = fixture_options(fixture);
    options.username = credentials.username;
    connect_engine(options, SecretString::from(credentials.password), None)
        .await
        .unwrap()
}

fn user(name: &str) -> EnginePrincipalRef {
    EnginePrincipalRef {
        name: name.to_owned(),
        is_role: false,
    }
}

fn role(name: &str) -> EnginePrincipalRef {
    EnginePrincipalRef {
        name: name.to_owned(),
        is_role: true,
    }
}

fn member_of(role: &str) -> Vec<EngineRoleMembership> {
    vec![EngineRoleMembership {
        role: role.to_owned(),
        admin_option: false,
    }]
}

async fn apply(session: &EngineSession, change: EnginePrincipalChange) {
    let plan = session.plan_principal_change(change).unwrap();
    assert_eq!(plan.refusal, None);
    assert!(!plan.statements.is_empty());
    for statement in plan.statements {
        run(session, &statement.sql).await.completed();
    }
}

async fn listed(session: &EngineSession, name: &str) -> Option<EnginePrincipal> {
    let principals = session.principals(None).await.unwrap();
    principals.into_iter().find(|listed| listed.principal.name == name)
}

#[tokio::test]
#[ignore = "requires docker"]
async fn users_roles_and_grants_are_read_and_changed() {
    let fixture = start().await;
    let owner = connect(&fixture).await;
    run(&owner, "CREATE TABLE orders (id NUMBER, note VARCHAR2(9))")
        .await
        .completed();
    let admin = as_admin(&fixture).await;
    assert!(owner.manages_principals());
    assert_eq!(owner.current_principal(None).await.unwrap(), Some(user(OWNER)));
    assert_eq!(
        owner.principal_database(None).await.unwrap().is_some(),
        fixture.version().major() >= 12
    );

    accounts_are_made_and_changed(&admin).await;
    grants_are_given_and_taken(&owner, &admin).await;

    apply(
        &admin,
        EnginePrincipalChange::Drop {
            principal: user("Lisa"),
        },
    )
    .await;
    apply(
        &admin,
        EnginePrincipalChange::Drop {
            principal: role("READERS"),
        },
    )
    .await;
    assert_eq!(listed(&admin, "Lisa").await, None);
    admin.close().await.unwrap();
    assert!(matches!(admin.principals(None).await, Err(CoreError::Failed { .. })));
}

async fn accounts_are_made_and_changed(admin: &EngineSession) {
    let create = |principal, password: Option<&str>, roles| EnginePrincipalChange::Create {
        principal,
        password: password.map(SecretString::from),
        member_of: roles,
    };
    apply(admin, create(role("READERS"), None, Vec::new())).await;
    apply(admin, create(user("Lisa"), Some("Tiger_99x"), member_of("READERS"))).await;
    let lisa = listed(admin, "Lisa").await.unwrap();
    assert!(lisa.can_login);
    assert_eq!(lisa.member_of, member_of("READERS"));

    let locked = EnginePrincipal {
        can_login: false,
        member_of: Vec::new(),
        ..lisa.clone()
    };
    apply(
        admin,
        EnginePrincipalChange::Alter {
            from: lisa,
            to: locked.clone(),
        },
    )
    .await;
    assert_eq!(listed(admin, "Lisa").await, Some(locked.clone()));
    let nothing = EnginePrincipalChange::Alter {
        from: locked.clone(),
        to: locked,
    };
    assert_eq!(admin.plan_principal_change(nothing).unwrap().statements, []);

    let password = EnginePrincipalChange::SetPassword {
        principal: user("Lisa"),
        password: SecretString::from("Other_77y"),
    };
    let plan = admin.plan_principal_change(password.clone()).unwrap();
    assert!(plan.statements[0].holds_password);
    assert!(!format!("{plan:?}").contains("Other_77y"));
    apply(admin, password).await;
}

async fn grants_are_given_and_taken(owner: &EngineSession, admin: &EngineSession) {
    let orders = TableName {
        schema: Some(OWNER.to_owned()),
        name: "ORDERS".to_owned(),
    };
    let table = EnginePrivilegeScope::Table { table: orders.clone() };
    let note = EnginePrivilegeScope::Column {
        table: orders,
        column: "NOTE".to_owned(),
    };
    let given = vec![
        EngineGrant {
            privilege: "SELECT".to_owned(),
            scope: table.clone(),
            grantable: true,
        },
        EngineGrant {
            privilege: "UPDATE".to_owned(),
            scope: note.clone(),
            grantable: false,
        },
    ];
    apply(
        owner,
        EnginePrincipalChange::Grant {
            grants: given.clone(),
            to: user("Lisa"),
        },
    )
    .await;
    assert_eq!(admin.grants(user("Lisa"), None).await.unwrap(), given);
    let exported = admin
        .grant_statements(
            EngineGrantsOf::Principal {
                principal: user("Lisa"),
            },
            None,
        )
        .await
        .unwrap();
    assert!(exported.iter().any(|sql| sql.contains("SELECT")), "{exported:?}");

    let refusal = owner
        .plan_principal_change(EnginePrincipalChange::Revoke {
            grants: given[1..].to_vec(),
            from: user("Lisa"),
        })
        .unwrap()
        .refusal
        .unwrap();
    assert_eq!(refusal.code, "principal.column_revoke");
    assert_eq!(
        (refusal.subject.as_deref(), refusal.column.as_deref()),
        (Some("UPDATE"), Some("NOTE"))
    );
    apply(
        owner,
        EnginePrincipalChange::Revoke {
            grants: given[..1].to_vec(),
            from: user("Lisa"),
        },
    )
    .await;
    assert_eq!(admin.grants(user("Lisa"), None).await.unwrap(), given[1..]);

    assert!(owner.privilege_cascades(table.clone(), note.clone()));
    assert!(!owner.privilege_cascades(note.clone(), table.clone()));
    assert!(
        owner
            .grantable_children(table.clone(), None)
            .await
            .unwrap()
            .contains(&note)
    );
    assert!(
        owner
            .search_grantable_scopes("rder".to_owned(), 50, None)
            .await
            .unwrap()
            .contains(&table)
    );
    let catalog = owner.privilege_catalog(None).await.unwrap();
    assert!(catalog.table.iter().any(|privilege| privilege.name == "SELECT"));
    assert!(catalog.server.len() > 50);
}
