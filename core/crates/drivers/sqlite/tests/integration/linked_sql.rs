//! The SQL the SQLite the core links must take, because the ones it
//! replaced took it (core ADR 0150).

use tablepro_core::{ReadStatement, RunEnd, UserSql, Value, WorkspaceSettings};
use tokio_util::sync::CancellationToken;

use crate::support::{Collected, TestFile, apply, call, connect, query, run};

const REWRITE_A_PAGE: &str = "UPDATE sqlite_dbpage SET data = data WHERE pgno = 1";

#[tokio::test]
async fn a_percentile_and_the_pages_of_a_file_can_be_read() {
    let file = TestFile::new().await;
    let connection = file.open().await;
    apply(
        connection.as_ref(),
        &["CREATE TABLE t (a)", "INSERT INTO t VALUES (1), (2), (9)"],
    )
    .await
    .unwrap();

    let middle = query(connection.as_ref(), "SELECT median(a), percentile(a, 100) FROM t").await;
    let page = query(
        connection.as_ref(),
        "SELECT CAST(substr(data, 1, 15) AS TEXT) FROM sqlite_dbpage WHERE pgno = 1",
    )
    .await;

    assert_eq!(middle.rows[0], [Value::Float64(2.0), Value::Float64(9.0)]);
    assert_eq!(page.rows[0][0], Value::Text("SQLite format 3".to_owned()));
    connection.close().await.unwrap();
}

/// `sqlite_dbpage` writes raw pages, so what only reads must not reach it.
#[tokio::test]
async fn no_read_and_no_read_only_connection_writes_a_page() {
    let file = TestFile::new().await;
    let owner = file.open().await;
    apply(owner.as_ref(), &["CREATE TABLE t (a)"]).await.unwrap();
    let read = owner
        .stream_read(
            &ReadStatement::User(UserSql::new(REWRITE_A_PAGE)),
            Collected::default().sink(),
            call(),
        )
        .await;
    let reader = connect(file.endpoint(), WorkspaceSettings::workspace(true))
        .await
        .unwrap();
    let session = reader
        .open_editor_session(Default::default(), CancellationToken::new())
        .await
        .unwrap();
    let (summary, _) = run(session.as_ref(), REWRITE_A_PAGE).await;

    assert!(read.is_err(), "{read:?}");
    assert!(matches!(summary.end, RunEnd::Failed(_)), "{:?}", summary.end);
}
