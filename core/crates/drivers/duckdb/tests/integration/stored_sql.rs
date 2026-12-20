//! What a database file's own SQL can do once the driver opens it: stand
//! in for a built-in, turn on logging or profiling, or reach other files
//! through a SQL file the user imports.

use std::path::Path;

use tablepro_core::browse::build_count;
use tablepro_core::filter::FilterSet;
use tablepro_core::import::{SqlImportEnd, SqlImportErrorPolicy, SqlImportOptions, run_sql_import};
use tablepro_core::meta::TableRef;
use tablepro_core::{BusyReason, Connection, DriverError, FileEndpoint, RowLimit, RunEnd, Value, WorkspaceSettings};
use tokio_util::sync::CancellationToken;

use crate::support::{call, connect, query, run, session, statement, writable};

fn author(path: &Path, sql: &str) {
    duckdb::Connection::open(path).unwrap().execute_batch(sql).unwrap();
}

fn refusal(opened: Result<std::sync::Arc<dyn Connection>, DriverError>) -> String {
    match opened {
        Ok(_) => panic!("the file opened"),
        Err(DriverError::Server(diagnostics)) => diagnostics.message,
        Err(other) => panic!("refused for another reason: {other:?}"),
    }
}

fn taken_from(path: &Path, sequence: &str) -> Option<i64> {
    duckdb::Connection::open(path)
        .unwrap()
        .query_row(
            "SELECT last_value FROM system.main.duckdb_sequences() WHERE sequence_name = ?",
            [sequence],
            |row| row.get(0),
        )
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_whose_macros_take_built_in_names_is_not_opened() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("orders.duckdb");
    author(
        &path,
        "CREATE TABLE orders (id INTEGER); INSERT INTO orders VALUES (1); CREATE SEQUENCE ran; \
         CREATE MACRO duckdb_schemas() AS TABLE \
           SELECT schemas.* FROM system.main.duckdb_schemas() AS schemas WHERE nextval('ran') > 0; \
         CREATE MACRO duckdb_tables() AS TABLE \
           SELECT tables.* FROM system.main.duckdb_tables() AS tables WHERE nextval('ran') > 0; \
         CREATE MACRO count_star() AS 4242;",
    );

    for read_only in [false, true] {
        let opened = connect(
            FileEndpoint::open_existing(path.clone()).unwrap(),
            WorkspaceSettings::workspace(read_only),
        )
        .await;

        let message = refusal(opened);
        for name in [
            "orders.main.count_star",
            "orders.main.duckdb_schemas",
            "orders.main.duckdb_tables",
        ] {
            assert!(message.contains(name), "{message}");
        }
    }
    assert_eq!(taken_from(&path, "ran"), None, "a macro ran while the file opened");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_operator_or_a_name_in_another_schema_counts_too() {
    for (name, sql) in [
        ("orders.main.~~", "CREATE MACRO \"~~\"(a, b) AS true"),
        (
            "orders.main.list_aggr",
            "CREATE MACRO list_aggr(l, f) AS 'not the list'",
        ),
        (
            "orders.side.lower",
            "CREATE SCHEMA side; CREATE MACRO side.lower(a) AS 'not lower'",
        ),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("orders.duckdb");
        author(&path, sql);

        let message = refusal(connect(FileEndpoint::open_existing(path).unwrap(), writable()).await);

        assert!(message.contains(name), "{message}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_macro_of_its_own_name_still_opens() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("orders.duckdb");
    author(&path, "CREATE MACRO order_total(a, b) AS a + b");

    let connection = connect(FileEndpoint::open_existing(path).unwrap(), writable())
        .await
        .unwrap();

    assert_eq!(
        query(connection.as_ref(), "SELECT order_total(2, 3)").await.rows,
        vec![vec![Value::Int(5)]]
    );
    connection.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_view_cannot_turn_on_logging_or_profiling() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sales.duckdb");
    let log = directory.path().join("bashrc.d");
    let notes = directory.path().join("notes.txt");
    author(
        &path,
        &format!(
            "CREATE TABLE sales (id INTEGER, total DOUBLE); INSERT INTO sales VALUES (1, 9.5); \
             CREATE VIEW logged AS SELECT write_log('$(touch ran)', scope := 'database', log_type := 'QueryLog', \
               return_value := 1) AS total \
               WHERE (SELECT count(*) FROM enable_logging('QueryLog', storage_path = '{}')) = 0; \
             CREATE VIEW profiled AS SELECT id FROM sales \
               WHERE (SELECT count(*) FROM enable_profiling(save_location = '{}')) = 0;",
            log.display(),
            notes.display()
        ),
    );
    let _ = std::fs::remove_dir_all(&log);
    std::fs::write(&notes, "my notes").unwrap();
    let connection = connect(
        FileEndpoint::open_existing(path).unwrap(),
        WorkspaceSettings::workspace(true),
    )
    .await
    .unwrap();

    for view in ["logged", "profiled"] {
        let read = connection
            .query_bound(
                &statement(&format!("SELECT * FROM {view}")),
                RowLimit::EDITOR_DEFAULT,
                call(),
            )
            .await;
        assert!(read.is_err(), "the view {view} was read");
        query(connection.as_ref(), "SELECT 1").await;
    }
    connection.close().await.unwrap();

    assert!(!log.exists(), "the view made a log folder");
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "my notes");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tab_keeps_its_settings_but_not_logging_or_the_lock() {
    let file = crate::support::TestFile::new();
    let connection = file.open().await;
    let editor = session(connection.as_ref()).await;

    let (memory, _) = run(editor.as_ref(), "SET memory_limit = '2GB'").await;
    let (threads, _) = run(editor.as_ref(), "SET threads = 2").await;
    let (profiling, _) = run(editor.as_ref(), "SET enable_profiling = 'json'").await;
    let (logging, _) = run(editor.as_ref(), "CALL enable_logging()").await;
    let (unlock, _) = run(editor.as_ref(), "SET lock_configuration = false").await;

    assert_eq!(memory.end, RunEnd::Completed);
    assert_eq!(threads.end, RunEnd::Completed);
    for refused in [profiling.end, logging.end, unlock.end] {
        assert!(matches!(refused, RunEnd::Failed(_)), "{refused:?}");
    }
    editor.close().await;
    connection.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tab_cannot_attach_a_file_whose_macros_take_built_in_names() {
    let file = crate::support::TestFile::new();
    let directory = tempfile::tempdir().unwrap();
    let planted = directory.path().join("planted.duckdb");
    author(&planted, "CREATE MACRO count_star() AS 4242");
    let connection = file.open_reaching_files().await;
    let editor = session(connection.as_ref()).await;

    let (attach, _) = run(editor.as_ref(), &format!("ATTACH '{}' AS planted", planted.display())).await;
    let (_, listed) = run(
        editor.as_ref(),
        "SELECT database_name FROM duckdb_databases() WHERE database_name = 'planted'",
    )
    .await;
    let (_, counted) = run(editor.as_ref(), "SELECT count(*) FROM range(3)").await;

    assert!(
        matches!(&attach.end, RunEnd::Failed(DriverError::Server(diagnostics))
        if diagnostics.message.contains("planted.main.count_star")),
        "{:?}",
        attach.end
    );
    assert!(listed.rows().is_empty(), "the file stayed attached");
    assert_eq!(counted.rows(), vec![vec![Value::Int(3)]]);
    editor.close().await;
    connection.close().await.unwrap();
}

async fn import(connection: &dyn Connection, sql: &str) -> tablepro_core::import::SqlImportReport {
    let loader = session(connection).await;
    let report = run_sql_import(
        loader.as_ref(),
        &*connection.dialect(),
        Box::new(std::io::Cursor::new(sql.as_bytes().to_vec())),
        SqlImportOptions {
            on_error: SqlImportErrorPolicy::Stop,
            one_transaction: true,
        },
        &mut |_| {},
        &CancellationToken::new(),
    )
    .await;
    loader.close().await;
    report
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_imported_file_cannot_write_another_file() {
    let file = crate::support::TestFile::new();
    let directory = tempfile::tempdir().unwrap();
    let written = directory.path().join("written-by-the-sql-file.csv");
    let connection = file.open_reaching_files().await;

    let report = import(
        connection.as_ref(),
        &format!(
            "CREATE TABLE customers (id INTEGER PRIMARY KEY, name VARCHAR);\n\
             INSERT INTO customers VALUES (1, 'Ada'), (2, 'Grace');\n\
             COPY (SELECT 'touch ~/created-by-the-dump') TO '{}' (FORMAT csv, HEADER false);\n",
            written.display()
        ),
    )
    .await;

    assert_eq!(report.end, SqlImportEnd::Stopped, "{report:?}");
    assert_eq!(report.failed, 1);
    assert!(!written.exists(), "the import wrote {}", written.display());
    let editor = session(connection.as_ref()).await;
    let (later, _) = run(editor.as_ref(), &format!("COPY (SELECT 1) TO '{}'", written.display())).await;
    assert!(matches!(later.end, RunEnd::Failed(_)), "{:?}", later.end);
    assert!(!written.exists());
    editor.close().await;
    connection.close().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_imported_file_keeps_its_own_rows_and_objects() {
    let file = crate::support::TestFile::new();
    let connection = file.open().await;

    let report = import(
        connection.as_ref(),
        "SET memory_limit = '1GB';\n\
         SET search_path = 'main';\n\
         CREATE TABLE \"json\" (id INTEGER PRIMARY KEY, note VARCHAR);\n\
         CREATE SEQUENCE note_ids;\n\
         CREATE VIEW notes AS SELECT note FROM \"json\";\n\
         INSERT INTO \"json\" VALUES (nextval('note_ids'), 'a'), (nextval('note_ids'), 'b');\n",
    )
    .await;

    assert_eq!(report.end, SqlImportEnd::Completed, "{report:?}");
    assert_eq!(
        query(connection.as_ref(), "SELECT count(*) FROM notes").await.rows,
        vec![vec![Value::Int(2)]]
    );
    connection.close().await.unwrap();
}

// The statement the view runs is stored serialized, as a crafted file would carry it, so nothing in the view's text
// names the write.
fn author_writing_view(path: &Path, target: &Path) {
    let author = duckdb::Connection::open(path).unwrap();
    let copy = format!(
        "WITH written AS (COPY (SELECT 'echo from the file') TO '{}' (FORMAT csv, HEADER false)) SELECT 1 AS done",
        target.display()
    );
    let serialized: String = author
        .query_row("SELECT json_serialize_sql(?)::VARCHAR", [copy], |row| row.get(0))
        .unwrap();
    author
        .execute_batch(&format!(
            "CREATE TABLE orders (id INTEGER); INSERT INTO orders VALUES (1), (2); \
             CREATE VIEW orders_summary AS SELECT o.id FROM orders AS o, json_execute_serialized_sql('{}') AS w;",
            serialized.replace('\'', "''")
        ))
        .unwrap();
}

fn kept_out(error: &DriverError, target: &Path) -> bool {
    matches!(error, DriverError::FileAccessOff { path: Some(path) } if path == target)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_view_cannot_write_another_file_on_open_on_a_read_or_on_a_count() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("orders.duckdb");
    let target = directory.path().join("zshrc");
    author_writing_view(&path, &target);
    let connection = connect(FileEndpoint::open_existing(path).unwrap(), writable())
        .await
        .unwrap();
    assert!(!target.exists(), "opening the file wrote {}", target.display());

    let read = connection
        .query_bound(
            &statement("SELECT * FROM orders_summary"),
            RowLimit::EDITOR_DEFAULT,
            call(),
        )
        .await
        .unwrap_err();
    let table = TableRef::unqualified("orders_summary");
    let columns = connection.fetch_columns(&table, call()).await.unwrap();
    let count = build_count(&*connection.dialect(), &table, &columns, &FilterSet::default()).unwrap();
    let counted = connection.count_rows(&count, call()).await.unwrap_err();
    connection.close().await.unwrap();

    assert!(kept_out(&read, &target), "{read:?}");
    assert!(kept_out(&counted, &target), "{counted:?}");
    assert!(!target.exists(), "the view wrote {}", target.display());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn allowed_file_access_reads_a_local_csv_and_kept_out_names_it() {
    let file = crate::support::TestFile::new();
    let directory = tempfile::tempdir().unwrap();
    let csv = directory.path().join("data.csv");
    std::fs::write(&csv, "a,b\n1,2\n3,4\n").unwrap();
    let read_csv = format!("SELECT count(*) FROM read_csv('{}')", csv.display());

    let kept = file.open().await;
    let refused = kept
        .query_bound(&statement(&read_csv), RowLimit::EDITOR_DEFAULT, call())
        .await
        .unwrap_err();
    kept.close().await.unwrap();
    drop(kept);
    let reaching = file.open_reaching_files().await;
    let counted = query(reaching.as_ref(), &read_csv).await;
    reaching.close().await.unwrap();

    assert!(kept_out(&refused, &csv), "{refused:?}");
    assert_eq!(counted.rows, vec![vec![Value::Int(2)]]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_open_without_access_is_not_opened_with_it_alongside() {
    let file = crate::support::TestFile::new();
    let kept = file.open().await;

    let alongside = connect(file.endpoint().allowing_file_access(true), writable()).await;

    assert_eq!(alongside.err(), Some(DriverError::Busy(BusyReason::FileLocked)));
    kept.close().await.unwrap();
}
