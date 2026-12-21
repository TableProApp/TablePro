//! Editor sessions and the workspace connection, side by side.

use std::time::Duration;

use tablepro_core::column::ColumnOrigin;
use tablepro_core::meta::TableRef;
use tablepro_core::{
    BusyReason, CallOptions, DriverError, EditorSession, EditorSessionOptions, EditorSessionState, ErrorCategory,
    ReadStatement, ResultEvent, RowLimit, RunEnd, RunOptions, TransactionState, Truncation, UserSql, Value,
    WorkspaceSettings, WriteKind,
};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::sqlite_engine::create_database;
use crate::support::{Collected, TestFile, apply, batch, call, connect, query, run, run_with, statement};

const UNBOUNDED: &str = "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT count(*) FROM r";

#[tokio::test]
async fn temp_table_visible_across_runs() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();

    run(
        session.as_ref(),
        "CREATE TEMP TABLE scratch (a); INSERT INTO scratch VALUES (7)",
    )
    .await;
    let (summary, collected) = run(session.as_ref(), "SELECT a FROM scratch").await;

    assert_eq!(summary.end, RunEnd::Completed);
    assert_eq!(collected.rows(), vec![vec![Value::Int(7)]]);
    session.close().await;
    connection.close().await.unwrap();
}

/// sqlite re-prepares a statement whose table changed shape, so the same
/// text can come back with more columns than the first run had.
#[tokio::test]
async fn select_star_after_add_column_reads_the_new_column() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();
    run(session.as_ref(), "CREATE TABLE grown (a); INSERT INTO grown VALUES (1)").await;
    run(session.as_ref(), "SELECT * FROM grown").await;

    run(session.as_ref(), "ALTER TABLE grown ADD COLUMN b DEFAULT 2").await;
    let (summary, collected) = run(session.as_ref(), "SELECT * FROM grown").await;

    assert_eq!(summary.end, RunEnd::Completed);
    assert_eq!(collected.rows(), vec![vec![Value::Int(1), Value::Int(2)]]);
    session.close().await;
    connection.close().await.unwrap();
}

/// A comment left open at the end makes the script unfinished, which
/// must not merge its statements into one run under the first header.
#[tokio::test]
async fn an_unterminated_comment_keeps_each_statement_its_own_columns() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();

    let (summary, collected) = run(session.as_ref(), "SELECT 1 AS a; SELECT 2 AS b, 3 AS c /* open").await;

    assert_eq!(summary.end, RunEnd::Completed);
    let headers: Vec<Vec<String>> = collected
        .events()
        .into_iter()
        .filter_map(|event| match event {
            ResultEvent::ResultSetStarted { columns } => {
                Some(columns.iter().map(|column| column.name.clone()).collect())
            }
            _ => None,
        })
        .collect();
    assert_eq!(headers, [vec!["a".to_owned()], vec!["b".to_owned(), "c".to_owned()]]);
    assert_eq!(
        collected.rows(),
        vec![vec![Value::Int(1)], vec![Value::Int(2), Value::Int(3)]]
    );
    session.close().await;
    connection.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recursive_cte_cancelled() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();
    let cancel = CancellationToken::new();
    let stopper = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        stopper.cancel();
    });

    let started = Instant::now();
    let (summary, _) = run_with(session.as_ref(), UNBOUNDED, RunOptions::new(cancel)).await;

    assert_eq!(summary.end, RunEnd::Cancelled);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "the cancel took {:?}",
        started.elapsed()
    );
    assert_eq!(session.state(), EditorSessionState::Ready);
    let (after, _) = run(session.as_ref(), "SELECT 1").await;
    assert_eq!(after.end, RunEnd::Completed);
    session.close().await;
    connection.close().await.unwrap();
}

/// The interrupt reaches a statement only every thousand instructions,
/// and the DELETE needs fewer, so only not starting it keeps the row.
#[tokio::test]
async fn a_stop_during_one_statement_runs_nothing_after_it() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();
    let (created, _) = run(
        session.as_ref(),
        "CREATE TABLE t (id INTEGER PRIMARY KEY); INSERT INTO t VALUES (1)",
    )
    .await;
    assert_eq!(created.end, RunEnd::Completed);
    let cancel = CancellationToken::new();
    let collected = Collected::default();

    let summary = session
        .run(
            UserSql::new("SELECT 1; DELETE FROM t"),
            RunOptions::new(cancel.clone()),
            collected.cancelling(cancel),
        )
        .await
        .unwrap();

    assert_eq!(summary.end, RunEnd::Cancelled);
    assert_eq!(session.state(), EditorSessionState::Ready);
    let (_, counted) = run(session.as_ref(), "SELECT count(*) FROM t").await;
    assert_eq!(counted.rows(), vec![vec![Value::Int(1)]]);
    session.close().await;
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_run_past_its_deadline_times_out_on_the_server() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();
    let bounded = RunOptions::new(CancellationToken::new()).with_deadline(Some(Duration::from_millis(200)));

    let (summary, _) = run_with(session.as_ref(), UNBOUNDED, bounded).await;

    assert_eq!(summary.end, RunEnd::TimedOut { server_cancelled: true });
    session.close().await;
    connection.close().await.unwrap();
}

#[tokio::test]
async fn transaction_state_after_begin_in_transaction() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(connection.as_ref(), &["CREATE TABLE t (a)"]).await.unwrap();
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();

    let (begun, _) = run(session.as_ref(), "BEGIN; INSERT INTO t VALUES (1)").await;
    let asked = session.transaction_state(call()).await.unwrap();
    let (committed, _) = run(session.as_ref(), "COMMIT").await;

    assert_eq!(begun.transaction_state, TransactionState::InTransaction);
    assert_eq!(asked, TransactionState::InTransaction);
    assert_eq!(committed.transaction_state, TransactionState::Idle);
    assert_eq!(session.transaction_state(call()).await.unwrap(), TransactionState::Idle);
    session.close().await;
    connection.close().await.unwrap();
}

#[tokio::test]
async fn begin_insert_big_select_commit_persists() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(connection.as_ref(), &["CREATE TABLE t (a)"]).await.unwrap();
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();
    let limited = RunOptions::new(CancellationToken::new()).with_row_limit(RowLimit::new(10).unwrap());

    run(session.as_ref(), "BEGIN; INSERT INTO t VALUES (1)").await;
    let (big, collected) = run_with(
        session.as_ref(),
        "WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r WHERE n < 100000) SELECT n FROM r; INSERT INTO t VALUES (2)",
        limited,
    )
    .await;
    let (committed, _) = run(session.as_ref(), "COMMIT").await;

    assert_eq!(big.end, RunEnd::Completed);
    assert_eq!(collected.rows().len(), 10);
    let finished: Vec<_> = collected
        .events()
        .into_iter()
        .filter_map(|event| match event {
            tablepro_core::ResultEvent::ResultSetFinished { truncation, .. } => Some(truncation),
            _ => None,
        })
        .collect();
    assert_eq!(finished, [Truncation::ReadPastLimit]);
    assert_eq!(committed.end, RunEnd::Completed);
    let persisted = query(connection.as_ref(), "SELECT count(*) FROM t").await;
    assert_eq!(
        persisted.rows[0][0],
        Value::Int(2),
        "the statement after the limited read did not land"
    );
    session.close().await;
    connection.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn session_read_concurrent_with_workspace_write_busy_or_commit_never_hangs() {
    let file = TestFile::new().await;
    let settings = WorkspaceSettings {
        lock_timeout: Duration::from_millis(500),
        ..WorkspaceSettings::workspace(false)
    };
    let connection = connect(file.endpoint(), settings).await.unwrap();
    apply(connection.as_ref(), &["CREATE TABLE t (a)", "INSERT INTO t VALUES (1)"])
        .await
        .unwrap();
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();
    // An open read transaction holds a shared lock until it ends.
    run(session.as_ref(), "BEGIN; SELECT a FROM t").await;

    let started = Instant::now();
    let written = connection
        .write_batch(&batch(WriteKind::RowChanges, &["INSERT INTO t VALUES (2)"]), call())
        .await;
    let elapsed = started.elapsed();

    let acceptable = match &written {
        Ok(_) => true,
        Err(DriverError::RolledBack { source, .. }) => matches!(**source, DriverError::Busy(BusyReason::FileLocked)),
        Err(DriverError::Busy(BusyReason::FileLocked)) => true,
        Err(_) => false,
    };
    assert!(acceptable, "{written:?}");
    assert!(elapsed < Duration::from_secs(5), "the write took {elapsed:?}");
    run(session.as_ref(), "COMMIT").await;
    let after = connection
        .write_batch(&batch(WriteKind::RowChanges, &["INSERT INTO t VALUES (3)"]), call())
        .await;
    assert!(
        after.is_ok(),
        "the connection is unusable after a busy commit: {after:?}"
    );
    session.close().await;
    connection.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn write_interrupt_before_commit_rolls_back() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(connection.as_ref(), &["CREATE TABLE t (a)"]).await.unwrap();
    let cancel = CancellationToken::new();
    let stopper = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        stopper.cancel();
    });
    let slow = batch(
        WriteKind::RowChanges,
        &[
            "INSERT INTO t VALUES (1)",
            "INSERT INTO t SELECT n FROM (WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT n FROM r)",
        ],
    );

    let written = connection.write_batch(&slow, CallOptions::new(None, cancel)).await;

    assert!(
        matches!(&written, Err(DriverError::RolledBack { statement_index: 1, source }) if **source == DriverError::Cancelled),
        "{written:?}"
    );
    let rows = query(connection.as_ref(), "SELECT count(*) FROM t").await;
    assert_eq!(rows.rows[0][0], Value::Int(0), "a stopped save left rows behind");
    connection.close().await.unwrap();
}

/// ON CONFLICT ROLLBACK ends the transaction inside SQLite before the
/// batch gets to roll back itself; the workspace connection, and the
/// temporary table on it, must survive that.
#[tokio::test]
async fn a_batch_sqlite_already_rolled_back_keeps_its_connection() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE t (a INTEGER UNIQUE ON CONFLICT ROLLBACK)",
            "INSERT INTO t VALUES (1)",
            "CREATE TEMP TABLE kept (a)",
        ],
    )
    .await
    .unwrap();

    let written = connection
        .write_batch(
            &batch(
                WriteKind::RowChanges,
                &["INSERT INTO t VALUES (2)", "INSERT INTO t VALUES (1)"],
            ),
            call(),
        )
        .await;

    assert!(
        matches!(&written, Err(DriverError::RolledBack { statement_index: 1, .. })),
        "{written:?}"
    );
    let rows = query(connection.as_ref(), "SELECT count(*) FROM t").await;
    assert_eq!(rows.rows[0][0], Value::Int(1));
    let kept = query(connection.as_ref(), "SELECT count(*) FROM temp.kept").await;
    assert_eq!(kept.rows[0][0], Value::Int(0), "the workspace connection was replaced");
    let after = connection
        .write_batch(&batch(WriteKind::RowChanges, &["INSERT INTO t VALUES (3)"]), call())
        .await;
    assert!(after.is_ok(), "{after:?}");
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_second_run_while_one_is_going_is_refused() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();
    let cancel = CancellationToken::new();
    let first = run_with(session.as_ref(), UNBOUNDED, RunOptions::new(cancel.clone()));
    let second = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        let refused = session
            .run(
                tablepro_core::UserSql::new("SELECT 1"),
                RunOptions::new(CancellationToken::new()),
                crate::support::Collected::default().sink(),
            )
            .await;
        cancel.cancel();
        refused
    };

    let ((summary, _), refused) = tokio::join!(first, second);

    assert!(matches!(refused, Err(DriverError::EditorSessionBusy)), "{refused:?}");
    assert_eq!(summary.end, RunEnd::Cancelled);
    session.close().await;
    assert_eq!(session.state(), EditorSessionState::Lost);
    connection.close().await.unwrap();
}

#[tokio::test]
async fn stream_read_sends_every_row_and_refuses_writes() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &[
            "CREATE TABLE t (a)",
            "INSERT INTO t SELECT value FROM json_each('[1,2,3,4,5,6,7,8,9,10]')",
        ],
    )
    .await
    .unwrap();
    let generated = crate::support::Collected::default();
    let written = crate::support::Collected::default();

    let streamed = connection
        .stream_read(
            &ReadStatement::Generated(statement("SELECT a FROM t ORDER BY a")),
            generated.sink(),
            call(),
        )
        .await
        .unwrap();
    let refused = connection
        .stream_read(
            &ReadStatement::User(UserSql::new("SELECT 1; INSERT INTO t VALUES (11)")),
            written.sink(),
            call(),
        )
        .await;

    assert_eq!(streamed.rows, 10);
    assert_eq!(generated.rows().len(), 10);
    assert!(matches!(
        generated.events().first(),
        Some(ResultEvent::ResultSetStarted { .. })
    ));
    assert!(matches!(
        generated.events().last(),
        Some(ResultEvent::ResultSetFinished {
            retained: 10,
            truncation: Truncation::Complete,
            ..
        })
    ));
    assert!(
        matches!(&refused, Err(error) if error.category() == ErrorCategory::ReadOnly),
        "{refused:?}"
    );
    let rows = query(connection.as_ref(), "SELECT count(*) FROM t").await;
    assert_eq!(rows.rows[0][0], Value::Int(10));
    connection.close().await.unwrap();
}

/// A stopped streamed read returns only once its own connection has shut the file, also when the read is dropped past
/// its grace for a sink that never answers, so a session closed next holds none of it (#5158).
#[cfg(unix)]
#[tokio::test]
async fn a_stopped_stream_read_has_shut_its_own_connection_when_it_returns() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &["CREATE VIEW endless AS WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT x FROM c"],
    )
    .await
    .unwrap();
    let endless = ReadStatement::User(UserSql::new("SELECT x FROM endless"));
    let before = crate::support::descriptors_on(&file.path);

    for _ in 0..5 {
        let cancel = CancellationToken::new();
        let collected = Collected::default();
        let stopped = connection
            .stream_read(
                &endless,
                collected.cancelling(cancel.clone()),
                CallOptions::new(None, cancel),
            )
            .await;
        assert!(stopped.is_err(), "{stopped:?}");
        assert_eq!(
            crate::support::descriptors_on(&file.path),
            before,
            "a cancelled read still holds its file"
        );
    }
    let cancel = CancellationToken::new();
    let stalled = connection
        .stream_read(
            &endless,
            Box::new(Stalling(Some(cancel.clone()))),
            CallOptions::new(None, cancel),
        )
        .await;

    assert!(
        matches!(stalled, Err(DriverError::ConnectionLost { .. })),
        "{stalled:?}"
    );
    assert_eq!(
        crate::support::descriptors_on(&file.path),
        before,
        "a read dropped past its grace still holds its file"
    );
    connection.close().await.unwrap();
}

// Cancels the read at its first rows and then never answers, so the call gives the read up after its grace.
#[cfg(unix)]
struct Stalling(Option<CancellationToken>);

#[cfg(unix)]
#[async_trait::async_trait]
impl tablepro_core::ResultSink for Stalling {
    async fn accept(&mut self, event: ResultEvent) -> tablepro_core::SinkFlow {
        if matches!(event, ResultEvent::Rows(_))
            && let Some(cancel) = self.0.take()
        {
            cancel.cancel();
            std::future::pending::<()>().await;
        }
        tablepro_core::SinkFlow::Continue
    }
}

/// A read-only open still lets SQLite attach another file, write a copy
/// of the database with `VACUUM INTO`, and set pragmas, and sqlx runs
/// every statement a text holds.
#[tokio::test]
async fn a_read_attaches_nothing_sets_no_pragma_and_runs_one_statement() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(connection.as_ref(), &["CREATE TABLE t (a)", "INSERT INTO t VALUES (1)"])
        .await
        .unwrap();
    let copy = file.directory().join("copy.db");
    let copy_name = copy.display().to_string();
    let attach = format!("ATTACH '{}' AS other", file.path.display());
    let vacuum = format!("VACUUM INTO '{copy_name}'");
    let hidden = format!("SELECT $1('); VACUUM INTO '{copy_name}'; --'");
    let other = TestFile::new().await;
    let pages = format!(
        "SELECT $1(') AS pgno, 2 AS data WHERE 0; ATTACH DATABASE '{}' AS other; \
         SELECT pgno, hex(data) FROM sqlite_dbpage('other'); --'",
        other.path.display()
    );

    for sql in [
        vacuum.as_str(),
        attach.as_str(),
        hidden.as_str(),
        pages.as_str(),
        "PRAGMA foreign_keys = OFF",
        "EXPLAIN PRAGMA hard_heap_limit = 1",
        "PRAGMA user_version = 7",
        "SELECT 1; SELECT 2",
    ] {
        let collected = Collected::default();
        let refused = connection
            .stream_read(&ReadStatement::User(UserSql::new(sql)), collected.sink(), call())
            .await;
        assert!(refused.is_err(), "{sql}: {refused:?}");
    }
    assert!(!copy.exists());

    for sql in ["PRAGMA table_info(t)", "SELECT a FROM t", "SELECT a FROM t; -- note"] {
        let collected = Collected::default();
        let read = connection
            .stream_read(&ReadStatement::User(UserSql::new(sql)), collected.sink(), call())
            .await;
        assert!(read.is_ok(), "{sql}: {read:?}");
        assert!(!collected.rows().is_empty(), "{sql}");
    }
    connection.close().await.unwrap();
}

/// SQLite takes a NUL as the end of the text, and sqlx then prepares what
/// follows it again and again without moving on.
#[tokio::test]
async fn a_statement_holding_a_nul_is_refused_at_once() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();
    let collected = Collected::default();

    let read = tokio::time::timeout(
        Duration::from_secs(5),
        connection.stream_read(
            &ReadStatement::User(UserSql::new("SELECT 1\u{0}")),
            collected.sink(),
            call(),
        ),
    )
    .await
    .expect("the read came back");
    let (summary, ran) = tokio::time::timeout(Duration::from_secs(5), run(session.as_ref(), "SELECT 1\u{0}; SELECT 2"))
        .await
        .expect("the run came back");

    assert!(read.is_err(), "{read:?}");
    assert!(collected.rows().is_empty());
    assert!(matches!(summary.end, RunEnd::Failed(_)), "{:?}", summary.end);
    assert!(ran.rows().is_empty(), "a statement before the NUL ran");
    session.close().await;
    connection.close().await.unwrap();
}

fn traced(schema: Option<&str>, table: &str, column: &str) -> Option<ColumnOrigin> {
    Some(ColumnOrigin::new(
        TableRef::new(schema.map(str::to_owned), table),
        column,
    ))
}

async fn origins(session: &dyn EditorSession, sql: &str) -> Vec<Option<ColumnOrigin>> {
    let (summary, collected) = run(session, sql).await;
    assert_eq!(summary.end, RunEnd::Completed, "{sql}");
    collected
        .events()
        .into_iter()
        .find_map(|event| match event {
            ResultEvent::ResultSetStarted { columns } => {
                Some(columns.iter().map(|column| column.origin.clone()).collect())
            }
            _ => None,
        })
        .unwrap()
}

#[tokio::test]
async fn only_a_plain_read_of_a_permanent_table_traces_its_columns() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();
    let other = file.directory().join("other.sqlite3");
    create_database(&other).await.unwrap();
    let other = other.display().to_string().replace('\'', "''");
    let setup = format!(
        "CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT, b INTEGER); INSERT INTO t VALUES (1, 'x', 2); \
         CREATE VIEW v AS SELECT * FROM t; CREATE TABLE \"a.b\" (id INTEGER PRIMARY KEY); \
         CREATE TEMP TABLE tt (id INTEGER PRIMARY KEY); \
         CREATE TABLE s (id INTEGER PRIMARY KEY); CREATE TEMP VIEW s AS SELECT * FROM main.s; \
         ATTACH DATABASE '{other}' AS other; CREATE TABLE other.w (id INTEGER PRIMARY KEY, c INTEGER)"
    );
    let (made, _) = run(session.as_ref(), &setup).await;
    assert_eq!(made.end, RunEnd::Completed);
    let table = |column: &str| traced(None, "t", column);
    let session = session.as_ref();

    assert_eq!(
        origins(session, "SELECT * FROM t").await,
        [table("id"), table("a"), table("b")]
    );
    assert_eq!(
        origins(session, "SELECT * FROM main.t").await,
        [table("id"), table("a"), table("b")]
    );
    assert_eq!(
        origins(session, "SELECT a AS x, id FROM t").await,
        [table("a"), table("id")]
    );
    assert_eq!(
        origins(session, "SELECT id, b + 1 AS c FROM t").await,
        [table("id"), None]
    );
    assert_eq!(origins(session, "SELECT * FROM v").await, [None, None, None]);
    assert_eq!(origins(session, "SELECT * FROM tt").await, [None]);
    assert_eq!(
        origins(session, "SELECT * FROM s").await,
        [None],
        "a temp view over main.s"
    );
    assert_eq!(
        origins(session, "SELECT * FROM main.s").await,
        [traced(None, "s", "id")]
    );
    assert_eq!(
        origins(session, "SELECT * FROM \"a.b\"").await,
        [traced(None, "a.b", "id")]
    );
    assert_eq!(
        origins(session, "SELECT * FROM other.w").await,
        [traced(Some("other"), "w", "id"), traced(Some("other"), "w", "c")]
    );
    assert_eq!(
        origins(session, "SELECT id, a FROM t UNION ALL SELECT id, c FROM other.w").await,
        [None, None]
    );
    assert_eq!(
        origins(session, "SELECT (SELECT a FROM t) AS s, id FROM t").await,
        [None, None]
    );
    session.close().await;
    connection.close().await.unwrap();
}

#[tokio::test]
async fn a_read_inside_a_transaction_traces_nothing() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &["CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT)"],
    )
    .await
    .unwrap();
    let session = connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap();

    let (begun, _) = run(session.as_ref(), "BEGIN").await;
    let inside = origins(session.as_ref(), "SELECT * FROM t").await;
    let (committed, _) = run(session.as_ref(), "COMMIT").await;
    let after = origins(session.as_ref(), "SELECT * FROM t").await;

    assert_eq!(begun.transaction_state, TransactionState::InTransaction);
    assert_eq!(inside, [None, None]);
    assert_eq!(committed.transaction_state, TransactionState::Idle);
    assert_eq!(after, [traced(None, "t", "id"), traced(None, "t", "a")]);
    session.close().await;
    connection.close().await.unwrap();
}
