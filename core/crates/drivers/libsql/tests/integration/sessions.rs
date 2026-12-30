//! Editor sessions on a libSQL server, whose stream is what a tab's
//! transaction lives on.

use std::time::Duration;

use tablepro_core::{
    CallOptions, DriverError, EditorSessionState, LinkState, LossPhase, ReadOnlyRefusal, RowLimit, RunEnd, RunOptions,
    TransactionState, Value, WorkspaceSettings,
};
use tablepro_test_support::conformance::test_liveness;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::support::{
    batch, connect, connect_with, count, faulty_options, rows, run, run_ok, run_with, session, setup, start, statement,
    try_run,
};

fn state_call() -> CallOptions {
    crate::support::within(crate::support::CALL)
}

/// The server drops a stream after ten seconds without a request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_transaction_outlives_the_servers_idle_limit() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE t (id INTEGER PRIMARY KEY)"]).await;
    let tab = session(connection.as_ref()).await;
    run_ok(tab.as_ref(), "BEGIN").await;
    run_ok(tab.as_ref(), "INSERT INTO t VALUES (1)").await;

    tokio::time::sleep(Duration::from_secs(14)).await;

    let state = tab.transaction_state(state_call()).await.expect("a state");
    assert_eq!(state, TransactionState::InTransaction);
    run_ok(tab.as_ref(), "COMMIT").await;
    assert_eq!(count(connection.as_ref(), "SELECT count(*) FROM t").await, 1);
    tab.close().await;
    connection.close().await.expect("a close");
}

/// Another writer waits five seconds and takes the lock, which ends the
/// tab's transaction. What the tab sends next was meant for it, so it must
/// not land on its own, whether the keep-alive saw the end first or not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_statement_for_a_transaction_the_server_ended_does_not_run() {
    for wait in [Duration::ZERO, Duration::from_secs(5)] {
        let fixture = start().await;
        let connection = connect(&fixture, false).await;
        setup(connection.as_ref(), &["CREATE TABLE t (id INTEGER PRIMARY KEY)"]).await;
        let tab = session(connection.as_ref()).await;
        run_ok(tab.as_ref(), "BEGIN IMMEDIATE").await;
        run_ok(tab.as_ref(), "INSERT INTO t VALUES (1)").await;
        connection
            .write_batch(&batch(&["INSERT INTO t VALUES (2)"]), state_call())
            .await
            .expect("the other writer's save");
        tokio::time::sleep(wait).await;

        let (summary, _) = run(tab.as_ref(), "INSERT INTO t VALUES (3)").await;

        assert!(matches!(summary.end, RunEnd::Failed(_)), "{:?}", summary.end);
        assert_eq!(summary.transaction_state, TransactionState::Idle);
        assert_eq!(
            rows(connection.as_ref(), "SELECT id FROM t").await,
            [vec![Value::Int(2)]]
        );
        run_ok(tab.as_ref(), "INSERT INTO t VALUES (4)").await;
        tab.close().await;
        connection.close().await.expect("a close");
    }
}

/// The route drops while the keep-alive asks, and the user runs a
/// statement before it gives up. The transaction the statement was meant
/// for is gone, so it must not land on a new stream.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_run_that_waited_for_a_failed_keep_alive_does_not_land() {
    let fixture = start().await;
    let watching = connect(&fixture, false).await;
    setup(
        watching.as_ref(),
        &["CREATE TABLE t (id INTEGER PRIMARY KEY)", "INSERT INTO t VALUES (1)"],
    )
    .await;
    let (options, fault) = faulty_options(&fixture, WorkspaceSettings::workspace(false), test_liveness());
    let connection = connect_with(options).await;
    let tab = session(connection.as_ref()).await;
    run_ok(tab.as_ref(), "BEGIN; INSERT INTO t VALUES (2)").await;
    fault.stall_reads_after_write_containing("get_autocommit");
    let asked = Instant::now();
    while fault.stalls_triggered() == 0 {
        assert!(asked.elapsed() < Duration::from_secs(20), "the keep-alive never asked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let (ran, _) = try_run(tab.as_ref(), "DELETE FROM t", RunOptions::new(CancellationToken::new())).await;

    assert_eq!(
        ran.map(|summary| summary.end),
        Err(DriverError::ConnectionLost {
            during: LossPhase::Idle
        })
    );
    assert_eq!(tab.state(), EditorSessionState::Lost);
    tokio::time::timeout(Duration::from_secs(5), tab.lost())
        .await
        .expect("the loss to reach who waits for it");
    assert_eq!(rows(watching.as_ref(), "SELECT id FROM t").await, [vec![Value::Int(1)]]);
    connection.close().await.expect("a close");
    watching.close().await.expect("a close");
}

/// The server hangs up at a text value that is not valid UTF-8, on a tab
/// and on a table's page. No connection was lost, and the tab's
/// transaction is still there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_value_the_server_cannot_send_is_not_a_lost_connection() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE t (id INTEGER PRIMARY KEY, label TEXT)",
            "INSERT INTO t VALUES (1, 'one'), (2, CAST(x'ff' AS TEXT))",
        ],
    )
    .await;
    let says_why = |error: &DriverError| match error {
        DriverError::Server(diagnostics) => diagnostics.message.contains("UTF-8"),
        _ => false,
    };

    let page = connection
        .query_bound(
            &statement("SELECT id, label FROM t"),
            RowLimit::EDITOR_DEFAULT,
            state_call(),
        )
        .await;
    assert!(page.as_ref().is_err_and(says_why), "{page:?}");
    assert_eq!(connection.link_state(), LinkState::Live);

    let tab = session(connection.as_ref()).await;
    run_ok(tab.as_ref(), "BEGIN; INSERT INTO t VALUES (3, 'three')").await;
    let (summary, events) = run(tab.as_ref(), "SELECT id, label FROM t").await;
    assert!(
        matches!(&summary.end, RunEnd::Failed(error) if says_why(error)),
        "{:?}",
        summary.end
    );
    assert_eq!(summary.transaction_state, TransactionState::InTransaction);
    // The server sometimes hangs up before it has sent the row it read.
    let rows = events.rows();
    assert!(
        rows.is_empty() || rows == [vec![Value::Int(1), Value::Text("one".to_owned())]],
        "{rows:?}"
    );
    run_ok(tab.as_ref(), "COMMIT").await;
    assert_eq!(count(connection.as_ref(), "SELECT count(*) FROM t").await, 3);
    tab.close().await;
    connection.close().await.expect("a close");
}

/// Stop ends a tab's transaction, so its lock must not make the next
/// writer wait for the stream to expire.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_stopped_result_frees_the_lock_of_its_transaction() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE t (id INTEGER PRIMARY KEY)"]).await;
    let tab = session(connection.as_ref()).await;
    run_ok(tab.as_ref(), "BEGIN IMMEDIATE; INSERT INTO t VALUES (1)").await;
    let cancel = CancellationToken::new();
    let stopping = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        cancel.cancel();
    };

    let endless = "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT n FROM r";
    let running = run_with(tab.as_ref(), endless, RunOptions::new(cancel.clone()));
    let ((summary, _), ()) = tokio::join!(running, stopping);
    assert_eq!(summary.end, RunEnd::Cancelled);
    assert_eq!(summary.transaction_state, TransactionState::Idle);
    let asked = Instant::now();
    connection
        .write_batch(&batch(&["INSERT INTO t VALUES (2)"]), state_call())
        .await
        .expect("the next save");

    assert!(asked.elapsed() < Duration::from_secs(3), "{:?}", asked.elapsed());
    assert_eq!(
        rows(connection.as_ref(), "SELECT id FROM t").await,
        [vec![Value::Int(2)]]
    );
    tab.close().await;
    connection.close().await.expect("a close");
}

/// A mistyped statement ends the run and nothing else, as in SQLite.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_statement_that_does_not_parse_keeps_the_transaction() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE t (id INTEGER PRIMARY KEY)"]).await;
    let tab = session(connection.as_ref()).await;
    run_ok(tab.as_ref(), "BEGIN; INSERT INTO t VALUES (1)").await;

    for wrong in ["SELEC 1", "SELECT * FROM missing", "INSERT INTO t VALUES (1)"] {
        let (summary, _) = run(tab.as_ref(), wrong).await;
        assert!(
            matches!(summary.end, RunEnd::Failed(DriverError::Server(_))),
            "{wrong}: {:?}",
            summary.end
        );
        assert_eq!(summary.transaction_state, TransactionState::InTransaction, "{wrong}");
    }

    run_ok(tab.as_ref(), "COMMIT").await;
    assert_eq!(count(connection.as_ref(), "SELECT count(*) FROM t").await, 1);
    tab.close().await;
    connection.close().await.expect("a close");
}

/// The rows past the limit are not shown, and the insert still happens.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_row_limit_does_not_undo_a_write_that_returns_rows() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE t (id INTEGER PRIMARY KEY)"]).await;
    let tab = session(connection.as_ref()).await;
    let limit = RowLimit::new(2).expect("a limit");
    let inserts = [
        "INSERT INTO t VALUES (1), (2), (3), (4) RETURNING id",
        "WITH more(n) AS (VALUES (5), (6), (7), (8)) INSERT INTO t SELECT n FROM more RETURNING id",
    ];

    for (done, insert) in (1..).zip(inserts) {
        let options = RunOptions::new(CancellationToken::new()).with_row_limit(limit);
        let (summary, events) = run_with(tab.as_ref(), insert, options).await;
        assert_eq!(summary.end, RunEnd::Completed);
        assert_eq!(events.rows().len(), 2);
        assert_eq!(count(connection.as_ref(), "SELECT count(*) FROM t").await, done * 4);
    }
    tab.close().await;
    connection.close().await.expect("a close");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_pragma_holds_for_the_tab_that_set_it() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let tab = session(connection.as_ref()).await;
    let other = session(connection.as_ref()).await;

    run_ok(tab.as_ref(), "PRAGMA foreign_keys = OFF").await;

    let here = run_ok(tab.as_ref(), "PRAGMA foreign_keys").await.rows();
    let there = run_ok(other.as_ref(), "PRAGMA foreign_keys").await.rows();
    assert_eq!(here, [vec![Value::Int(0)]]);
    assert_eq!(there, [vec![Value::Int(1)]]);
    tab.close().await;
    other.close().await;
    connection.close().await.expect("a close");
}

/// The server enforces no read-only connection, so nothing a user can
/// write may get past the check: not after a read, nor under a CTE.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_read_only_tab_runs_no_statement_that_writes() {
    let fixture = start().await;
    let writable = connect(&fixture, false).await;
    setup(writable.as_ref(), &["CREATE TABLE t (id INTEGER PRIMARY KEY)"]).await;
    let connection = connect(&fixture, true).await;
    let tab = session(connection.as_ref()).await;
    let writes = [
        "INSERT INTO t VALUES (1)",
        "SELECT 1; INSERT INTO t VALUES (1)",
        "/* SELECT */ ;; INSERT INTO t VALUES (1)",
        "WITH more(n) AS (VALUES (5)) INSERT INTO t SELECT n FROM more RETURNING id",
        "PRAGMA user_version = 4",
        "CREATE TABLE u (id INTEGER)",
        "BEGIN IMMEDIATE",
    ];

    for write in writes {
        let (summary, _) = run(tab.as_ref(), write).await;
        assert_eq!(
            summary.end,
            RunEnd::Failed(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard)),
            "{write}"
        );
    }
    run_ok(
        tab.as_ref(),
        "SELECT count(*) FROM t; EXPLAIN QUERY PLAN SELECT * FROM t; PRAGMA table_info(t)",
    )
    .await;

    assert_eq!(count(writable.as_ref(), "SELECT count(*) FROM t").await, 0);
    assert_eq!(count(writable.as_ref(), "SELECT count(*) FROM sqlite_schema").await, 1);
    tab.close().await;
    connection.close().await.expect("a close");
    writable.close().await.expect("a close");
}
