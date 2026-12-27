use std::time::{Duration, Instant};

use secrecy::SecretString;
use tablepro_ffi::{
    CancelToken, ConnectionWarningTag, CoreError, EngineOptions, EngineSession, TableName, TlsModeTag, TlsSettings,
    TransactionStateTag, connect_engine,
};
use tablepro_test_fixtures::OracleFixture;
use tokio::net::TcpListener;

use crate::support::{OWNER, as_admin, cell, connect, fixture_options, info, options, password, run, start};

async fn refused(options: EngineOptions) -> CoreError {
    connect_engine(options, SecretString::from("secret"), None, None)
        .await
        .expect_err("no session")
}

// A listener that takes the connection and never answers it.
async fn silent() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    (listener, port)
}

#[tokio::test]
async fn an_engine_this_build_does_not_have_says_so() {
    let unknown = EngineOptions {
        driver_id: "no_such_engine".to_owned(),
        ..options("127.0.0.1", 1521, "XE")
    };

    let error = info(refused(unknown).await);

    assert_eq!(error.codes, ["connect.unknown_driver"]);
}

#[tokio::test]
async fn an_address_no_server_can_have_is_refused_before_a_dial() {
    let error = info(refused(options("", 1521, "XE")).await);

    assert!(
        error.codes.iter().any(|code| code.starts_with("config.")),
        "{:?}",
        error.codes
    );
}

#[tokio::test]
async fn the_deadline_covers_the_whole_connect() {
    let (_listener, port) = silent().await;
    let started = Instant::now();

    let error = info(
        refused(EngineOptions {
            connect_timeout_ms: Some(400),
            ..options("127.0.0.1", port, "XE")
        })
        .await,
    );

    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(
        error.codes.iter().any(|code| code.contains("timeout")),
        "{:?}",
        error.codes
    );
}

#[tokio::test]
async fn a_cancel_ends_a_connect_the_server_does_not_answer() {
    let (_listener, port) = silent().await;
    let cancel = CancelToken::new();
    let started = Instant::now();

    let connecting = connect_engine(
        options("127.0.0.1", port, "XE"),
        SecretString::from("secret"),
        None,
        Some(cancel.clone()),
    );
    let firing = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        cancel.cancel();
    };
    let (ended, ()) = tokio::join!(connecting, firing);

    assert!(matches!(ended, Err(CoreError::Cancelled)), "{ended:?}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_session_names_its_server_answers_and_closes() {
    let fixture = start().await;

    let session = connect(&fixture).await;

    let server = session.server();
    let major = fixture.version().major().to_string();
    let version = server.version.unwrap_or_default();
    assert!(version.starts_with(&major), "{version}");
    assert_eq!(version.split('.').count(), 5, "{version}");
    assert!(session.warnings().is_empty(), "{:?}", session.warnings());
    session.ping(None).await.unwrap();
    assert!(!session.is_lost());

    let mut wrong = connect_engine(fixture_options(&fixture), SecretString::from("not it"), None, None)
        .await
        .map(|_| ())
        .map_err(info);
    let error = wrong.as_mut().expect_err("a refused login");
    assert_eq!(
        error.server.as_ref().and_then(|server| server.code.as_deref()),
        Some("ORA-01017"),
        "{error:?}"
    );

    // The service is a name only the tunnel knows.
    let tunnelled = EngineOptions {
        host: "database.behind.the.tunnel".to_owned(),
        port: 1521,
        tunnel_port: Some(fixture.port()),
        ..fixture_options(&fixture)
    };
    let through = connect_engine(tunnelled, password(&fixture), None, None).await.unwrap();
    through.ping(None).await.unwrap();
    through.close().await.unwrap();

    let unencrypted = EngineOptions {
        tls: TlsSettings {
            mode: TlsModeTag::Prefer,
            ..fixture_options(&fixture).tls
        },
        ..fixture_options(&fixture)
    };
    let preferring = connect_engine(unencrypted, password(&fixture), None, None)
        .await
        .unwrap();
    assert_eq!(preferring.warnings(), [ConnectionWarningTag::TlsNotUsed]);
    preferring.close().await.unwrap();

    session.close().await.unwrap();
    assert!(session.ping(None).await.is_err());

    a_killed_session_opens_again_only_when_it_held_nothing(&fixture).await;
}

async fn kill(admin: &EngineSession, session: &EngineSession) {
    let sid = cell(session, "SELECT SYS_CONTEXT('USERENV', 'SID') FROM dual")
        .await
        .unwrap();
    let serial = cell(
        admin,
        &format!("SELECT TO_CHAR(serial#) FROM v$session WHERE sid = {sid}"),
    )
    .await
    .unwrap();
    let kill = format!("ALTER SYSTEM KILL SESSION '{sid},{serial}' IMMEDIATE");
    run(admin, &kill).await.completed();
    // The server closes the connection a moment after it answered.
    tokio::time::sleep(Duration::from_secs(2)).await;
}

async fn a_killed_session_opens_again_only_when_it_held_nothing(fixture: &OracleFixture) {
    let session = connect(fixture).await;
    let admin = as_admin(fixture).await;
    run(&admin, &format!("CREATE TABLE {OWNER}.once (id NUMBER)"))
        .await
        .completed();
    cell(&session, "SELECT COUNT(*) FROM once").await.unwrap();
    kill(&admin, &session).await;

    let counted = cell(&session, "SELECT COUNT(*) FROM once").await;

    assert_eq!(counted.as_deref(), Some("0"));
    assert!(!session.is_lost());

    run(&session, "ALTER SESSION SET NLS_TERRITORY = 'FRANCE'")
        .await
        .completed();
    kill(&admin, &session).await;

    let lost = run(&session, "INSERT INTO once VALUES (1)").await;

    assert_eq!(lost.failure().code, "driver.connection_lost", "{:?}", lost.failure());
    assert!(session.is_lost());
    assert!(session.ping(None).await.is_err());
    assert!(!session.reopen(None).await.unwrap(), "its settings are gone");
    let written = cell(&admin, &format!("SELECT COUNT(*) FROM {OWNER}.once")).await;
    assert_eq!(written.as_deref(), Some("0"));
}

#[tokio::test]
#[ignore = "requires docker"]
async fn an_account_of_one_session_browses_and_runs_on_it() {
    let fixture = start().await;
    let admin = as_admin(&fixture).await;
    let holder = connect(&fixture).await;
    run(&holder, "CREATE TABLE ledger (id NUMBER)").await.completed();
    holder.close().await.unwrap();
    for limiting in [
        "ALTER SYSTEM SET RESOURCE_LIMIT = TRUE".to_owned(),
        "CREATE PROFILE one_session LIMIT SESSIONS_PER_USER 1".to_owned(),
        format!("ALTER USER {OWNER} PROFILE one_session"),
    ] {
        run(&admin, &limiting).await.completed();
    }

    let session = connect(&fixture).await;
    let ledger = TableName {
        schema: Some(OWNER.to_owned()),
        name: "LEDGER".to_owned(),
    };
    session.begin(None).await.unwrap();
    run(&session, "INSERT INTO ledger VALUES (1)").await.completed();
    let columns = session.columns(ledger.clone(), None).await.unwrap();

    assert_eq!(columns.len(), 1);
    assert_eq!(
        session.transaction_state(None).await.unwrap(),
        TransactionStateTag::InTransaction
    );
    let unsaved = format!("SELECT COUNT(*) FROM {OWNER}.ledger");
    assert_eq!(cell(&admin, &unsaved).await.as_deref(), Some("0"));
    session.roll_back(None).await.unwrap();
    assert_eq!(
        cell(&session, "SELECT COUNT(*) FROM ledger").await.as_deref(),
        Some("0")
    );
    let sessions = format!("SELECT COUNT(*) FROM v$session WHERE username = '{OWNER}'");
    assert_eq!(cell(&admin, &sessions).await.as_deref(), Some("1"));

    let second = connect_engine(fixture_options(&fixture), password(&fixture), None, None).await;
    let error = info(second.map(|_| ()).expect_err("no room for a second"));
    assert_eq!(
        error.server.as_ref().and_then(|server| server.code.as_deref()),
        Some("ORA-02391"),
        "{error:?}"
    );
}
