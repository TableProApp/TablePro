//! What CockroachDB does its own way behind the PostgreSQL protocol:
//! saves without a transaction id, structure changes outside a
//! transaction, and what only its SHOW statements answer.

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use tablepro_core::admin::{ActivityDialect, ProcessAction, ProcessActivity, ProcessList, ServerProcess};
use tablepro_core::ddl::{TableDraft, diff_table};
use tablepro_core::meta::{IndexInfo, IndexKey, ObjectScope, RowCountEstimate, TableInfo};
use tablepro_core::plan::parse;
use tablepro_core::statement::GuardedStatement;
use tablepro_core::{
    Connection, Credentials, DriverError, EditorSession, ErrorCategory, NetworkEndpoint, ReadStatement, RowLimit,
    RunEnd, RunOptions, StatementOutcome, TableRef, TlsConfig, TransactionState, Transport, UserSql, Value,
    WorkspaceSettings, WriteKind,
};
#[cfg(unix)]
use tablepro_net::LocalSocketTransport;
use tablepro_test_fixtures::{CockroachFixture, CockroachPoolerFixture};
use tablepro_test_support::FaultTransport;
use tablepro_test_support::conformance::test_liveness;
use tokio_util::sync::CancellationToken;

use crate::support::{
    CALL, EventSink, Events, apply, batch, connect_with, direct, options_over, origin, origins, password, run, run_ok,
    run_with, scalar, session, setup, statement, text, within,
};

async fn start() -> CockroachFixture {
    CockroachFixture::start().await.expect("a CockroachDB container")
}

async fn connect_over(
    fixture: &CockroachFixture,
    transport: Arc<dyn Transport>,
    read_only: bool,
) -> Arc<dyn Connection> {
    connect_as(fixture, password(&fixture.password_credentials()), transport, read_only).await
}

async fn connect_as(
    fixture: &CockroachFixture,
    login: Credentials,
    transport: Arc<dyn Transport>,
    read_only: bool,
) -> Arc<dyn Connection> {
    connect_with(options_over(
        transport,
        login,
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
    assert_eq!(index_names(connection, "t").await, ["t_pkey"]);
}

/// The statement only waits for a job the server runs, and the timeout
/// ends the wait. The user's open transaction holds the job back, as a
/// large table would.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_structure_change_the_logins_timeout_cuts_short_is_unknown() {
    let fixture = start().await;
    let owner = connect(&fixture, false).await;
    setup(
        owner.as_ref(),
        &[
            "CREATE TABLE t (id int PRIMARY KEY, v int)",
            "CREATE USER hurried",
            "ALTER TABLE t OWNER TO hurried",
            "ALTER ROLE hurried SET statement_timeout = '2s'",
        ],
    )
    .await;
    let login = Credentials::Password {
        username: "hurried".to_owned(),
        password: String::new().into(),
    };
    let transport = direct(fixture.host(), fixture.port(), &test_liveness());
    let hurried = connect_as(&fixture, login, transport, false).await;
    let holder = session(owner.as_ref()).await;
    run_ok(holder.as_ref(), "BEGIN; INSERT INTO t VALUES (1, 1)").await;

    let outcome = apply(
        hurried.as_ref(),
        WriteKind::SchemaChanges,
        &["CREATE INDEX t_v ON t (v)"],
    )
    .await;

    assert!(
        matches!(&outcome, Err(DriverError::CommitOutcomeUnknown { token: None, .. })),
        "{outcome:?}"
    );
    // The table still opens while the index is being built.
    assert_eq!(index_names(owner.as_ref(), "t").await, ["t_pkey"]);
    let definition = owner.fetch_table_definition(&public("t"), within(CALL)).await;
    assert!(definition.is_ok(), "{definition:?}");

    run_ok(holder.as_ref(), "ROLLBACK").await;
    let built = async {
        while index_names(owner.as_ref(), "t").await != ["t_pkey", "t_v"] {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    };
    tokio::time::timeout(CALL, built)
        .await
        .expect("the server finished the index it had reported as cancelled");
}

async fn index_names(connection: &dyn Connection, table: &str) -> Vec<String> {
    let indexes = connection
        .fetch_indexes(&public(table), within(CALL))
        .await
        .expect("the indexes");
    indexes.into_iter().map(|index| index.name).collect()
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
async fn both_plans_read_as_a_tree() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE orders (id int PRIMARY KEY, person int)",
            "INSERT INTO orders VALUES (1, 7), (2, 7)",
        ],
    )
    .await;
    let editor = session(connection.as_ref()).await;
    let variants = connection
        .dialect()
        .explain_variants()
        .expect("CockroachDB's own plans");

    for variant in variants {
        let sent = variant.sent_text("SELECT person, count(*) FROM orders GROUP BY person");
        let lines: Vec<String> = run_ok(editor.as_ref(), &sent)
            .await
            .rows()
            .iter()
            .flatten()
            .map(text)
            .collect();
        let raw = lines.join("\n");
        let plan = parse(variant.format.as_str(), &raw).unwrap_or_else(|| panic!("no plan: {raw}"));

        let mut step = &plan.root;
        while let Some(child) = step.children.first() {
            step = child;
        }
        assert_eq!(step.operation, "scan", "{raw}");
        assert_eq!(step.relation.as_deref(), Some("orders"), "{raw}");
        assert_eq!(plan.execution_time.is_some(), variant.runs_statement(), "{raw}");
        assert_eq!(step.actual_rows, variant.runs_statement().then_some(2), "{raw}");
    }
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
        "BEGIN; SELECT set_config('autocommit_before_ddl', 'on', true); CREATE TABLE slipped (id int PRIMARY KEY)",
        "ROLLBACK; BEGIN; SELECT set_config('transaction_read_only', 'off', true); CREATE SEQUENCE slipped",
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

/// The server takes the setting at any point of a transaction, where
/// PostgreSQL refuses it once a query has run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_read_only_transaction_a_function_call_made_writable_still_refuses_a_row() {
    let fixture = start().await;
    let owner = connect(&fixture, false).await;
    setup(owner.as_ref(), &["CREATE TABLE t (id int PRIMARY KEY)"]).await;
    let reader = connect(&fixture, true).await;
    let editor = session(reader.as_ref()).await;

    let (summary, _) = run(
        editor.as_ref(),
        "BEGIN; SELECT set_config('transaction_read_only', 'off', true); INSERT INTO t VALUES (1); COMMIT",
    )
    .await;

    assert!(
        matches!(&summary.end, RunEnd::Failed(error) if error.category() == ErrorCategory::ReadOnly),
        "{:?}",
        summary.end
    );
    run_ok(editor.as_ref(), "ROLLBACK").await;
    assert_eq!(scalar(owner.as_ref(), "SELECT count(*) FROM t").await, Value::Int(0));
}

/// Stop `sql` once the server runs the query behind its cursor.
async fn stop_before_the_first_row(watcher: &dyn Connection, editor: &dyn EditorSession, marker: &str) -> RunEnd {
    let cancel = CancellationToken::new();
    let stopping = async {
        while running(watcher, marker).await < 2 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        cancel.cancel();
    };
    let sql = format!("SELECT pg_sleep(60), '{marker}'");
    let ((summary, _), ()) = tokio::join!(run_with(editor, &sql, RunOptions::new(cancel.clone())), async {
        tokio::time::timeout(CALL, stopping).await.expect("the query started");
    });
    summary.end
}

/// How many statements run with `marker` in them: a cursor's DECLARE and
/// the query behind it are two.
async fn running(watcher: &dyn Connection, marker: &str) -> i64 {
    let (left, right) = marker.split_at(1);
    let counting = format!("SELECT count(*) FROM [SHOW CLUSTER STATEMENTS] WHERE query LIKE '%{left}' || '{right}%'");
    let Value::Int(count) = scalar(watcher, &counting).await else {
        unreachable!("count(*) answers an integer");
    };
    count
}

/// Every session on a Unix socket has the same client address.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_stop_over_the_servers_socket_leaves_the_other_tabs_query_running() {
    // Docker Desktop on macOS does not carry a Unix socket from a container to the host.
    let base = std::env::var_os("CARGO_TARGET_TMPDIR").unwrap_or_else(|| std::env::temp_dir().into_os_string());
    let dir = tempfile::Builder::new()
        .prefix("crdb")
        .tempdir_in(base)
        .expect("a socket folder");
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o777)).expect("an open folder");
    let fixture = CockroachFixture::start_with_socket_dir(dir.path())
        .await
        .expect("a CockroachDB container");
    let transport = Arc::new(LocalSocketTransport::new(
        dir.path().join(format!(".s.PGSQL.{}", CockroachFixture::PORT)),
        NetworkEndpoint::new(dir.path().display().to_string(), CockroachFixture::PORT).expect("a socket host"),
        &test_liveness(),
    ));

    stop_one_of_two(connect_over(&fixture, transport, false).await.as_ref()).await;
}

async fn stop_one_of_two(connection: &dyn Connection) {
    let stopped = session(connection).await;
    let kept = session(connection).await;
    let waiting = async {
        while running(connection, "bystander").await < 2 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        stop_before_the_first_row(connection, stopped.as_ref(), "stopped").await
    };

    let ((bystander, events), end) = tokio::join!(run(kept.as_ref(), "SELECT pg_sleep(8), 'bystander'"), async {
        tokio::time::timeout(CALL, waiting).await.expect("the stop")
    });

    assert_eq!(end, RunEnd::Cancelled);
    assert_eq!(bystander.end, RunEnd::Completed);
    assert_eq!(text(&events.rows()[0][1]), "bystander");
    run_ok(stopped.as_ref(), "SELECT 1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_transaction_pooler_carries_an_export_a_stop_and_a_read_only_editor() {
    let pooler = CockroachPoolerFixture::start().await.expect("PgBouncer");
    let through = |read_only| {
        let transport = direct(pooler.host(), pooler.port(), &test_liveness());
        connect_over(pooler.upstream(), transport, read_only)
    };
    let owner = through(false).await;
    setup(
        owner.as_ref(),
        &["CREATE TABLE t (id int PRIMARY KEY)", "INSERT INTO t VALUES (1), (2)"],
    )
    .await;

    let events = Events::default();
    let exported = owner
        .stream_read(
            &ReadStatement::User(UserSql::new("SELECT id FROM t ORDER BY id")),
            Box::new(EventSink::new(&events)),
            within(CALL),
        )
        .await;
    assert!(exported.is_ok(), "{exported:?}");
    assert_eq!(events.rows().len(), 2);

    let reader = through(true).await;
    let editor = session(reader.as_ref()).await;
    for sql in [
        "CREATE TABLE slipped (id int PRIMARY KEY)",
        "INSERT INTO t VALUES (3)",
        "BEGIN; CREATE TABLE slipped (id int PRIMARY KEY)",
    ] {
        let (summary, _) = run(editor.as_ref(), sql).await;
        assert!(
            matches!(&summary.end, RunEnd::Failed(error) if error.category() == ErrorCategory::ReadOnly),
            "{sql}: {:?}",
            summary.end
        );
    }
    run_ok(editor.as_ref(), "ROLLBACK").await;

    stop_one_of_two(owner.as_ref()).await;
    // Nothing the reader needed is left on a server connection the owner gets.
    let written = apply(
        owner.as_ref(),
        WriteKind::SchemaChanges,
        &["CREATE TABLE made (id int PRIMARY KEY)"],
    )
    .await;
    assert!(written.is_ok(), "{written:?}");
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_result_traces_to_the_table_it_reads() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE t (id int PRIMARY KEY, a text)",
            "INSERT INTO t VALUES (1, 'x')",
            "CREATE VIEW v AS SELECT id, a FROM t",
            "CREATE SCHEMA app",
            "CREATE TABLE app.t (id int PRIMARY KEY)",
            "CREATE DATABASE elsewhere",
            "CREATE TABLE elsewhere.public.t (id int PRIMARY KEY)",
        ],
    )
    .await;
    let editor = session(connection.as_ref()).await;

    let (summary, renamed) = run(editor.as_ref(), "SELECT a AS x, id, id + 1 AS next FROM t").await;
    assert_eq!(summary.end, RunEnd::Completed);
    assert_eq!(summary.transaction_state, TransactionState::Idle);
    assert_eq!(
        origins(&renamed),
        [origin("public", "t", "a"), origin("public", "t", "id"), None]
    );
    assert_eq!(renamed.rows().len(), 1);

    for untraced in ["SELECT id FROM v", "SELECT id FROM elsewhere.t"] {
        assert_eq!(origins(&run_ok(editor.as_ref(), untraced).await), [None], "{untraced}");
    }

    run_ok(editor.as_ref(), "SET search_path = app, public").await;
    let found = run_ok(editor.as_ref(), "SELECT id FROM t").await;
    assert_eq!(origins(&found), [origin("app", "t", "id")]);
}

// 25.4 can resolve the name again for the lookup there, and find a table the result was not read from.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_result_read_at_read_committed_has_no_table() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE t (id int PRIMARY KEY)"]).await;
    let editor = session(connection.as_ref()).await;
    let read = "SELECT id FROM t";

    run_ok(editor.as_ref(), "SET default_transaction_isolation = 'read committed'").await;
    assert_eq!(origins(&run_ok(editor.as_ref(), read).await), [None]);

    run_ok(editor.as_ref(), "SET default_transaction_isolation = 'serializable'").await;
    assert_eq!(
        origins(&run_ok(editor.as_ref(), read).await),
        [origin("public", "t", "id")]
    );
}

// What lets the origin lookup go without PostgreSQL's pg_locks check.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_transaction_resolves_a_name_to_the_table_it_first_read() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &["CREATE TABLE t (id int PRIMARY KEY)", "CREATE SCHEMA app"],
    )
    .await;
    let editor = session(connection.as_ref()).await;
    let resolved = "SELECT pg_catalog.to_regclass('t')::oid = 'public.t'::regclass::oid";

    run_ok(
        editor.as_ref(),
        "SET search_path = app, public; BEGIN ISOLATION LEVEL SERIALIZABLE; SELECT id FROM t",
    )
    .await;
    setup(connection.as_ref(), &["CREATE TABLE app.t (id int PRIMARY KEY)"]).await;
    let inside = run_ok(editor.as_ref(), resolved).await;
    run_ok(editor.as_ref(), "COMMIT").await;
    let after = run_ok(editor.as_ref(), resolved).await;

    assert_eq!(inside.rows(), [[Value::Text("t".to_owned())]]);
    assert_eq!(after.rows(), [[Value::Text("f".to_owned())]]);
}

async fn sessions(connection: &dyn Connection, activity: &dyn ActivityDialect) -> Vec<ServerProcess> {
    let listing = statement(&activity.processes_sql());
    let result = connection
        .query_bound(&listing, RowLimit::EDITOR_DEFAULT, within(CALL))
        .await
        .expect("the sessions");
    ProcessList::read(activity, &result).expect("a list with ids").processes
}

async fn listed_as(connection: &dyn Connection, id: &str, activity: ProcessActivity) -> ServerProcess {
    let dialect = connection.dialect();
    let dialect = dialect.activity().expect("a session list");
    let shown = async {
        loop {
            let listed = sessions(connection, dialect).await;
            if let Some(process) = listed
                .into_iter()
                .find(|process| process.id == id && process.activity == activity)
            {
                return process;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(CALL, shown)
        .await
        .expect("the session in its state")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_statement_is_cancelled_then_its_open_transaction_ended() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    let dialect = connection.dialect();
    let activity = dialect.activity().expect("a session list");
    let worker = session(connection).await;
    let admin = session(connection).await;
    let id = text(&run_ok(worker.as_ref(), "SHOW session_id").await.rows()[0][0]);
    let order = |action, process: &ServerProcess| activity.process_action_sql(action, process).expect("a statement");

    let cancelling = async {
        let running = listed_as(connection, &id, ProcessActivity::Running).await;
        // The editor reads a SELECT through a cursor, so the server lists the DECLARE.
        assert_eq!(
            running.query.as_deref(),
            Some("DECLARE tablepro_cursor NO SCROLL CURSOR FOR SELECT pg_sleep(60)")
        );
        assert!(running.seconds.is_some() && running.takes(ProcessAction::Cancel));
        run_ok(admin.as_ref(), &order(ProcessAction::Cancel, &running)).await;
        running
    };
    let ((summary, _), cancelled) = tokio::join!(run(worker.as_ref(), "SELECT pg_sleep(60)"), cancelling);
    assert!(matches!(summary.end, RunEnd::Failed(_)), "{:?}", summary.end);

    let idle = listed_as(connection, &id, ProcessActivity::Idle).await;
    assert_eq!((idle.seconds, idle.takes(ProcessAction::Cancel)), (None, false));
    run_ok(worker.as_ref(), "BEGIN").await;
    let open = listed_as(connection, &id, ProcessActivity::IdleInTransaction).await;
    assert!(open.is_still(&cancelled, ProcessAction::Terminate));
    run_ok(admin.as_ref(), &order(ProcessAction::Terminate, &open)).await;

    for late in [
        order(ProcessAction::Cancel, &cancelled),
        order(ProcessAction::Terminate, &open),
    ] {
        let missed = async {
            loop {
                match run(admin.as_ref(), &late).await.0.end {
                    RunEnd::Failed(error) if activity.process_action_missed(&error) => return,
                    // The server takes a second order until the session is gone.
                    RunEnd::Completed => tokio::time::sleep(Duration::from_millis(50)).await,
                    end => panic!("{late}: {end:?}"),
                }
            }
        };
        tokio::time::timeout(CALL, missed).await.expect("a target already gone");
    }
    assert!(
        !sessions(connection, activity)
            .await
            .iter()
            .any(|process| process.id == id)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_function_ahead_of_the_catalog_does_not_change_the_session_list() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    let dialect = connection.dialect();
    let activity = dialect.activity().expect("a session list");
    let admin = session(connection).await;
    let worker = session(connection).await;
    let other = text(&run_ok(worker.as_ref(), "SHOW session_id").await.rows()[0][0]);
    for sql in [
        "CREATE SCHEMA ahead",
        "CREATE FUNCTION ahead.\"left\"(a text, b int) RETURNS text LANGUAGE SQL AS $$ SELECT 'ahead' $$",
        "SET search_path = ahead, pg_catalog",
    ] {
        run_ok(admin.as_ref(), sql).await;
    }

    let rows = run_ok(admin.as_ref(), &activity.processes_sql()).await.rows();

    let row = rows
        .iter()
        .find(|row| text(&row[0]) == other)
        .expect("the other session");
    assert_ne!(text(row.last().expect("the statement")), "ahead");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn the_reading_session_and_the_one_behind_a_cursor_are_not_listed() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let connection = connection.as_ref();
    let dialect = connection.dialect();
    let activity = dialect.activity().expect("a session list");
    let worker = session(connection).await;
    let id = text(&run_ok(worker.as_ref(), "SHOW session_id").await.rows()[0][0]);

    let reading = async {
        let running = listed_as(connection, &id, ProcessActivity::Running).await;
        let listed = sessions(connection, activity).await;
        let order = activity
            .process_action_sql(ProcessAction::Cancel, &running)
            .expect("a statement");
        run_ok(session(connection).await.as_ref(), &order).await;
        listed
    };
    let (_, listed) = tokio::join!(run(worker.as_ref(), "SELECT pg_sleep(60)"), reading);

    let running: Vec<_> = listed
        .iter()
        .filter(|process| process.activity == ProcessActivity::Running)
        .map(|process| process.id.as_str())
        .collect();
    assert_eq!(running, [id.as_str()]);
}

/// A compare drops no table on the word of a login that misses some.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_that_misses_tables_says_so() {
    let fixture = start().await;
    let owner = connect(&fixture, false).await;
    setup(
        owner.as_ref(),
        &[
            "CREATE TABLE hidden (id int PRIMARY KEY)",
            "CREATE TABLE seen (id int PRIMARY KEY, state int DEFAULT 1)",
            "CREATE TABLE pointing (id int PRIMARY KEY REFERENCES hidden)",
            "CREATE USER partly",
            "GRANT SELECT ON seen, pointing TO partly",
        ],
    )
    .await;
    let login = Credentials::Password {
        username: "partly".to_owned(),
        password: String::new().into(),
    };
    let transport = direct(fixture.host(), fixture.port(), &test_liveness());
    let partly = connect_as(&fixture, login, transport, false).await;
    let scope = ObjectScope::Schema("public".to_owned());
    let complete = async |connection: &dyn Connection| {
        connection
            .lists_every_table(&scope, within(CALL))
            .await
            .expect("an answer")
    };

    assert!(complete(owner.as_ref()).await);
    assert!(!complete(partly.as_ref()).await);
    for (name, hides) in [("seen", false), ("pointing", true)] {
        let table = public(name);
        let keys = partly.fetch_foreign_keys(&table, within(CALL)).await.expect("the keys");
        let answer = partly.hides_parts_of(&table, within(CALL)).await.expect("an answer");
        assert_eq!((keys.len(), answer), (0, hides), "{name}");
    }
    let seen = public("seen");
    let columns = async |connection: &dyn Connection| {
        let definition = connection.fetch_table_definition(&seen, within(CALL)).await;
        definition.expect("the definition").columns
    };
    assert_eq!(columns(partly.as_ref()).await, columns(owner.as_ref()).await);

    setup(owner.as_ref(), &["GRANT admin TO partly"]).await;
    assert!(complete(partly.as_ref()).await);
}
