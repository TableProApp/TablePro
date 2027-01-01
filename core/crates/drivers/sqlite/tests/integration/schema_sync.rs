//! One database file made like another by the plan of a schema sync.

use tablepro_core::ddl::TableDefinition;
use tablepro_core::meta::TableRef;
use tablepro_core::schema_diff::{
    SchemaDiff, SchemaDiffOptions, SchemaSide, SyncAction, SyncRefusal, SyncStep, TableDiffStatus, diff_schemas,
    plan_schema_sync,
};

use tablepro_core::{Connection, EditorSessionOptions, RunEnd, RunOptions, UserSql};
use tablepro_sqlite_dialect::{SqliteDialect, SqliteVersion};
use tokio_util::sync::CancellationToken;

use crate::support::{Collected, TestFile, apply, call, query};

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

/// The script of a sync on D1 or a libSQL server, where foreign keys
/// stay on and each statement stands alone.
#[tokio::test]
async fn no_drop_on_a_server_with_foreign_keys_on_empties_a_table_that_stays() {
    let parent = "CREATE TABLE parent (id INTEGER PRIMARY KEY)";
    let child =
        "CREATE TABLE child (id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES parent (id) ON DELETE CASCADE)";
    let rows = ["INSERT INTO parent VALUES (1)", "INSERT INTO child VALUES (1, 1)"];
    let (source, target) = both(&[child], &[parent, child, rows[0], rows[1]]).await;
    let (source, target) = (source.open().await, target.open().await);
    let version = SqliteVersion::new(3, 46, 0);
    let (wanted, standing) = (read(source.as_ref()).await, read(target.as_ref()).await);

    for dialect in [SqliteDialect::d1(version), SqliteDialect::libsql_server(version)] {
        // The child stays and points at the parent, so there is no drop at all.
        let held = plan_schema_sync(&compared(&wanted, &standing, target.as_ref()), &dialect);
        assert!(
            matches!(&held.refused[..], [table] if matches!(table.refusal, SyncRefusal::ReferencedBy(_))),
            "{held:?}"
        );
        assert_eq!(held.script(&dialect), "");

        // Both go, the child first.
        let plan = plan_schema_sync(&compared(&[], &standing, target.as_ref()), &dialect);
        let script = plan.script(&dialect);
        assert!(!plan.script_undoes_itself(&dialect));
        assert!(!script.contains("PRAGMA"), "{script}");
        assert!(
            script.find("DROP TABLE \"child\"").unwrap() < script.find("DROP TABLE \"parent\"").unwrap(),
            "{script}"
        );

        // Another table got a key to the parent since the compare.
        let file = TestFile::new().await;
        let other = child.replace("child", "later");
        let writes = [
            parent,
            child,
            other.as_str(),
            rows[0],
            "INSERT INTO later VALUES (1, 1)",
        ];
        apply(file.open().await.as_ref(), &writes).await.unwrap();
        let connection = file.open().await;
        let editor = connection
            .open_editor_session(EditorSessionOptions::default(), CancellationToken::new())
            .await
            .unwrap();
        let options = RunOptions::new(CancellationToken::new());
        let ran = editor
            .run(UserSql::new(script), options, Collected::default().sink())
            .await;
        assert!(
            !matches!(ran.unwrap().end, RunEnd::Completed),
            "the check stops the script"
        );
        let later = query(connection.as_ref(), "SELECT count(*) FROM later").await;
        assert_eq!(later.rows, [[tablepro_core::Value::Int(1)]]);
    }
}
