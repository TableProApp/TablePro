use std::path::Path;
use std::sync::Arc;

use secrecy::SecretString;
use tablepro_ffi::{
    AuthModeTag, CellEdit, ChangeSummaryInfo, ConnectionRecord, ConnectionSecrets, Core, DatabaseSession, EditLock,
    EditStart, FileOpenRequest, HostConfig, HostSecretError, HostSecrets, ProfileKindTag, ResultSet, RowSaveOutcome,
    RunListener, RunOutcome, RunSettings, SafeModeTag, SaveGate, SecretDeletionTag, SecretItemTag, SecretKindTag,
    StorageClass, TableEditor, TableName, TlsModeTag, TlsSettings, ValueKind,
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

fn file(path: &Path, read_only: bool) -> FileOpenRequest {
    FileOpenRequest {
        path: path.display().to_string(),
        driver_id: None,
        read_only,
        create: false,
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

async fn seeded(core: &Core, path: &Path) {
    let create = FileOpenRequest {
        create: true,
        ..file(path, false)
    };
    let session = core.open_file(create, None).await.unwrap();
    run(
        &session,
        "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT NOT NULL, age INTEGER, \
         joined TEXT DEFAULT 'today'); \
         INSERT INTO people (id, name, age) VALUES (1, 'Ada', 36), (2, 'Grace', 45), (3, 'Linus', 21); \
         CREATE TABLE notes (body TEXT)",
    )
    .await;
    session.close().await.unwrap();
}

// The page as a table tab reads it.
async fn page_of(session: &DatabaseSession, table: TableName) -> Arc<ResultSet> {
    let read = session
        .read_table_page(table, None, None, 100, 0, None, Box::new(Quiet), None)
        .await
        .unwrap();
    let run = read.run();
    assert!(matches!(run.outcome().await.unwrap(), RunOutcome::Completed { .. }));
    run.result_set(0).unwrap()
}

async fn page(session: &DatabaseSession) -> Arc<ResultSet> {
    page_of(session, people()).await
}

async fn rows(session: &DatabaseSession) -> Vec<Vec<Option<String>>> {
    let set = run(session, "SELECT id, name, age, joined FROM people ORDER BY id")
        .await
        .unwrap();
    (0..set.row_count())
        .map(|row| (0..4).map(|column| set.cell_text(row, column).unwrap()).collect())
        .collect()
}

fn text(value: &str) -> CellEdit {
    CellEdit::Text { text: value.to_owned() }
}

fn row(values: [Option<&str>; 4]) -> Vec<Option<String>> {
    values.iter().map(|value| value.map(str::to_owned)).collect()
}

// Records a cell the user committed, failing the test on a refusal.
fn set(editor: &TableEditor, shown: &Arc<ResultSet>, row: u64, column: u32, edit: CellEdit) {
    editor.set_cell(shown.clone(), row, column, edit).unwrap();
}

async fn saved(core: &Core, path: &Path, safe_mode: SafeModeTag) -> Arc<DatabaseSession> {
    let record = ConnectionRecord {
        id: String::new(),
        name: "people".to_owned(),
        driver_id: "sqlite".to_owned(),
        host: String::new(),
        port: 0,
        database: path.display().to_string(),
        username: String::new(),
        auth_mode: AuthModeTag::Password,
        tls: TlsSettings {
            mode: TlsModeTag::Disable,
            ca_file: None,
            client_certificate: None,
            client_key: None,
            server_name: None,
        },
        ssh: None,
        safe_mode,
        query_timeout_secs: None,
        color: None,
        group_id: None,
        last_opened_ms: None,
        tags: Vec::new(),
        ai_policy: None,
        external_access: None,
        project_id: None,
        icon: None,
        order: 0,
        local_only: None,
        connect_timeout_secs: None,
        allows_file_access: None,
        edited_from: None,
        oracle: None,
    };
    let saved = core
        .library()
        .unwrap()
        .save(record, ConnectionSecrets::default())
        .await
        .unwrap();
    core.connect_saved(
        saved.id,
        None,
        ConnectionSecrets::default(),
        ConnectionSecrets::default(),
        None,
        None,
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn an_update_an_insert_and_a_delete_save_as_one_batch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.sqlite");
    let core = core(dir.path());
    seeded(&core, &path).await;
    let session = core.open_file(file(&path, false), None).await.unwrap();
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;

    set(&editor, &shown, 0, 1, text("Ada Lovelace"));
    editor.insert_row().unwrap();
    // The draft sits after the three data rows.
    set(&editor, &shown, 3, 1, text("Edsger"));
    set(&editor, &shown, 3, 2, CellEdit::Null);
    editor.delete_rows(shown.clone(), vec![2]).unwrap();
    let preview = editor.preview().unwrap();
    let outcome = editor.save(shown.clone(), false, None).await.unwrap();
    // The tracker settled on the commit, so a second save has nothing to send.
    let again = editor.save(shown, false, None).await.unwrap();
    let after = rows(&session).await;
    session.close().await.unwrap();

    assert_eq!(preview.gate, SaveGate::Run);
    assert_eq!(preview.statements.len(), 3);
    assert!(preview.statements[0].sql.starts_with("UPDATE"), "{preview:?}");
    assert_eq!(preview.statements[0].values, ["'Ada Lovelace'", "1"]);
    assert!(preview.statements[1].sql.starts_with("INSERT"), "{preview:?}");
    assert!(preview.statements[2].sql.starts_with("DELETE"), "{preview:?}");
    assert_eq!(preview.statements[2].values, ["3"]);
    assert_eq!(outcome, RowSaveOutcome::Saved { rows: Some(3) });
    assert_eq!(again, RowSaveOutcome::Saved { rows: Some(0) });
    assert_eq!(
        after,
        [
            row([Some("1"), Some("Ada Lovelace"), Some("36"), Some("today")]),
            row([Some("2"), Some("Grace"), Some("45"), Some("today")]),
            row([Some("4"), Some("Edsger"), None, Some("today")]),
        ]
    );
}

#[tokio::test]
async fn a_cell_edited_back_to_its_value_saves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.sqlite");
    let core = core(dir.path());
    seeded(&core, &path).await;
    let session = core.open_file(file(&path, false), None).await.unwrap();
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;

    set(&editor, &shown, 1, 1, text("Changed"));
    set(&editor, &shown, 1, 1, text("Grace"));
    set(&editor, &shown, 1, 2, text("45"));
    let preview = editor.preview().unwrap();
    session.close().await.unwrap();

    assert!(preview.is_empty);
    assert_eq!(editor.pending().pending_count, 0);
}

#[tokio::test]
async fn text_the_column_cannot_hold_is_refused_with_its_code() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.sqlite");
    let core = core(dir.path());
    seeded(&core, &path).await;
    let session = core.open_file(file(&path, false), None).await.unwrap();
    let editor = session.table_editor(people(), false, None).await.unwrap();

    let number = editor.check(2, text("forty"), false).unwrap_err();
    let required = editor.check(1, CellEdit::Null, false).unwrap_err();
    let fine = editor.check(2, text("40"), false);
    session.close().await.unwrap();

    assert_eq!(number.code(), "edit.invalid_integer");
    assert_eq!(required.code(), "edit.required");
    assert!(fine.is_ok());
}

#[tokio::test]
async fn the_editor_starts_from_the_whole_value_and_a_new_row_from_the_server_s_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.sqlite");
    let core = core(dir.path());
    seeded(&core, &path).await;
    let session = core.open_file(file(&path, false), None).await.unwrap();
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;

    let name = editor.edit_start(shown.clone(), 0, 1).unwrap();
    let columns = editor.columns();
    session.close().await.unwrap();

    assert_eq!(
        name,
        EditStart::Editable {
            text: "Ada".to_owned(),
            is_null: false
        }
    );
    assert_eq!(editor.lock(), None);
    let news: Vec<CellEdit> = columns.iter().map(|column| column.new_row.clone()).collect();
    assert_eq!(
        news,
        [CellEdit::Default, CellEdit::Null, CellEdit::Null, CellEdit::Default]
    );
    assert!(columns[0].primary_key);
    assert!(!columns[0].editable);
    assert!(columns[1].editable);
    assert!(columns[1].takes_empty);
    assert!(!columns[3].takes_default);
}

#[tokio::test]
async fn a_table_with_no_primary_key_and_a_read_only_file_lock_every_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.sqlite");
    let core = core(dir.path());
    seeded(&core, &path).await;
    let session = core.open_file(file(&path, false), None).await.unwrap();
    let notes = session
        .table_editor(
            TableName {
                schema: None,
                name: "notes".to_owned(),
            },
            false,
            None,
        )
        .await
        .unwrap();
    let no_key = notes.lock();
    session.close().await.unwrap();
    let read_only = core.open_file(file(&path, true), None).await.unwrap();
    let locked = read_only.table_editor(people(), false, None).await.unwrap();
    let shown = page(&read_only).await;
    let refused = locked.delete_rows(shown, vec![0]);
    read_only.close().await.unwrap();

    assert_eq!(no_key, Some(EditLock::NoPrimaryKey));
    assert_eq!(locked.lock(), Some(EditLock::ReadOnlyConnection));
    assert_eq!(refused.err().unwrap().code(), "edit.read_only_connection");
}

#[tokio::test]
async fn confirm_writes_asks_first_and_an_unanswered_save_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.sqlite");
    let core = core(dir.path());
    seeded(&core, &path).await;
    let session = saved(&core, &path, SafeModeTag::Silent).await;
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;

    editor.delete_rows(shown.clone(), vec![0]).unwrap();
    let at_off = editor.preview().unwrap();
    assert!(session.set_safe_mode(SafeModeTag::Alert));
    let asked = editor.preview().unwrap();
    let unanswered = editor.save(shown.clone(), false, None).await.err().unwrap();
    let outcome = editor.save(shown, true, None).await.unwrap();
    let after = rows(&session).await;
    session.close().await.unwrap();

    assert_eq!(at_off.gate, SaveGate::Run);
    assert_eq!(at_off.deletes, 1);
    assert_eq!(asked.gate, SaveGate::Confirm);
    assert_eq!(unanswered.code(), "edit.not_confirmed");
    assert_eq!(outcome, RowSaveOutcome::Saved { rows: Some(1) });
    assert_eq!(after.len(), 2);
}

#[tokio::test]
async fn a_row_that_changed_under_the_save_rolls_every_change_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.sqlite");
    let core = core(dir.path());
    seeded(&core, &path).await;
    let session = core.open_file(file(&path, false), None).await.unwrap();
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;
    run(&session, "DELETE FROM people WHERE id = 2").await;

    set(&editor, &shown, 0, 2, text("37"));
    set(&editor, &shown, 1, 2, text("46"));
    let outcome = editor.save(shown.clone(), false, None).await.unwrap();
    let after = rows(&session).await;
    session.close().await.unwrap();

    match outcome {
        RowSaveOutcome::RolledBack { error, row } => {
            assert_eq!(error.code, "driver.row_guard_failed");
            assert_eq!(row, Some(1));
        }
        other => panic!("expected a rollback, got {other:?}"),
    }
    assert_eq!(after[0][2].as_deref(), Some("36"));
}

#[tokio::test]
async fn a_saved_row_is_written_once_and_its_key_and_default_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.sqlite");
    let core = core(dir.path());
    seeded(&core, &path).await;
    let session = core.open_file(file(&path, false), None).await.unwrap();
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;

    let key = editor.check(0, text("9"), false).unwrap_err();
    let rowid_in_new_row = editor.check(0, text("9"), true).unwrap_err();
    let default = editor.check(3, CellEdit::Default, false).unwrap_err();
    set(&editor, &shown, 0, 1, text("first"));
    set(&editor, &shown, 1, 1, text("gone anyway"));
    editor.delete_rows(shown.clone(), vec![1]).unwrap();
    // Back to the fetched name, so column 1 drops out and only the age is written.
    set(&editor, &shown, 0, 1, text("Ada"));
    set(&editor, &shown, 0, 2, text("37"));
    let preview = editor.preview().unwrap();
    session.close().await.unwrap();

    assert_eq!(key.code(), "edit.not_editable");
    // A rowid alias is the server's to fill, as the Linux grid locks an auto-increment key in a new row.
    assert_eq!(rowid_in_new_row.code(), "edit.not_editable");
    assert_eq!(default.code(), "edit.no_default");
    assert_eq!(preview.statements.len(), 2, "{preview:?}");
    let update = preview
        .statements
        .iter()
        .find(|statement| statement.sql.starts_with("UPDATE"))
        .expect("one UPDATE");
    assert_eq!(update.values, ["37", "1"]);
    assert!(
        preview
            .statements
            .iter()
            .any(|statement| statement.sql.starts_with("DELETE")),
        "{preview:?}"
    );
}

#[tokio::test]
async fn deleting_a_row_then_restoring_it_leaves_nothing_to_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.sqlite");
    let core = core(dir.path());
    seeded(&core, &path).await;
    let session = core.open_file(file(&path, false), None).await.unwrap();
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;

    let deleted = editor.delete_rows(shown.clone(), vec![0, 1]).unwrap();
    let restored = editor.restore_rows(shown.clone(), vec![0, 1]).unwrap();
    // Undo the restore: both rows are marked for deletion again.
    let undone = editor.undo();
    session.close().await.unwrap();

    assert_eq!(deleted.pending_count, 2);
    assert_eq!(
        deleted.changes,
        ChangeSummaryInfo {
            inserted: 0,
            updated: 0,
            deleted: 2,
        }
    );
    assert_eq!(restored.pending_count, 0);
    assert_eq!(restored.changes, ChangeSummaryInfo::default());
    assert!(!restored.has_changes);
    assert_eq!(undone.pending_count, 2);
    assert!(undone.can_redo);
}

#[tokio::test]
async fn an_edit_survives_a_sort_and_the_overlay_follows_the_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.sqlite");
    let core = core(dir.path());
    seeded(&core, &path).await;
    let session = core.open_file(file(&path, false), None).await.unwrap();
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let ascending = page(&session).await;

    set(&editor, &ascending, 0, 1, text("Ada Lovelace"));
    // A second page in the other order: id 1 is now last.
    let descending = page_of_sorted(&session).await;
    let up = editor.overlay(ascending);
    let down = editor.overlay(descending);
    session.close().await.unwrap();

    assert_eq!(up.cells.len(), 1);
    assert_eq!(up.cells[0].row, 0);
    assert_eq!(down.cells.len(), 1);
    assert_eq!(down.cells[0].row, 2, "the edit followed id 1 to the bottom");
    assert_eq!(down.cells[0].cell.text, "Ada Lovelace");
}

async fn page_of_sorted(session: &DatabaseSession) -> Arc<ResultSet> {
    run(session, "SELECT id, name, age, joined FROM people ORDER BY id DESC")
        .await
        .unwrap()
}

// The grid has no editor for a blob, but a copy of its row holds it, and so does that copy after a relaunch.
#[tokio::test]
async fn a_copied_row_keeps_its_blob_and_so_does_one_put_back() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.sqlite");
    let core = core(dir.path());
    seeded(&core, &path).await;
    let session = core.open_file(file(&path, false), None).await.unwrap();
    for sql in [
        "CREATE TABLE files (id INTEGER PRIMARY KEY, name TEXT, body BLOB)",
        "INSERT INTO files VALUES (1, 'logo', x'0aff'), (2, 'none', NULL)",
    ] {
        run(&session, sql).await;
    }
    let files = TableName {
        schema: None,
        name: "files".to_owned(),
    };
    let editor = session.table_editor(files.clone(), false, None).await.unwrap();
    let shown = page_of(&session, files.clone()).await;

    assert!(editor.copies_exactly(shown.clone(), 0));
    editor.duplicate_rows(shown.clone(), vec![0, 1]).unwrap();
    let copied = editor.overlay(shown.clone());
    let body = copied
        .drafts
        .iter()
        .map(|row| row.cells[2].text.clone())
        .collect::<Vec<_>>();
    editor.insert_row().unwrap();
    set(&editor, &shown, 4, 2, text("0x0aff"));
    let typed = editor.set_cell(shown.clone(), 4, 2, text("not a blob")).unwrap_err();
    let outcome = editor.save(shown, false, None).await.unwrap();
    let stored = run(&session, "SELECT hex(body) FROM files ORDER BY id").await.unwrap();
    let stored: Vec<Option<String>> = (0..stored.row_count())
        .map(|row| stored.cell_text(row, 0).unwrap())
        .collect();
    session.close().await.unwrap();

    assert_eq!(body[0], "0x0aff");
    assert_eq!(typed.code(), "edit.not_editable");
    assert_eq!(outcome, RowSaveOutcome::Saved { rows: Some(3) });
    let stored: Vec<&str> = stored.iter().map(|text| text.as_deref().unwrap_or("NULL")).collect();
    assert_eq!(stored, ["0AFF", "", "0AFF", "", "0AFF"]);
}

// DuckDB prints a UNION as its value alone, which reads back as the first member it fits.
#[tokio::test]
async fn a_copied_row_keeps_its_list_and_a_union_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let request = FileOpenRequest {
        path: dir.path().join("lists.duckdb").display().to_string(),
        driver_id: Some("duckdb".to_owned()),
        read_only: false,
        create: true,
        key: None,
    };
    let core = core(dir.path());
    let session = core.open_file(request, None).await.unwrap();
    for sql in [
        "CREATE TABLE lists (id INTEGER PRIMARY KEY, tags VARCHAR[])",
        "CREATE TABLE unions (id INTEGER PRIMARY KEY, either UNION(n INTEGER, s VARCHAR))",
        "INSERT INTO unions VALUES (1, union_value(s := '42'))",
        "INSERT INTO lists VALUES (1, ['a, b', NULL, '{x}'])",
    ] {
        run(&session, sql).await;
    }
    let named = |name: &str| TableName {
        schema: None,
        name: name.to_owned(),
    };
    let unions = session.table_editor(named("unions"), false, None).await.unwrap();
    let union_page = page_of(&session, named("unions")).await;
    let editor = session.table_editor(named("lists"), false, None).await.unwrap();
    let shown = page_of(&session, named("lists")).await;

    let exact = [
        editor.copies_exactly(shown.clone(), 0),
        unions.copies_exactly(union_page.clone(), 0),
    ];
    let union = unions.duplicate_rows(union_page, vec![0]).unwrap_err();
    editor.duplicate_rows(shown.clone(), vec![0]).unwrap();
    set(&editor, &shown, 1, 0, text("3"));
    let copied = editor.overlay(shown.clone()).drafts[0].cells[1].text.clone();
    editor.insert_row().unwrap();
    set(&editor, &shown, 2, 0, text("4"));
    set(&editor, &shown, 2, 1, text(&copied));
    let outcome = editor.save(shown, false, None).await.unwrap();
    let same = run(
        &session,
        "SELECT count(*) FROM lists a JOIN lists b ON b.id > a.id AND a.id = 1 AND a.tags IS NOT DISTINCT FROM b.tags",
    )
    .await
    .unwrap();
    let same = same.cell_text(0, 0).unwrap();
    session.close().await.unwrap();

    assert_eq!(exact, [true, false]);
    assert_eq!(union.code(), "edit.not_copyable");
    assert_eq!(outcome, RowSaveOutcome::Saved { rows: Some(2) });
    assert_eq!(same.as_deref(), Some("2"));
}

#[tokio::test]
async fn a_new_row_leaves_a_blob_null_and_a_refresh_reads_the_columns_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.sqlite");
    let core = core(dir.path());
    seeded(&core, &path).await;
    let session = core.open_file(file(&path, false), None).await.unwrap();
    run(
        &session,
        "CREATE TABLE files (id INTEGER PRIMARY KEY, name TEXT, body BLOB)",
    )
    .await;
    let files = TableName {
        schema: None,
        name: "files".to_owned(),
    };
    let editor = session.table_editor(files.clone(), false, None).await.unwrap();
    let shown = page_of(&session, files.clone()).await;

    let typed = editor.check(2, text("0x00"), true).unwrap_err();
    editor.insert_row().unwrap();
    set(&editor, &shown, 0, 1, text("notes.txt"));
    let outcome = editor.save(shown, false, None).await.unwrap();
    run(&session, "ALTER TABLE files ADD COLUMN size INTEGER").await;
    let cached = session.table_editor(files.clone(), false, None).await.unwrap();
    let refreshed = session.table_editor(files, true, None).await.unwrap();
    session.close().await.unwrap();

    assert_eq!(typed.code(), "edit.not_editable");
    assert_eq!(outcome, RowSaveOutcome::Saved { rows: Some(1) });
    assert_eq!(cached.columns().len(), 3);
    assert_eq!(refreshed.columns().len(), 4);
}

#[tokio::test]
async fn a_column_says_what_it_holds_and_an_enum_names_its_labels() {
    let dir = tempfile::tempdir().unwrap();
    let request = FileOpenRequest {
        path: dir.path().join("moods.duckdb").display().to_string(),
        driver_id: Some("duckdb".to_owned()),
        read_only: false,
        create: true,
        key: None,
    };
    let core = core(dir.path());
    let session = core.open_file(request, None).await.unwrap();
    run(&session, "CREATE TYPE mood AS ENUM ('sad', 'ok', 'happy')").await;
    run(
        &session,
        "CREATE TABLE days (id INTEGER PRIMARY KEY, feeling mood, done BOOLEAN, happened DATE, logged TIMESTAMP)",
    )
    .await;
    let days = TableName {
        schema: None,
        name: "days".to_owned(),
    };

    let columns = session.table_editor(days, false, None).await.unwrap().columns();

    let kinds: Vec<_> = columns.iter().map(|column| column.kind).collect();
    assert_eq!(
        kinds,
        [
            ValueKind::Integer,
            ValueKind::Text,
            ValueKind::Bool,
            ValueKind::Date,
            ValueKind::Timestamp
        ]
    );
    assert_eq!(columns[1].labels, ["sad", "ok", "happy"]);
    assert!(!columns[1].multiple);
    assert!(
        columns
            .iter()
            .filter(|column| column.name != "feeling")
            .all(|column| column.labels.is_empty())
    );
    assert!(columns.iter().all(|column| !column.needs_offset));
}

#[tokio::test]
async fn a_timestamp_with_a_time_zone_needs_its_offset_typed() {
    let dir = tempfile::tempdir().unwrap();
    let request = FileOpenRequest {
        path: dir.path().join("stamps.duckdb").display().to_string(),
        driver_id: Some("duckdb".to_owned()),
        read_only: false,
        create: true,
        key: None,
    };
    let core = core(dir.path());
    let session = core.open_file(request, None).await.unwrap();
    run(
        &session,
        "CREATE TABLE stamps (id INTEGER PRIMARY KEY, zoned TIMESTAMPTZ, plain TIMESTAMP)",
    )
    .await;
    let stamps = TableName {
        schema: None,
        name: "stamps".to_owned(),
    };

    let columns = session.table_editor(stamps, false, None).await.unwrap().columns();

    let needs: Vec<_> = columns.iter().map(|column| column.needs_offset).collect();
    assert_eq!(needs, [false, true, false]);
    assert_eq!(columns[1].kind, ValueKind::TimestampWithOffset);
}

#[tokio::test]
async fn duplicated_rows_follow_the_data_in_the_order_they_were_picked() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("people.sqlite");
    let core = core(dir.path());
    seeded(&core, &path).await;
    let session = core.open_file(file(&path, false), None).await.unwrap();
    let editor = session.table_editor(people(), false, None).await.unwrap();
    let shown = page(&session).await;

    editor.insert_row().unwrap();
    editor.duplicate_rows(shown.clone(), vec![0, 1]).unwrap();
    // The third new row, the copy of Grace, takes an edit by its place.
    set(&editor, &shown, 5, 2, text("46"));
    let overlay = editor.overlay(shown);
    session.close().await.unwrap();

    let names: Vec<&str> = overlay
        .drafts
        .iter()
        .map(|draft| draft.cells[1].text.as_str())
        .collect();
    assert_eq!(names, ["", "Ada", "Grace"]);
    assert_eq!(overlay.drafts[2].cells[2].text, "46");
}

// A table file seeded by `sql`, open, with its editor and the page a table tab reads.
async fn table_page(
    core: &Core,
    path: &Path,
    sql: &str,
    name: &str,
) -> (Arc<DatabaseSession>, Arc<TableEditor>, Arc<ResultSet>) {
    let create = FileOpenRequest {
        create: true,
        ..file(path, false)
    };
    let session = core.open_file(create, None).await.unwrap();
    run(&session, sql).await;
    let table = TableName {
        schema: None,
        name: name.to_owned(),
    };
    let editor = session.table_editor(table.clone(), false, None).await.unwrap();
    let shown = page_of(&session, table).await;
    (session, editor, shown)
}

#[tokio::test]
async fn a_later_row_whose_key_cannot_be_read_refuses_duplicate_and_delete_for_every_row_picked() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tags.sqlite");
    let core = core(dir.path());
    // SQLite keeps TEXT that is not UTF-8, which the driver reads as undecodable.
    let (session, editor, shown) = table_page(
        &core,
        &path,
        "CREATE TABLE tags (k TEXT PRIMARY KEY, v TEXT); \
         INSERT INTO tags VALUES ('a', 'x'), (CAST(X'FF' AS TEXT), 'y')",
        "tags",
    )
    .await;

    let lock = editor.lock_for(shown.clone());
    let duplicate = editor.duplicate_rows(shown.clone(), vec![0, 1]).unwrap_err();
    let delete = editor.delete_rows(shown.clone(), vec![0, 1]).unwrap_err();
    let refused = editor.pending();
    editor.delete_rows(shown.clone(), vec![0]).unwrap();
    let overlay = editor.overlay(shown);
    session.close().await.unwrap();

    assert_eq!(lock, None, "the first row's key reads, so the page is not locked");
    assert_eq!(duplicate.code(), "edit.key_unreadable");
    assert_eq!(delete.code(), "edit.key_unreadable");
    assert!(
        !refused.has_changes,
        "a refused row leaves the rows picked with it as they were"
    );
    assert_eq!(overlay.deleted_rows, [0]);
}

#[tokio::test]
async fn a_value_the_driver_could_not_decode_is_not_duplicated_until_it_is_edited() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("notes.sqlite");
    let core = core(dir.path());
    let (session, editor, shown) = table_page(
        &core,
        &path,
        "CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT, score REAL); \
         INSERT INTO notes VALUES (1, 'fine', 1.5), (2, CAST(X'FF' AS TEXT), 2.5)",
        "notes",
    )
    .await;

    let readable = editor.copies_exactly(shown.clone(), 0);
    let unreadable = editor.copies_exactly(shown.clone(), 1);
    let refused = editor.duplicate_rows(shown.clone(), vec![0, 1]).unwrap_err();
    let after_refusal = editor.pending();
    set(&editor, &shown, 1, 1, text("typed"));
    let edited = editor.copies_exactly(shown.clone(), 1);
    editor.duplicate_rows(shown.clone(), vec![0, 1]).unwrap();
    let overlay = editor.overlay(shown);
    session.close().await.unwrap();

    assert!(readable);
    assert!(!unreadable);
    assert_eq!(refused.code(), "edit.not_copyable");
    assert!(!after_refusal.has_changes, "a refused copy adds no row");
    assert!(edited, "the pending edit is copied in place of the value");
    // A REAL is copied too, which no key could match exactly.
    let copies: Vec<Vec<&str>> = overlay
        .drafts
        .iter()
        .map(|draft| draft.cells.iter().skip(1).map(|cell| cell.text.as_str()).collect())
        .collect();
    assert_eq!(copies, [["fine", "1.5"], ["typed", "2.5"]]);
}

#[tokio::test]
async fn a_float_in_a_column_of_no_declared_type_is_duplicated_as_a_real() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("loose.sqlite");
    let core = core(dir.path());
    let (session, editor, shown) = table_page(
        &core,
        &path,
        "CREATE TABLE loose (id INTEGER PRIMARY KEY, v); \
         INSERT INTO loose VALUES (1, 1.5), (2, 2)",
        "loose",
    )
    .await;

    let float = editor.copies_exactly(shown.clone(), 0);
    editor.duplicate_rows(shown.clone(), vec![0]).unwrap();
    let outcome = editor.save(shown, false, None).await.unwrap();
    let stored = run(&session, "SELECT typeof(v), v FROM loose WHERE id > 2")
        .await
        .unwrap();
    let copy = (stored.cell_text(0, 0).unwrap(), stored.cell_text(0, 1).unwrap());
    session.close().await.unwrap();

    assert!(float);
    assert_eq!(outcome, RowSaveOutcome::Saved { rows: Some(1) });
    assert_eq!(copy, (Some("real".to_owned()), Some("1.5".to_owned())));
}

#[tokio::test]
async fn an_edited_number_in_a_column_of_no_declared_type_stays_a_number() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("loose.sqlite");
    let core = core(dir.path());
    let (session, editor, shown) = table_page(
        &core,
        &path,
        "CREATE TABLE loose (id INTEGER PRIMARY KEY, v); \
         INSERT INTO loose VALUES (1, 10), (2, 1.5), (3, '10'), (4, 1.5)",
        "loose",
    )
    .await;

    for row in 0..3 {
        set(&editor, &shown, row, 1, text("11"));
    }
    set(&editor, &shown, 3, 1, text(".5"));
    editor.save(shown, false, None).await.unwrap();
    let stored = run(&session, "SELECT typeof(v) FROM loose ORDER BY id").await.unwrap();
    let classes: Vec<_> = (0..4).map(|row| stored.cell_text(row, 0).unwrap().unwrap()).collect();
    session.close().await.unwrap();

    assert_eq!(classes, ["integer", "real", "text", "real"]);
}

#[tokio::test]
async fn a_picked_key_keeps_its_storage_class_in_a_column_of_no_declared_type() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keys.sqlite");
    let core = core(dir.path());
    let (session, editor, shown) = table_page(
        &core,
        &path,
        "CREATE TABLE a (id INTEGER PRIMARY KEY, name TEXT); \
         CREATE TABLE b (id INTEGER PRIMARY KEY, a_id REFERENCES a(id)); \
         CREATE TABLE p (price DECIMAL(10, 2) PRIMARY KEY); \
         CREATE TABLE q (id INTEGER PRIMARY KEY, price REFERENCES p(price)); \
         INSERT INTO a VALUES (5, 'Ada'); INSERT INTO b VALUES (1, NULL)",
        "b",
    )
    .await;
    let child = TableName {
        schema: None,
        name: "b".to_owned(),
    };
    let keys = session.table_keys(child, None).await.unwrap();
    let found = session
        .foreign_key_lookup(keys, "a_id".to_owned(), "5".to_owned(), None, None)
        .await
        .unwrap();
    let picked = CellEdit::Stored {
        value: found.rows[0].key.clone(),
        storage: found.rows[0].storage,
    };
    let prices = TableName {
        schema: None,
        name: "q".to_owned(),
    };
    let keys = session.table_keys(prices, None).await.unwrap();
    let price = session
        .foreign_key_lookup(keys, "price".to_owned(), "7".to_owned(), None, None)
        .await
        .unwrap();

    set(&editor, &shown, 0, 1, picked.clone());
    editor.insert_row().unwrap();
    set(&editor, &shown, 1, 1, picked);
    editor.save(shown, false, None).await.unwrap();
    let stored = run(&session, "SELECT typeof(a_id) FROM b WHERE a_id = 5")
        .await
        .unwrap();
    let classes: Vec<_> = (0..stored.row_count())
        .map(|row| stored.cell_text(row, 0).unwrap().unwrap())
        .collect();
    session.close().await.unwrap();

    assert_eq!(found.typed_key_storage, StorageClass::Integer);
    assert!(price.rows.is_empty() && price.accepts_typed_key);
    assert_eq!(price.typed_key_storage, StorageClass::Integer);
    assert_eq!(classes, ["integer", "integer"]);
}

#[tokio::test]
async fn a_toggle_over_text_saves_the_number_a_sqlite_boolean_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("flags.sqlite");
    let core = core(dir.path());
    let (session, editor, shown) = table_page(
        &core,
        &path,
        "CREATE TABLE flags (id INTEGER PRIMARY KEY, active BOOLEAN); INSERT INTO flags VALUES (1, 'yes')",
        "flags",
    )
    .await;

    set(&editor, &shown, 0, 1, CellEdit::Toggle { value: false });
    editor.save(shown, false, None).await.unwrap();
    let stored = run(&session, "SELECT typeof(active), active FROM flags").await.unwrap();
    let class = stored.cell_text(0, 0).unwrap();
    let value = stored.cell_text(0, 1).unwrap();
    session.close().await.unwrap();

    assert_eq!((class.as_deref(), value.as_deref()), (Some("integer"), Some("0")));
}

#[tokio::test]
async fn a_float_set_to_null_is_an_edit_a_duplicate_copies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("measured.sqlite");
    let core = core(dir.path());
    let (session, editor, shown) = table_page(
        &core,
        &path,
        "CREATE TABLE measured (id INTEGER PRIMARY KEY, v REAL); \
         INSERT INTO measured VALUES (1, 1.5)",
        "measured",
    )
    .await;

    set(&editor, &shown, 0, 1, CellEdit::Null);
    let restored = editor.set_cell(shown.clone(), 0, 1, text("1.5")).unwrap().has_changes;
    set(&editor, &shown, 0, 1, CellEdit::Null);
    editor.duplicate_rows(shown.clone(), vec![0]).unwrap();
    editor.save(shown, false, None).await.unwrap();
    let stored = run(&session, "SELECT count(*), count(v) FROM measured").await.unwrap();
    let counts = (stored.cell_text(0, 0).unwrap(), stored.cell_text(0, 1).unwrap());
    session.close().await.unwrap();

    assert!(!restored, "typing the value back is no edit");
    assert_eq!(counts, (Some("2".to_owned()), Some("0".to_owned())));
}

// A relaunch puts a duplicate back from the session file as a new row and its cells' edits, on a fresh read.
#[tokio::test]
async fn a_duplicated_float_in_a_column_of_no_declared_type_is_restored_as_a_real() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("loose.sqlite");
    let core = core(dir.path());
    let (session, editor, shown) = table_page(
        &core,
        &path,
        "CREATE TABLE loose (id INTEGER PRIMARY KEY, v); INSERT INTO loose VALUES (1, 1.5)",
        "loose",
    )
    .await;
    editor.duplicate_rows(shown.clone(), vec![0]).unwrap();
    let copied = editor.overlay(shown).drafts[0].cells[1].clone();
    session.close().await.unwrap();

    let session = core.open_file(file(&path, false), None).await.unwrap();
    let table = TableName {
        schema: None,
        name: "loose".to_owned(),
    };
    let editor = session.table_editor(table.clone(), false, None).await.unwrap();
    let shown = page_of(&session, table).await;
    editor.insert_row().unwrap();
    editor
        .set_cell(
            shown.clone(),
            1,
            1,
            CellEdit::Float {
                value: copied.text.clone(),
            },
        )
        .unwrap();
    editor.insert_row().unwrap();
    set(&editor, &shown, 2, 1, text(&copied.text));
    let refused = editor
        .check(
            1,
            CellEdit::Float {
                value: "1.50".to_owned(),
            },
            true,
        )
        .unwrap_err();
    let outcome = editor.save(shown, false, None).await.unwrap();
    let stored = run(&session, "SELECT typeof(v), v FROM loose WHERE id > 1 ORDER BY id")
        .await
        .unwrap();
    let rows: Vec<_> = (0..stored.row_count())
        .map(|row| (stored.cell_text(row, 0).unwrap(), stored.cell_text(row, 1).unwrap()))
        .collect();
    session.close().await.unwrap();

    assert!(
        copied.float,
        "the overlay says its text alone would not put the double back"
    );
    assert_eq!(copied.text, "1.5");
    assert_eq!(refused.code(), "edit.invalid_float");
    assert_eq!(outcome, RowSaveOutcome::Saved { rows: Some(2) });
    assert_eq!(
        rows,
        [
            (Some("real".to_owned()), Some("1.5".to_owned())),
            (Some("text".to_owned()), Some("1.5".to_owned())),
        ],
        "the same text typed binds as text"
    );
}

// A whole file stays in the editor: the overlay and the preview name its start, and the app asks for the bytes.
#[tokio::test]
async fn a_loaded_file_is_read_back_by_its_place_and_saved_whole() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("files.sqlite");
    let core = core(dir.path());
    let (session, editor, shown) = table_page(
        &core,
        &path,
        "CREATE TABLE files (id INTEGER PRIMARY KEY, body BLOB, note TEXT); \
         INSERT INTO files VALUES (1, x'00ff', 'a'), (2, NULL, 'b')",
        "files",
    )
    .await;
    let loaded: Vec<u8> = (0..100_000_u32).map(|index| (index % 251) as u8).collect();
    let whole = CellEdit::Bytes { bytes: loaded.clone() };

    let unedited = editor.pending_bytes(shown.clone(), 1, 1, 10).unwrap();
    set(&editor, &shown, 1, 1, whole.clone());
    set(&editor, &shown, 1, 2, text("c"));
    editor.insert_row().unwrap();
    set(&editor, &shown, 2, 1, whole);
    let overlay = editor.overlay(shown.clone());
    let preview = editor.preview().unwrap();
    let head = editor.pending_bytes(shown.clone(), 1, 1, 10).unwrap().unwrap();
    let draft = editor.pending_bytes(shown.clone(), 2, 1, u64::MAX).unwrap().unwrap();
    let typed = editor.pending_bytes(shown.clone(), 1, 2, 10).unwrap();
    let gone = editor.pending_bytes(shown.clone(), 9, 1, 10).unwrap();
    editor.save(shown, false, None).await.unwrap();
    let stored = run(&session, "SELECT body FROM files ORDER BY id").await.unwrap();
    let saved: Vec<_> = (0..3)
        .map(|row| stored.cell_bytes(row, 0, u64::MAX).unwrap().unwrap())
        .collect();
    session.close().await.unwrap();

    assert_eq!(unedited, None);
    for cell in [&overlay.cells[0].cell, &overlay.drafts[0].cells[1]] {
        assert_eq!(cell.byte_length, Some(100_000));
        assert!(cell.text.len() < 200, "{}", cell.text.len());
    }
    assert!(
        preview
            .statements
            .iter()
            .flat_map(|each| &each.values)
            .all(|value| value.len() < 200)
    );
    assert_eq!((head.bytes.as_slice(), head.length), (&loaded[..10], 100_000));
    assert_eq!(draft.bytes, loaded);
    assert_eq!((typed, gone), (None, None));
    assert_eq!(saved[0].bytes, [0x00, 0xff]);
    assert_eq!(saved[1].bytes, loaded);
    assert_eq!(saved[2].bytes, loaded);
}
