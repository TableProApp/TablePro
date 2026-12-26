use tablepro_core::{
    ConnectOptions, ConnectTarget, DriverError, ErrorCategory, OracleLogin, OracleRole, TlsConfig, WorkspaceSettings,
};
use tablepro_test_fixtures::{FixtureCredentials, OracleFixture};
use tablepro_test_support::conformance::test_liveness;

use crate::support::{dial, direct, options_over, password, run, scalar, session, start, text};

fn login(
    fixture: &OracleFixture,
    credentials: &FixtureCredentials,
    database: &str,
    login: OracleLogin,
) -> ConnectOptions {
    let liveness = test_liveness();
    let mut options = options_over(
        direct(fixture.host(), fixture.port(), &liveness),
        password(credentials),
        database,
        TlsConfig::disabled(),
        WorkspaceSettings::workspace(false),
        liveness,
    );
    if let ConnectTarget::Network(target) = &mut options.target {
        target.options.oracle = login;
    }
    options
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_names_a_service_or_a_sid_and_may_take_a_role() {
    let fixture = start().await;
    let by_sid = OracleLogin {
        names_sid: true,
        ..OracleLogin::default()
    };
    let connection = dial(login(&fixture, &fixture.admin_credentials(), fixture.sid(), by_sid))
        .await
        .expect("a login by SID");
    assert_eq!(
        text(
            &scalar(
                connection.as_ref(),
                "SELECT SYS_CONTEXT('USERENV', 'SESSION_USER') FROM dual"
            )
            .await
        ),
        "SYSTEM"
    );

    let sys = FixtureCredentials {
        username: "sys".to_owned(),
        ..fixture.admin_credentials()
    };
    let as_sysdba = OracleLogin {
        role: OracleRole::SysDba,
        ..OracleLogin::default()
    };
    let connection = dial(login(&fixture, &sys, fixture.service(), as_sysdba))
        .await
        .expect("a login as SYSDBA");
    assert_eq!(
        text(&scalar(connection.as_ref(), "SELECT SYS_CONTEXT('USERENV', 'ISDBA') FROM dual").await),
        "TRUE"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_refused_login_says_why() {
    let fixture = start().await;
    let refused = async |credentials: &FixtureCredentials, database: &str| {
        dial(login(&fixture, credentials, database, OracleLogin::default()))
            .await
            .err()
            .expect("a refusal")
    };

    let wrong = FixtureCredentials {
        password: "not the password".to_owned(),
        ..fixture.password_credentials()
    };
    let error = refused(&wrong, fixture.service()).await;
    assert_eq!(error.category(), ErrorCategory::Authentication, "{error:?}");

    let error = refused(&fixture.password_credentials(), "no_such_service").await;
    assert!(
        matches!(&error, DriverError::DatabaseNotFound { database } if database == "no_such_service"),
        "{error:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_with_no_grants_still_lists_its_schema() {
    let fixture = start().await;
    let connection = dial(login(
        &fixture,
        &fixture.limited_credentials(),
        fixture.service(),
        OracleLogin::default(),
    ))
    .await
    .expect("a login");
    let schemas = connection
        .list_schemas(crate::support::within(crate::support::CALL))
        .await
        .expect("the schemas");
    assert!(
        schemas
            .iter()
            .any(|schema| schema.name == "TABLEPRO_LIMITED" && schema.is_default),
        "{schemas:?}"
    );
    let session = session(connection.as_ref()).await;
    let (refused, _) = run(session.as_ref(), "SELECT * FROM TABLEPRO.nothing").await;
    assert!(!refused.succeeded());
}
