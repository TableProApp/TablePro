//! StarRocks driver surface, against a live `starrocks/allin1-ubuntu` frontend on 9030
//! (`TABLEPRO_TEST_STARROCKS=host:port` to point elsewhere). Ignored without one.
//!
//! It walks every catalog read, the grid read/filter/count, a bulk export, the process
//! list, writes on a primary-key table, and EXPLAIN, and fails if a supported operation
//! surfaces a server or protocol error. A clean `Unsupported` or read-only refusal is
//! fine: the bar is that nothing raw reaches a screen.

use std::sync::Arc;
use std::time::{Duration, Instant};

use secrecy::SecretString;
use tablepro_core::admin::ProcessList;
use tablepro_core::column::ColumnInfo;
use tablepro_core::dialect::SqlDialect;
use tablepro_core::dml::{BuildSqlError, build_delete, build_insert, build_update};
use tablepro_core::edit::CellInput;
use tablepro_core::filter::{FilterOp, FilterRule, FilterSet, FilterValue, build_filter, operators_for};
use tablepro_core::import::{ImportColumn, plan_import};
use tablepro_core::meta::{ObjectScope, RowIdentity};
use tablepro_core::save::{ChangeSet, RowChange, plan_save};
use tablepro_core::statement::{GuardedStatement, Statement, StatementBuilder};
use tablepro_core::{
    Connection, Credentials, DatabaseDriver, DriverError, EditorSession, ForeignKeyMode, ReadStatement, RowLimit,
    RunEnd, RunOptions, TableRef, TlsConfig, UserSql, Value, WorkspaceSettings, WriteBatch, WriteKind,
};
use tablepro_driver_mysql::StarRocksDriver;
use tablepro_test_support::conformance::test_liveness;
use tokio_util::sync::CancellationToken;

use crate::support::{
    CALL, EventSink, Events, count, direct, options_over, rows, run, run_ok, run_with, session, statement, text, within,
};

const DB: &str = "tablepro_smoke";

fn host_port() -> (String, u16) {
    let addr = std::env::var("TABLEPRO_TEST_STARROCKS").unwrap_or_else(|_| "127.0.0.1:9030".to_owned());
    let (host, port) = addr.rsplit_once(':').expect("host:port");
    (host.to_owned(), port.parse().expect("a port"))
}

fn root() -> Credentials {
    Credentials::Password {
        username: "root".to_owned(),
        password: SecretString::from(String::new()),
    }
}

async fn connect(tls: TlsConfig, read_only: bool) -> Result<Arc<dyn Connection>, DriverError> {
    let (host, port) = host_port();
    let liveness = test_liveness();
    let options = options_over(
        direct(&host, port, &liveness),
        root(),
        "information_schema",
        tls,
        WorkspaceSettings::workspace(read_only),
        liveness,
    );
    StarRocksDriver.connect(options, CancellationToken::new()).await
}

/// Print an operation's outcome. A server or protocol error is recorded as
/// screen-breaking; a clean `Unsupported`/`ReadOnly`/guard refusal is not.
// Records only a breaking failure (a server or protocol error); a clean result or a cleanly-refused operation is
// dropped. The test asserts the list is empty.
fn note(fail: &mut Vec<String>, label: &str, result: Result<String, DriverError>) {
    if let Err(error) = result
        && matches!(error, DriverError::Server(_) | DriverError::Protocol(_))
    {
        fail.push(format!("{label}: {error:?}"));
    }
}

async fn surface_catalog_objects(
    connection: &dyn Connection,
    pk: &TableRef,
    kinds: &TableRef,
    dup: &TableRef,
    view: &TableRef,
    fail: &mut Vec<String>,
) {
    note(
        fail,
        "list_schemas",
        connection
            .list_schemas(within(CALL))
            .await
            .map(|s| format!("{} schemas", s.len())),
    );
    note(
        fail,
        "list_objects schema",
        connection
            .list_objects(&ObjectScope::Schema(DB.to_owned()), within(CALL))
            .await
            .map(|o| format!("{:?}", o.iter().map(|o| (o.name.clone(), o.kind)).collect::<Vec<_>>())),
    );
    note(
        fail,
        "list_objects all",
        connection
            .list_objects(&ObjectScope::AllSchemas, within(CALL))
            .await
            .map(|o| format!("{} objects", o.len())),
    );
    for (label, table) in [("pk", pk), ("kinds", kinds), ("dup", dup), ("view", view)] {
        note(
            fail,
            &format!("fetch_columns {label}"),
            connection.fetch_columns(table, within(CALL)).await.map(|c| {
                format!(
                    "{:?}",
                    c.iter()
                        .map(|c| (c.name.clone(), c.column_type.name.clone()))
                        .collect::<Vec<_>>()
                )
            }),
        );
    }
}

async fn surface_catalog_keys(connection: &dyn Connection, pk: &TableRef, dup: &TableRef, fail: &mut Vec<String>) {
    note(
        fail,
        "fetch_indexes pk",
        connection
            .fetch_indexes(pk, within(CALL))
            .await
            .map(|i| format!("{} indexes", i.len())),
    );
    note(
        fail,
        "row_identity pk",
        connection
            .row_identity(pk, within(CALL))
            .await
            .map(|r| format!("{r:?}")),
    );
    note(
        fail,
        "row_identity dup",
        connection
            .row_identity(dup, within(CALL))
            .await
            .map(|r| format!("{r:?}")),
    );
    note(
        fail,
        "fetch_foreign_keys pk",
        connection
            .fetch_foreign_keys(pk, within(CALL))
            .await
            .map(|f| format!("{} fks", f.len())),
    );
    note(
        fail,
        "fetch_outbound_foreign_keys pk",
        connection
            .fetch_outbound_foreign_keys(pk, within(CALL))
            .await
            .map(|f| format!("{} outbound", f.len())),
    );
    note(
        fail,
        "fetch_inbound_foreign_keys pk",
        connection
            .fetch_inbound_foreign_keys(pk, within(CALL))
            .await
            .map(|f| format!("{} inbound", f.len())),
    );
}

async fn surface_catalog_meta(connection: &dyn Connection, pk: &TableRef, view: &TableRef, fail: &mut Vec<String>) {
    note(
        fail,
        "fetch_table_definition pk",
        connection.fetch_table_definition(pk, within(CALL)).await.map(|d| {
            format!(
                "cols={} pk={} idx={} fk={} inbound={} ddl={}",
                d.columns.len(),
                d.primary_key.is_some(),
                d.indexes.len(),
                d.foreign_keys.len(),
                d.inbound_foreign_keys.len(),
                d.source.is_some()
            )
        }),
    );
    note(
        fail,
        "fetch_table_definition view",
        connection
            .fetch_table_definition(view, within(CALL))
            .await
            .map(|d| format!("cols={} ddl={}", d.columns.len(), d.source.is_some())),
    );
    note(
        fail,
        "table_estimate pk",
        connection
            .table_estimate(pk, within(CALL))
            .await
            .map(|e| format!("{:?}", e.rows)),
    );
    note(
        fail,
        "table_info pk",
        connection
            .table_info(pk, within(CALL))
            .await
            .map(|i| format!("data={:?} total={:?}", i.data_bytes, i.total_bytes)),
    );
    note(
        fail,
        "fetch_character_sets",
        connection
            .fetch_character_sets(within(CALL))
            .await
            .map(|s| format!("{} sets", s.len())),
    );
}

async fn surface_reads(connection: &dyn Connection, dialect: &dyn SqlDialect, pk: &TableRef, fail: &mut Vec<String>) {
    note(
        fail,
        "query_bound kinds (int/text/date/decimal/null/array/json)",
        connection
            .query_bound(
                &statement(&format!("SELECT id, i, t, d, amt, arr, j FROM {DB}.kinds ORDER BY id")),
                RowLimit::EDITOR_DEFAULT,
                within(CALL),
            )
            .await
            .map(|r| format!("{} rows, {} cols", r.rows.len(), r.columns.len())),
    );
    note(
        fail,
        "count_rows kinds",
        connection
            .count_rows(&statement(&format!("SELECT COUNT(*) FROM {DB}.kinds")), within(CALL))
            .await
            .map(|n| format!("{n}")),
    );

    let columns = connection.fetch_columns(pk, within(CALL)).await.expect("pk columns");
    let mut builder = StatementBuilder::for_dialect(dialect);
    builder.push_sql(&format!("SELECT id, v FROM {} WHERE ", dialect.qualify(pk)));
    let filter = FilterSet {
        rules: vec![FilterRule {
            column: "id".to_owned(),
            op: FilterOp::Eq,
            value: Some(FilterValue::Single("1".to_owned())),
        }],
        ..FilterSet::default()
    };
    build_filter(&mut builder, dialect, &columns, &filter).expect("a bound filter");
    builder.push_sql(" ORDER BY id");
    note(
        fail,
        "query_bound pk bound-filter+sort",
        connection
            .query_bound(&builder.finish(), RowLimit::EDITOR_DEFAULT, within(CALL))
            .await
            .map(|r| format!("{} rows", r.rows.len())),
    );

    let events = Events::default();
    let outcome = connection
        .stream_read(
            &ReadStatement::User(UserSql::new(format!("SELECT id, v FROM {DB}.pk ORDER BY id").as_str())),
            Box::new(EventSink::new(&events)),
            within(CALL),
        )
        .await;
    note(
        fail,
        "stream_read export",
        outcome.map(|s| format!("{} rows streamed", s.rows)),
    );
}

async fn surface_activity_and_settings(connection: &dyn Connection, dialect: &dyn SqlDialect, fail: &mut Vec<String>) {
    if let Some(activity) = dialect.activity() {
        note(
            fail,
            "processes_sql",
            connection
                .query_bound(
                    &statement(&activity.processes_sql()),
                    RowLimit::EDITOR_DEFAULT,
                    within(CALL),
                )
                .await
                .map(|r| {
                    format!(
                        "{} rows; parsed={}",
                        r.rows.len(),
                        ProcessList::read(activity, &r).is_some()
                    )
                }),
        );
    }
    if let Some(settings) = dialect.settings() {
        if let Some(sql) = settings.variables_sql() {
            note(
                fail,
                "server variables",
                connection
                    .query_bound(&statement(&sql), RowLimit::EDITOR_DEFAULT, within(CALL))
                    .await
                    .map(|r| format!("{} rows", r.rows.len())),
            );
        }
        if let Some(sql) = settings.status_sql() {
            note(
                fail,
                "server status",
                connection
                    .query_bound(&statement(&sql), RowLimit::EDITOR_DEFAULT, within(CALL))
                    .await
                    .map(|r| format!("{} rows", r.rows.len())),
            );
        }
    }
}

async fn surface_write_and_explain(
    connection: &dyn Connection,
    editor: &dyn EditorSession,
    dialect: &dyn SqlDialect,
    pk: &TableRef,
    fail: &mut Vec<String>,
) {
    let identity = connection.row_identity(pk, within(CALL)).await.expect("row identity");
    if !matches!(identity, RowIdentity::Unordered) {
        let columns = connection.fetch_columns(pk, within(CALL)).await.expect("pk columns");
        let cells = [
            CellInput::Value(Value::Int(3)),
            CellInput::Value(Value::Text("c".to_owned())),
        ];
        if let Ok(insert) = build_insert(dialect, pk, &columns, &cells) {
            note(
                fail,
                "write insert pk",
                connection
                    .write_batch(
                        &WriteBatch::new(
                            WriteKind::RowChanges,
                            pk.clone(),
                            vec![GuardedStatement::affecting_exactly(insert, 1)],
                            ForeignKeyMode::Enforced,
                        ),
                        within(CALL),
                    )
                    .await
                    .map(|r| format!("{:?}", r.rows_affected)),
            );
        }
    }

    let (explain_end, explain) = run(editor, &format!("EXPLAIN SELECT id FROM {DB}.pk")).await;
    if explain_end.end != RunEnd::Completed || explain.rows().is_empty() {
        fail.push(format!(
            "explain: end={:?} rows={}",
            explain_end.end,
            explain.rows().len()
        ));
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_full_surface() {
    let connection = connect(TlsConfig::disabled(), false)
        .await
        .expect("a StarRocks connection");
    let editor = session(connection.as_ref()).await;
    let dialect = connection.dialect();

    for sql in [
        format!("DROP DATABASE IF EXISTS {DB}"),
        format!("CREATE DATABASE {DB}"),
        format!(
            "CREATE TABLE {DB}.pk (id INT NOT NULL, v VARCHAR(50)) \
             PRIMARY KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
        format!(
            "CREATE TABLE {DB}.kinds (id INT, i INT, t VARCHAR(50), d DATE, amt DECIMAL(10,2), arr ARRAY<INT>, j JSON) \
             DUPLICATE KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
        format!(
            "CREATE TABLE {DB}.dup (id INT, n VARCHAR(50)) \
             DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
        format!("CREATE VIEW {DB}.v AS SELECT id, v FROM {DB}.pk"),
        format!("INSERT INTO {DB}.pk VALUES (1, 'a'), (2, 'b')"),
        format!(
            "INSERT INTO {DB}.kinds VALUES \
             (1, 10, 'x', '2027-01-02', 12.34, [1,2,3], parse_json('{{\"k\":1}}')), \
             (2, NULL, NULL, NULL, NULL, NULL, NULL)"
        ),
        format!("INSERT INTO {DB}.dup VALUES (1, 'a'), (1, 'a')"),
    ] {
        let (summary, _) = run(editor.as_ref(), &sql).await;
        assert_eq!(summary.end, RunEnd::Completed, "setup: {sql}");
    }

    let pk = TableRef::new(Some(DB.to_owned()), "pk");
    let kinds = TableRef::new(Some(DB.to_owned()), "kinds");
    let dup = TableRef::new(Some(DB.to_owned()), "dup");
    let view = TableRef::new(Some(DB.to_owned()), "v");

    let mut fail = Vec::new();

    // The handshake banner is a MySQL-compat lie (8.0.33); the inspector must show StarRocks' own version.
    if connection.server_info().major == 8 {
        fail.push(format!(
            "version leaked the MySQL-compat banner: {:?}",
            connection.server_info()
        ));
    }

    surface_catalog_objects(connection.as_ref(), &pk, &kinds, &dup, &view, &mut fail).await;
    surface_catalog_keys(connection.as_ref(), &pk, &dup, &mut fail).await;
    surface_catalog_meta(connection.as_ref(), &pk, &view, &mut fail).await;

    // StarRocks does not claim to list every table, and a table is treated as hiding parts, so compare never
    // drops what the login could not see.
    assert!(
        !connection
            .lists_every_table(&ObjectScope::Schema(DB.to_owned()), within(CALL))
            .await
            .expect("lists_every_table"),
        "StarRocks does not list every table"
    );
    assert!(
        connection
            .hides_parts_of(&pk, within(CALL))
            .await
            .expect("hides_parts_of"),
        "StarRocks is treated as hiding parts of a table"
    );

    surface_reads(connection.as_ref(), dialect.as_ref(), &pk, &mut fail).await;
    surface_activity_and_settings(connection.as_ref(), dialect.as_ref(), &mut fail).await;
    // A primary-key table is editable: the driver surfaces its key as the row identity, so the grid builds
    // a write. starrocks_pk_editing exercises the full edit path; here we only record that a write on the
    // key table reaches the server, then that EXPLAIN runs.
    surface_write_and_explain(connection.as_ref(), editor.as_ref(), dialect.as_ref(), &pk, &mut fail).await;

    run_ok(editor.as_ref(), &format!("DROP DATABASE {DB}")).await;
    connection.close().await.expect("close");

    assert!(
        fail.is_empty(),
        "screen-breaking errors on StarRocks:\n{}",
        fail.join("\n")
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_tls_required_against_a_plaintext_server_fails() {
    let result = connect(TlsConfig::verify_full(), false).await;
    match &result {
        Ok(_) => println!("tls-required result: Ok(connection)"),
        Err(error) => println!("tls-required result: Err({error:?})"),
    }
    assert!(
        result.is_err(),
        "TLS-required connect to a plaintext StarRocks should fail"
    );
}

const PREP_DB: &str = "tablepro_prep";

/// The text protocol carries every StarRocks read: a bound read must not fail, serially or with many
/// connections at once, where a prepared read lost about one in five (allin1 4.2.1).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_parallel_reads() {
    let setup = connect(TlsConfig::disabled(), false)
        .await
        .expect("a StarRocks connection");
    let editor = session(setup.as_ref()).await;
    run_ok(editor.as_ref(), &format!("DROP DATABASE IF EXISTS {PREP_DB}")).await;
    run_ok(editor.as_ref(), &format!("CREATE DATABASE {PREP_DB}")).await;
    run_ok(
        editor.as_ref(),
        &format!(
            "CREATE TABLE {PREP_DB}.t (id INT, v VARCHAR(20)) DUPLICATE KEY(id) \
             DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
    )
    .await;
    run_ok(
        editor.as_ref(),
        &format!("INSERT INTO {PREP_DB}.t VALUES (1, 'a'), (2, 'b'), (3, 'c')"),
    )
    .await;

    let bound = format!("SELECT id, v FROM {PREP_DB}.t WHERE id = 1");
    let mut sample = String::new();

    // Serial: one connection, many reads.
    let solo = connect(TlsConfig::disabled(), false).await.expect("connect");
    let mut serial_fail = 0usize;
    for _ in 0..200 {
        if let Err(error) = solo
            .query_bound(&statement(&bound), RowLimit::EDITOR_DEFAULT, within(CALL))
            .await
        {
            serial_fail += 1;
            if sample.is_empty() {
                sample = format!("{error:?}");
            }
        }
    }

    // Concurrent: four connections reading at once, as the sidebar, counts and a tab do.
    let mut handles = Vec::new();
    for _ in 0..4 {
        let connection = connect(TlsConfig::disabled(), false).await.expect("connect");
        let sql = bound.clone();
        handles.push(tokio::spawn(async move {
            let mut fail = 0usize;
            let mut first = String::new();
            for _ in 0..150 {
                if let Err(error) = connection
                    .query_bound(&statement(&sql), RowLimit::EDITOR_DEFAULT, within(CALL))
                    .await
                {
                    fail += 1;
                    if first.is_empty() {
                        first = format!("{error:?}");
                    }
                }
            }
            (fail, first)
        }));
    }
    let mut parallel_fail = 0usize;
    for handle in handles {
        let (fail, first) = handle.await.expect("join");
        parallel_fail += fail;
        if sample.is_empty() && !first.is_empty() {
            sample = first;
        }
    }

    run_ok(editor.as_ref(), &format!("DROP DATABASE {PREP_DB}")).await;
    setup.close().await.expect("close");

    assert_eq!(
        (serial_fail, parallel_fail),
        (0, 0),
        "StarRocks bound reads failed on the text protocol: serial {serial_fail}/200, parallel {parallel_fail}/600; first {sample}"
    );
}

/// One row change as the grid sends it on StarRocks: no row-count guard, since the driver
/// distrusts counts and confirms a save with a follow-up probe.
async fn save(connection: &dyn Connection, table: &TableRef, statement: Statement) -> Result<(), DriverError> {
    connection
        .write_batch(
            &WriteBatch::new(
                WriteKind::RowChanges,
                table.clone(),
                vec![GuardedStatement::unguarded(statement)],
                ForeignKeyMode::Enforced,
            ),
            within(CALL),
        )
        .await
        .map(|_| ())
}

// Count the rows a column filter matches, the way the grid builds one: the value is escaped and bound, inlined
// as a literal for StarRocks.
async fn filtered_count(
    connection: &dyn Connection,
    dialect: &dyn SqlDialect,
    table: &TableRef,
    columns: &[ColumnInfo],
    op: FilterOp,
    value: &str,
) -> u64 {
    let mut builder = StatementBuilder::for_dialect(dialect);
    builder.push_sql(&format!("SELECT count(*) FROM {} WHERE ", dialect.qualify(table)));
    let filter = FilterSet {
        rules: vec![FilterRule {
            column: "v".to_owned(),
            op,
            value: Some(FilterValue::Single(value.to_owned())),
        }],
        ..FilterSet::default()
    };
    build_filter(&mut builder, dialect, columns, &filter).expect("a bound filter");
    connection
        .count_rows(&builder.finish(), within(CALL))
        .await
        .expect("a filtered count")
}

// StarRocks reads a grid filter value as text: the driver escapes it and inlines it as a literal, so a wildcard
// in the value matches itself and a value of SQL punctuation matches nothing. The row count is read after each.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_reads_a_filter_value_as_text() {
    const HDB: &str = "tablepro_filter";
    let connection = connect(TlsConfig::disabled(), false)
        .await
        .expect("a StarRocks connection");
    let editor = session(connection.as_ref()).await;
    let dialect_arc = connection.dialect();
    let dialect = dialect_arc.as_ref();

    for sql in [
        format!("DROP DATABASE IF EXISTS {HDB}"),
        format!("CREATE DATABASE {HDB}"),
        format!(
            "CREATE TABLE {HDB}.hv (id INT NOT NULL, v VARCHAR(200)) \
             PRIMARY KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
    ] {
        let (summary, _) = run(editor.as_ref(), &sql).await;
        assert_eq!(summary.end, RunEnd::Completed, "setup failed: {sql}");
    }

    let hv = TableRef::new(Some(HDB.to_owned()), "hv");
    let columns = connection.fetch_columns(&hv, within(CALL)).await.expect("hv columns");
    // Row 2 holds a literal %, row 3 a literal _, row 4 a backslash; the others hold neither.
    let seeded = [
        (1_i64, "plain"),
        (2, "90% off"),
        (3, "a_b"),
        (4, "back\\slash"),
        (5, "100 percent"),
    ];
    for (id, value) in seeded {
        let cells = [
            CellInput::Value(Value::Int(id)),
            CellInput::Value(Value::Text(value.to_owned())),
        ];
        save(
            connection.as_ref(),
            &hv,
            build_insert(dialect, &hv, &columns, &cells).expect("build insert"),
        )
        .await
        .unwrap_or_else(|error| panic!("insert {id}: {error:?}"));
    }
    let total_sql = format!("SELECT count(*) FROM {HDB}.hv");
    assert_eq!(count(connection.as_ref(), &total_sql).await, 5, "five rows seeded");

    // A wildcard in the value matches only the row that holds it: the driver escapes % _ and \ with a
    // backslash, and StarRocks takes no ESCAPE clause. Broken escaping would match many rows.
    for (value, label) in [("%", "percent"), ("_", "underscore"), ("\\", "backslash")] {
        assert_eq!(
            filtered_count(connection.as_ref(), dialect, &hv, &columns, FilterOp::Contains, value).await,
            1,
            "Contains {label:?} matches only its own row"
        );
    }

    // A value made of SQL punctuation and keywords is one escaped literal: it equals no row, and the row count
    // is unchanged.
    for value in ["--'", "--\"", "`", "'; DROP TABLE hv --", "1) OR (1=1"] {
        assert_eq!(
            filtered_count(connection.as_ref(), dialect, &hv, &columns, FilterOp::Eq, value).await,
            0,
            "{value:?} equals no row"
        );
        assert_eq!(
            count(connection.as_ref(), &total_sql).await,
            5,
            "the row count is unchanged after {value:?}"
        );
    }

    run_ok(editor.as_ref(), &format!("DROP DATABASE {HDB}")).await;
    connection.close().await.expect("close");
}

// The filter dropdown's operators come from each column's kind. Text matches as text; numbers and dates compare.
// One assertion per type, so a misread type (its own charset, a name with no branch) shows as the wrong operators.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_maps_each_type_to_its_filter_operators() {
    const TDB: &str = "tablepro_types";
    let connection = connect(TlsConfig::disabled(), false)
        .await
        .expect("a StarRocks connection");
    let editor = session(connection.as_ref()).await;
    for sql in [
        format!("DROP DATABASE IF EXISTS {TDB}"),
        format!("CREATE DATABASE {TDB}"),
        format!(
            "CREATE TABLE {TDB}.t (\
               id INT NOT NULL, s STRING, c CHAR(10), v VARCHAR(50), j JSON, \
               big LARGEINT, amt DECIMAL(10,2), d DATE, ts DATETIME) \
             DUPLICATE KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
    ] {
        let (summary, _) = run(editor.as_ref(), &sql).await;
        assert_eq!(summary.end, RunEnd::Completed, "setup failed: {sql}");
    }

    let t = TableRef::new(Some(TDB.to_owned()), "t");
    let columns = connection.fetch_columns(&t, within(CALL)).await.expect("columns");
    let ops = |name: &str| {
        let column = columns
            .iter()
            .find(|column| column.name == name)
            .unwrap_or_else(|| panic!("no column {name}"));
        operators_for(&column.column_type.kind)
    };

    // What the server reports for each column, so a misread type shows its DATA_TYPE/COLUMN_TYPE.
    let reported = rows(
        connection.as_ref(),
        &format!(
            "SELECT column_name, data_type, column_type FROM information_schema.columns \
             WHERE table_schema = '{TDB}' AND table_name = 't' ORDER BY ordinal_position"
        ),
    )
    .await
    .iter()
    .map(|row| format!("{}={}/{}", text(&row[0]), text(&row[1]), text(&row[2])))
    .collect::<Vec<_>>()
    .join(", ");

    for name in ["s", "c", "v", "j"] {
        assert!(
            ops(name).contains(&FilterOp::Contains),
            "{name} matches as text: {:?} [{reported}]",
            ops(name)
        );
    }
    for name in ["big", "amt", "d", "ts"] {
        assert!(
            ops(name).contains(&FilterOp::Between),
            "{name} compares: {:?} [{reported}]",
            ops(name)
        );
        assert!(
            !ops(name).contains(&FilterOp::Contains),
            "{name} is not text: {:?} [{reported}]",
            ops(name)
        );
    }

    run_ok(editor.as_ref(), &format!("DROP DATABASE {TDB}")).await;
    connection.close().await.expect("close");
}

const EDB: &str = "tablepro_edit";

async fn edit_row_identity_is_pk_only(
    connection: &dyn Connection,
    dialect: &dyn SqlDialect,
    pk1: &TableRef,
    pk2: &TableRef,
) {
    // Only a primary-key table carries a row identity; every other key model is read-only,
    // the same rule every engine follows on Windows and Linux.
    let id1 = RowIdentity::UniqueKey {
        columns: vec!["id".to_owned()],
    };
    let id2 = RowIdentity::UniqueKey {
        columns: vec!["region".to_owned(), "id".to_owned()],
    };
    assert_eq!(connection.row_identity(pk1, within(CALL)).await.expect("id pk1"), id1);
    assert_eq!(connection.row_identity(pk2, within(CALL)).await.expect("id pk2"), id2);
    for name in ["uniq", "agg", "dup"] {
        let table = TableRef::new(Some(EDB.to_owned()), name);
        assert_eq!(
            connection.row_identity(&table, within(CALL)).await.expect("identity"),
            RowIdentity::Unordered,
            "{name} must be read-only"
        );
        let columns = connection.fetch_columns(&table, within(CALL)).await.expect("columns");
        assert!(
            columns.iter().all(|column| !column.primary_key),
            "{name} has no primary-key column"
        );
        assert!(
            build_delete(dialect, &table, &columns, &RowIdentity::Unordered, &[]).is_err(),
            "the builder refuses a delete on read-only {name}"
        );
    }
}

async fn edit_single_key(connection: &dyn Connection, dialect: &dyn SqlDialect, pk1: &TableRef) {
    // Single primary key: insert each tricky value, read it back byte-for-byte, then update and delete.
    let cols1 = connection.fetch_columns(pk1, within(CALL)).await.expect("pk1 columns");
    assert!(
        cols1.iter().any(|column| column.name == "id" && column.primary_key),
        "pk1.id is the key"
    );
    let id1 = RowIdentity::UniqueKey {
        columns: vec!["id".to_owned()],
    };
    let tricky = [
        (101_i64, "O'Brien"),
        (102, "back\\slash"),
        (103, "line\nbreak"),
        (104, "tab\there"),
        (105, "\"quoted\""),
        (106, "semi;colon -- /* */"),
        (107, "emoji 🦀 accent é"),
        (108, ""),
        (109, "NULL"),
        (110, "90% _like_ pattern"),
    ];
    for (id, value) in tricky {
        let cells = [
            CellInput::Value(Value::Int(id)),
            CellInput::Value(Value::Text(value.to_owned())),
        ];
        let insert = build_insert(dialect, pk1, &cols1, &cells).expect("build insert");
        let outcome = save(connection, pk1, insert).await;
        assert!(outcome.is_ok(), "insert {id} ({value:?}): {outcome:?}");
        let got = rows(connection, &format!("SELECT v FROM {EDB}.pk1 WHERE id = {id}")).await;
        assert_eq!(got.len(), 1, "one row for id {id}");
        assert_eq!(text(&got[0][0]), value, "read back id {id}");
    }
    let new_value = "O'Brien & co \\ \"ok\"";
    let update = build_update(
        dialect,
        pk1,
        &cols1,
        &id1,
        &[Value::Int(101)],
        &[(1, CellInput::Value(Value::Text(new_value.to_owned())))],
        &[],
    )
    .expect("build update");
    save(connection, pk1, update).await.expect("update");
    let got = rows(connection, &format!("SELECT v FROM {EDB}.pk1 WHERE id = 101")).await;
    assert_eq!(text(&got[0][0]), new_value, "update read back");
    let delete = build_delete(dialect, pk1, &cols1, &id1, &[Value::Int(101)]).expect("build delete");
    save(connection, pk1, delete).await.expect("delete");
}

async fn edit_refuses_a_taken_key(connection: &dyn Connection, dialect: &dyn SqlDialect, pk1: &TableRef) {
    let cols1 = connection.fetch_columns(pk1, within(CALL)).await.expect("pk1 columns");
    let id1 = RowIdentity::UniqueKey {
        columns: vec!["id".to_owned()],
    };
    // An insert whose key is already taken is refused before it can replace the row without a word.
    let taken = |v: &str| ChangeSet {
        changes: vec![RowChange::Insert {
            cells: vec![
                CellInput::Value(Value::Int(200)),
                CellInput::Value(Value::Text(v.to_owned())),
            ],
        }],
    };
    let first = plan_save(dialect, pk1, &cols1, &id1, &taken("first")).expect("plan first insert");
    connection
        .write_batch(&first.batch, within(CALL))
        .await
        .expect("first insert");
    let second = plan_save(dialect, pk1, &cols1, &id1, &taken("second")).expect("plan second insert");
    assert!(
        connection.write_batch(&second.batch, within(CALL)).await.is_err(),
        "an insert with a taken key is refused"
    );
    let got = rows(connection, &format!("SELECT v FROM {EDB}.pk1 WHERE id = 200")).await;
    assert_eq!(text(&got[0][0]), "first", "the taken key is not overwritten");
    assert_eq!(
        count(connection, &format!("SELECT count(*) FROM {EDB}.pk1 WHERE id = 101")).await,
        0,
        "row deleted"
    );
}

async fn edit_composite_key(connection: &dyn Connection, dialect: &dyn SqlDialect, pk2: &TableRef) {
    // Composite primary key: the WHERE carries every key column.
    let id2 = RowIdentity::UniqueKey {
        columns: vec!["region".to_owned(), "id".to_owned()],
    };
    let cols2 = connection.fetch_columns(pk2, within(CALL)).await.expect("pk2 columns");
    let cells = [
        CellInput::Value(Value::Text("eu-west".to_owned())),
        CellInput::Value(Value::Int(7)),
        CellInput::Value(Value::Text("O'Hare".to_owned())),
    ];
    save(
        connection,
        pk2,
        build_insert(dialect, pk2, &cols2, &cells).expect("insert pk2"),
    )
    .await
    .expect("insert pk2");
    let key2 = [Value::Text("eu-west".to_owned()), Value::Int(7)];
    let update2 = build_update(
        dialect,
        pk2,
        &cols2,
        &id2,
        &key2,
        &[(2, CellInput::Value(Value::Text("changed".to_owned())))],
        &[],
    )
    .expect("update pk2");
    save(connection, pk2, update2).await.expect("update pk2");
    let got = rows(
        connection,
        &format!("SELECT v FROM {EDB}.pk2 WHERE region = 'eu-west' AND id = 7"),
    )
    .await;
    assert_eq!(text(&got[0][0]), "changed", "composite update read back");
    let delete2 = build_delete(dialect, pk2, &cols2, &id2, &key2).expect("delete pk2");
    save(connection, pk2, delete2).await.expect("delete pk2");
    assert_eq!(
        count(
            connection,
            &format!("SELECT count(*) FROM {EDB}.pk2 WHERE region = 'eu-west' AND id = 7")
        )
        .await,
        0,
        "composite row deleted"
    );
}

async fn edit_json_column(connection: &dyn Connection, dialect: &dyn SqlDialect, pkj: &TableRef) {
    // JSON column: valid documents round-trip, a non-JSON string is refused cleanly, SQL NULL stays NULL.
    let colsj = connection.fetch_columns(pkj, within(CALL)).await.expect("pkj columns");
    let json_ok = [
        (201_i64, r#"{"a":"say \"hi\""}"#),
        (202, r#"{"s":"line\nbreak"}"#),
        (203, r#""\u00e9""#),
        (204, r#"{"path":"C:\\dir\\"}"#),
        (205, "{\n  \"pretty\": true\n}"),
        (206, r#"{"emoji":"🦀"}"#),
        (207, r#"{"sql":"SELECT 1; DROP TABLE x"}"#),
        (208, "null"),
    ];
    for (id, doc) in json_ok {
        let cells = [
            CellInput::Value(Value::Int(id)),
            CellInput::Value(Value::Text(doc.to_owned())),
        ];
        let insert = build_insert(dialect, pkj, &colsj, &cells).expect("build json insert");
        let outcome = save(connection, pkj, insert).await;
        assert!(outcome.is_ok(), "json insert {id} ({doc:?}): {outcome:?}");
        assert_eq!(
            count(
                connection,
                &format!("SELECT count(*) FROM {EDB}.pkj WHERE id = {id} AND j IS NOT NULL")
            )
            .await,
            1,
            "json {id} stored"
        );
    }
    // StarRocks is lenient: a plain string casts to a JSON string rather than being rejected. The grid
    // sends the value escaped and lets the server decide; the point here is that nothing raw leaks through.
    let not_json = [
        CellInput::Value(Value::Int(291)),
        CellInput::Value(Value::Text("this is not json".to_owned())),
    ];
    let insert = build_insert(dialect, pkj, &colsj, &not_json).expect("build insert");
    save(connection, pkj, insert)
        .await
        .expect("lenient cast stores the value");
    assert_eq!(
        count(
            connection,
            &format!("SELECT count(*) FROM {EDB}.pkj WHERE id = 291 AND j IS NOT NULL")
        )
        .await,
        1,
        "the coerced value is stored, not NULL"
    );
    let sql_null = [CellInput::Value(Value::Int(292)), CellInput::Value(Value::Null)];
    save(
        connection,
        pkj,
        build_insert(dialect, pkj, &colsj, &sql_null).expect("insert null"),
    )
    .await
    .expect("insert null");
    assert_eq!(
        count(
            connection,
            &format!("SELECT count(*) FROM {EDB}.pkj WHERE id = 292 AND j IS NULL")
        )
        .await,
        1,
        "SQL NULL stays NULL, not the JSON literal null"
    );
}

async fn edit_autocommits_before_a_rejected_statement(
    connection: &dyn Connection,
    dialect: &dyn SqlDialect,
    pk1: &TableRef,
) {
    // Two statements, the second rejected by the server: StarRocks autocommits the first, so the save
    // reports the first as written rather than claiming the whole batch landed.
    let cols1 = connection.fetch_columns(pk1, within(CALL)).await.expect("pk1 columns");
    let good = build_insert(
        dialect,
        pk1,
        &cols1,
        &[
            CellInput::Value(Value::Int(150)),
            CellInput::Value(Value::Text("kept".to_owned())),
        ],
    )
    .expect("good insert");
    let bad = statement(&format!("INSERT INTO {EDB}.pk1 (id, nope) VALUES (151, 'x')"));
    let batch = WriteBatch::new(
        WriteKind::RowChanges,
        pk1.clone(),
        vec![GuardedStatement::unguarded(good), GuardedStatement::unguarded(bad)],
        ForeignKeyMode::Enforced,
    );
    assert!(
        connection.write_batch(&batch, within(CALL)).await.is_err(),
        "the second statement fails the batch"
    );
    assert_eq!(
        count(connection, &format!("SELECT count(*) FROM {EDB}.pk1 WHERE id = 150")).await,
        1,
        "the first statement is already committed"
    );
}

async fn edit_read_only_refuses_a_write(connection: &dyn Connection, dialect: &dyn SqlDialect, pk1: &TableRef) {
    // A read-only connection refuses a write before it reaches the server.
    let cols1 = connection.fetch_columns(pk1, within(CALL)).await.expect("pk1 columns");
    let read_only = connect(TlsConfig::disabled(), true)
        .await
        .expect("read-only connection");
    let refused = build_insert(
        dialect,
        pk1,
        &cols1,
        &[
            CellInput::Value(Value::Int(199)),
            CellInput::Value(Value::Text("no".to_owned())),
        ],
    )
    .expect("build insert");
    assert!(
        save(read_only.as_ref(), pk1, refused).await.is_err(),
        "read-only refuses a write"
    );
    assert_eq!(
        count(connection, &format!("SELECT count(*) FROM {EDB}.pk1 WHERE id = 199")).await,
        0,
        "the refused write left nothing behind"
    );
    read_only.close().await.expect("close read-only");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_pk_editing() {
    let connection = connect(TlsConfig::disabled(), false)
        .await
        .expect("a StarRocks connection");
    let editor = session(connection.as_ref()).await;
    let dialect_arc = connection.dialect();
    let dialect = dialect_arc.as_ref();

    for sql in [
        format!("DROP DATABASE IF EXISTS {EDB}"),
        format!("CREATE DATABASE {EDB}"),
        format!(
            "CREATE TABLE {EDB}.pk1 (id INT NOT NULL, v VARCHAR(200)) \
             PRIMARY KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
        format!(
            "CREATE TABLE {EDB}.pkj (id INT NOT NULL, j JSON) \
             PRIMARY KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
        format!(
            "CREATE TABLE {EDB}.pk2 (region VARCHAR(20) NOT NULL, id INT NOT NULL, v VARCHAR(200)) \
             PRIMARY KEY(region, id) DISTRIBUTED BY HASH(region, id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
        format!(
            "CREATE TABLE {EDB}.uniq (id INT NOT NULL, v VARCHAR(50)) \
             UNIQUE KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
        format!(
            "CREATE TABLE {EDB}.agg (id INT NOT NULL, total INT SUM) \
             AGGREGATE KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
        format!(
            "CREATE TABLE {EDB}.dup (id INT NOT NULL, v VARCHAR(50)) \
             DUPLICATE KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
    ] {
        let (summary, _) = run(editor.as_ref(), &sql).await;
        assert_eq!(summary.end, RunEnd::Completed, "setup failed: {sql}");
    }

    let pk1 = TableRef::new(Some(EDB.to_owned()), "pk1");
    let pkj = TableRef::new(Some(EDB.to_owned()), "pkj");
    let pk2 = TableRef::new(Some(EDB.to_owned()), "pk2");

    edit_row_identity_is_pk_only(connection.as_ref(), dialect, &pk1, &pk2).await;
    edit_single_key(connection.as_ref(), dialect, &pk1).await;
    edit_refuses_a_taken_key(connection.as_ref(), dialect, &pk1).await;
    edit_composite_key(connection.as_ref(), dialect, &pk2).await;
    edit_json_column(connection.as_ref(), dialect, &pkj).await;
    edit_autocommits_before_a_rejected_statement(connection.as_ref(), dialect, &pk1).await;
    edit_read_only_refuses_a_write(connection.as_ref(), dialect, &pk1).await;

    run_ok(editor.as_ref(), &format!("DROP DATABASE {EDB}")).await;
    connection.close().await.expect("close");
}

const GDB: &str = "tablepro_guard";

async fn guard_refuses_a_same_key_insert(connection: &dyn Connection, dialect: &dyn SqlDialect) {
    let pk = TableRef::new(Some(GDB.to_owned()), "pk");
    let pk_id = RowIdentity::UniqueKey {
        columns: vec!["id".to_owned()],
    };
    let cols = connection.fetch_columns(&pk, within(CALL)).await.expect("pk columns");
    let row = |id: i64, v: &str| RowChange::Insert {
        cells: vec![
            CellInput::Value(Value::Int(id)),
            CellInput::Value(Value::Text(v.to_owned())),
        ],
    };
    // Two rows with the same key in one save: the first writes, the second is refused before it can overwrite it.
    let both = ChangeSet {
        changes: vec![row(1, "first"), row(1, "second")],
    };
    let plan = plan_save(dialect, &pk, &cols, &pk_id, &both).expect("plan same-key inserts");
    let outcome = connection.write_batch(&plan.batch, within(CALL)).await;
    assert!(
        matches!(
            &outcome,
            Err(DriverError::PartiallyApplied { applied: 1, source, .. })
                if matches!(source.as_ref(), DriverError::RowGuardFailed { expected: 0, actual: 1, .. })
        ),
        "the first same-key insert lands and the second is refused by its guard: {outcome:?}"
    );
    let got = rows(connection, &format!("SELECT v FROM {GDB}.pk WHERE id = 1")).await;
    assert_eq!(text(&got[0][0]), "first", "the first row stands");
}

async fn guard_runs_a_delete_then_reinsert(connection: &dyn Connection, dialect: &dyn SqlDialect) {
    let pk = TableRef::new(Some(GDB.to_owned()), "pk");
    let pk_id = RowIdentity::UniqueKey {
        columns: vec!["id".to_owned()],
    };
    let cols = connection.fetch_columns(&pk, within(CALL)).await.expect("pk columns");
    // A delete and an insert of one key in one save run in order: the row ends with the inserted value.
    let seed = ChangeSet {
        changes: vec![RowChange::Insert {
            cells: vec![
                CellInput::Value(Value::Int(2)),
                CellInput::Value(Value::Text("old".to_owned())),
            ],
        }],
    };
    let plan = plan_save(dialect, &pk, &cols, &pk_id, &seed).expect("plan seed");
    connection
        .write_batch(&plan.batch, within(CALL))
        .await
        .expect("seed id 2");
    let swap = ChangeSet {
        changes: vec![
            RowChange::Delete {
                key: vec![Value::Int(2)],
            },
            RowChange::Insert {
                cells: vec![
                    CellInput::Value(Value::Int(2)),
                    CellInput::Value(Value::Text("new".to_owned())),
                ],
            },
        ],
    };
    let plan = plan_save(dialect, &pk, &cols, &pk_id, &swap).expect("plan swap");
    connection
        .write_batch(&plan.batch, within(CALL))
        .await
        .expect("delete then insert one key");
    let got = rows(connection, &format!("SELECT v FROM {GDB}.pk WHERE id = 2")).await;
    assert_eq!(text(&got[0][0]), "new", "the re-inserted value stands");
}

async fn guard_probes_a_default_key(connection: &dyn Connection, dialect: &dyn SqlDialect) {
    let def = TableRef::new(Some(GDB.to_owned()), "def");
    let def_id = RowIdentity::UniqueKey {
        columns: vec!["region".to_owned(), "id".to_owned()],
    };
    let cols = connection.fetch_columns(&def, within(CALL)).await.expect("def columns");
    // A key column left to its literal default is probed by that default, so a second insert cannot overwrite the row.
    let insert = |v: &str| ChangeSet {
        changes: vec![RowChange::Insert {
            cells: vec![
                CellInput::Default,
                CellInput::Value(Value::Int(7)),
                CellInput::Value(Value::Text(v.to_owned())),
            ],
        }],
    };
    let plan = plan_save(dialect, &def, &cols, &def_id, &insert("first")).expect("plan first");
    connection
        .write_batch(&plan.batch, within(CALL))
        .await
        .expect("first default-region insert");
    let plan = plan_save(dialect, &def, &cols, &def_id, &insert("second")).expect("plan second");
    let outcome = connection.write_batch(&plan.batch, within(CALL)).await;
    assert!(
        matches!(
            &outcome,
            Err(DriverError::RowGuardFailed {
                expected: 0,
                actual: 1,
                ..
            })
        ),
        "the second insert through the default key is refused by its guard: {outcome:?}"
    );
    let got = rows(
        connection,
        &format!("SELECT v FROM {GDB}.def WHERE region = 'eu' AND id = 7"),
    )
    .await;
    assert_eq!(text(&got[0][0]), "first", "the default-key row is not overwritten");
}

async fn guard_skips_an_auto_increment_key(connection: &dyn Connection, dialect: &dyn SqlDialect) {
    let ai = TableRef::new(Some(GDB.to_owned()), "ai");
    let ai_id = RowIdentity::UniqueKey {
        columns: vec!["id".to_owned()],
    };
    let cols = connection.fetch_columns(&ai, within(CALL)).await.expect("ai columns");
    // StarRocks leaves EXTRA empty, so the auto-increment id reads with no default and is not probed; the server
    // fills it, and two rows that leave it out both land.
    let insert = |v: &str| ChangeSet {
        changes: vec![RowChange::Insert {
            cells: vec![CellInput::Default, CellInput::Value(Value::Text(v.to_owned()))],
        }],
    };
    let plan = plan_save(dialect, &ai, &cols, &ai_id, &insert("one")).expect("plan one");
    assert!(
        plan.batch.steps[0].guard.probe().is_none(),
        "an insert that leaves out the auto-increment key is not probed"
    );
    connection
        .write_batch(&plan.batch, within(CALL))
        .await
        .expect("first auto-increment insert");
    let plan = plan_save(dialect, &ai, &cols, &ai_id, &insert("two")).expect("plan two");
    connection
        .write_batch(&plan.batch, within(CALL))
        .await
        .expect("second auto-increment insert");
    assert_eq!(
        count(connection, &format!("SELECT count(*) FROM {GDB}.ai")).await,
        2,
        "both auto-increment rows landed"
    );
}

async fn guard_refuses_a_server_computed_key(connection: &dyn Connection, dialect: &dyn SqlDialect) {
    let tok = TableRef::new(Some(GDB.to_owned()), "tok_key");
    let tok_id = RowIdentity::UniqueKey {
        columns: vec!["tok".to_owned()],
    };
    let cols = connection
        .fetch_columns(&tok, within(CALL))
        .await
        .expect("tok_key columns");
    // The key's default is uuid(), which the server computes; the probe cannot name it, so the save is refused
    // rather than probed for the literal text "uuid()".
    let insert = ChangeSet {
        changes: vec![RowChange::Insert {
            cells: vec![CellInput::Default, CellInput::Value(Value::Text("v".to_owned()))],
        }],
    };
    let outcome = plan_save(dialect, &tok, &cols, &tok_id, &insert);
    assert!(
        matches!(outcome, Err(BuildSqlError::ServerComputedValue { .. })),
        "a uuid() key default is refused, not probed as text: {outcome:?}"
    );
}

async fn guard_imports_a_key_left_to_its_default(connection: &dyn Connection, dialect: &dyn SqlDialect) {
    let imp = TableRef::new(Some(GDB.to_owned()), "imp");
    let definition = connection
        .fetch_table_definition(&imp, within(CALL))
        .await
        .expect("imp definition");
    let columns: Vec<ImportColumn> = definition.columns.iter().map(ImportColumn::from_definition).collect();
    // The file writes only v; region is the key and falls to its "eu" default, so both rows probe the same key
    // and the second is refused instead of overwriting the first without a word.
    let file_rows = vec![
        vec![CellInput::Default, CellInput::Value(Value::Text("first".to_owned()))],
        vec![CellInput::Default, CellInput::Value(Value::Text("second".to_owned()))],
    ];
    let plan = plan_import(dialect, &imp, &columns, file_rows).expect("import plan");
    let outcome = connection.write_batch(&plan.batch, within(CALL)).await;
    assert!(
        matches!(
            &outcome,
            Err(DriverError::PartiallyApplied { applied: 1, source, .. })
                if matches!(source.as_ref(), DriverError::RowGuardFailed { expected: 0, actual: 1, .. })
        ),
        "the import's second defaulted-key row is refused, the first stands: {outcome:?}"
    );
    let got = rows(connection, &format!("SELECT v FROM {GDB}.imp WHERE region = 'eu'")).await;
    assert_eq!(got.len(), 1, "only the first import row landed");
    assert_eq!(text(&got[0][0]), "first", "the first import row is not overwritten");
}

// An insert is guarded by its whole key, even across one batch and on an import: two rows with the same key do not
// overwrite each other, a delete and an insert of one key run in order, a key column left to a literal default is
// probed by that default, an auto-increment key is left unprobed for the server to fill, and a key whose default
// the server computes is refused.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_guards_inserts_by_their_full_key() {
    let connection = connect(TlsConfig::disabled(), false)
        .await
        .expect("a StarRocks connection");
    let editor = session(connection.as_ref()).await;
    let dialect_arc = connection.dialect();
    let dialect = dialect_arc.as_ref();

    for sql in [
        format!("DROP DATABASE IF EXISTS {GDB}"),
        format!("CREATE DATABASE {GDB}"),
        format!(
            "CREATE TABLE {GDB}.pk (id INT NOT NULL, v VARCHAR(50)) \
             PRIMARY KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
        format!(
            "CREATE TABLE {GDB}.def (region VARCHAR(20) NOT NULL DEFAULT \"eu\", id INT NOT NULL, v VARCHAR(50)) \
             PRIMARY KEY(region, id) DISTRIBUTED BY HASH(region, id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
        format!(
            "CREATE TABLE {GDB}.ai (id BIGINT NOT NULL AUTO_INCREMENT, v VARCHAR(50)) \
             PRIMARY KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
        format!(
            "CREATE TABLE {GDB}.tok_key (tok VARCHAR(64) NOT NULL DEFAULT (uuid()), v VARCHAR(50)) \
             PRIMARY KEY(tok) DISTRIBUTED BY HASH(tok) PROPERTIES(\"replication_num\"=\"1\")"
        ),
        format!(
            "CREATE TABLE {GDB}.imp (region VARCHAR(20) NOT NULL DEFAULT \"eu\", v VARCHAR(50)) \
             PRIMARY KEY(region) DISTRIBUTED BY HASH(region) PROPERTIES(\"replication_num\"=\"1\")"
        ),
    ] {
        let (summary, _) = run(editor.as_ref(), &sql).await;
        assert_eq!(summary.end, RunEnd::Completed, "setup failed: {sql}");
    }

    guard_refuses_a_same_key_insert(connection.as_ref(), dialect).await;
    guard_runs_a_delete_then_reinsert(connection.as_ref(), dialect).await;
    guard_probes_a_default_key(connection.as_ref(), dialect).await;
    guard_skips_an_auto_increment_key(connection.as_ref(), dialect).await;
    guard_refuses_a_server_computed_key(connection.as_ref(), dialect).await;
    guard_imports_a_key_left_to_its_default(connection.as_ref(), dialect).await;

    run_ok(editor.as_ref(), &format!("DROP DATABASE {GDB}")).await;
    connection.close().await.expect("close");
}

// StarRocks pages a primary-key table by a keyset, reads a float, a date and a binary value back, and reads its
// own -- and /*! */ comments as the one statement before them.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_pages_and_reads_each_value_kind() {
    const PDB: &str = "tablepro_page";
    let connection = connect(TlsConfig::disabled(), false)
        .await
        .expect("a StarRocks connection");
    let editor = session(connection.as_ref()).await;
    let dialect_arc = connection.dialect();
    let dialect = dialect_arc.as_ref();

    for sql in [
        format!("DROP DATABASE IF EXISTS {PDB}"),
        format!("CREATE DATABASE {PDB}"),
        format!(
            "CREATE TABLE {PDB}.p (id INT NOT NULL, amt DOUBLE, d DATE, bin VARBINARY(16)) \
             PRIMARY KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
    ] {
        let (summary, _) = run(editor.as_ref(), &sql).await;
        assert_eq!(summary.end, RunEnd::Completed, "setup failed: {sql}");
    }

    let p = TableRef::new(Some(PDB.to_owned()), "p");
    let columns = connection.fetch_columns(&p, within(CALL)).await.expect("p columns");
    for id in 1..=5_i64 {
        let cells = [
            CellInput::Value(Value::Int(id)),
            CellInput::Value(Value::Float64(id as f64 + 0.5)),
            CellInput::Value(Value::Text("2027-01-02".to_owned())),
            CellInput::Value(Value::Bytes(vec![id as u8, 0xff])),
        ];
        save(
            connection.as_ref(),
            &p,
            build_insert(dialect, &p, &columns, &cells).expect("build insert"),
        )
        .await
        .unwrap_or_else(|error| panic!("insert {id}: {error:?}"));
    }

    // Keyset page: order by the key, take two, then take the two after the last id read.
    let first = rows(
        connection.as_ref(),
        &format!("SELECT id FROM {PDB}.p ORDER BY id LIMIT 2"),
    )
    .await;
    assert_eq!(first.len(), 2, "first page has two rows");
    assert_eq!(text(&first[0][0]), "1");
    assert_eq!(text(&first[1][0]), "2", "first page is 1 then 2");
    let next = rows(
        connection.as_ref(),
        &format!("SELECT id FROM {PDB}.p WHERE id > 2 ORDER BY id LIMIT 2"),
    )
    .await;
    assert_eq!(next.len(), 2, "next page has two rows");
    assert_eq!(text(&next[0][0]), "3");
    assert_eq!(text(&next[1][0]), "4", "the page after id 2 is 3 then 4");

    // A float and a date read back as the text the grid shows.
    let got = rows(connection.as_ref(), &format!("SELECT amt, d FROM {PDB}.p WHERE id = 1")).await;
    assert_eq!(
        text(&got[0][0]).parse::<f64>().expect("a float"),
        1.5,
        "float read back"
    );
    assert_eq!(text(&got[0][1]), "2027-01-02", "date read back");

    // A binary value round-trips; the grid reads it without a decode error.
    assert_eq!(
        count(
            connection.as_ref(),
            &format!("SELECT count(*) FROM {PDB}.p WHERE id = 1 AND bin IS NOT NULL")
        )
        .await,
        1,
        "binary value stored"
    );

    // StarRocks reads -- to end of line and /*! */ as a plain comment, so each runs as the one statement before it.
    for sql in ["SELECT 1 -- trailing", "SELECT 1 /*! ; SELECT 2 */"] {
        let (summary, result) = run(editor.as_ref(), sql).await;
        assert_eq!(summary.end, RunEnd::Completed, "{sql:?} ran");
        let body = result.rows();
        assert_eq!(body.len(), 1, "{sql:?} returned one row");
        assert_eq!(text(&body[0][0]), "1", "{sql:?} returned 1");
    }

    run_ok(editor.as_ref(), &format!("DROP DATABASE {PDB}")).await;
    connection.close().await.expect("close");
}

// The sessions the server is running a statement whose text holds `needle`, the reading session left out.
async fn running_like(connection: &dyn Connection, needle: &str) -> usize {
    let dialect = connection.dialect();
    let Some(activity) = dialect.activity() else {
        return 0;
    };
    let result = connection
        .query_bound(
            &statement(&activity.processes_sql()),
            RowLimit::EDITOR_DEFAULT,
            within(CALL),
        )
        .await
        .expect("a process list read");
    ProcessList::read(activity, &result)
        .map(|list| {
            list.processes
                .iter()
                .filter(|process| {
                    process
                        .query
                        .as_deref()
                        .is_some_and(|query| query.to_ascii_lowercase().contains(needle))
                })
                .count()
        })
        .unwrap_or(0)
}

// A 128-bit key edits and deletes: the value is past what an i64 or a u64 param can hold, so the sent statement
// inlines its digits and the recorded form binds NULL where the value would go. A broken record path used to fail
// the save before it reached the server.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_edits_by_a_largeint_key_above_u64() {
    const LDB: &str = "tablepro_largeint";
    // 2^127 - 1, the largest LARGEINT, well past u64::MAX.
    const BIG: &str = "170141183460469231731687303715884105727";
    let connection = connect(TlsConfig::disabled(), false)
        .await
        .expect("a StarRocks connection");
    let editor = session(connection.as_ref()).await;
    let dialect_arc = connection.dialect();
    let dialect = dialect_arc.as_ref();

    for sql in [
        format!("DROP DATABASE IF EXISTS {LDB}"),
        format!("CREATE DATABASE {LDB}"),
        format!(
            "CREATE TABLE {LDB}.k (big LARGEINT NOT NULL, v VARCHAR(50)) \
             PRIMARY KEY(big) DISTRIBUTED BY HASH(big) PROPERTIES(\"replication_num\"=\"1\")"
        ),
    ] {
        let (summary, _) = run(editor.as_ref(), &sql).await;
        assert_eq!(summary.end, RunEnd::Completed, "setup failed: {sql}");
    }
    run_ok(editor.as_ref(), &format!("INSERT INTO {LDB}.k VALUES ({BIG}, 'start')")).await;

    let k = TableRef::new(Some(LDB.to_owned()), "k");
    let columns = connection.fetch_columns(&k, within(CALL)).await.expect("k columns");
    assert!(
        columns.iter().any(|column| column.name == "big" && column.primary_key),
        "big is the key"
    );
    let id = RowIdentity::UniqueKey {
        columns: vec!["big".to_owned()],
    };
    assert_eq!(connection.row_identity(&k, within(CALL)).await.expect("identity"), id);

    // Read the key back as the grid decodes it, then send it back as the row identity, the way an edit does.
    let seeded = rows(connection.as_ref(), &format!("SELECT big FROM {LDB}.k")).await;
    assert_eq!(seeded.len(), 1, "one seeded row");
    assert_eq!(text(&seeded[0][0]), BIG, "the 128-bit key reads back whole");
    let key = vec![seeded[0][0].clone()];

    let update = build_update(
        dialect,
        &k,
        &columns,
        &id,
        &key,
        &[(1, CellInput::Value(Value::Text("changed".to_owned())))],
        &[],
    )
    .expect("build update");
    save(connection.as_ref(), &k, update)
        .await
        .expect("update by the largeint key");
    let got = rows(connection.as_ref(), &format!("SELECT v FROM {LDB}.k WHERE big = {BIG}")).await;
    assert_eq!(text(&got[0][0]), "changed", "update read back");

    let delete = build_delete(dialect, &k, &columns, &id, &key).expect("build delete");
    save(connection.as_ref(), &k, delete)
        .await
        .expect("delete by the largeint key");
    assert_eq!(
        count(
            connection.as_ref(),
            &format!("SELECT count(*) FROM {LDB}.k WHERE big = {BIG}")
        )
        .await,
        0,
        "row deleted by its 128-bit key"
    );

    run_ok(editor.as_ref(), &format!("DROP DATABASE {LDB}")).await;
    connection.close().await.expect("close");
}

// A read-only editor session runs reads, a USE and a session SET, and refuses every write on our side, since
// StarRocks opens no read-only transaction. A writable session runs the same write.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_read_only_editor_refuses_writes_but_runs_use_and_set() {
    const RDB: &str = "tablepro_readonly";
    let writable = connect(TlsConfig::disabled(), false)
        .await
        .expect("a writable connection");
    let setup = session(writable.as_ref()).await;
    for sql in [
        format!("DROP DATABASE IF EXISTS {RDB}"),
        format!("CREATE DATABASE {RDB}"),
        format!(
            "CREATE TABLE {RDB}.t (id INT NOT NULL, v VARCHAR(50)) \
             PRIMARY KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
        format!("INSERT INTO {RDB}.t VALUES (1, 'a')"),
    ] {
        let (summary, _) = run(setup.as_ref(), &sql).await;
        assert_eq!(summary.end, RunEnd::Completed, "setup failed: {sql}");
    }

    let read_only = connect(TlsConfig::disabled(), true)
        .await
        .expect("a read-only connection");
    let reader = session(read_only.as_ref()).await;

    for sql in [
        format!("SELECT count(*) FROM {RDB}.t"),
        format!("USE {RDB}"),
        "SET query_timeout = 5".to_owned(),
    ] {
        let (summary, _) = run(reader.as_ref(), &sql).await;
        assert_eq!(summary.end, RunEnd::Completed, "{sql} runs read-only");
    }

    for write in [
        format!("INSERT INTO {RDB}.t VALUES (2, 'b')"),
        format!("UPDATE {RDB}.t SET v = 'x' WHERE id = 1"),
        format!("DELETE FROM {RDB}.t WHERE id = 1"),
        format!("DROP TABLE {RDB}.t"),
        "SET GLOBAL query_timeout = 5".to_owned(),
    ] {
        let (summary, _) = run(reader.as_ref(), &write).await;
        assert!(
            matches!(summary.end, RunEnd::Failed(_)),
            "{write} is refused read-only, got {:?}",
            summary.end
        );
    }
    assert_eq!(
        count(read_only.as_ref(), &format!("SELECT count(*) FROM {RDB}.t")).await,
        1,
        "the refused writes changed nothing"
    );

    // The same write runs on a writable session.
    let (written, _) = run(setup.as_ref(), &format!("INSERT INTO {RDB}.t VALUES (2, 'b')")).await;
    assert_eq!(written.end, RunEnd::Completed, "a writable session inserts");
    assert_eq!(
        count(writable.as_ref(), &format!("SELECT count(*) FROM {RDB}.t")).await,
        2,
        "row written"
    );

    run_ok(setup.as_ref(), &format!("DROP DATABASE {RDB}")).await;
    read_only.close().await.expect("close read-only");
    writable.close().await.expect("close writable");
}

// Cancelling a long read returns to us at once and stops the statement on the server. A second connection watches
// the process list: the sleeping query is gone soon after our side returns.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_cancel_returns_and_ends_the_server_query() {
    let connection = connect(TlsConfig::disabled(), false)
        .await
        .expect("a StarRocks connection");
    let probe = connect(TlsConfig::disabled(), false)
        .await
        .expect("a second connection");
    let editor = session(connection.as_ref()).await;

    let token = CancellationToken::new();
    let stopper = {
        let token = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            token.cancel();
        })
    };
    let started = Instant::now();
    let (summary, _) = run_with(editor.as_ref(), "SELECT SLEEP(30)", RunOptions::new(token)).await;
    let elapsed = started.elapsed();
    stopper.await.expect("stopper");

    assert!(
        matches!(summary.end, RunEnd::Cancelled | RunEnd::TimedOut { .. }),
        "the cancel returns, got {:?}",
        summary.end
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "our side returned without waiting out the sleep: {elapsed:?}"
    );

    let mut cleared = false;
    for _ in 0..20 {
        if running_like(probe.as_ref(), "sleep").await == 0 {
            cleared = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert!(cleared, "the server ended the cancelled sleep");

    connection.close().await.expect("close");
    probe.close().await.expect("close probe");
}
