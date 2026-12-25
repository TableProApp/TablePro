#![cfg(feature = "engines")]
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "the setup helpers fail a test the way the test functions themselves do"
)]

use std::path::Path;
use std::sync::Arc;

use secrecy::SecretString;
use tablepro_ffi::{
    CellEdit, Core, DatabaseSession, FileOpenRequest, GridCopyFormat, HostConfig, HostSecretError, HostSecrets,
    PasteRead, PasteSource, PastedRows, ProfileKindTag, ResultSet, RunListener, RunOutcome, RunSettings,
    SecretDeletionTag, SecretItemTag, SecretKindTag, TableEditor, TableName, grid_cells_format, paste_byte_limit,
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

fn core(dir: &Path) -> Arc<Core> {
    Core::new(
        HostConfig {
            client_version: "test".to_owned(),
            storage_dir: Some(dir.display().to_string()),
        },
        Box::new(NoSecrets),
    )
    .unwrap()
}

fn file(path: &Path, create: bool) -> FileOpenRequest {
    FileOpenRequest {
        path: path.display().to_string(),
        driver_id: None,
        read_only: false,
        create,
        key: None,
    }
}

fn people() -> TableName {
    TableName {
        schema: None,
        name: "people".to_owned(),
    }
}

async fn run(session: &DatabaseSession, sql: &str) -> Option<Arc<ResultSet>> {
    let editor = session.open_editor(None, None).await.unwrap();
    let run = editor.run(sql.to_owned(), RunSettings::default(), Box::new(Quiet));
    assert!(matches!(run.outcome().await.unwrap(), RunOutcome::Completed { .. }));
    let set = run.result_set(0);
    editor.close().await.unwrap();
    set
}

// Ada, Grace and Linus under an id the server numbers, a name, an age and a column with a default.
async fn open(dir: &Path) -> (Arc<Core>, Arc<DatabaseSession>) {
    let path = dir.join("people.sqlite");
    let core = core(dir);
    let session = core.open_file(file(&path, true), None).await.unwrap();
    run(
        &session,
        "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT NOT NULL, age INTEGER, \
         joined TEXT DEFAULT 'today'); \
         INSERT INTO people (id, name, age) VALUES (1, 'Ada', 36), (2, 'Grace', 45), (3, 'Linus', NULL)",
    )
    .await;
    (core, session)
}

async fn page(session: &DatabaseSession) -> Arc<ResultSet> {
    let read = session
        .read_table_page(people(), None, None, 100, 0, None, Box::new(Quiet), None)
        .await
        .unwrap();
    let run = read.run();
    assert!(matches!(run.outcome().await.unwrap(), RunOutcome::Completed { .. }));
    run.result_set(0).unwrap()
}

fn text(value: &str) -> CellEdit {
    CellEdit::Text { text: value.to_owned() }
}

// Ada renamed and a new row named Edsger after the three data rows.
fn edited(editor: &TableEditor, shown: &Arc<ResultSet>) {
    editor.set_cell(shown.clone(), 0, 1, text("Ada Lovelace")).unwrap();
    editor.insert_row().unwrap();
    editor.set_cell(shown.clone(), 3, 1, text("Edsger")).unwrap();
}

fn pasted(read: PasteRead) -> Arc<PastedRows> {
    match read {
        PasteRead::Rows { rows } => rows,
        _ => panic!("the paste read no rows"),
    }
}

#[tokio::test]
async fn a_copy_takes_pending_edits_and_new_rows_as_the_grid_shows_them() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;
    edited(&editor, &shown);

    let copy = editor
        .copy(shown.clone(), vec![0, 2, 3], vec![1, 2], GridCopyFormat::TsvWithHeaders)
        .unwrap();
    let csv = editor
        .copy(shown.clone(), vec![0], vec![2, 1], GridCopyFormat::Csv)
        .unwrap();
    session.close().await.unwrap();

    assert_eq!(copy.text, "name\tage\nAda Lovelace\t36\nLinus\tNULL\nEdsger\tNULL\n");
    assert_eq!(copy.rows, 3);
    assert!(copy.cells.unwrap().contains("Ada Lovelace"));
    assert_eq!(csv.text.trim_end(), "36,Ada Lovelace");
}

#[tokio::test]
async fn a_row_marked_for_delete_copies_what_was_read_as_the_grid_shows_it() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;
    editor.set_cell(shown.clone(), 0, 1, text("Ada Lovelace")).unwrap();
    editor.delete_rows(shown.clone(), vec![0]).unwrap();

    let copy = editor
        .copy(shown.clone(), vec![0], vec![1], GridCopyFormat::Tsv)
        .unwrap();
    session.close().await.unwrap();

    assert_eq!(copy.text, "Ada\n");
}

#[tokio::test]
async fn an_insert_copy_leaves_out_what_the_server_fills_in_a_new_row() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;
    edited(&editor, &shown);

    let copy = editor
        .copy_as_insert(shown.clone(), vec![0, 3], vec![0, 1, 2, 3])
        .unwrap();
    session.close().await.unwrap();

    let lines: Vec<&str> = copy.text.lines().collect();
    assert!(editor.copies_inserts());
    assert_eq!(lines.len(), 2, "{}", copy.text);
    assert!(lines[0].contains("1, 'Ada Lovelace', 36, 'today'"), "{}", lines[0]);
    assert!(lines[1].contains("\"name\""), "{}", lines[1]);
    assert!(
        !lines[1].contains("\"id\""),
        "the server numbers a new row: {}",
        lines[1]
    );
    assert!(
        !lines[1].contains("\"joined\""),
        "a new row takes the default: {}",
        lines[1]
    );
}

#[tokio::test]
async fn an_in_clause_takes_the_pending_value_and_leaves_null_out() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;
    edited(&editor, &shown);

    let names = editor.copy_in_clause(shown.clone(), vec![0, 1], 1).unwrap();
    let ages = editor.copy_in_clause(shown.clone(), vec![0, 2], 2).unwrap();
    let speaks_sql = session.speaks_sql();
    session.close().await.unwrap();

    assert!(speaks_sql);
    assert_eq!(names.text, "('Ada Lovelace', 'Grace')");
    assert_eq!((ages.text.as_str(), ages.skipped), ("(36)", 1));
}

#[tokio::test]
async fn pasted_rows_are_new_rows_that_one_undo_takes_back() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;

    let rows = pasted(editor.read_paste(
        PasteSource::Text {
            text: "Hopper\t50\nTuring\t41\n".to_owned(),
        },
        vec![1, 2, 3],
        false,
    ));
    let summary = editor.insert_pasted(rows.clone()).unwrap();
    let copy = editor
        .copy(shown.clone(), vec![3, 4], vec![0, 1, 2, 3], GridCopyFormat::Tsv)
        .unwrap();
    let again = editor.insert_pasted(rows.clone());
    let undone = editor.undo();
    session.close().await.unwrap();

    assert_eq!((rows.count(), rows.skipped(), rows.asks_first()), (2, 0, false));
    assert_eq!(summary.added_rows, 2);
    assert!(summary.can_undo);
    assert_eq!(copy.text, "NULL\tHopper\t50\tNULL\nNULL\tTuring\t41\tNULL\n");
    assert!(again.is_err(), "the same rows went in twice");
    assert_eq!(undone.added_rows, 0);
}

#[tokio::test]
async fn copied_cells_paste_back_by_column_name_with_null_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;
    let copy = editor
        .copy(shown.clone(), vec![2], vec![2, 1], GridCopyFormat::Tsv)
        .unwrap();

    // Pasted from the age column on, the cells still go to the columns they came from.
    let rows = pasted(editor.read_paste(
        PasteSource::Cells {
            json: copy.cells.clone().unwrap(),
        },
        vec![2, 3],
        false,
    ));
    editor.insert_pasted(rows).unwrap();
    let new_row = editor
        .copy(shown.clone(), vec![3], vec![1, 2], GridCopyFormat::Json)
        .unwrap();
    session.close().await.unwrap();

    assert_eq!(grid_cells_format(), "application/x-tablepro-cells+json");
    assert_eq!(paste_byte_limit(), 64 * 1024 * 1024);
    assert!(new_row.text.contains("\"name\":\"Linus\""), "{}", new_row.text);
    assert!(new_row.text.contains("\"age\":null"), "{}", new_row.text);
}

#[tokio::test]
async fn one_value_is_the_cell_s_and_a_value_its_column_cannot_read_names_its_line() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let editor = session.table_editor(people(), false, None).await.unwrap();

    let one = editor.read_paste(
        PasteSource::Text {
            text: "Ada\n".to_owned(),
        },
        vec![1],
        true,
    );
    let refused = editor.read_paste(
        PasteSource::Text {
            text: "Ada\t36\nGrace\tforty\n".to_owned(),
        },
        vec![1, 2],
        true,
    );
    let wide = editor.read_paste(
        PasteSource::Text {
            text: "x\t".repeat(5_000),
        },
        vec![1],
        false,
    );
    let empty = editor.read_paste(PasteSource::Text { text: String::new() }, vec![1], true);
    session.close().await.unwrap();

    assert!(matches!(one, PasteRead::Value { text: Some(text) } if text == "Ada"));
    match refused {
        PasteRead::Refused { fault } => {
            assert_eq!(
                (fault.line, fault.column.as_str(), fault.text.as_str()),
                (2, "age", "forty")
            );
            assert_eq!(fault.reason, "edit.invalid_integer");
        }
        _ => panic!("forty was read as an age"),
    }
    assert!(matches!(wide, PasteRead::TooWide { line: 1, .. }));
    assert!(matches!(empty, PasteRead::Nothing));
}

#[tokio::test]
async fn rows_read_by_another_editor_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let first = session.table_editor(people(), false, None).await.unwrap();
    let second = session.table_editor(people(), true, None).await.unwrap();

    let rows = pasted(first.read_paste(
        PasteSource::Text {
            text: "Hopper\n".to_owned(),
        },
        vec![1],
        false,
    ));
    let refused = second.insert_pasted(rows).unwrap_err();
    session.close().await.unwrap();

    assert_eq!(refused.code(), "edit.paste_changed");
    assert_eq!(second.pending().added_rows, 0);
}

#[tokio::test]
async fn a_query_result_s_copy_pastes_back_under_its_aliases() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let sql = "SELECT id, name AS label, age AS name FROM people";
    let shown = run(&session, sql).await.unwrap();
    let editor = session
        .result_editor(sql.to_owned(), shown.clone(), None)
        .await
        .unwrap();
    let copy = editor
        .copy(shown.clone(), vec![0], vec![1, 2], GridCopyFormat::Json)
        .unwrap();

    // Pasted from the id column on, the cells still find label and name by the names the grid shows.
    let rows = pasted(editor.read_paste(
        PasteSource::Cells {
            json: copy.cells.unwrap(),
        },
        vec![0, 1, 2],
        false,
    ));
    editor.insert_pasted(rows).unwrap();
    let new_row = editor
        .copy(shown.clone(), vec![3], vec![1, 2], GridCopyFormat::Tsv)
        .unwrap();
    session.close().await.unwrap();

    assert_eq!(new_row.text, "Ada\t36\n");
}

#[tokio::test]
async fn a_name_two_columns_of_a_result_share_finds_neither() {
    let dir = tempfile::tempdir().unwrap();
    let (_core, session) = open(dir.path()).await;
    let sql = "SELECT id, name AS label, age AS label FROM people";
    let shown = run(&session, sql).await.unwrap();
    let editor = session
        .result_editor(sql.to_owned(), shown.clone(), None)
        .await
        .unwrap();
    let copy = editor
        .copy(shown.clone(), vec![0], vec![2], GridCopyFormat::Tsv)
        .unwrap();

    // The copied age goes where the paste starts, not into the first column called label.
    let rows = pasted(editor.read_paste(
        PasteSource::Cells {
            json: copy.cells.unwrap(),
        },
        vec![2],
        false,
    ));
    editor.insert_pasted(rows).unwrap();
    let new_row = editor
        .copy(shown.clone(), vec![3], vec![1, 2], GridCopyFormat::Tsv)
        .unwrap();
    let refused = editor.read_paste(
        PasteSource::Text {
            text: "forty\n".to_owned(),
        },
        vec![2],
        false,
    );
    session.close().await.unwrap();

    assert_eq!(new_row.text, "NULL\t36\n");
    match refused {
        PasteRead::Refused { fault } => assert_eq!(fault.column, "label"),
        _ => panic!("forty was read as an age"),
    }
}
