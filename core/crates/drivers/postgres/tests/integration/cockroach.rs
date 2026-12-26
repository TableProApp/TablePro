//! What CockroachDB does its own way behind the PostgreSQL protocol:
//! saves without a transaction id, structure changes outside a
//! transaction, and what only its SHOW statements answer.

use std::sync::Arc;
use std::time::Duration;

use tablepro_core::ddl::{TableDraft, diff_table};
use tablepro_core::meta::{IndexInfo, IndexKey, ObjectScope, RowCountEstimate, TableInfo};
use tablepro_core::statement::GuardedStatement;
use tablepro_core::{
    Connection, DriverError, ErrorCategory, NetworkEndpoint, RunEnd, StatementOutcome, TableRef, TlsConfig,
    TransactionState, Transport, Value, WorkspaceSettings, WriteKind,
};
use tablepro_test_fixtures::CockroachFixture;
use tablepro_test_support::FaultTransport;
use tablepro_test_support::conformance::test_liveness;

use crate::support::{
    CALL, apply, batch, connect_with, direct, options_over, password, run, scalar, session, setup, statement, within,
};

async fn start() -> CockroachFixture {
    CockroachFixture::start().await.expect("a CockroachDB container")
}

async fn connect_over(
    fixture: &CockroachFixture,
    transport: Arc<dyn Transport>,
    read_only: bool,
) -> Arc<dyn Connection> {
    connect_with(options_over(
        transport,
        password(&fixture.password_credentials()),
        fixture.database(),
        TlsConfig::disabled(),
        WorkspaceSettings::workspace(read_only),
        test_liveness(),
    ))
    .await
}

async fn connect(fixture: &CockroachFixture, read_only: bool) -> Arc<dyn Connection> {
    let transport = direct(fixture.host(), fixture.port(), &test_liveness());
    connect_over(fixture, transport, read_only).await
}

fn public(name: &str) -> TableRef {
    TableRef::new(Some("public".to_owned()), name)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn the_server_is_named_and_its_own_catalog_is_marked() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let server = connection.server_info();

    assert_eq!(server.product, "CockroachDB");
    assert_eq!((server.major, server.minor), fixture.version().reported());
    assert!(
        server
            .release
            .starts_with(&format!("{}.{}.", server.major, server.minor)),
        "{server:?}"
    );

    let system = |listed: Vec<tablepro_core::meta::SchemaInfo>| -> Vec<String> {
        let system = listed.into_iter().filter(|item| item.is_system);
        system.map(|item| item.name).collect()
    };
    let schemas = connection.list_schemas(within(CALL)).await.expect("the schemas");
    assert!(
        schemas
            .iter()
            .any(|schema| schema.name == "public" && schema.is_default)
    );
    let schemas = system(schemas);
    for own in ["crdb_internal", "information_schema", "pg_catalog", "pg_extension"] {
        assert!(schemas.iter().any(|name| name == own), "{own} in {schemas:?}");
    }
    let databases = connection.list_databases(within(CALL)).await.expect("the databases");
    assert_eq!(system(databases), ["postgres", "system"]);

    setup(connection.as_ref(), &["CREATE TABLE plain (id int PRIMARY KEY)"]).await;
    let objects = connection
        .list_objects(&ObjectScope::AllSchemas, within(CALL))
        .await
        .expect("the objects");
    let names: Vec<&str> = objects.iter().map(|object| object.name.as_str()).collect();
    assert_eq!(names, ["plain"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn rows_are_saved_in_one_transaction() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    setup(
        connection,
        &[
            "CREATE TABLE t (id int PRIMARY KEY, v text)",
            "INSERT INTO t VALUES (1, 'a')",
        ],
    )
    .await;

    let mut saved = batch(&["UPDATE t SET v = 'b' WHERE id = 1", "INSERT INTO t VALUES (2, 'c')"]);
    saved.steps[0] = GuardedStatement::affecting_exactly(statement("UPDATE t SET v = 'b' WHERE id = 1"), 1);
    let report = connection.write_batch(&saved, within(CALL)).await;
    assert!(report.is_ok(), "{report:?}");
    assert_eq!(
        scalar(connection, "SELECT string_agg(v, ',' ORDER BY id) FROM t").await,
        Value::Text("b,c".to_owned())
    );

    let refused = connection
        .write_batch(
            &batch(&["DELETE FROM t WHERE id = 1", "INSERT INTO t VALUES (2, 'd')"]),
            within(CALL),
        )
        .await;
    assert!(
        matches!(refused, Err(DriverError::RolledBack { statement_index: 1, .. })),
        "{refused:?}"
    );
    assert_eq!(scalar(connection, "SELECT count(*) FROM t").await, Value::Int(2));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_commit_whose_answer_is_lost_or_partial_is_unknown() {
    let fixture = start().await;
    let liveness = test_liveness();
    let endpoint = NetworkEndpoint::new(fixture.host(), fixture.port()).expect("an endpoint");
    let fault = Arc::new(FaultTransport::direct(endpoint, &liveness).expect("a fault transport"));
    let connection = connect_over(&fixture, fault.clone(), false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE t (id int PRIMARY KEY)",
            "CREATE TABLE twice (id int PRIMARY KEY, v int) WITH (schema_locked = false)",
            "INSERT INTO twice VALUES (1, 7), (2, 7)",
        ],
    )
    .await;

    // The server commits the row, then fails to build the index.
    let partial = apply(
        connection.as_ref(),
        WriteKind::RowChanges,
        &[
            "SET LOCAL autocommit_before_ddl = off",
            "INSERT INTO t VALUES (8)",
            "CREATE UNIQUE INDEX twice_v ON twice (v)",
        ],
    )
    .await;
    assert!(
        matches!(&partial, Err(DriverError::CommitOutcomeUnknown { token: None, .. })),
        "{partial:?}"
    );
    assert_eq!(
        scalar(connection.as_ref(), "SELECT count(*) FROM t").await,
        Value::Int(1)
    );

    fault.stall_reads_after_write_containing("COMMIT");
    let lost = connection
        .write_batch(&batch(&["INSERT INTO t VALUES (9)"]), within(Duration::from_secs(1)))
        .await;
    assert!(
        matches!(&lost, Err(DriverError::CommitOutcomeUnknown { token: None, .. })),
        "{lost:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_failed_structure_change_reports_the_statements_it_kept() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    setup(
        connection,
        &[
            "CREATE TABLE t (id int PRIMARY KEY, v int)",
            "INSERT INTO t VALUES (1, 7), (2, 7)",
        ],
    )
    .await;

    let outcome = apply(
        connection,
        WriteKind::SchemaChanges,
        &["ALTER TABLE t ADD COLUMN w int", "CREATE UNIQUE INDEX t_v ON t (v)"],
    )
    .await;

    assert!(
        matches!(
            outcome,
            Err(DriverError::PartiallyApplied {
                applied: 1,
                statement_index: 1,
                failed_outcome: StatementOutcome::Failed,
                ..
            })
        ),
        "{outcome:?}"
    );
    let columns = connection
        .fetch_columns(&public("t"), within(CALL))
        .await
        .expect("the columns");
    let columns: Vec<&str> = columns.iter().map(|column| column.name.as_str()).collect();
    assert_eq!(columns, ["id", "v", "w"]);
    let indexes = connection
        .fetch_indexes(&public("t"), within(CALL))
        .await
        .expect("the indexes");
    let indexes: Vec<&str> = indexes.iter().map(|index| index.name.as_str()).collect();
    assert_eq!(indexes, ["t_pkey"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn one_edit_changes_a_type_a_default_and_the_key() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    setup(
        connection,
        &[
            "CREATE TABLE t (id int PRIMARY KEY, code int NOT NULL, note text)",
            "INSERT INTO t VALUES (1, 10, 'a'), (2, 20, 'b')",
        ],
    )
    .await;
    let original = connection
        .fetch_table_definition(&public("t"), within(CALL))
        .await
        .expect("the definition");

    let mut draft = TableDraft::from_definition(&original);
    draft.columns[1].primary_key = true;
    draft.columns[2].column_type = tablepro_core::ddl::DraftType::Typed("varchar(40)".to_owned());
    draft.columns[2].nullable = false;
    draft.columns.remove(0);
    let dialect = connection.dialect();
    let plan = dialect
        .ddl()
        .expect("a DDL dialect")
        .plan_alter_table(&original, &diff_table(&original, &draft))
        .expect("the change plans");
    let applied = apply(connection, plan.kind, &plan.sql()).await;
    assert!(applied.is_ok(), "{:?}: {applied:?}", plan.sql());

    let changed = connection
        .fetch_table_definition(&public("t"), within(CALL))
        .await
        .expect("the definition");
    let columns: Vec<&str> = changed.columns.iter().map(|column| column.name()).collect();
    assert_eq!(columns, ["code", "note"]);
    assert_eq!(changed.primary_key.expect("a key").columns, ["code"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn indexes_and_the_row_estimate_come_from_the_servers_own_answers() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    setup(
        connection,
        &[
            "CREATE TABLE \"T one\" (id int PRIMARY KEY, name text, amount int, ts timestamptz, INDEX hashed (ts) USING HASH)",
            "CREATE INDEX by_name ON \"T one\" (name DESC, id) STORING (amount)",
            "CREATE UNIQUE INDEX lowered ON \"T one\" (lower(name)) WHERE amount > 0",
            "INSERT INTO \"T one\" (id, name) SELECT n, 'n' || n::text FROM generate_series(1, 300) AS g(n)",
            "ANALYZE \"T one\"",
            "CREATE VIEW seen AS SELECT id FROM \"T one\"",
        ],
    )
    .await;
    let table = public("T one");

    let indexes = connection
        .fetch_indexes(&table, within(CALL))
        .await
        .expect("the indexes");
    let named = |name: &str| -> &IndexInfo {
        let found = indexes.iter().find(|index| index.name == name);
        found.unwrap_or_else(|| panic!("{name} in {indexes:?}"))
    };
    let column = |name: &str, descending| IndexKey::Column {
        name: name.to_owned(),
        descending,
    };
    assert!(named("T one_pkey").primary);
    assert_eq!(named("by_name").keys, [column("name", true), column("id", false)]);
    let lowered = named("lowered");
    assert!(
        lowered.unique
            && lowered
                .predicate
                .as_deref()
                .is_some_and(|predicate| predicate.contains("amount"))
    );
    assert!(
        matches!(&lowered.keys[..], [IndexKey::Expression { sql, descending: false }] if sql.contains("lower")),
        "{lowered:?}"
    );

    let estimate = connection
        .table_estimate(&table, within(CALL))
        .await
        .expect("the estimate");
    assert_eq!(estimate.rows, RowCountEstimate::Approximate(300));
    assert_eq!(estimate.heap_blocks, None);
    let view = connection
        .table_estimate(&public("seen"), within(CALL))
        .await
        .expect("the estimate");
    assert_eq!(view.rows, RowCountEstimate::Unknown);
    let info = connection.table_info(&table, within(CALL)).await.expect("the sizes");
    assert_eq!(info, TableInfo::default(), "a size the server does not keep is no zero");

    let definition = connection
        .fetch_table_definition(&table, within(CALL))
        .await
        .expect("the definition");
    let dialect = connection.dialect();
    let script = dialect
        .ddl()
        .expect("a DDL dialect")
        .create_table_script(&definition)
        .expect("a script");
    setup(connection, &["DROP VIEW seen", "DROP TABLE \"T one\""]).await;
    setup(connection, &script.sql()).await;
    let mut again = connection
        .fetch_table_definition(&table, within(CALL))
        .await
        .expect("the definition");
    for (index, before) in again.indexes.iter_mut().zip(&definition.indexes) {
        // `pg_get_indexdef` prints one index the same way twice.
        assert_eq!(index, before);
    }
    again.indexes.clone_from(&definition.indexes);
    assert_eq!(again, definition);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_schema_change_that_ends_the_users_transaction_leaves_the_session_idle() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let editor = session(connection.as_ref()).await;

    let (summary, events) = run(
        editor.as_ref(),
        "BEGIN; CREATE TABLE made (id int PRIMARY KEY); SELECT 'read on'",
    )
    .await;

    assert_eq!(summary.end, RunEnd::Completed);
    assert_eq!(summary.transaction_state, TransactionState::Idle);
    assert_eq!(events.rows(), [[Value::Text("read on".to_owned())]]);
    let (kept, _) = run(editor.as_ref(), "BEGIN; INSERT INTO made VALUES (1)").await;
    assert_eq!(kept.transaction_state, TransactionState::InTransaction);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_read_only_session_refuses_every_schema_change() {
    let fixture = start().await;
    let owner = connect(&fixture, false).await;
    let reader = connect(&fixture, true).await;
    let editor = session(reader.as_ref()).await;

    for sql in [
        "CREATE TABLE slipped (id int PRIMARY KEY)",
        "BEGIN; CREATE TABLE slipped (id int PRIMARY KEY)",
        "ROLLBACK; RESET ALL; CREATE TABLE slipped (id int PRIMARY KEY)",
        "SELECT set_config('default_transaction_read_only', 'off', false); CREATE TABLE slipped (id int PRIMARY KEY)",
    ] {
        let (summary, _) = run(editor.as_ref(), sql).await;
        assert!(
            matches!(&summary.end, RunEnd::Failed(error) if error.category() == ErrorCategory::ReadOnly),
            "{sql}: {:?}",
            summary.end
        );
    }
    let objects = owner
        .list_objects(&ObjectScope::AllSchemas, within(CALL))
        .await
        .expect("the objects");
    assert_eq!(objects, []);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_sequence_a_function_and_a_trigger_open_as_the_statement_that_makes_them() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let body = "LANGUAGE plpgsql AS $$ BEGIN RETURN new; END $$";
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE marked (id int PRIMARY KEY)",
            "CREATE SEQUENCE counter",
            &format!("CREATE FUNCTION mark() RETURNS trigger {body}"),
            "CREATE TRIGGER marks BEFORE INSERT ON marked FOR EACH ROW EXECUTE FUNCTION mark()",
        ],
    )
    .await;

    let objects = connection
        .list_objects(&ObjectScope::AllSchemas, within(CALL))
        .await
        .expect("the objects");
    let mut made = Vec::new();
    for object in objects.iter().filter(|object| object.name != "marked") {
        let definition = connection
            .fetch_object_definition(object, within(CALL))
            .await
            .expect("the definition reads")
            .expect("the object is there");
        made.push(definition.sql);
    }

    let starts = |start: &str| made.iter().any(|sql| sql.starts_with(start));
    assert_eq!(made.len(), 3, "{made:?}");
    assert!(starts("CREATE SEQUENCE public.counter\n    AS bigint\n"), "{made:?}");
    assert!(starts("CREATE FUNCTION public.mark()"), "{made:?}");
    assert!(
        // 25.4 names the database in front of the schema.
        starts("CREATE TRIGGER marks BEFORE INSERT ON public.marked")
            || starts("CREATE TRIGGER marks BEFORE INSERT ON defaultdb.public.marked"),
        "{made:?}"
    );
}
