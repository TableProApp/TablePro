//! One schema made like another by the plan of a schema sync, run
//! against a real server.

use tablepro_core::Connection;
use tablepro_core::ddl::TableDefinition;
use tablepro_core::meta::TableRef;
use tablepro_core::schema_diff::{
    SchemaDiff, SchemaDiffOptions, SchemaSide, SyncStep, TableDiffStatus, diff_schemas, plan_schema_sync,
};

use crate::support::{CALL, connect, rows, scalar, setup, start, text, within};

async fn read(connection: &dyn Connection, schema: &str) -> Vec<TableDefinition> {
    let listed = rows(
        connection,
        &format!("SELECT tablename::text FROM pg_catalog.pg_tables WHERE schemaname = '{schema}' ORDER BY 1"),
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

fn compared(source: &[TableDefinition], target: &[TableDefinition], connection: &dyn Connection) -> SchemaDiff {
    let side = |schema, tables| SchemaSide {
        schema: Some(schema),
        tables,
        unreadable: &[],
    };
    let dialect = connection.dialect();
    let ddl = dialect.ddl().expect("PostgreSQL plans its DDL");
    diff_schemas(
        side("staging", source),
        side("live", target),
        &SchemaDiffOptions::default(),
        ddl,
    )
}

/// Make `live` like `staging` and check that a second look finds them
/// identical.
async fn synced(connection: &dyn Connection) -> Vec<SyncStep> {
    let source = read(connection, "staging").await;
    let diff = compared(&source, &read(connection, "live").await, connection);
    let dialect = connection.dialect();
    let plan = plan_schema_sync(&diff, dialect.ddl().expect("PostgreSQL plans its DDL"));
    assert_eq!(plan.refused, []);
    let script = plan.script();
    assert!(!script.contains("staging"), "the plan names the source: {script}");
    for step in plan.steps.clone() {
        let sql = step.plan.preview();
        connection
            .write_batch(&step.plan.into_write_batch(step.table), within(CALL))
            .await
            .unwrap_or_else(|error| panic!("{error}: {sql}"));
    }
    let left = compared(&source, &read(connection, "live").await, connection);
    assert!(
        left.tables
            .iter()
            .all(|table| table.status == TableDiffStatus::Identical),
        "{left:#?}"
    );
    plan.steps
}

const STAGING: &[&str] = &[
    "CREATE SCHEMA staging",
    "CREATE SCHEMA live",
    "CREATE TYPE staging.status AS ENUM ('new', 'done')",
    "CREATE TYPE live.status AS ENUM ('new', 'done')",
    "CREATE TABLE staging.customers (id bigserial PRIMARY KEY, email text NOT NULL UNIQUE, tags text[], best_order bigint)",
    "CREATE INDEX customers_tags ON staging.customers USING gin (tags)",
    "CREATE TABLE staging.orders (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, customer_id bigint NOT NULL \
     REFERENCES staging.customers (id) ON DELETE CASCADE, state staging.status NOT NULL DEFAULT 'new', qty int, \
     price numeric(10,2), total numeric GENERATED ALWAYS AS (qty * price) STORED)",
    "CREATE INDEX orders_customer ON staging.orders (customer_id) INCLUDE (qty) WHERE qty > 0",
    "ALTER TABLE staging.customers ADD CONSTRAINT customers_best FOREIGN KEY (best_order) REFERENCES staging.orders (id)",
    "CREATE TABLE staging.lines (sku text, order_id bigint REFERENCES staging.orders (id), PRIMARY KEY (order_id, sku))",
];

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_empty_schema_gets_every_table() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), STAGING).await;

    synced(connection.as_ref()).await;

    let key = scalar(
        connection.as_ref(),
        "SELECT pg_get_constraintdef(oid) FROM pg_constraint WHERE conrelid = 'live.lines'::regclass AND contype = 'p'",
    )
    .await;
    assert_eq!(text(&key), "PRIMARY KEY (order_id, sku)");
}

/// Keys of another type and a UNIQUE the source lacks, with rows in the
/// tables.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_drifted_schema_is_changed_in_place() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), STAGING).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE live.regions (id int PRIMARY KEY)",
            "CREATE TABLE live.customers (id serial PRIMARY KEY, email text, tags text[], nickname text UNIQUE, \
             region_id int REFERENCES live.regions (id))",
            "CREATE INDEX customers_tags ON live.customers (tags)",
            "CREATE TABLE live.orders (id int GENERATED ALWAYS AS IDENTITY PRIMARY KEY, customer_id int NOT NULL \
             REFERENCES live.customers (id) ON DELETE CASCADE, state live.status NOT NULL DEFAULT 'done', qty int)",
            "INSERT INTO live.customers (email) VALUES ('a@example.com')",
            "INSERT INTO live.orders (customer_id, qty) VALUES (1, 2)",
        ],
    )
    .await;

    synced(connection.as_ref()).await;

    let joined = "SELECT c.email FROM live.orders o JOIN live.customers c ON c.id = o.customer_id";
    assert_eq!(text(&scalar(connection.as_ref(), joined).await), "a@example.com");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn tables_the_source_lacks_go_though_they_reference_each_other() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE SCHEMA staging",
            "CREATE SCHEMA live",
            "CREATE TABLE live.a (id int PRIMARY KEY, b_id int)",
            "CREATE TABLE live.b (id int PRIMARY KEY, a_id int REFERENCES live.a (id))",
            "ALTER TABLE live.a ADD CONSTRAINT a_b FOREIGN KEY (b_id) REFERENCES live.b (id)",
        ],
    )
    .await;

    synced(connection.as_ref()).await;

    assert_eq!(read(connection.as_ref(), "live").await, []);
}
