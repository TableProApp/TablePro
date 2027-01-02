//! The text of a table rebuild, run as a person runs a copied script: in
//! a tool that stops at the first error, and in one that carries on.

use std::sync::Arc;

use tablepro_core::ddl::{DdlDialect, DdlPlan, DraftType, ForeignKeyDetails, TableDraft, diff_table};
use tablepro_core::meta::{IndexInfo, IndexKey, TableRef};
use tablepro_core::{Connection, EditorSession, EditorSessionOptions, ForeignKeyInfo, RunOptions, UserSql, Value};
use tablepro_sqlite_dialect::{SqliteDialect, SqliteVersion};
use tokio_util::sync::CancellationToken;

use crate::support::{Collected, TestFile, call, query, run};

const SCHEMA: &str = "
CREATE TABLE pets (id INTEGER PRIMARY KEY, name TEXT, code TEXT, age INTEGER CHECK (age >= 0));
CREATE TABLE visits (id INTEGER PRIMARY KEY, pet INTEGER REFERENCES pets (id) ON DELETE CASCADE);
CREATE TABLE log (what TEXT);
CREATE INDEX pets_by_name ON pets (name);
CREATE TRIGGER pets_log AFTER UPDATE ON pets BEGIN INSERT INTO log VALUES ('pet'); END;
CREATE TRIGGER visits_log AFTER DELETE ON visits BEGIN UPDATE pets SET age = 0 WHERE id = old.pet; END;
CREATE VIEW old_pets AS SELECT id, name FROM pets WHERE age > 10;
INSERT INTO pets VALUES (1, 'Rex', 'a', 3), (2, 'Ada', 'b', 12);
INSERT INTO visits VALUES (10, 1), (11, 2);";

/// A key other tables point at stays as it is, so its edits need a table
/// nothing points at.
const NO_KEY_TO_PETS: &str = "DROP TABLE visits; CREATE TABLE visits (id INTEGER PRIMARY KEY, pet INTEGER); \
                              INSERT INTO visits VALUES (10, 1), (11, 2)";

type Edit = fn(&mut TableDraft);

fn column<'a>(draft: &'a mut TableDraft, name: &str) -> &'a mut tablepro_core::ddl::DraftColumn {
    draft.columns.iter_mut().find(|column| column.name == name).unwrap()
}

fn retype(draft: &mut TableDraft) {
    column(draft, "age").column_type = DraftType::Typed("NUMERIC".to_owned());
}

fn key(column: &str, parent: &str) -> ForeignKeyInfo {
    ForeignKeyInfo {
        name: format!("pets_{column}"),
        columns: vec![column.to_owned()],
        ref_schema: None,
        ref_table: parent.to_owned(),
        ref_columns: vec!["id".to_owned()],
        on_delete: None,
        on_update: None,
        details: ForeignKeyDetails::default(),
    }
}

/// What the new table refuses, the rows that make it refuse, and the edit.
const REFUSED: [(&str, &str, Edit); 8] = [
    ("a NULL", "INSERT INTO pets VALUES (3, NULL, 'c', 1)", |draft| {
        column(draft, "name").nullable = false;
    }),
    (
        "a duplicate key",
        "DROP TABLE visits; CREATE TABLE visits (id INTEGER PRIMARY KEY, pet INTEGER); \
         INSERT INTO pets VALUES (3, 'Bo', 'a', 1)",
        |draft| {
            column(draft, "id").primary_key = false;
            column(draft, "code").primary_key = true;
        },
    ),
    (
        "a CHECK",
        "PRAGMA ignore_check_constraints = ON; INSERT INTO pets VALUES (3, 'Bo', 'c', -1); \
         PRAGMA ignore_check_constraints = OFF",
        retype,
    ),
    (
        "an index made again",
        "CREATE UNIQUE INDEX pets_by_code ON pets (code); UPDATE pets SET code = CASE id WHEN 1 THEN '7' ELSE '007' END",
        |draft| column(draft, "code").column_type = DraftType::Typed("INTEGER".to_owned()),
    ),
    (
        "a foreign key",
        "PRAGMA foreign_keys = OFF; CREATE TABLE owners (id INTEGER PRIMARY KEY)",
        |draft| {
            draft.foreign_keys.push(key("age", "owners"));
        },
    ),
    (
        "a foreign key in place of another that is broken as often",
        "PRAGMA foreign_keys = OFF; CREATE TABLE owners (id INTEGER PRIMARY KEY); \
         CREATE TABLE vets (id INTEGER PRIMARY KEY); ALTER TABLE pets ADD COLUMN owner INTEGER REFERENCES owners (id); \
         UPDATE pets SET owner = 99",
        |draft| draft.foreign_keys = vec![key("owner", "vets")],
    ),
    // 7 and '7' are the same to a TEXT parent, and not to a BLOB one.
    (
        "a foreign key of another table",
        "CREATE UNIQUE INDEX pets_by_code ON pets (code); UPDATE pets SET code = '7' WHERE id = 1; \
         CREATE TABLE \"Éclairs\" (id INTEGER PRIMARY KEY, pet_code INTEGER REFERENCES pets (code)); \
         INSERT INTO \"Éclairs\" VALUES (1, 7)",
        |draft| column(draft, "code").column_type = DraftType::Typed("BLOB".to_owned()),
    ),
    (
        "an index after the copy",
        "INSERT INTO pets VALUES (3, 'Bo', 'a', 1)",
        |draft| {
            retype(draft);
            draft.indexes.push(IndexInfo {
                name: "pets_code".to_owned(),
                schema: None,
                keys: vec![IndexKey::Column {
                    name: "code".to_owned(),
                    descending: false,
                }],
                unique: true,
                primary: false,
                predicate: None,
                definition: None,
                constraint: None,
            });
        },
    ),
];

async fn editor(connection: &dyn Connection) -> Arc<dyn EditorSession> {
    connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap()
}

async fn filled(rows: &str) -> TestFile {
    let file = TestFile::new().await;
    let connection = file.open().await;
    let session = editor(connection.as_ref()).await;
    for sql in [SCHEMA, rows] {
        let (summary, _) = run(session.as_ref(), sql).await;
        assert!(summary.succeeded(), "{sql}: {:?}", summary.end);
    }
    session.close().await;
    connection.close().await.unwrap();
    file
}

async fn planned(connection: &dyn Connection, ddl: &dyn DdlDialect, edit: Edit) -> DdlPlan {
    let before = connection
        .fetch_table_definition(&TableRef::unqualified("pets"), call())
        .await
        .unwrap();
    let mut draft = TableDraft::from_definition(&before);
    edit(&mut draft);
    let plan = ddl.plan_alter_table(&before, &diff_table(&before, &draft)).unwrap();
    assert!(plan.rebuild.is_some(), "the edit rebuilds the table");
    plan
}

/// Every statement on its own, as a tool sends them. Gives how many failed.
async fn run_script(session: &dyn EditorSession, script: &[String], stops: bool) -> usize {
    let mut failed = 0;
    for sql in script {
        let options = RunOptions::new(CancellationToken::new());
        let ran = session
            .run(UserSql::new(sql.as_str()), options, Collected::default().sink())
            .await;
        if !ran.is_ok_and(|summary| summary.succeeded()) {
            failed += 1;
            if stops {
                break;
            }
        }
    }
    failed
}

/// The schema and the rows, read on a connection that only sees what was
/// committed.
async fn contents(file: &TestFile) -> Vec<Vec<Vec<Value>>> {
    let connection = file.open().await;
    let mut contents = Vec::new();
    for sql in [
        "SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name",
        "SELECT id, name, code, age FROM pets ORDER BY id",
        "SELECT id, pet FROM visits ORDER BY id",
        "SELECT what FROM log",
    ] {
        contents.push(query(connection.as_ref(), sql).await.rows);
    }
    connection.close().await.unwrap();
    contents
}

async fn foreign_keys_on(session: &dyn EditorSession) -> bool {
    run(session, "PRAGMA foreign_keys").await.1.rows() == [[Value::Int(1)]]
}

#[tokio::test]
async fn a_rebuild_that_fails_leaves_everything_whether_or_not_the_tool_stops() {
    for (case, rows, edit) in REFUSED {
        for stops in [true, false] {
            let file = filled(rows).await;
            let before = contents(&file).await;
            let connection = file.open().await;
            let dialect = connection.dialect();
            let plan = planned(connection.as_ref(), dialect.ddl().unwrap(), edit).await;
            let session = editor(connection.as_ref()).await;

            let failed = run_script(session.as_ref(), &plan.script_statements(), stops).await;
            assert!(failed > 0, "{case}: nothing failed");
            if stops {
                // What the script's first lines say to do.
                run(session.as_ref(), "ROLLBACK").await;
                run(session.as_ref(), "PRAGMA foreign_keys = ON").await;
            }

            assert!(foreign_keys_on(session.as_ref()).await, "{case}, stops: {stops}");
            session.close().await;
            connection.close().await.unwrap();
            assert_eq!(contents(&file).await, before, "{case}, stops: {stops}");
        }
    }
}

/// The script refuses what the app's own save does.
#[tokio::test]
async fn the_save_refuses_the_same_rebuilds() {
    for (case, rows, edit) in REFUSED {
        let file = filled(rows).await;
        let before = contents(&file).await;
        let connection = file.open().await;
        let dialect = connection.dialect();
        let plan = planned(connection.as_ref(), dialect.ddl().unwrap(), edit).await;

        let saved = connection
            .write_batch(&plan.into_write_batch(TableRef::unqualified("pets")), call())
            .await;

        assert!(saved.is_err(), "{case}");
        connection.close().await.unwrap();
        assert_eq!(contents(&file).await, before, "{case}");
    }
}

#[tokio::test]
async fn a_rebuild_script_makes_the_change_and_keeps_rows_triggers_and_views() {
    let edit: Edit = |draft| {
        retype(draft);
        column(draft, "code").name = "tag".to_owned();
    };
    let (by_script, by_save) = (filled("SELECT 1").await, filled("SELECT 1").await);
    for (file, script) in [(&by_script, true), (&by_save, false)] {
        let connection = file.open().await;
        let dialect = connection.dialect();
        let plan = planned(connection.as_ref(), dialect.ddl().unwrap(), edit).await;
        if script {
            let session = editor(connection.as_ref()).await;
            assert_eq!(
                run_script(session.as_ref(), &plan.script_statements(), true).await,
                0,
                "{}",
                plan.preview()
            );
            assert!(foreign_keys_on(session.as_ref()).await);
            session.close().await;
        } else {
            connection
                .write_batch(&plan.into_write_batch(TableRef::unqualified("pets")), call())
                .await
                .unwrap();
        }
        connection.close().await.unwrap();
    }

    let schema = "SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name";
    for sql in [
        schema,
        "SELECT id, name, tag, age FROM pets",
        "SELECT id, pet FROM visits",
    ] {
        let (script, save) = (by_script.open().await, by_save.open().await);
        assert_eq!(
            query(script.as_ref(), sql).await.rows,
            query(save.as_ref(), sql).await.rows,
            "{sql}"
        );
    }
}

/// SQLite refuses to check a whole database that holds one such key.
#[tokio::test]
async fn a_key_to_columns_that_are_not_unique_elsewhere_does_not_stop_the_script() {
    let file = filled("CREATE TABLE other (x); CREATE TABLE tags (x REFERENCES other (x))").await;
    let connection = file.open().await;
    let dialect = connection.dialect();
    let plan = planned(connection.as_ref(), dialect.ddl().unwrap(), retype).await;
    let session = editor(connection.as_ref()).await;

    assert_eq!(run_script(session.as_ref(), &plan.script_statements(), true).await, 0);

    session.close().await;
    connection.close().await.unwrap();
}

/// A script copied earlier would put the table back as it was then, and
/// SQLite numbers a NULL that is copied into the rowid by itself.
#[tokio::test]
async fn a_script_that_no_longer_fits_the_table_changes_nothing() {
    let rowid: Edit = |draft| {
        column(draft, "id").primary_key = false;
        column(draft, "age").primary_key = true;
    };
    let cases: [(&str, &str, Edit); 4] = [
        ("SELECT 1", "ALTER TABLE pets ADD COLUMN owner TEXT", retype),
        ("SELECT 1", "CREATE INDEX pets_by_age ON pets (age)", retype),
        (
            "SELECT 1",
            "DROP VIEW old_pets; CREATE VIEW old_pets AS SELECT id FROM pets",
            retype,
        ),
        (NO_KEY_TO_PETS, "INSERT INTO pets VALUES (3, 'Bo', 'c', NULL)", rowid),
    ];
    for (rows, since, edit) in cases {
        for stops in [true, false] {
            let file = filled(rows).await;
            let connection = file.open().await;
            let dialect = connection.dialect();
            let script = planned(connection.as_ref(), dialect.ddl().unwrap(), edit)
                .await
                .script_statements();
            let session = editor(connection.as_ref()).await;
            let (summary, _) = run(session.as_ref(), since).await;
            assert!(summary.succeeded(), "{since}: {:?}", summary.end);
            let before = contents(&file).await;

            assert!(run_script(session.as_ref(), &script, stops).await > 0, "{since}");
            if stops {
                run(session.as_ref(), "ROLLBACK").await;
                run(session.as_ref(), "PRAGMA foreign_keys = ON").await;
            }

            session.close().await;
            connection.close().await.unwrap();
            assert_eq!(contents(&file).await, before, "{since}, stops: {stops}");
        }
    }
}

/// The app's save lets them be as well, and refuses only new ones.
#[tokio::test]
async fn rows_that_broke_a_key_before_do_not_stop_the_script() {
    let file = filled("PRAGMA foreign_keys = OFF; INSERT INTO visits VALUES (12, 99); PRAGMA foreign_keys = ON").await;
    let connection = file.open().await;
    let dialect = connection.dialect();
    let plan = planned(connection.as_ref(), dialect.ddl().unwrap(), retype).await;
    let session = editor(connection.as_ref()).await;

    assert_eq!(
        run_script(session.as_ref(), &plan.script_statements(), true).await,
        0,
        "{}",
        plan.preview()
    );

    session.close().await;
    let kind = query(
        connection.as_ref(),
        "SELECT type FROM pragma_table_info('pets') WHERE name = 'age'",
    )
    .await;
    assert_eq!(kind.rows, [[Value::Text("NUMERIC".to_owned())]]);
    connection.close().await.unwrap();
}

/// A statement that writes does it on a full disk or an interrupt, never
/// a SAVEPOINT. What follows has no transaction of its own, and where someone had opened one before, the
/// table of notes is gone too.
#[tokio::test]
async fn a_rollback_by_sqlite_itself_anywhere_loses_nothing() {
    let changed = filled("SELECT 1").await;
    let before = contents(&changed).await;
    let connection = changed.open().await;
    let dialect = connection.dialect();
    let script = planned(connection.as_ref(), dialect.ddl().unwrap(), retype)
        .await
        .script_statements();
    let session = editor(connection.as_ref()).await;
    assert_eq!(run_script(session.as_ref(), &script, true).await, 0);
    session.close().await;
    connection.close().await.unwrap();
    let made = contents(&changed).await;
    assert_ne!(made, before);

    let commit = script.iter().position(|sql| sql == "COMMIT").unwrap();
    let writes = (0..commit).filter(|at| !script[*at].starts_with("SAVEPOINT"));
    for (at, opened_before) in writes.flat_map(|at| [(at, true), (at, false)]) {
        let file = filled("SELECT 1").await;
        let connection = file.open().await;
        let session = editor(connection.as_ref()).await;
        if opened_before {
            run(session.as_ref(), "BEGIN").await;
        }

        run_script(session.as_ref(), &script[..at], false).await;
        run(session.as_ref(), "ROLLBACK").await;
        run_script(session.as_ref(), &script[at + 1..], false).await;

        assert!(foreign_keys_on(session.as_ref()).await);
        session.close().await;
        connection.close().await.unwrap();
        let after = contents(&file).await;
        assert!(
            after == before || after == made,
            "at {}, in an open transaction: {opened_before}: {after:?}",
            script[at]
        );
    }
}

#[tokio::test]
async fn a_new_table_that_cannot_be_made_or_is_already_there_leaves_everything() {
    for taken in [true, false] {
        for stops in [true, false] {
            let file = filled("SELECT 1").await;
            let connection = file.open().await;
            let dialect = connection.dialect();
            let mut script = planned(connection.as_ref(), dialect.ddl().unwrap(), retype)
                .await
                .script_statements();
            let session = editor(connection.as_ref()).await;
            if taken {
                // It takes the rows, so only its name gives it away.
                run(
                    session.as_ref(),
                    "CREATE TABLE _tablepro_rebuild_pets (id INTEGER PRIMARY KEY, name, code, age)",
                )
                .await;
            } else {
                let create = script
                    .iter()
                    .position(|sql| sql.contains("_tablepro_rebuild_pets\" ("))
                    .unwrap();
                script[create] = "CREATE TABLE \"_tablepro_rebuild_pets\" (a TEXT, a TEXT)".to_owned();
            }
            let before = contents(&file).await;

            assert!(run_script(session.as_ref(), &script, stops).await > 0);
            if stops {
                run(session.as_ref(), "ROLLBACK").await;
                run(session.as_ref(), "PRAGMA foreign_keys = ON").await;
            }

            assert!(foreign_keys_on(session.as_ref()).await);
            session.close().await;
            connection.close().await.unwrap();
            assert_eq!(contents(&file).await, before, "taken: {taken}, stops: {stops}");
        }
    }
}

/// `PRAGMA foreign_keys` does nothing there, so dropping the table would
/// delete the visits with it.
#[tokio::test]
async fn in_a_transaction_someone_opened_the_script_changes_nothing() {
    for stops in [true, false] {
        let file = filled("SELECT 1").await;
        let before = contents(&file).await;
        let connection = file.open().await;
        let dialect = connection.dialect();
        let plan = planned(connection.as_ref(), dialect.ddl().unwrap(), retype).await;
        let session = editor(connection.as_ref()).await;
        run(session.as_ref(), "BEGIN").await;

        assert!(run_script(session.as_ref(), &plan.script_statements(), stops).await > 0);

        run(session.as_ref(), "ROLLBACK").await;
        session.close().await;
        connection.close().await.unwrap();
        assert_eq!(contents(&file).await, before, "stops: {stops}");
    }
}

/// A libSQL server may take each statement as a request of its own.
#[tokio::test]
async fn where_no_transaction_lasts_the_script_deletes_nothing_by_itself() {
    for (case, rows, edit) in REFUSED {
        let file = filled(rows).await;
        let before = contents(&file).await;
        let connection = file.open().await;
        let libsql = SqliteDialect::libsql_server(SqliteVersion::new(3, 45, 0));
        let plan = planned(connection.as_ref(), &libsql, edit).await;
        let session = editor(connection.as_ref()).await;

        run_script(session.as_ref(), &plan.script_statements(), false).await;

        run(session.as_ref(), "DROP TABLE _tablepro_rebuild_pets").await;
        session.close().await;
        connection.close().await.unwrap();
        assert_eq!(contents(&file).await, before, "{case}");
    }
}

/// The copy that the first run left has the right number of rows, so the
/// second one has to show that it is not new.
#[tokio::test]
async fn where_no_transaction_lasts_a_second_run_shows_the_old_copy() {
    // Nothing runs at all where a key, a view or a trigger elsewhere needs the table.
    let file = filled(&format!("{NO_KEY_TO_PETS}; DROP VIEW old_pets")).await;
    let connection = file.open().await;
    let libsql = SqliteDialect::libsql_server(SqliteVersion::new(3, 45, 0));
    let script = planned(connection.as_ref(), &libsql, retype).await.script_statements();
    let name_free = script.iter().find(|sql| sql.contains("SELECT count(*), 0")).unwrap();
    assert_eq!(
        query(connection.as_ref(), name_free).await.rows,
        [[Value::Int(0), Value::Int(0)]]
    );

    let session = editor(connection.as_ref()).await;
    run_script(session.as_ref(), &script, false).await;
    session.close().await;

    assert_eq!(
        query(connection.as_ref(), name_free).await.rows,
        [[Value::Int(1), Value::Int(0)]]
    );
    let pets = query(connection.as_ref(), "SELECT count(*) FROM pets").await.rows;
    assert_eq!(pets, [[Value::Int(2)]]);
}
