//! One schema made like another by the plan of a schema sync, run
//! against a real server.

use tablepro_core::ddl::TableDefinition;
use tablepro_core::schema_diff::{
    SchemaDiff, SchemaDiffOptions, SchemaSide, SyncRefusal, TableDiffStatus, diff_schemas, plan_schema_sync,
};
use tablepro_core::{Connection, TableRef};

use crate::support::{CALL, connect, rows, run, run_ok, scalar, session, setup, start, text, within};

async fn read(connection: &dyn Connection, schema: &str) -> Vec<TableDefinition> {
    let listed = rows(
        connection,
        &format!("SELECT name FROM sys.tables WHERE schema_id = SCHEMA_ID('{schema}') ORDER BY name"),
    )
    .await;
    let mut tables = Vec::new();
    for row in &listed {
        let table = TableRef::new(Some(schema.to_owned()), text(&row[0]));
        let definition = connection.fetch_table_definition(&table, within(CALL)).await;
        tables.push(definition.expect("the definition"));
    }
    tables
}

async fn compared(connection: &dyn Connection) -> SchemaDiff {
    let (source, target) = (read(connection, "staging").await, read(connection, "live").await);
    let side = |schema, tables| SchemaSide {
        schema: Some(schema),
        tables,
        unreadable: &[],
        other_kinds: &[],
        complete: true,
    };
    let dialect = connection.dialect();
    diff_schemas(
        side("staging", &source),
        side("live", &target),
        &SchemaDiffOptions::default(),
        dialect.ddl().expect("SQL Server plans its DDL"),
    )
}

/// A key that is off stays off when the sync makes it again, and a
/// partitioned table is not made without its scheme.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_disabled_key_stays_disabled_and_a_partitioned_table_is_refused() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    for schema in ["staging", "live"] {
        setup(connection.as_ref(), &[&format!("CREATE SCHEMA {schema}")]).await;
    }
    setup(
        connection.as_ref(),
        &[
            "CREATE PARTITION FUNCTION by_id (int) AS RANGE LEFT FOR VALUES (10)",
            "CREATE PARTITION SCHEME split AS PARTITION by_id ALL TO ([PRIMARY])",
            "CREATE TABLE staging.logs (id int NOT NULL) ON split (id)",
            "CREATE TABLE staging.rooms (id int NOT NULL CONSTRAINT rooms_key PRIMARY KEY)",
            "CREATE TABLE staging.beds (id int NOT NULL, room_id int CONSTRAINT beds_room REFERENCES staging.rooms (id))",
            "CREATE TABLE staging.cots (id int NOT NULL, room_id int NOT NULL \
             CONSTRAINT cots_room REFERENCES staging.rooms (id))",
            "ALTER TABLE staging.beds NOCHECK CONSTRAINT beds_room",
            "ALTER TABLE staging.cots NOCHECK CONSTRAINT cots_room",
            "CREATE TABLE live.rooms (id int NOT NULL CONSTRAINT rooms_key PRIMARY KEY)",
            "CREATE TABLE live.cots (id int NOT NULL, room_id int NOT NULL \
             CONSTRAINT cots_room REFERENCES live.rooms (id))",
        ],
    )
    .await;

    let diff = compared(connection.as_ref()).await;
    let dialect = connection.dialect();
    let plan = plan_schema_sync(&diff, dialect.ddl().expect("SQL Server plans its DDL"));
    assert_eq!(plan.refused.len(), 1);
    assert_eq!(plan.refused[0].table.name, "logs");
    assert_eq!(plan.refused[0].refusal, SyncRefusal::Partitioned);
    for step in plan.steps {
        let sql = step.plan.preview();
        connection
            .write_batch(&step.plan.into_write_batch(step.table), within(CALL))
            .await
            .expect(&sql);
    }

    let left = compared(connection.as_ref()).await;
    let differing: Vec<_> = left
        .tables
        .iter()
        .filter(|table| table.status != TableDiffStatus::Identical)
        .filter_map(|table| table.table())
        .map(|table| table.name.as_str())
        .collect();
    assert_eq!(differing, ["logs"], "{left:#?}");
    let off = "SELECT COUNT(*) FROM sys.foreign_keys WHERE schema_id = SCHEMA_ID('live') AND is_disabled = 1";
    assert_eq!(text(&scalar(connection.as_ref(), off).await), "2");
}

/// The script as a person runs it: a statement that fails undoes the
/// ones before it, and the whole of it can go in one batch.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn the_script_of_a_sync_makes_all_of_it_or_nothing() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    for schema in ["staging", "live"] {
        setup(connection.as_ref(), &[&format!("CREATE SCHEMA {schema}")]).await;
    }
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE staging.beds (id int NOT NULL PRIMARY KEY, size int NOT NULL, note nvarchar(20))",
            "CREATE INDEX beds_note ON staging.beds (note)",
            "CREATE TABLE live.attic (id int NOT NULL)",
            "CREATE TABLE live.beds (id int NOT NULL PRIMARY KEY, size int)",
            "INSERT INTO live.beds VALUES (1, NULL)",
        ],
    )
    .await;
    for (column, comment) in [("id", "the key"), ("size", "in cm")] {
        let describe = format!(
            "EXEC sp_addextendedproperty N'MS_Description', N'{comment}', N'SCHEMA', N'staging', N'TABLE', N'beds', \
             N'COLUMN', N'{column}'"
        );
        setup(connection.as_ref(), &[&describe]).await;
    }
    let (source, target) = (
        read(connection.as_ref(), "staging").await,
        read(connection.as_ref(), "live").await,
    );
    let side = |schema, tables| SchemaSide {
        schema: Some(schema),
        tables,
        unreadable: &[],
        other_kinds: &[],
        complete: true,
    };
    let options = SchemaDiffOptions {
        ignore_comments: false,
        ..SchemaDiffOptions::default()
    };
    let dialect = connection.dialect();
    let ddl = dialect.ddl().expect("SQL Server plans its DDL");
    let plan = plan_schema_sync(
        &diff_schemas(side("staging", &source), side("live", &target), &options, ddl),
        ddl,
    );
    assert_eq!(plan.refused, []);
    assert!(plan.script_undoes_itself(ddl));
    let script = plan.script(ddl);
    let editor = session(connection.as_ref()).await;

    run(editor.as_ref(), &script).await;

    let open = run_ok(editor.as_ref(), "SELECT @@TRANCOUNT").await.rows();
    assert_eq!(text(&open[0][0]), "0", "{script}");
    assert_eq!(read(connection.as_ref(), "live").await, target, "{script}");

    setup(connection.as_ref(), &["UPDATE live.beds SET size = 90"]).await;
    run_ok(editor.as_ref(), &script).await;

    let left = compared(connection.as_ref()).await;
    assert!(!left.has_changes(), "{left:#?}");
    let described = "SELECT COUNT(*) FROM sys.extended_properties WHERE major_id = OBJECT_ID('live.beds')";
    assert_eq!(text(&scalar(connection.as_ref(), described).await), "2");
}
