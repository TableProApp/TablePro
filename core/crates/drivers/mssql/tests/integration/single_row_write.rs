//! The keyless UPDATE and DELETE the macOS app's SQL Server plugin sends
//! (`MSSQLSingleRowWrite` in `apple/Packages/TableProCore`): the rows its
//! match finds are counted over the read that writes them, and it writes
//! only when there is one. These pin what the server does with that
//! shape, on a heap with large-object columns, which only a real server
//! can answer.

use tablepro_core::Value;

use crate::support::{connect, run_ok, scalar, session, setup, start, statement, write};

const COUNTED: &str = "SELECT *, COUNT(*) OVER () AS [tablepro_matches] FROM [dbo].[heap]";

fn update(match_sql: &str) -> String {
    format!(
        "UPDATE [matched] SET [note] = N'changed', [pic] = 0x02 FROM ({COUNTED} WHERE {match_sql}) AS [matched] \
         WHERE [matched].[tablepro_matches] = 1"
    )
}

fn delete(match_sql: &str) -> String {
    format!("DELETE [matched] FROM ({COUNTED} WHERE {match_sql}) AS [matched] WHERE [matched].[tablepro_matches] = 1")
}

// Two rows the grid cannot tell apart, and one it can.
const TWINS: &str = "[id] = 1 AND CAST([note] AS NVARCHAR(MAX)) = N'n'";
const SINGLE: &str = "[id] = 2 AND CAST([note] AS NVARCHAR(MAX)) = N'n'";

async fn heap(connection: &dyn tablepro_core::Connection) {
    setup(
        connection,
        &[
            "CREATE TABLE dbo.heap (id int NULL, note ntext NULL, body text NULL, pic image NULL, doc xml NULL, \
             v sql_variant NULL, g geography NULL)",
            "INSERT INTO dbo.heap VALUES (1, N'n', 'b', 0x01, N'<x/>', 1, NULL), (1, N'n', 'b', 0x01, N'<x/>', 1, NULL), \
             (2, N'n', 'b', 0x01, N'<x/>', 1, geography::Point(1, 2, 4326))",
        ],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_counted_keyless_write_changes_only_a_row_its_match_finds_alone() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    heap(connection.as_ref()).await;

    let twins = write(connection.as_ref(), vec![statement(&update(TWINS))])
        .await
        .expect("the update of two rows alike");
    assert_eq!(twins.rows_affected, vec![Some(0)]);
    let removed = write(connection.as_ref(), vec![statement(&delete(TWINS))])
        .await
        .expect("the delete of two rows alike");
    assert_eq!(removed.rows_affected, vec![Some(0)]);
    assert_eq!(
        scalar(
            connection.as_ref(),
            "SELECT COUNT_BIG(*) FROM dbo.heap WHERE id = 1 AND CAST(note AS nvarchar(max)) = N'n'"
        )
        .await,
        Value::Int(2)
    );

    let single = write(connection.as_ref(), vec![statement(&update(SINGLE))])
        .await
        .expect("the update of one row");
    assert_eq!(single.rows_affected, vec![Some(1)]);
    assert_eq!(
        scalar(
            connection.as_ref(),
            "SELECT CAST(note AS nvarchar(max)) + CONVERT(nvarchar(10), CAST(pic AS varbinary(10)), 1) \
             FROM dbo.heap WHERE id = 2"
        )
        .await,
        Value::Text("changed0x02".to_owned())
    );
    let gone = write(
        connection.as_ref(),
        vec![statement(&delete(
            "[id] = 2 AND CAST([note] AS NVARCHAR(MAX)) = N'changed'",
        ))],
    )
    .await
    .expect("the delete of one row");
    assert_eq!(gone.rows_affected, vec![Some(1)]);
    assert_eq!(
        scalar(connection.as_ref(), "SELECT COUNT_BIG(*) FROM dbo.heap").await,
        Value::Int(2)
    );
}

// `UPDLOCK, HOLDLOCK` on the lookup held a lock on the whole heap that kept
// out an insert until the save committed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_counted_keyless_write_in_an_open_transaction_lets_another_session_insert() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    heap(connection.as_ref()).await;
    let saving = session(connection.as_ref()).await;
    let other = connect(&fixture, false).await;

    run_ok(saving.as_ref(), "BEGIN TRANSACTION").await;
    run_ok(saving.as_ref(), &update(SINGLE)).await;
    write(
        other.as_ref(),
        vec![statement(
            "SET LOCK_TIMEOUT 5000; INSERT INTO dbo.heap (id, note) VALUES (3, N'n')",
        )],
    )
    .await
    .expect("the insert is not held back by the open write");
    run_ok(saving.as_ref(), "ROLLBACK TRANSACTION").await;

    assert_eq!(
        scalar(connection.as_ref(), "SELECT COUNT_BIG(*) FROM dbo.heap").await,
        Value::Int(4)
    );
}
