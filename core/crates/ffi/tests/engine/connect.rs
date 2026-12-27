use std::time::{Duration, Instant};

use secrecy::SecretString;
use tablepro_ffi::{
    CancelToken, ConnectionWarningTag, CoreError, EngineOptions, TlsModeTag, TlsSettings, connect_engine,
};
use tablepro_test_fixtures::OracleFixture;
use tokio::net::TcpListener;

use crate::support::{as_admin, cell, connect, fixture_options, info, options, password, run, start};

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

    a_killed_session_is_lost(&fixture).await;
}

async fn a_killed_session_is_lost(fixture: &OracleFixture) {
    let session = connect(fixture).await;
    let admin = as_admin(fixture).await;
    let sid = cell(&session, "SELECT SYS_CONTEXT('USERENV', 'SID') FROM dual")
        .await
        .unwrap();
    let serial = cell(
        &admin,
        &format!("SELECT TO_CHAR(serial#) FROM v$session WHERE sid = {sid}"),
    )
    .await
    .unwrap();
    let kill = format!("ALTER SYSTEM KILL SESSION '{sid},{serial}' IMMEDIATE");
    run(&admin, &kill).await.completed();

    let ended = run(&session, "SELECT 1 FROM dual").await;

    ended.failure();
    assert!(session.is_lost());
    assert!(session.ping(None).await.is_err());
    assert!(session.reopen(None).await.unwrap(), "it held nothing");
    assert!(!session.is_lost());
    run(&session, "SELECT 1 FROM dual").await.completed();
}
