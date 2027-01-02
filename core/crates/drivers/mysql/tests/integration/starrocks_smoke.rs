//! StarRocks driver surface, against a live `starrocks/allin1-ubuntu` frontend on 9030
//! (`TABLEPRO_TEST_STARROCKS=host:port` to point elsewhere). Ignored without one.
//!
//! It walks every catalog read, the grid read/filter/count, a bulk export, the process
//! list, writes on a primary-key table, and EXPLAIN, and fails if a supported operation
//! surfaces a server or protocol error. A clean `Unsupported` or read-only refusal is
//! fine: the bar is that nothing raw reaches a screen.

use std::sync::Arc;

use secrecy::SecretString;
use tablepro_core::admin::ProcessList;
use tablepro_core::dml::build_insert;
use tablepro_core::edit::CellInput;
use tablepro_core::filter::{FilterOp, FilterRule, FilterSet, FilterValue, build_filter};
use tablepro_core::meta::{ObjectScope, RowIdentity};
use tablepro_core::statement::{GuardedStatement, StatementBuilder};
use tablepro_core::{
    Connection, Credentials, DatabaseDriver, DriverError, ForeignKeyMode, ReadStatement, RowLimit, RunEnd, TableRef,
    TlsConfig, UserSql, Value, WorkspaceSettings, WriteBatch, WriteKind,
};
use tablepro_driver_mysql::StarRocksDriver;
use tablepro_test_support::conformance::test_liveness;
use tokio_util::sync::CancellationToken;

use crate::support::{CALL, EventSink, Events, direct, options_over, run, run_ok, session, statement, within};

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
fn note(fail: &mut Vec<String>, label: &str, result: Result<String, DriverError>) {
    match result {
        Ok(summary) => println!("[ ok  ] {label}: {summary}"),
        Err(error) => {
            let breaking = matches!(error, DriverError::Server(_) | DriverError::Protocol(_));
            println!("[{}] {label}: {error:?}", if breaking { "BREAK" } else { " off " });
            if breaking {
                fail.push(format!("{label}: {error:?}"));
            }
        }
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

    println!("server_info: {:?}", connection.server_info());
    let (end, version) = run(editor.as_ref(), "SELECT current_version()").await;
    println!("current_version(): end={:?} rows={:?}", end.end, version.rows());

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
        if summary.end != RunEnd::Completed {
            println!("[setup] NOT Completed: end={:?} :: {sql}", summary.end);
        }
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

    note(
        &mut fail,
        "list_schemas",
        connection
            .list_schemas(within(CALL))
            .await
            .map(|s| format!("{} schemas", s.len())),
    );
    note(
        &mut fail,
        "list_objects schema",
        connection
            .list_objects(&ObjectScope::Schema(DB.to_owned()), within(CALL))
            .await
            .map(|o| format!("{:?}", o.iter().map(|o| (o.name.clone(), o.kind)).collect::<Vec<_>>())),
    );
    note(
        &mut fail,
        "list_objects all",
        connection
            .list_objects(&ObjectScope::AllSchemas, within(CALL))
            .await
            .map(|o| format!("{} objects", o.len())),
    );
    for (label, table) in [("pk", &pk), ("kinds", &kinds), ("dup", &dup), ("view", &view)] {
        note(
            &mut fail,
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
    note(
        &mut fail,
        "fetch_indexes pk",
        connection
            .fetch_indexes(&pk, within(CALL))
            .await
            .map(|i| format!("{} indexes", i.len())),
    );
    note(
        &mut fail,
        "row_identity pk",
        connection
            .row_identity(&pk, within(CALL))
            .await
            .map(|r| format!("{r:?}")),
    );
    note(
        &mut fail,
        "row_identity dup",
        connection
            .row_identity(&dup, within(CALL))
            .await
            .map(|r| format!("{r:?}")),
    );
    note(
        &mut fail,
        "fetch_foreign_keys pk",
        connection
            .fetch_foreign_keys(&pk, within(CALL))
            .await
            .map(|f| format!("{} fks", f.len())),
    );
    note(
        &mut fail,
        "fetch_outbound_foreign_keys pk",
        connection
            .fetch_outbound_foreign_keys(&pk, within(CALL))
            .await
            .map(|f| format!("{} outbound", f.len())),
    );
    note(
        &mut fail,
        "fetch_inbound_foreign_keys pk",
        connection
            .fetch_inbound_foreign_keys(&pk, within(CALL))
            .await
            .map(|f| format!("{} inbound", f.len())),
    );
    note(
        &mut fail,
        "fetch_table_definition pk",
        connection.fetch_table_definition(&pk, within(CALL)).await.map(|d| {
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
        &mut fail,
        "fetch_table_definition view",
        connection
            .fetch_table_definition(&view, within(CALL))
            .await
            .map(|d| format!("cols={} ddl={}", d.columns.len(), d.source.is_some())),
    );
    note(
        &mut fail,
        "table_estimate pk",
        connection
            .table_estimate(&pk, within(CALL))
            .await
            .map(|e| format!("{:?}", e.rows)),
    );
    note(
        &mut fail,
        "table_info pk",
        connection
            .table_info(&pk, within(CALL))
            .await
            .map(|i| format!("data={:?} total={:?}", i.data_bytes, i.total_bytes)),
    );
    note(
        &mut fail,
        "fetch_character_sets",
        connection
            .fetch_character_sets(within(CALL))
            .await
            .map(|s| format!("{} sets", s.len())),
    );

    note(
        &mut fail,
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
        &mut fail,
        "count_rows kinds",
        connection
            .count_rows(&statement(&format!("SELECT COUNT(*) FROM {DB}.kinds")), within(CALL))
            .await
            .map(|n| format!("{n}")),
    );

    {
        let columns = connection.fetch_columns(&pk, within(CALL)).await.expect("pk columns");
        let mut builder = StatementBuilder::new();
        builder.push_sql(&format!("SELECT id, v FROM {} WHERE ", dialect.qualify(&pk)));
        let filter = FilterSet {
            rules: vec![FilterRule {
                column: "id".to_owned(),
                op: FilterOp::Eq,
                value: Some(FilterValue::Single("1".to_owned())),
            }],
            ..FilterSet::default()
        };
        build_filter(&mut builder, dialect.as_ref(), &columns, &filter).expect("a bound filter");
        builder.push_sql(" ORDER BY id");
        note(
            &mut fail,
            "query_bound pk bound-filter+sort",
            connection
                .query_bound(&builder.finish(), RowLimit::EDITOR_DEFAULT, within(CALL))
                .await
                .map(|r| format!("{} rows", r.rows.len())),
        );
    }

    {
        let events = Events::default();
        let outcome = connection
            .stream_read(
                &ReadStatement::User(UserSql::new(format!("SELECT id, v FROM {DB}.pk ORDER BY id").as_str())),
                Box::new(EventSink::new(&events)),
                within(CALL),
            )
            .await;
        note(
            &mut fail,
            "stream_read export",
            outcome.map(|s| format!("{} rows streamed", s.rows)),
        );
    }

    match dialect.activity() {
        None => println!("[ off ] activity: StarRocks exposes no process list"),
        Some(activity) => note(
            &mut fail,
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
        ),
    }

    if let Some(settings) = dialect.settings() {
        if let Some(sql) = settings.variables_sql() {
            note(
                &mut fail,
                "server variables",
                connection
                    .query_bound(&statement(&sql), RowLimit::EDITOR_DEFAULT, within(CALL))
                    .await
                    .map(|r| format!("{} rows", r.rows.len())),
            );
        }
        if let Some(sql) = settings.status_sql() {
            note(
                &mut fail,
                "server status",
                connection
                    .query_bound(&statement(&sql), RowLimit::EDITOR_DEFAULT, within(CALL))
                    .await
                    .map(|r| format!("{} rows", r.rows.len())),
            );
        }
    }

    // Writes reach the grid only when the driver finds a row identity. A StarRocks table reports Unordered,
    // so the grid is read-only and the app never builds a write. Record that; attempt a write only if a key appears.
    {
        let identity = connection.row_identity(&pk, within(CALL)).await.expect("row identity");
        if matches!(identity, RowIdentity::Unordered) {
            println!("[ off ] writes pk: grid read-only (row_identity {identity:?})");
        } else {
            let columns = connection.fetch_columns(&pk, within(CALL)).await.expect("pk columns");
            let cells = [
                CellInput::Value(Value::Int(3)),
                CellInput::Value(Value::Text("c".to_owned())),
            ];
            match build_insert(dialect.as_ref(), &pk, &columns, &cells) {
                Ok(insert) => note(
                    &mut fail,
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
                ),
                Err(error) => println!("[ off ] write insert pk: build refused: {error:?}"),
            }
        }
    }

    let (explain_end, explain) = run(editor.as_ref(), &format!("EXPLAIN SELECT id FROM {DB}.pk")).await;
    println!("explain: end={:?} rows={}", explain_end.end, explain.rows().len());
    if explain_end.end != RunEnd::Completed || explain.rows().is_empty() {
        fail.push(format!(
            "explain: end={:?} rows={}",
            explain_end.end,
            explain.rows().len()
        ));
    }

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

fn hex_upper(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02X}"));
    }
    out
}

const PREP_DB: &str = "tablepro_prep";

/// Diagnostic (removed before the final push): why a StarRocks bound (prepared) read fails when
/// connections run in parallel, and whether a plain `X'..'` lands as text in every text column type.
/// Prints rates and outcomes; asserts only its setup, so the run is green and the log carries the data.
/// Single-conn phase runs alone because the suite runs with --test-threads=1.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires a running starrocks/allin1 on 9030"]
async fn starrocks_prepared_isolation() {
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

    // condition 3: a plain X'..' into every text column type, read back by hex() and length.
    run_ok(
        editor.as_ref(),
        &format!(
            "CREATE TABLE {PREP_DB}.types (id INT, vc VARCHAR(100), ch CHAR(20), st STRING, js JSON) \
             DUPLICATE KEY(id) DISTRIBUTED BY HASH(id) PROPERTIES(\"replication_num\"=\"1\")"
        ),
    )
    .await;
    let tricky = "a'b\\c\nd\u{1a}\u{20ac}";
    let hex = hex_upper(tricky.as_bytes());
    let (ins, _) = run(
        editor.as_ref(),
        &format!("INSERT INTO {PREP_DB}.types VALUES (1, X'{hex}', X'{hex}', X'{hex}', X'{hex}')"),
    )
    .await;
    println!(
        "[types] insert X'..' into vc/ch/st/js: end={:?} expected_hex={hex}",
        ins.end
    );
    for col in ["vc", "ch", "st", "js"] {
        let (_, back) = run(
            editor.as_ref(),
            &format!("SELECT hex({col}), char_length({col}) FROM {PREP_DB}.types WHERE id = 1"),
        )
        .await;
        println!("[types] {col}: {:?}", back.rows());
    }
    for (how, lit) in [
        ("xhex", format!("X'{}'", hex_upper(b"{\"k\":1}"))),
        ("quoted", "'{\"k\":1}'".to_owned()),
        ("parse_json", "parse_json('{\"k\":1}')".to_owned()),
    ] {
        let (e, _) = run(
            editor.as_ref(),
            &format!("INSERT INTO {PREP_DB}.types (id, js) VALUES (9, {lit})"),
        )
        .await;
        let (_, back) = run(editor.as_ref(), &format!("SELECT js FROM {PREP_DB}.types WHERE id = 9")).await;
        run(editor.as_ref(), &format!("DELETE FROM {PREP_DB}.types WHERE id = 9")).await;
        println!("[json] {how}: insert={:?} stored={:?}", e.end, back.rows());
    }
    let (_, matched) = run(
        editor.as_ref(),
        &format!("SELECT count(*) FROM {PREP_DB}.types WHERE vc = X'{hex}'"),
    )
    .await;
    println!("[types] WHERE vc = X'..' on a key: {:?}", matched.rows());

    // The bound (prepared) read that failed in parallel. No binds: the prepared path still prepares it.
    let bound = format!("SELECT id, v FROM {PREP_DB}.t WHERE id = 1");

    // S: one connection, serial. A failure here would point at the client's statement cache.
    let a = connect(TlsConfig::disabled(), false).await.expect("connect");
    let mut s_fail = 0usize;
    let mut s_err = String::new();
    for _ in 0..200 {
        if let Err(error) = a
            .query_bound(&statement(&bound), RowLimit::EDITOR_DEFAULT, within(CALL))
            .await
        {
            s_fail += 1;
            if s_err.is_empty() {
                s_err = format!("{error:?}");
            }
        }
    }
    println!("[S single-conn serial x200] failures={s_fail} {s_err}");

    // X: A prepares and sqlx caches its id; B churns distinct prepares; A re-runs the cached id.
    // A failing only now points at the server dropping A's statement for B's activity.
    let ax = connect(TlsConfig::disabled(), false).await.expect("connect");
    let bx = connect(TlsConfig::disabled(), false).await.expect("connect");
    let a_before = ax
        .query_bound(&statement(&bound), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await;
    for k in 0..300 {
        let churn = format!("SELECT id FROM {PREP_DB}.t WHERE id = {k}");
        let _ = bx
            .query_bound(&statement(&churn), RowLimit::EDITOR_DEFAULT, within(CALL))
            .await;
    }
    let a_after = ax
        .query_bound(&statement(&bound), RowLimit::EDITOR_DEFAULT, within(CALL))
        .await;
    let before = match a_before {
        Ok(result) => format!("{} rows", result.rows.len()),
        Err(error) => format!("Err {error:?}"),
    };
    let after = match a_after {
        Ok(result) => format!("{} rows", result.rows.len()),
        Err(error) => format!("Err {error:?}"),
    };
    println!("[X cross-conn] A before B churn: {before}; A after: {after}");

    // M: four connections, bound reads concurrently.
    let mut handles = Vec::new();
    for _ in 0..4 {
        let c = connect(TlsConfig::disabled(), false).await.expect("connect");
        let sql = bound.clone();
        handles.push(tokio::spawn(async move {
            let mut fail = 0usize;
            let mut sample = String::new();
            for _ in 0..150 {
                if let Err(error) = c
                    .query_bound(&statement(&sql), RowLimit::EDITOR_DEFAULT, within(CALL))
                    .await
                {
                    fail += 1;
                    if sample.is_empty() {
                        sample = format!("{error:?}");
                    }
                }
            }
            (fail, sample)
        }));
    }
    let mut m_fail = 0usize;
    let mut m_sample = String::new();
    for handle in handles {
        let (fail, sample) = handle.await.expect("join");
        m_fail += fail;
        if m_sample.is_empty() && !sample.is_empty() {
            m_sample = sample;
        }
    }
    println!("[M 4-conn x150 concurrent] failures={m_fail}/600 sample={m_sample}");

    run_ok(editor.as_ref(), &format!("DROP DATABASE {PREP_DB}")).await;
    setup.close().await.expect("close");
}
