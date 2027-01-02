//! One schema made like another by the plan of a schema sync, run
//! against a real server.

use tablepro_core::ddl::TableDefinition;
use tablepro_core::meta::TableRef;
use tablepro_core::schema_diff::{
    SchemaDiff, SchemaDiffOptions, SchemaSide, SyncRefusal, SyncStep, TableDiffStatus, diff_schemas, plan_schema_sync,
};
use tablepro_core::{Connection, TlsConfig, WorkspaceSettings};
use tablepro_test_fixtures::{FixtureCredentials, PostgresVersion, ServerVersion};
use tablepro_test_support::conformance::test_liveness;

use crate::support::{
    CALL, connect, connect_with, direct, options_over, password, rows, scalar, setup, start, text, within,
};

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
        other_kinds: &[],
        complete: true,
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
    let ddl = dialect.ddl().expect("PostgreSQL plans its DDL");
    let plan = plan_schema_sync(&diff, ddl);
    assert_eq!(plan.refused, []);
    let script = plan.script(ddl);
    assert!(!script.contains("staging"), "the plan names the source: {script}");
    for step in plan.steps.clone() {
        let sql = step.plan.preview();
        connection
            .write_batch(&step.plan.into_write_batch(step.table), within(CALL))
            .await
            .expect(&sql);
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

/// What a constraint or a foreign key says beyond its columns.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn constraints_keep_their_clauses() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    // NULLS NOT DISTINCT came in 15, INCLUDE in 11.
    let unique = match PostgresVersion::selected().is_ok_and(|version| version.major() < 15) {
        true => "UNIQUE (code) DEFERRABLE",
        false => "UNIQUE NULLS NOT DISTINCT (code) INCLUDE (floor) DEFERRABLE",
    };
    let rooms =
        format!("CREATE TABLE staging.rooms (id int PRIMARY KEY, code int, floor int, CONSTRAINT rooms_code {unique})");
    setup(
        connection.as_ref(),
        &[
            "CREATE SCHEMA staging",
            "CREATE SCHEMA live",
            rooms.as_str(),
            "CREATE TABLE staging.bookings (id int PRIMARY KEY, during int4range, \
             CONSTRAINT bookings_apart EXCLUDE USING gist (during WITH &&) WHERE (id > 0))",
            "CREATE TABLE staging.beds (id int PRIMARY KEY, room_id bigint, \
             CONSTRAINT beds_room FOREIGN KEY (room_id) REFERENCES staging.rooms (id) MATCH FULL \
             ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED)",
            // The key is the same and its column is retyped.
            "CREATE TABLE live.rooms (id int PRIMARY KEY, code int, floor int, \
             CONSTRAINT rooms_code UNIQUE (code))",
            "CREATE TABLE live.beds (id int PRIMARY KEY, room_id int, \
             CONSTRAINT beds_room FOREIGN KEY (room_id) REFERENCES live.rooms (id) MATCH FULL \
             ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED)",
        ],
    )
    .await;

    synced(connection.as_ref()).await;

    let stated = rows(
        connection.as_ref(),
        "SELECT pg_get_constraintdef(oid) FROM pg_constraint WHERE connamespace = 'live'::regnamespace \
         AND conname IN ('rooms_code', 'bookings_apart', 'beds_room') ORDER BY conname",
    )
    .await;
    let stated: Vec<String> = stated.iter().map(|row| text(&row[0])).collect();
    assert_eq!(
        stated,
        [
            "FOREIGN KEY (room_id) REFERENCES live.rooms(id) MATCH FULL ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED",
            "EXCLUDE USING gist (during WITH &&) WHERE ((id > 0))",
            unique,
        ]
    );
}

/// The server will not drop a UNIQUE a foreign key points at (2BP01).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_unique_a_foreign_key_points_at_is_replaced() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE SCHEMA staging",
            "CREATE SCHEMA live",
            "CREATE TABLE staging.rooms (id int PRIMARY KEY, code int, floor int, \
             CONSTRAINT rooms_code UNIQUE (floor), CONSTRAINT rooms_only UNIQUE (code))",
            "CREATE TABLE staging.beds (id int PRIMARY KEY, code int CONSTRAINT beds_room REFERENCES staging.rooms (code))",
            "CREATE TABLE live.rooms (id int PRIMARY KEY, code int, floor int, CONSTRAINT rooms_code UNIQUE (code))",
            "CREATE TABLE live.beds (id int PRIMARY KEY, code int CONSTRAINT beds_room REFERENCES live.rooms (code))",
        ],
    )
    .await;

    synced(connection.as_ref()).await;
}

/// A partition is a table of its own, so neither side of the family is
/// made, changed or dropped, and nothing fails partway.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn partitioned_tables_are_refused() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let logs = |schema: &str, columns: &str| {
        [
            format!("CREATE TABLE {schema} ({columns}) PARTITION BY RANGE (id)"),
            format!("CREATE TABLE {schema}_low PARTITION OF {schema} FOR VALUES FROM (0) TO (10)"),
        ]
    };
    let mut statements = vec!["CREATE SCHEMA staging".to_owned(), "CREATE SCHEMA live".to_owned()];
    statements.extend(logs("staging.created", "id int"));
    statements.extend(logs("staging.altered", "id int, note text"));
    statements.extend(logs("staging.same", "id int"));
    statements.extend(logs("live.altered", "id int"));
    statements.extend(logs("live.dropped", "id int"));
    statements.extend(logs("live.same", "id int"));
    let statements: Vec<&str> = statements.iter().map(String::as_str).collect();
    setup(connection.as_ref(), &statements).await;

    let source = read(connection.as_ref(), "staging").await;
    let diff = compared(&source, &read(connection.as_ref(), "live").await, connection.as_ref());
    let plan = plan_schema_sync(&diff, connection.dialect().ddl().expect("PostgreSQL plans its DDL"));

    assert_eq!(plan.steps, []);
    let refused: Vec<&str> = plan.refused.iter().map(|refused| refused.table.name.as_str()).collect();
    assert_eq!(
        refused,
        [
            "altered",
            "altered_low",
            "created",
            "created_low",
            "dropped",
            "dropped_low"
        ]
    );
    assert!(
        plan.refused
            .iter()
            .all(|table| table.refusal == SyncRefusal::Partitioned)
    );
    let same = diff
        .tables
        .iter()
        .filter(|table| table.status == TableDiffStatus::Identical);
    assert_eq!(same.count(), 2);
}

/// A grant on one column still shows the whole of every table.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_that_may_read_one_column_sees_the_whole_table() {
    let fixture = start().await;
    let owner = connect(&fixture, false).await;
    setup(
        owner.as_ref(),
        &[
            "CREATE SCHEMA staging",
            "CREATE TABLE staging.parents (id int PRIMARY KEY)",
            "CREATE TABLE staging.narrow (id int PRIMARY KEY, secret int DEFAULT 7 NOT NULL REFERENCES staging.parents, \
             twice int GENERATED ALWAYS AS (secret * 2) STORED, CHECK (secret > 0))",
            "CREATE INDEX few ON staging.narrow (secret) WHERE secret > 1",
            "CREATE ROLE partly LOGIN PASSWORD 'partly'",
            "GRANT USAGE ON SCHEMA staging TO partly",
            "GRANT SELECT (id) ON staging.narrow TO partly",
        ],
    )
    .await;
    let liveness = test_liveness();
    let credentials = FixtureCredentials {
        username: "partly".to_owned(),
        password: "partly".to_owned(),
    };
    let partly = connect_with(options_over(
        direct(fixture.host(), fixture.port(), &liveness),
        password(&credentials),
        fixture.database(),
        TlsConfig::disabled(),
        WorkspaceSettings::workspace(false),
        liveness,
    ))
    .await;

    assert_eq!(
        read(partly.as_ref(), "staging").await,
        read(owner.as_ref(), "staging").await
    );
}
