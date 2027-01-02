//! Saves and imports on a live D1 database.

use tablepro_core::dml::{build_delete, build_insert, build_multi_row_insert, build_update};
use tablepro_core::edit::CellInput;
use tablepro_core::{ColumnInfo, DriverError, TableRef, Value};

use crate::support::{CALL, browsed, close, connect, live, rows, save, setup, statement, within};

const LARGE: i64 = 9_007_199_254_740_993;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Cloudflare D1 credentials in TABLEPRO_D1_*"]
async fn a_save_writes_each_value_as_it_is_and_counts_its_rows() {
    let Some(live) = live() else {
        return;
    };
    let connection = connect(&live, false).await;
    setup(
        connection.as_ref(),
        &[
            "DROP TABLE IF EXISTS \"tablepro-throwaway-saves\"",
            "CREATE TABLE \"tablepro-throwaway-saves\" (id INTEGER PRIMARY KEY, n INTEGER, any_kind, t TEXT, b BLOB)",
        ],
    )
    .await;
    let saves = browsed(connection.as_ref(), "tablepro-throwaway-saves").await;
    let dialect = connection.dialect();
    let insert = |id: i64| {
        let cells = [
            Value::Int(id),
            Value::Int(LARGE),
            Value::Int(5),
            Value::Text("it's".to_owned()),
            Value::Bytes(vec![0, 255]),
        ]
        .map(CellInput::Value);
        build_insert(&*dialect, &saves.table, &saves.columns, &cells).expect("an insert")
    };

    let report = connection
        .write_batch(&save(&saves.table, vec![insert(1), insert(LARGE)]), within(CALL))
        .await
        .expect("the inserts");
    assert_eq!(report.rows_affected, vec![Some(1), Some(1)]);
    let stored = "SELECT CAST(id AS TEXT), typeof(n), CAST(n AS TEXT), typeof(any_kind), t, hex(b) \
                  FROM \"tablepro-throwaway-saves\" ORDER BY id";
    let row = |id: &str| {
        [id, "integer", "9007199254740993", "integer", "it's", "00FF"]
            .map(|text| Value::Text(text.to_owned()))
            .to_vec()
    };
    assert_eq!(
        rows(connection.as_ref(), stored).await,
        vec![row("1"), row("9007199254740993")]
    );

    let update = build_update(
        &*dialect,
        &saves.table,
        &saves.columns,
        &saves.identity,
        &[Value::Int(LARGE)],
        &[
            (1, CellInput::Value(Value::Int(i64::MIN))),
            (3, CellInput::Value(Value::Null)),
        ],
        &[],
    )
    .expect("an update");
    let delete = build_delete(
        &*dialect,
        &saves.table,
        &saves.columns,
        &saves.identity,
        &[Value::Int(1)],
    )
    .expect("a delete");
    let report = connection
        .write_batch(&save(&saves.table, vec![update, delete.clone()]), within(CALL))
        .await
        .expect("the update and the delete");
    assert_eq!(report.rows_affected, vec![Some(1), Some(1)]);
    assert_eq!(
        rows(
            connection.as_ref(),
            "SELECT CAST(n AS TEXT), t FROM \"tablepro-throwaway-saves\""
        )
        .await,
        vec![vec![Value::Text(i64::MIN.to_string()), Value::Null]]
    );

    // The row is gone, so the same delete changes none and the save says so.
    let missed = connection
        .write_batch(&save(&saves.table, vec![delete]), within(CALL))
        .await;
    assert!(missed.is_err(), "{missed:?}");

    setup(connection.as_ref(), &["DROP TABLE \"tablepro-throwaway-saves\""]).await;
    close(connection).await;
}

/// Each statement lands on its own, and the error says which did.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Cloudflare D1 credentials in TABLEPRO_D1_*"]
async fn a_save_does_not_count_the_rows_a_trigger_changes() {
    let Some(live) = live() else {
        return;
    };
    let connection = connect(&live, false).await;
    setup(
        connection.as_ref(),
        &[
            "DROP TABLE IF EXISTS \"tablepro-throwaway-triggered\"",
            "CREATE TABLE \"tablepro-throwaway-triggered\" (id INTEGER PRIMARY KEY, t TEXT)",
            "INSERT INTO \"tablepro-throwaway-triggered\" VALUES (1, 'a'), (2, 'b'), (3, 'c')",
            "CREATE TRIGGER \"tablepro-throwaway-after\" AFTER UPDATE ON \"tablepro-throwaway-triggered\" \
             WHEN NEW.id = 1 BEGIN UPDATE \"tablepro-throwaway-triggered\" SET t = 'z' WHERE id > 1; END",
        ],
    )
    .await;
    let table = TableRef::unqualified("tablepro-throwaway-triggered");
    let update = |id: i64| {
        statement(&format!(
            "UPDATE \"tablepro-throwaway-triggered\" SET t = 'x' WHERE id = {id}"
        ))
    };

    let report = connection
        .write_batch(&save(&table, vec![update(1)]), within(CALL))
        .await
        .expect("the update");
    assert_eq!(report.rows_affected, vec![Some(1)]);
    connection
        .write_batch(&save(&table, vec![update(9)]), within(CALL))
        .await
        .expect_err("no row has this key");

    setup(connection.as_ref(), &["DROP TABLE \"tablepro-throwaway-triggered\""]).await;
    close(connection).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Cloudflare D1 credentials in TABLEPRO_D1_*"]
async fn a_second_statement_that_fails_leaves_the_first_and_says_so() {
    let Some(live) = live() else {
        return;
    };
    let connection = connect(&live, false).await;
    setup(
        connection.as_ref(),
        &[
            "DROP TABLE IF EXISTS \"tablepro-throwaway-halves\"",
            "CREATE TABLE \"tablepro-throwaway-halves\" (id INTEGER PRIMARY KEY)",
        ],
    )
    .await;
    let halves = browsed(connection.as_ref(), "tablepro-throwaway-halves").await;
    let insert = || statement("INSERT INTO \"tablepro-throwaway-halves\" VALUES (1)");

    let outcome = connection
        .write_batch(&save(&halves.table, vec![insert(), insert()]), within(CALL))
        .await;
    let Err(DriverError::PartiallyApplied { .. }) = &outcome else {
        panic!("{outcome:?}");
    };
    assert_eq!(
        rows(
            connection.as_ref(),
            "SELECT count(*) FROM \"tablepro-throwaway-halves\""
        )
        .await,
        vec![vec![Value::Int(1)]]
    );

    setup(connection.as_ref(), &["DROP TABLE \"tablepro-throwaway-halves\""]).await;
    close(connection).await;
}

/// An import fills each statement up to the dialect's limits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Cloudflare D1 credentials in TABLEPRO_D1_*"]
async fn a_statement_as_large_as_the_limits_allow_is_taken() {
    let Some(live) = live() else {
        return;
    };
    let connection = connect(&live, false).await;
    setup(
        connection.as_ref(),
        &[
            "DROP TABLE IF EXISTS \"tablepro-throwaway-import\"",
            "CREATE TABLE \"tablepro-throwaway-import\" (id INTEGER PRIMARY KEY, t TEXT)",
        ],
    )
    .await;
    let import = browsed(connection.as_ref(), "tablepro-throwaway-import").await;
    let dialect = connection.dialect();
    let limits = dialect.insert_batch_limits();
    let columns: Vec<&ColumnInfo> = import.columns.iter().collect();
    let count = limits.rows.min(limits.params / columns.len());
    let batch = (1_i64..)
        .take(count)
        .map(|id| vec![Value::Int(id), Value::Text(format!("row {id}"))])
        .collect();
    let insert = build_multi_row_insert(&*dialect, &import.table, &columns, batch).expect("an insert");

    let mut batch = save(&import.table, vec![insert]);
    batch.steps[0].guard = tablepro_core::statement::RowGuard::AffectedExactly(count as u64);
    let report = connection.write_batch(&batch, within(CALL)).await.expect("the import");
    assert_eq!(report.rows_affected, vec![Some(count as u64)]);

    setup(connection.as_ref(), &["DROP TABLE \"tablepro-throwaway-import\""]).await;
    close(connection).await;
}
