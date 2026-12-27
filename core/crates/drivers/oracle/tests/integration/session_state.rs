use std::sync::Arc;
use std::time::Duration;

use tablepro_core::{
    CallOptions, Connection, DriverError, EditorSession, EditorSessionState, LossPhase, RunOptions, ServerCode,
    TransactionState, UserSql, WorkspaceSettings,
};
use tablepro_test_fixtures::OracleFixture;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::support::{
    CALL, Events, OWNER, connect, dial, fixture_options_as, owned, run_ok, scalar, session, setup, start, text, within,
};

const NEIGHBOUR: &str = "NEIGHBOUR";

const MOVES: &str = "CREATE FUNCTION wander(place VARCHAR2) RETURN NUMBER AS PRAGMA AUTONOMOUS_TRANSACTION; \
    BEGIN EXECUTE IMMEDIATE 'ALTER SESSION SET CURRENT_SCHEMA = ' || place; RETURN 1; END;";

async fn administrator(fixture: &OracleFixture) -> Arc<dyn Connection> {
    dial(fixture_options_as(
        fixture,
        &fixture.admin_credentials(),
        WorkspaceSettings::workspace(false),
    ))
    .await
    .expect("an administrator's connection")
}

async fn with_neighbour(fixture: &OracleFixture) -> Arc<dyn Connection> {
    let admin = administrator(fixture).await;
    setup(
        admin.as_ref(),
        &[
            "CREATE USER neighbour IDENTIFIED BY \"n-3ighbour\" DEFAULT TABLESPACE users QUOTA 1M ON users",
            "CREATE TABLE neighbour.fence (id NUMBER)",
            "GRANT SELECT ON neighbour.fence TO tablepro",
        ],
    )
    .await;
    admin
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_session_says_which_schema_it_is_in() {
    let fixture = start().await;
    with_neighbour(&fixture).await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &[MOVES]).await;
    let session = session(connection.as_ref()).await;
    assert_eq!(session.schema().as_deref(), Some(OWNER));

    for moving in [
        "ALTER SESSION SET CURRENT_SCHEMA = neighbour".to_owned(),
        "BEGIN EXECUTE IMMEDIATE 'ALTER SESSION SET CURRENT_SCHEMA = neighbour'; END;\n/".to_owned(),
        format!("SELECT {OWNER}.wander('neighbour') FROM dual"),
    ] {
        run_ok(session.as_ref(), &moving).await;
        assert_eq!(session.schema().as_deref(), Some(NEIGHBOUR), "{moving}");
        run_ok(session.as_ref(), "SELECT id FROM fence").await;
        session.use_schema(OWNER, within(CALL)).await.expect("back home");
        assert_eq!(session.schema().as_deref(), Some(OWNER));
    }

    let refused = session
        .use_schema("NOBODY", within(CALL))
        .await
        .expect_err("no such user");
    let DriverError::Server(diagnostics) = refused else {
        unreachable!("{refused:?}");
    };
    assert_eq!(diagnostics.code, Some(ServerCode::Oracle { number: 1435 }));
    assert_eq!(session.schema().as_deref(), Some(OWNER));
    assert_eq!(session.state(), EditorSessionState::Ready);

    run_ok(session.as_ref(), "SAVEPOINT here").await;
    session.use_schema(NEIGHBOUR, within(CALL)).await.expect("next door");
    assert_eq!(
        session.transaction_state(within(CALL)).await.expect("a state"),
        TransactionState::InTransaction
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_stopped_move_leaves_the_schema_the_server_is_in() {
    let fixture = start().await;
    with_neighbour(&fixture).await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    let mut stopped = 0;

    for step in 0..40 {
        let wanted = match session.schema().as_deref() {
            Some(OWNER) => NEIGHBOUR,
            _ => OWNER,
        };
        let cancel = CancellationToken::new();
        let stopping = cancel.clone();
        // A timer of the runtime counts whole milliseconds, and a move takes about one.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_micros(step * 50));
            stopping.cancel();
        });
        let moved = session
            .use_schema(wanted, CallOptions::new(Some(Instant::now() + CALL), cancel))
            .await;

        let said = session.schema();
        assert!(matches!(moved, Ok(()) | Err(DriverError::Cancelled)), "{moved:?}");
        assert_eq!(session.state(), EditorSessionState::Ready);
        stopped += u32::from(moved.is_err());
        let real = run_ok(
            session.as_ref(),
            "SELECT SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') FROM dual",
        )
        .await;
        assert_eq!(said, Some(text(&real.rows()[0][0])), "{step}: {moved:?}");
    }
    assert!(stopped > 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_session_says_which_temporary_rows_it_keeps() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let modern = connection.server_info().major >= 18;
    setup(
        connection.as_ref(),
        &[
            "CREATE GLOBAL TEMPORARY TABLE basket (id NUMBER) ON COMMIT PRESERVE ROWS",
            "CREATE GLOBAL TEMPORARY TABLE \"my scratch\" (id NUMBER) ON COMMIT PRESERVE ROWS",
            "CREATE GLOBAL TEMPORARY TABLE fleeting (id NUMBER) ON COMMIT DELETE ROWS",
            "CREATE PROCEDURE fill AS BEGIN INSERT INTO basket VALUES (1); END;",
        ],
    )
    .await;
    let session = session(connection.as_ref()).await;
    let held = async || {
        session
            .held_state(within(CALL))
            .await
            .expect("what is held")
            .temporary_tables
    };

    run_ok(session.as_ref(), "SAVEPOINT here; INSERT INTO fleeting VALUES (1)").await;
    assert_eq!(held().await, []);
    run_ok(session.as_ref(), "ROLLBACK; BEGIN fill; END;\n/").await;
    assert_eq!(held().await, [owned("BASKET")]);
    run_ok(session.as_ref(), "INSERT INTO \"my scratch\" VALUES (1)").await;
    assert_eq!(held().await, [owned("BASKET"), owned("my scratch")]);
    run_ok(session.as_ref(), "TRUNCATE TABLE basket; DELETE FROM \"my scratch\"").await;
    assert_eq!(held().await, []);

    if modern {
        run_ok(
            session.as_ref(),
            "CREATE PRIVATE TEMPORARY TABLE ora$ptt_mine (id NUMBER) ON COMMIT PRESERVE DEFINITION",
        )
        .await;
        assert_eq!(held().await, [owned("ORA$PTT_MINE")]);
    }
}

async fn cut(admin: &dyn Connection, session: &dyn EditorSession) {
    let sid = run_ok(session, "SELECT SYS_CONTEXT('USERENV', 'SID') FROM dual").await;
    let sid = text(&sid.rows()[0][0]);
    let serial = scalar(
        admin,
        &format!("SELECT TO_CHAR(serial#) FROM v$session WHERE sid = {sid}"),
    )
    .await;
    let kill = format!("ALTER SYSTEM DISCONNECT SESSION '{sid},{}' IMMEDIATE", text(&serial));
    setup(admin, &[kill.as_str()]).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let lost = session
        .run(
            UserSql::new("SELECT 1 FROM dual"),
            RunOptions::new(CancellationToken::new()),
            Box::new(Events::default()),
        )
        .await
        .expect_err("a closed connection");
    assert_eq!(
        lost,
        DriverError::ConnectionLost {
            during: LossPhase::Idle
        }
    );
    assert_eq!(session.state(), EditorSessionState::Lost);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_lost_session_comes_back_only_after_plain_reads() {
    let fixture = start().await;
    let admin = with_neighbour(&fixture).await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE FUNCTION tally RETURN NUMBER AS BEGIN RETURN 1; END;",
            "CREATE VIEW counted AS SELECT tally AS n FROM dual",
            "CREATE TABLE plain (id NUMBER)",
        ],
    )
    .await;

    let reader = session(connection.as_ref()).await;
    run_ok(reader.as_ref(), "SELECT id FROM plain").await;
    reader.use_schema(NEIGHBOUR, within(CALL)).await.expect("next door");
    cut(admin.as_ref(), reader.as_ref()).await;
    assert!(reader.reopen(within(CALL)).await.expect("a new connection"));
    assert_eq!(reader.state(), EditorSessionState::Ready);
    assert_eq!(reader.schema().as_deref(), Some(NEIGHBOUR));
    run_ok(reader.as_ref(), "SELECT id FROM fence").await;
    assert!(reader.reopen(within(CALL)).await.expect("nothing to do"));

    for held in [
        "SELECT tally FROM dual",
        "SELECT n FROM counted",
        "SELECT id FROM neighbour.fence",
        "ALTER SESSION SET NLS_TERRITORY = 'FRANCE'",
    ] {
        let changed = session(connection.as_ref()).await;
        run_ok(changed.as_ref(), held).await;
        cut(admin.as_ref(), changed.as_ref()).await;
        assert!(!changed.reopen(within(CALL)).await.expect("an answer"), "{held}");
        assert_eq!(changed.state(), EditorSessionState::Lost, "{held}");
    }

    let begun = session(connection.as_ref()).await;
    let control = begun.control().expect("the session's control");
    control.begin(within(CALL)).await.expect("a transaction");
    cut(admin.as_ref(), begun.as_ref()).await;
    assert!(!begun.reopen(within(CALL)).await.expect("an answer"));

    reader.close().await;
    assert!(!reader.reopen(within(CALL)).await.expect("an answer"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_server_is_named_by_its_own_banner_and_whole_release() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let server = connection.server_info();

    assert!(server.version.starts_with("Oracle "), "{}", server.version);
    // 21c leaves the update out of its banner: 21.0.0.0.0 for 21.3.0.0.0.
    assert!(
        server.version.contains(&format!("Release {}.", server.major)),
        "{} in {}",
        server.release,
        server.version
    );
    assert_eq!(server.release.split('.').count(), 5, "{}", server.release);
    assert_eq!(server.major, fixture.version().major());
}
