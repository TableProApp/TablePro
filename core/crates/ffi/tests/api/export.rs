use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use secrecy::SecretString;
use tablepro_ffi::{
    CancelToken, ColumnSort, CombinatorTag, Core, CoreError, CsvExportDecimal, CsvExportDelimiter, CsvExportLineBreak,
    CsvExportOptions, CsvExportQuote, DatabaseSession, ExportFormatTag, ExportProgress, FileOpenRequest, FilterOpTag,
    FilterRuleArg, FilterValueArg, HostConfig, HostSecretError, HostSecrets, ProfileKindTag, ResultSet, RunListener,
    RunOutcome, RunSettings, SecretDeletionTag, SecretItemTag, SecretKindTag, TableFilterArg, TableName,
};

struct NoSecrets;

impl HostSecrets for NoSecrets {
    fn load(&self, _: String, _: SecretKindTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(None)
    }

    fn store(&self, _: String, _: SecretKindTag, _: SecretString, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn relabel(&self, _: String, _: SecretKindTag, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete(&self, _: String, _: SecretKindTag) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_connection(&self, _: String) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_profile(&self, _: String, _: ProfileKindTag) -> Result<SecretDeletionTag, HostSecretError> {
        Ok(SecretDeletionTag::Deleted)
    }

    fn load_item(&self, _: SecretItemTag) -> Result<Option<SecretString>, HostSecretError> {
        Ok(None)
    }

    fn store_item(&self, _: SecretItemTag, _: SecretString) -> Result<(), HostSecretError> {
        Ok(())
    }

    fn delete_item(&self, _: SecretItemTag) -> Result<(), HostSecretError> {
        Ok(())
    }
}

struct Quiet;

impl RunListener for Quiet {
    fn events_pending(&self) {}
}

fn table(name: &str) -> TableName {
    TableName {
        schema: None,
        name: name.to_owned(),
    }
}

async fn run(session: &DatabaseSession, sql: &str) -> Option<Arc<ResultSet>> {
    let editor = session.open_editor(None, None).await.unwrap();
    let run = editor.run(sql.to_owned(), RunSettings::default(), Box::new(Quiet));
    let outcome = run.outcome().await.unwrap();
    assert!(matches!(outcome, RunOutcome::Completed { .. }), "{outcome:?}");
    let set = run.result_set(0);
    editor.close().await.unwrap();
    set
}

async fn fixture(dir: &Path) -> (Arc<Core>, Arc<DatabaseSession>) {
    let core = Core::new(
        HostConfig {
            client_version: "test".to_owned(),
            storage_dir: None,
        },
        Box::new(NoSecrets),
    )
    .unwrap();
    let request = FileOpenRequest {
        path: dir.join("app.sqlite").display().to_string(),
        driver_id: None,
        read_only: false,
        create: true,
        key: None,
    };
    let session = core.open_file(request, None).await.unwrap();
    run(
        &session,
        "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT NOT NULL, score REAL, note TEXT); \
         INSERT INTO people VALUES (1, 'Ada', 1.5, NULL), (2, 'Grace, \"Amazing\"', 2.25, 'line one\nline two')",
    )
    .await;
    (core, session)
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn named(dir: &Path, part: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(part))
        .collect();
    names.sort();
    names
}

fn spelled(path: &Path) -> String {
    path.display().to_string()
}

#[tokio::test]
async fn csv_and_json_of_a_result_set_hold_exactly_its_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    let set = run(&session, "SELECT id, name, score, note FROM people ORDER BY id")
        .await
        .unwrap();
    let csv = dir.path().join("people.csv");
    let json = dir.path().join("people.json");
    std::fs::write(&csv, "an older export").unwrap();

    let csv_rows = session
        .export_rows(
            set.clone(),
            4,
            ExportFormatTag::Csv,
            None,
            None,
            spelled(&csv),
            None,
            None,
        )
        .await
        .unwrap();
    let json_rows = session
        .export_rows(set, 4, ExportFormatTag::Json, None, None, spelled(&json), None, None)
        .await
        .unwrap();

    assert_eq!((csv_rows, json_rows), (2, 2));
    assert_eq!(
        text(&csv),
        "id,name,score,note\n1,Ada,1.5,\n2,\"Grace, \"\"Amazing\"\"\",2.25,\"line one\nline two\"\n"
    );
    assert_eq!(
        text(&json),
        concat!(
            "[\n",
            r#"{"id":1,"name":"Ada","score":1.5,"note":null}"#,
            ",\n",
            r#"{"id":2,"name":"Grace, \"Amazing\"","score":2.25,"note":"line one\nline two"}"#,
            "\n]"
        )
    );
    assert_eq!(named(dir.path(), "people."), ["people.csv", "people.json"]);
}

#[tokio::test]
async fn csv_export_options_shape_the_bytes_of_a_result_set() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    let set = run(&session, "SELECT id, name, score, note FROM people ORDER BY id")
        .await
        .unwrap();
    let path = dir.path().join("people.csv");
    let options = CsvExportOptions {
        null_to_empty: false,
        line_break_to_space: true,
        header_row: false,
        sanitize_formulas: false,
        delimiter: CsvExportDelimiter::Semicolon,
        quote: CsvExportQuote::Always,
        line_break: CsvExportLineBreak::CrLf,
        decimal: CsvExportDecimal::Comma,
    };

    let rows = session
        .export_rows(
            set,
            4,
            ExportFormatTag::Csv,
            Some(options),
            None,
            spelled(&path),
            None,
            None,
        )
        .await
        .unwrap();

    assert_eq!(rows, 2);
    assert_eq!(
        text(&path),
        "\"1\";\"Ada\";\"1,5\";\"NULL\"\r\n\
         \"2\";\"Grace, \"\"Amazing\"\"\";\"2,25\";\"line one line two\"\r\n"
    );
}

#[tokio::test]
async fn csv_export_options_shape_a_table_stream() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    run(&session, "INSERT INTO people VALUES (3, '=SUM(A1)', NULL, NULL)").await;
    let path = dir.path().join("people.csv");
    let options = CsvExportOptions {
        null_to_empty: true,
        line_break_to_space: false,
        header_row: true,
        sanitize_formulas: true,
        delimiter: CsvExportDelimiter::Pipe,
        quote: CsvExportQuote::IfNeeded,
        line_break: CsvExportLineBreak::Cr,
        decimal: CsvExportDecimal::Period,
    };

    let rows = session
        .export_table(
            table("people"),
            Some(ColumnSort {
                column: 0,
                ascending: true,
            }),
            None,
            ExportFormatTag::Csv,
            Some(options),
            spelled(&path),
            None,
            None,
        )
        .await
        .unwrap();

    assert_eq!(rows, 3);
    assert_eq!(
        text(&path),
        "\"id\"|\"name\"|\"score\"|\"note\"\r\
         \"1\"|\"Ada\"|\"1.5\"|\"\"\r\
         \"2\"|\"Grace, \"\"Amazing\"\"\"|\"2.25\"|\"line one\nline two\"\r\
         \"3\"|\"'=SUM(A1)\"|\"\"|\"\"\r"
    );
}

#[tokio::test]
async fn json_lines_of_a_result_set_holds_one_object_per_line() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    let set = run(&session, "SELECT id, name, score, note FROM people ORDER BY id")
        .await
        .unwrap();
    let path = dir.path().join("people.jsonl");

    let rows = session
        .export_rows(
            set,
            4,
            ExportFormatTag::JsonLines,
            None,
            None,
            spelled(&path),
            None,
            None,
        )
        .await
        .unwrap();

    assert_eq!(rows, 2);
    assert_eq!(
        text(&path),
        concat!(
            r#"{"id":1,"name":"Ada","score":1.5,"note":null}"#,
            "\n",
            r#"{"id":2,"name":"Grace, \"Amazing\"","score":2.25,"note":"line one\nline two"}"#,
            "\n"
        )
    );
    assert_eq!(named(dir.path(), "people."), ["people.jsonl"]);
}

#[tokio::test]
async fn tsv_of_a_result_set_is_csv_with_tabs() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    let set = run(&session, "SELECT id, name, score, note FROM people ORDER BY id")
        .await
        .unwrap();
    let path = dir.path().join("people.tsv");

    let rows = session
        .export_rows(set, 4, ExportFormatTag::Tsv, None, None, spelled(&path), None, None)
        .await
        .unwrap();

    assert_eq!(rows, 2);
    assert_eq!(
        text(&path),
        "id\tname\tscore\tnote\n1\tAda\t1.5\t\n2\t\"Grace, \"\"Amazing\"\"\"\t2.25\t\"line one\nline two\"\n"
    );
    assert_eq!(named(dir.path(), "people."), ["people.tsv"]);
}

#[tokio::test]
async fn a_tsv_export_takes_the_csv_options_and_keeps_its_tab() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    run(&session, "INSERT INTO people VALUES (3, '=SUM(A1)', NULL, 'a\tb')").await;
    let path = dir.path().join("people.tsv");
    let options = CsvExportOptions {
        null_to_empty: false,
        line_break_to_space: true,
        header_row: false,
        sanitize_formulas: true,
        delimiter: CsvExportDelimiter::Semicolon,
        quote: CsvExportQuote::IfNeeded,
        line_break: CsvExportLineBreak::CrLf,
        decimal: CsvExportDecimal::Comma,
    };

    let rows = session
        .export_table(
            table("people"),
            Some(ColumnSort {
                column: 0,
                ascending: true,
            }),
            None,
            ExportFormatTag::Tsv,
            Some(options),
            spelled(&path),
            None,
            None,
        )
        .await
        .unwrap();

    assert_eq!(rows, 3);
    assert_eq!(
        text(&path),
        "\"1\"\t\"Ada\"\t\"1,5\"\t\"NULL\"\r\n\
         \"2\"\t\"Grace, \"\"Amazing\"\"\"\t\"2,25\"\t\"line one line two\"\r\n\
         \"3\"\t\"'=SUM(A1)\"\t\"NULL\"\t\"a\tb\"\r\n"
    );
}

#[tokio::test]
async fn an_excel_export_is_a_workbook() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    let set = run(&session, "SELECT id, name, score, note FROM people ORDER BY id")
        .await
        .unwrap();
    let path = dir.path().join("people.xlsx");

    let rows = session
        .export_rows(set, 4, ExportFormatTag::Excel, None, None, spelled(&path), None, None)
        .await
        .unwrap();

    assert_eq!(rows, 2);
    assert!(
        std::fs::read(&path).unwrap().starts_with(b"PK"),
        "a workbook is a zip archive"
    );
}

#[tokio::test]
async fn a_page_exports_only_its_visible_columns() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    run(
        &session,
        "CREATE TABLE notes (body TEXT); INSERT INTO notes VALUES ('first'), ('second')",
    )
    .await;
    let page = session
        .read_table_page(table("notes"), None, None, 100, 0, None, Box::new(Quiet), None)
        .await
        .unwrap();
    let read = page.run();
    let outcome = read.outcome().await.unwrap();
    assert!(matches!(outcome, RunOutcome::Completed { .. }), "{outcome:?}");
    let set = read.result_set(0).unwrap();
    let visible = page.visible_columns();
    assert!(
        set.columns().len() > visible as usize,
        "a table with no key pages by its row address"
    );
    let path = dir.path().join("notes.csv");

    let rows = session
        .export_rows(
            set,
            visible,
            ExportFormatTag::Csv,
            None,
            Some(table("notes")),
            spelled(&path),
            None,
            None,
        )
        .await
        .unwrap();

    assert_eq!(rows, 2);
    assert_eq!(text(&path), "body\nfirst\nsecond\n");
}

#[tokio::test]
async fn sql_insert_of_a_table_names_it_and_leaves_out_what_the_server_computes() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    run(
        &session,
        "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL, \
         loud TEXT GENERATED ALWAYS AS (upper(name)) VIRTUAL); \
         INSERT INTO items (name) VALUES ('pen'), ('ink')",
    )
    .await;
    let path = dir.path().join("items.sql");

    let rows = session
        .export_table(
            table("items"),
            None,
            None,
            ExportFormatTag::SqlInsert,
            None,
            spelled(&path),
            None,
            None,
        )
        .await
        .unwrap();

    assert_eq!(rows, 2);
    assert_eq!(
        text(&path),
        "INSERT INTO \"items\" (\"id\", \"name\") VALUES (1, 'pen');\n\
         INSERT INTO \"items\" (\"id\", \"name\") VALUES (2, 'ink');\n"
    );
}

#[tokio::test]
async fn sql_insert_of_a_query_result_writes_into_query_results_under_its_own_column_names() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    let set = run(&session, "SELECT id, name AS label FROM people ORDER BY id")
        .await
        .unwrap();
    let path = dir.path().join("people.sql");

    let rows = session
        .export_rows(
            set,
            2,
            ExportFormatTag::SqlInsert,
            None,
            None,
            spelled(&path),
            None,
            None,
        )
        .await
        .unwrap();

    assert_eq!(rows, 2);
    assert_eq!(
        text(&path),
        "INSERT INTO \"query_results\" (\"id\", \"label\") VALUES (1, 'Ada');\n\
         INSERT INTO \"query_results\" (\"id\", \"label\") VALUES (2, 'Grace, \"Amazing\"');\n"
    );
}

#[tokio::test]
async fn sql_insert_of_a_result_naming_a_column_twice_is_refused_before_any_file() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    let set = run(&session, "SELECT a.id, b.id FROM people a JOIN people b ON a.id = b.id")
        .await
        .unwrap();
    let path = dir.path().join("pairs.sql");

    let error = session
        .export_rows(
            set,
            2,
            ExportFormatTag::SqlInsert,
            None,
            None,
            spelled(&path),
            None,
            None,
        )
        .await
        .unwrap_err();

    assert_eq!(error.code(), "ffi.export_duplicate_columns");
    assert_eq!(named(dir.path(), "pairs.sql"), Vec::<String>::new());
}

#[tokio::test]
async fn sql_insert_of_a_computed_result_writes_into_query_results() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    let set = run(&session, "SELECT id, upper(name) AS loud FROM people ORDER BY id")
        .await
        .unwrap();
    let path = dir.path().join("loud.sql");

    session
        .export_rows(
            set,
            2,
            ExportFormatTag::SqlInsert,
            None,
            None,
            spelled(&path),
            None,
            None,
        )
        .await
        .unwrap();

    assert!(
        text(&path).starts_with("INSERT INTO \"query_results\" (\"id\", \"loud\") VALUES (1, 'ADA');"),
        "{}",
        text(&path)
    );
}

#[tokio::test]
async fn a_table_export_writes_every_row_the_filter_selects_in_the_sort_order() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    run(
        &session,
        "CREATE TABLE numbers (n INTEGER PRIMARY KEY, label TEXT); \
         WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 3000) \
         INSERT INTO numbers (n, label) SELECT x, 'n' || x FROM c",
    )
    .await;
    let filter = TableFilterArg {
        combinator: CombinatorTag::And,
        rules: vec![FilterRuleArg {
            column: "n".to_owned(),
            op: FilterOpTag::Gt,
            value: Some(FilterValueArg::Single {
                value: "1000".to_owned(),
            }),
        }],
        raw_sql: None,
    };
    let newest_first = ColumnSort {
        column: 0,
        ascending: false,
    };
    let path = dir.path().join("numbers.csv");
    let progress = ExportProgress::new();

    let rows = session
        .export_table(
            table("numbers"),
            Some(newest_first),
            Some(filter),
            ExportFormatTag::Csv,
            None,
            spelled(&path),
            Some(progress.clone()),
            None,
        )
        .await
        .unwrap();

    let written = text(&path);
    let lines: Vec<&str> = written.lines().collect();
    assert_eq!(rows, 2_000);
    assert_eq!(progress.rows(), 2_000);
    assert_eq!(lines.len(), 2_001);
    assert_eq!(lines[0], "n,label");
    assert_eq!(lines[1], "3000,n3000");
    assert_eq!(lines[2_000], "1001,n1001");
}

#[tokio::test]
async fn a_cancelled_export_leaves_no_file_and_no_part_file() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    run(
        &session,
        "CREATE VIEW endless AS WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT x FROM c",
    )
    .await;
    let path = spelled(&dir.path().join("endless.csv"));
    let cancel = CancelToken::new();
    let export = session.export_table(
        table("endless"),
        None,
        None,
        ExportFormatTag::Csv,
        None,
        path,
        None,
        Some(cancel.clone()),
    );
    // Cancelled once its part file is on disk, so the cancel lands mid-write.
    let watch = async {
        let started = Instant::now();
        while named(dir.path(), "endless.csv").is_empty() {
            assert!(started.elapsed() < Duration::from_secs(10), "the export never wrote");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        cancel.cancel();
    };
    let (exported, ()) = tokio::join!(export, watch);
    let error = exported.unwrap_err();

    assert_eq!(error, CoreError::Cancelled);
    assert_eq!(named(dir.path(), "endless.csv"), Vec::<String>::new());
}

// Whether this process still has `path` open: Windows refuses to remove a file a handle holds.
#[cfg(windows)]
fn held_open(path: &Path) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const SHARING_VIOLATION: i32 = 32;
    match std::fs::OpenOptions::new().read(true).share_mode(0).open(path) {
        Ok(_) => false,
        Err(error) => error.raw_os_error() == Some(SHARING_VIOLATION),
    }
}

// Elsewhere an open file can be removed, so the process's descriptors are read for it.
#[cfg(unix)]
fn held_open(path: &Path) -> bool {
    tablepro_core::held_by_this_process(path)
}

// A cancelled export lets go of the database before it returns, so a session closed right after holds the file no
// longer (#5158).
#[tokio::test]
async fn a_cancelled_export_holds_no_handle_on_the_database_once_its_session_closes() {
    let dir = tempfile::tempdir().unwrap();
    let database = dir.path().join("app.sqlite");
    let (core, session) = fixture(dir.path()).await;
    run(
        &session,
        "CREATE VIEW endless AS WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT x FROM c",
    )
    .await;
    for round in 0..5 {
        let path = spelled(&dir.path().join(format!("endless-{round}.csv")));
        let cancel = CancelToken::new();
        let export = session.export_table(
            table("endless"),
            None,
            None,
            ExportFormatTag::Csv,
            None,
            path,
            None,
            Some(cancel.clone()),
        );
        let watch = async {
            let started = Instant::now();
            while named(dir.path(), &format!("endless-{round}.csv")).is_empty() {
                assert!(started.elapsed() < Duration::from_secs(10), "the export never wrote");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            cancel.cancel();
        };
        let (exported, ()) = tokio::join!(export, watch);
        assert_eq!(exported.unwrap_err(), CoreError::Cancelled);
    }

    session.close().await.unwrap();
    drop(session);
    drop(core);

    assert!(!held_open(&database), "a cancelled export still holds the database");
    std::fs::remove_file(&database).unwrap();
}

#[tokio::test]
async fn a_failed_export_keeps_the_file_it_would_have_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    run(&session, "INSERT INTO people VALUES (3, 'bell' || char(7), NULL, NULL)").await;
    let set = run(&session, "SELECT id, name FROM people ORDER BY id").await.unwrap();
    let path = dir.path().join("people.xml");
    std::fs::write(&path, "an older export").unwrap();

    let error = session
        .export_rows(set, 2, ExportFormatTag::Xml, None, None, spelled(&path), None, None)
        .await
        .unwrap_err();

    assert_eq!(error.code(), "ffi.export_not_xml_text");
    assert_eq!(text(&path), "an older export");
    assert_eq!(named(dir.path(), "people.xml"), ["people.xml"]);
}

#[tokio::test]
async fn rows_still_arriving_are_not_exported() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = fixture(dir.path()).await;
    let editor = session.open_editor(None, None).await.unwrap();
    let settings = RunSettings {
        row_limit: Some(u64::MAX),
        timeout_ms: None,
        byte_limit: Some(u64::MAX),
    };
    let run = editor.run(
        "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT x FROM c".to_owned(),
        settings,
        Box::new(Quiet),
    );
    let started = Instant::now();
    let set = loop {
        if let Some(set) = run.result_set(0) {
            break set;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "no set started");
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    let path = spelled(&dir.path().join("endless.csv"));

    let refused = session
        .export_rows(set, 1, ExportFormatTag::Csv, None, None, path, None, None)
        .await
        .unwrap_err();
    run.cancel();
    let _ended = run.outcome().await;
    editor.close().await.unwrap();

    assert_eq!(refused.code(), "ffi.export_unfinished");
    assert_eq!(named(dir.path(), "endless.csv"), Vec::<String>::new());
}
