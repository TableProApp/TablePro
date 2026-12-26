//! Saves on a libSQL server beyond what the conformance suite checks.

use std::time::Duration;

use tablepro_core::ddl::{DraftType, TableDraft, diff_table};
use tablepro_core::{CallOptions, DriverError, EditorSessionState, RunEnd, TransactionState, Value};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::support::{CALL, batch, connect, count, rows, run, run_ok, session, setup, start, table, within};

/// More than one request's worth of statements, which must still commit or
/// roll back as one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_save_of_many_requests_is_one_transaction() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE t (id INTEGER PRIMARY KEY)"]).await;
    let inserts: Vec<String> = (1..=1_200).map(|id| format!("INSERT INTO t VALUES ({id})")).collect();
    let mut statements: Vec<&str> = inserts.iter().map(String::as_str).collect();

    let saved = connection
        .write_batch(&batch(&statements), within(CALL))
        .await
        .expect("a save");
    assert_eq!(saved.rows_affected.len(), 1_200);
    assert!(saved.rows_affected.iter().all(|rows| *rows == Some(1)));

    setup(connection.as_ref(), &["DELETE FROM t"]).await;
    statements.push("INSERT INTO t VALUES (1)");
    let refused = connection.write_batch(&batch(&statements), within(CALL)).await;
    assert!(
        matches!(
            &refused,
            Err(DriverError::RolledBack {
                statement_index: 1_200,
                ..
            })
        ),
        "{refused:?}"
    );
    assert_eq!(count(connection.as_ref(), "SELECT count(*) FROM t").await, 0);
    connection.close().await.expect("a close");
}

/// The rebuild turns foreign keys off for its own stream, copies the rows
/// and swaps the tables.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_type_change_rebuilds_the_table_and_keeps_its_children() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE parents (id INTEGER PRIMARY KEY, label TEXT)",
            "CREATE TABLE children (id INTEGER PRIMARY KEY, parent INTEGER REFERENCES parents (id) ON DELETE CASCADE)",
            "CREATE INDEX parents_by_label ON parents (label)",
            "INSERT INTO parents VALUES (1, 'one'), (2, 'two')",
            "INSERT INTO children VALUES (10, 1), (20, 2)",
        ],
    )
    .await;
    let parents = table("parents");
    let before = connection
        .fetch_table_definition(&parents, within(CALL))
        .await
        .expect("the definition");
    let mut draft = TableDraft::from_definition(&before);
    draft.columns[1].column_type = DraftType::Typed("BLOB".to_owned());
    let dialect = connection.dialect();
    let plan = dialect
        .ddl()
        .expect("a DDL dialect")
        .plan_alter_table(&before, &diff_table(&before, &draft))
        .expect("a plan");

    connection
        .write_batch(&plan.into_write_batch(parents.clone()), within(CALL))
        .await
        .expect("the rebuild");

    let after = connection
        .fetch_table_definition(&parents, within(CALL))
        .await
        .expect("the definition");
    assert_eq!(after.indexes, before.indexes);
    assert_eq!(count(connection.as_ref(), "SELECT count(*) FROM children").await, 2);
    let orphan = connection
        .write_batch(&batch(&["INSERT INTO children VALUES (30, 99)"]), within(CALL))
        .await;
    assert!(orphan.is_err(), "foreign keys hold again: {orphan:?}");
    connection.close().await.expect("a close");
}

/// The server ends a transaction that holds the lock once another writer
/// has waited five seconds for it. What follows must not land on its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_save_beside_an_open_transaction_takes_the_lock_or_changes_nothing() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE t (id INTEGER PRIMARY KEY)"]).await;
    let holder = session(connection.as_ref()).await;
    run_ok(holder.as_ref(), "BEGIN IMMEDIATE").await;
    run_ok(holder.as_ref(), "INSERT INTO t VALUES (1)").await;

    let saved = connection
        .write_batch(&batch(&["INSERT INTO t VALUES (2)"]), within(CALL))
        .await;

    let (commit, _) = run(holder.as_ref(), "COMMIT").await;
    let kept = rows(connection.as_ref(), "SELECT id FROM t ORDER BY id").await;
    let mut expected = Vec::new();
    if commit.end == RunEnd::Completed {
        expected.push(vec![Value::Int(1)]);
    }
    if saved.is_ok() {
        expected.push(vec![Value::Int(2)]);
    }
    assert_eq!(
        kept, expected,
        "the save gave {saved:?} and the commit {:?}",
        commit.end
    );
    assert!(!kept.is_empty(), "one of the two lands");
    holder.close().await;
    connection.close().await.expect("a close");
}

/// A stopped save rolls back at once, so the next one does not wait for
/// the server to let its stream expire.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_stopped_save_leaves_nothing_and_frees_the_lock() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE t (id INTEGER PRIMARY KEY)"]).await;
    let endless = "INSERT INTO t WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM r) SELECT n FROM r";
    let cancel = CancellationToken::new();
    let options = CallOptions::new(None, cancel.clone());
    let stopping = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        cancel.cancel();
    };

    let save = batch(&["INSERT INTO t VALUES (-1)", endless]);
    let (stopped, ()) = tokio::join!(connection.write_batch(&save, options), stopping);
    let asked = Instant::now();
    connection
        .write_batch(&batch(&["INSERT INTO t VALUES (-2)"]), within(CALL))
        .await
        .expect("the next save");

    assert!(
        matches!(&stopped, Err(DriverError::RolledBack { source, .. }) if **source == DriverError::Cancelled),
        "{stopped:?}"
    );
    assert!(asked.elapsed() < Duration::from_secs(3), "{:?}", asked.elapsed());
    assert_eq!(
        rows(connection.as_ref(), "SELECT id FROM t").await,
        [vec![Value::Int(-2)]]
    );
    connection.close().await.expect("a close");
}

/// Its caller closes the connection while a tab holds a transaction.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_closed_session_rolls_its_transaction_back() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE t (id INTEGER PRIMARY KEY)"]).await;
    let tab = session(connection.as_ref()).await;
    let (begun, _) = run(tab.as_ref(), "BEGIN IMMEDIATE; INSERT INTO t VALUES (1)").await;
    assert_eq!(begun.transaction_state, TransactionState::InTransaction);

    tab.close().await;

    assert_eq!(tab.state(), EditorSessionState::Lost);
    let asked = Instant::now();
    connection
        .write_batch(&batch(&["INSERT INTO t VALUES (2)"]), within(CALL))
        .await
        .expect("a save");
    assert!(asked.elapsed() < Duration::from_secs(3), "{:?}", asked.elapsed());
    assert_eq!(
        rows(connection.as_ref(), "SELECT id FROM t").await,
        [vec![Value::Int(2)]]
    );
    connection.close().await.expect("a close");
}
