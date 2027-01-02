//! One database file made like another by the plan of a schema sync.

use std::sync::Arc;

use tablepro_core::ddl::TableDefinition;
use tablepro_core::meta::TableRef;
use tablepro_core::schema_diff::{
    SchemaDiff, SchemaDiffOptions, SchemaSide, SyncAction, SyncRefusal, SyncStep, TableDiffStatus, diff_schemas,
    plan_schema_sync,
};
use tablepro_core::{Connection, EditorSession, EditorSessionOptions, RunOptions, UserSql, Value};
use tablepro_sqlite_dialect::{SqliteDialect, SqliteVersion};
use tokio_util::sync::CancellationToken;

use crate::support::{Collected, TestFile, apply, call, query, run};

async fn read(connection: &dyn Connection) -> Vec<TableDefinition> {
    let listed = query(
        connection,
        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite%' ORDER BY name",
    )
    .await;
    let mut tables = Vec::new();
    for row in &listed.rows {
        let tablepro_core::Value::Text(name) = &row[0] else {
            panic!("a table's name is text: {row:?}");
        };
        let table = TableRef::unqualified(name.clone());
        tables.push(connection.fetch_table_definition(&table, call()).await.unwrap());
    }
    tables
}

fn compared(source: &[TableDefinition], target: &[TableDefinition], connection: &dyn Connection) -> SchemaDiff {
    let side = |tables| SchemaSide {
        schema: None,
        tables,
        unreadable: &[],
        other_kinds: &[],
        complete: true,
    };
    let dialect = connection.dialect();
    diff_schemas(
        side(source),
        side(target),
        &SchemaDiffOptions::default(),
        dialect.ddl().unwrap(),
    )
}

/// Make the target like the source, check that nothing is left, and give
/// the steps it took.
async fn synced(source: &dyn Connection, target: &dyn Connection) -> Vec<SyncStep> {
    let wanted = read(source).await;
    let diff = compared(&wanted, &read(target).await, target);
    let plan = plan_schema_sync(&diff, target.dialect().ddl().unwrap());
    assert_eq!(plan.refused, []);
    for step in plan.steps.clone() {
        let sql = step.plan.preview();
        target
            .write_batch(&step.plan.into_write_batch(step.table), call())
            .await
            .unwrap_or_else(|error| panic!("{error}: {sql}"));
    }
    let left = compared(&wanted, &read(target).await, target);
    assert!(!left.has_changes(), "{left:#?}");
    plan.steps
}

async fn both(source: &[&str], target: &[&str]) -> (TestFile, TestFile) {
    let files = (TestFile::new().await, TestFile::new().await);
    apply(files.0.open().await.as_ref(), source).await.unwrap();
    apply(files.1.open().await.as_ref(), target).await.unwrap();
    files
}

#[tokio::test]
async fn a_new_table_keeps_what_its_statement_says() {
    let (source, target) = both(
        &[
            "CREATE TABLE codes (code TEXT, region TEXT, n INTEGER CHECK (n > 0), twice INTEGER AS (n * 2) STORED, \
             UNIQUE (n, region), PRIMARY KEY (region, code)) WITHOUT ROWID",
            "CREATE INDEX codes_n ON codes (n DESC) WHERE n > 10",
        ],
        &["CREATE TABLE old (id INTEGER PRIMARY KEY)"],
    )
    .await;
    let target = target.open().await;

    synced(source.open().await.as_ref(), target.as_ref()).await;

    let tables = read(target.as_ref()).await;
    let create = &tables[0].source.as_ref().unwrap().create_statement;
    assert!(
        create.contains("CHECK (n > 0)") && create.contains("WITHOUT ROWID"),
        "{create}"
    );
    assert_eq!(tables[0].primary_key_columns(), ["region", "code"]);
    assert_eq!(tables.len(), 1, "the target's own table was dropped");
}

#[tokio::test]
async fn a_drifted_table_is_rebuilt_and_keeps_its_rows() {
    let (source, target) = both(
        &[
            "CREATE TABLE owners (id INTEGER PRIMARY KEY)",
            "CREATE TABLE pets (id INTEGER PRIMARY KEY, name TEXT NOT NULL, tag TEXT UNIQUE, \
             twice INTEGER AS (id * 2) STORED, owner_id INTEGER, \
             CONSTRAINT pets_owner FOREIGN KEY (owner_id) REFERENCES owners (id))",
            "CREATE INDEX pets_name ON pets (name)",
        ],
        &[
            "CREATE TABLE keepers (id INTEGER PRIMARY KEY)",
            "CREATE TABLE pets (id INTEGER PRIMARY KEY, name TEXT, tag TEXT, stray TEXT, keeper_id INTEGER, \
             CONSTRAINT pets_keeper FOREIGN KEY (keeper_id) REFERENCES keepers (id))",
            "INSERT INTO pets (id, name, tag) VALUES (1, 'Rex', 'a')",
        ],
    )
    .await;
    let target = target.open().await;

    synced(source.open().await.as_ref(), target.as_ref()).await;

    let rows = query(target.as_ref(), "SELECT name, tag, twice FROM pets").await.rows;
    assert_eq!(
        rows,
        [[
            tablepro_core::Value::Text("Rex".to_owned()),
            tablepro_core::Value::Text("a".to_owned()),
            tablepro_core::Value::Int(2)
        ]]
    );
}

#[tokio::test]
async fn tables_that_reference_each_other_come_and_go() {
    let circle = [
        "CREATE TABLE a (id INTEGER PRIMARY KEY, b_id INTEGER, CONSTRAINT a_b FOREIGN KEY (b_id) REFERENCES b (id))",
        "CREATE TABLE b (id INTEGER PRIMARY KEY, a_id INTEGER, CONSTRAINT b_a FOREIGN KEY (a_id) REFERENCES a (id))",
    ];
    let (full, empty) = both(&circle, &[]).await;
    let (full, empty) = (full.open().await, empty.open().await);
    let bare = TestFile::new().await;

    synced(full.as_ref(), empty.as_ref()).await;
    let steps = synced(bare.open().await.as_ref(), full.as_ref()).await;

    let actions: Vec<SyncAction> = steps.iter().map(|step| step.action).collect();
    assert_eq!(
        actions,
        [
            SyncAction::DropForeignKeys,
            SyncAction::DropForeignKeys,
            SyncAction::Drop,
            SyncAction::Drop
        ]
    );
}

/// SQLite takes the UNIQUE of a table only with the table, so the sync
/// says so and leaves the table alone.
#[tokio::test]
async fn a_unique_the_source_lacks_is_refused() {
    let (source, target) = both(&["CREATE TABLE t (a TEXT)"], &["CREATE TABLE t (a TEXT UNIQUE)"]).await;
    let (source, target) = (source.open().await, target.open().await);

    let diff = compared(
        &read(source.as_ref()).await,
        &read(target.as_ref()).await,
        target.as_ref(),
    );
    let plan = plan_schema_sync(&diff, target.dialect().ddl().unwrap());

    assert_eq!(diff.tables[0].status, TableDiffStatus::Differs);
    assert_eq!(plan.steps, []);
    assert!(matches!(plan.refused[0].refusal, SyncRefusal::Build(_)));
}

/// SQLite numbers the keys it lists, and most tables name none of them.
#[tokio::test]
async fn keys_without_names_match_in_any_order() {
    let parents = [
        "CREATE TABLE a (id INTEGER PRIMARY KEY)",
        "CREATE TABLE b (id INTEGER PRIMARY KEY)",
    ];
    let with = |child: &'static str| [parents[0], parents[1], child];
    let (source, target) = both(
        &with(
            "CREATE TABLE t (id INTEGER PRIMARY KEY, a_id INTEGER REFERENCES a (id), b_id INTEGER REFERENCES b (id))",
        ),
        &with(
            "CREATE TABLE t (id INTEGER PRIMARY KEY, b_id INTEGER REFERENCES b (id), a_id INTEGER REFERENCES a (id))",
        ),
    )
    .await;
    assert!(
        synced(source.open().await.as_ref(), target.open().await.as_ref())
            .await
            .is_empty()
    );

    let (source, target) = both(
        &with(
            "CREATE TABLE t (id INTEGER PRIMARY KEY, a_id INTEGER REFERENCES a (id), \
             b_id INTEGER REFERENCES b (id) DEFERRABLE INITIALLY DEFERRED)",
        ),
        &with("CREATE TABLE t (id INTEGER PRIMARY KEY, a_id INTEGER REFERENCES a (id), b_id INTEGER)"),
    )
    .await;
    let target = target.open().await;
    synced(source.open().await.as_ref(), target.as_ref()).await;

    let tables = read(target.as_ref()).await;
    let create = &tables[2].source.as_ref().unwrap().create_statement;
    assert!(
        !create.contains("CONSTRAINT") && create.contains("DEFERRABLE INITIALLY DEFERRED"),
        "{create}"
    );
}

/// The UNIQUE of a column goes with the column.
#[tokio::test]
async fn a_unique_column_the_source_lacks_is_dropped() {
    let (source, target) = both(
        &["CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT)"],
        &[
            "CREATE TABLE t (id INTEGER PRIMARY KEY, a TEXT, b TEXT UNIQUE)",
            "INSERT INTO t VALUES (1, 'x', 'y')",
        ],
    )
    .await;
    let target = target.open().await;

    synced(source.open().await.as_ref(), target.as_ref()).await;

    let rows = query(target.as_ref(), "SELECT a FROM t").await.rows;
    assert_eq!(rows, [[tablepro_core::Value::Text("x".to_owned())]]);
}

async fn editor(connection: &dyn Connection) -> Arc<dyn EditorSession> {
    connection
        .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
        .await
        .unwrap()
}

/// Every statement on its own, in a tool that carries on after an error.
async fn run_apart(session: &dyn EditorSession, script: &str) {
    for sql in script.split_inclusive(";\n") {
        let options = RunOptions::new(CancellationToken::new());
        // A statement that fails is what the tool carries on after.
        let _ = session
            .run(UserSql::new(sql), options, Collected::default().sink())
            .await;
    }
}

const OWNED: [&str; 7] = [
    "CREATE TABLE owners (id INTEGER PRIMARY KEY)",
    "CREATE TABLE pets (id INTEGER PRIMARY KEY, owner INTEGER REFERENCES owners (id) ON DELETE CASCADE)",
    "CREATE TABLE visits (id INTEGER PRIMARY KEY, pet INTEGER REFERENCES pets (id) ON DELETE CASCADE)",
    "CREATE VIEW all_pets AS SELECT id FROM pets -- every pet",
    "INSERT INTO owners VALUES (1)",
    "INSERT INTO pets VALUES (1, 1)",
    "INSERT INTO visits VALUES (1, 1)",
];

fn on_their_own() -> [SqliteDialect; 2] {
    let version = SqliteVersion::new(3, 46, 0);
    [SqliteDialect::d1(version), SqliteDialect::libsql_server(version)]
}

/// D1 and a libSQL server keep foreign keys on, whatever a PRAGMA said
/// before, so a DROP TABLE empties the tables that point at the table.
#[tokio::test]
async fn nothing_is_dropped_where_foreign_keys_stay_on() {
    let without_key = [
        "CREATE TABLE pets (id INTEGER PRIMARY KEY, owner INTEGER)",
        OWNED[2],
        OWNED[3],
    ];
    let sources: [&[&str]; 3] = [&without_key, &[OWNED[1], OWNED[2], OWNED[3]], &[]];
    for source in sources {
        for dialect in on_their_own() {
            let (source, file) = both(source, &OWNED).await;
            let (source, target) = (source.open().await, file.open().await);
            let diff = compared(
                &read(source.as_ref()).await,
                &read(target.as_ref()).await,
                target.as_ref(),
            );
            let plan = plan_schema_sync(&diff, &dialect);
            let script = plan.script(&dialect);
            assert!(script.ends_with(&plan.step_scripts(&dialect).join("\n\n")), "{script}");
            let session = editor(target.as_ref()).await;

            run_apart(session.as_ref(), &script).await;

            session.close().await;
            // D1 refuses the change of a key, which leaves the first script empty.
            assert!(script.is_empty() || script.contains("\n-- DROP TABLE"), "{script}");
            assert!(!script.contains("\nDROP TABLE"), "{script}");
            assert!(!script.contains("PRAGMA"), "{script}");
            for table in ["pets", "visits"] {
                let count = query(target.as_ref(), &format!("SELECT count(*) FROM {table}"))
                    .await
                    .rows;
                assert_eq!(count, [[Value::Int(1)]], "{table}: {script}");
            }
        }
    }
}

/// Any statement can fail, and one that writes can take the transaction
/// with it, on a full disk or an interrupt. A SAVEPOINT never does. Wherever that happens, a tool that carries on makes
/// all of the change or none.
#[tokio::test]
async fn an_error_or_a_rollback_anywhere_in_a_syncs_script_leaves_no_half() {
    let source = [
        "CREATE TABLE owners (id INTEGER PRIMARY KEY, name TEXT)",
        "CREATE TABLE vets (id INTEGER PRIMARY KEY)",
        "CREATE TABLE pets (id INTEGER PRIMARY KEY, owner TEXT REFERENCES owners (id) ON DELETE CASCADE)",
        "CREATE VIEW all_pets AS SELECT id FROM pets",
    ];
    let schema = "SELECT type, name, sql FROM sqlite_schema ORDER BY type, name";
    let (source, first) = both(&source, &OWNED).await;
    let wanted = read(source.open().await.as_ref()).await;
    let target = first.open().await;
    let before = query(target.as_ref(), schema).await.rows;
    let dialect = target.dialect();
    let ddl = dialect.ddl().unwrap();
    let plan = plan_schema_sync(&compared(&wanted, &read(target.as_ref()).await, target.as_ref()), ddl);
    let script = plan.script(ddl);
    assert!(script.starts_with("-- Run this with no transaction open"), "{script}");
    let statements: Vec<&str> = script.split("\n\n").collect();
    let begin = statements.iter().position(|sql| *sql == "BEGIN;").unwrap();
    let commit = statements.iter().position(|sql| *sql == "COMMIT;").unwrap();

    let session = editor(target.as_ref()).await;
    run_apart(session.as_ref(), &script).await;
    session.close().await;
    let made = query(target.as_ref(), schema).await.rows;
    assert_ne!(made, before, "{script}");

    // The last one checks the others, so it is the one that has to run.
    let writes = (begin + 1..commit - 1).filter(|at| !statements[*at].starts_with("SAVEPOINT"));
    let places = writes.flat_map(|at| [(at, true, false), (at, true, true), (at, false, false)]);
    for (at, rolled_back, opened_before) in places {
        let file = TestFile::new().await;
        let connection = file.open().await;
        apply(connection.as_ref(), &OWNED).await.unwrap();
        let session = editor(connection.as_ref()).await;
        if opened_before {
            run(session.as_ref(), "BEGIN").await;
        }
        for (index, sql) in statements.iter().enumerate() {
            match (index == at, rolled_back) {
                (true, true) => {
                    run(session.as_ref(), "ROLLBACK").await;
                }
                (true, false) => {}
                (false, _) => run_apart(session.as_ref(), sql).await,
            }
        }

        session.close().await;
        let after = query(connection.as_ref(), schema).await.rows;
        let place = format!(
            "{}, rolled back: {rolled_back}, in an open transaction: {opened_before}",
            statements[at]
        );
        assert!(after == before || after == made, "{place}: {after:?}");
        let left = ["owners", "pets", "visits"].into_iter();
        for table in left.filter(|table| *table != "visits" || after == before) {
            let count = query(connection.as_ref(), &format!("SELECT count(*) FROM {table}"))
                .await
                .rows;
            assert_eq!(count, [[Value::Int(1)]], "{table}, {place}");
        }
    }
}
