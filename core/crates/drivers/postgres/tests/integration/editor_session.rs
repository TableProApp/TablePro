//! Editor sessions in psql's model: one statement per message, the
//! transaction status followed exactly, and the row limit applied by a
//! cursor that never changes what a script does.

use std::time::Duration;

use secrecy::SecretString;
use tablepro_core::column::ColumnOrigin;
use tablepro_core::{
    Credentials, DriverError, EditorSessionState, ResultEvent, RowLimit, RunEnd, RunOptions, TableRef, TlsConfig,
    TransactionState, Truncation, Value, WorkspaceSettings,
};
use tablepro_test_support::conformance::test_liveness;
use tokio_util::sync::CancellationToken;

use crate::support::{
    CALL, EventSink, Events, connect, connect_with, direct, options_over, run, run_ok, run_with, scalar, session,
    setup, start, text, within,
};

fn limited(rows: u64) -> RunOptions {
    RunOptions::new(CancellationToken::new()).with_row_limit(RowLimit::new(rows).expect("a limit"))
}

fn texts(events: &Events) -> Vec<String> {
    events.rows().iter().flatten().map(text).collect()
}

/// A numeric column comes back decoded to its type, so the result store orders it by value ("10"
/// after "9") rather than as the text the simple protocol used to return, which sorted "10" first.
/// The store's own sort is pinned in `tablepro_ffi::results::store::tests`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_numeric_column_reads_back_typed_not_as_text() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let events = run_ok(
        session.as_ref(),
        "SELECT n, n::numeric / 2 AS half FROM (VALUES (2), (10), (9)) AS t(n)",
    )
    .await;

    let rows = events.rows();
    assert_eq!(
        rows.iter().map(|row| row[0].clone()).collect::<Vec<_>>(),
        [Value::Int(2), Value::Int(10), Value::Int(9)]
    );
    assert!(
        rows.iter().all(|row| matches!(row[1], Value::Decimal(_))),
        "a numeric expression reads back as a decimal: {rows:?}"
    );
}

/// A type with no exact binary decoder still comes back as the server's own text, as before: the
/// per-column format asks for it in text, not binary.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_type_without_a_binary_decoder_reads_back_as_server_text() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let events = run_ok(session.as_ref(), "SELECT '[1,5)'::int4range AS r").await;

    assert_eq!(events.rows(), [[Value::Text("[1,5)".to_owned())]]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn begin_update_rollback_persists_state() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE t (id int PRIMARY KEY, v text)",
            "INSERT INTO t VALUES (1, 'a')",
        ],
    )
    .await;
    let session = session(connection.as_ref()).await;

    let (begun, _) = run(session.as_ref(), "BEGIN").await;
    let (updated, _) = run(session.as_ref(), "UPDATE t SET v = 'b' WHERE id = 1").await;
    let elsewhere = scalar(connection.as_ref(), "SELECT v FROM t").await;
    let (rolled_back, _) = run(session.as_ref(), "ROLLBACK").await;

    assert_eq!(begun.transaction_state, TransactionState::InTransaction);
    assert_eq!(updated.transaction_state, TransactionState::InTransaction);
    assert_eq!(text(&elsewhere), "a", "an uncommitted update was visible elsewhere");
    assert_eq!(rolled_back.transaction_state, TransactionState::Idle);
    assert_eq!(
        session.transaction_state(within(CALL)).await,
        Ok(TransactionState::Idle)
    );
    assert_eq!(text(&scalar(connection.as_ref(), "SELECT v FROM t").await), "a");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn set_search_path_and_temp_table_persist() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    run_ok(session.as_ref(), "CREATE SCHEMA app; CREATE TABLE app.items (n int)").await;
    run_ok(session.as_ref(), "SET search_path TO app, public").await;
    run_ok(session.as_ref(), "CREATE TEMP TABLE scratch AS SELECT 7 AS n").await;
    let temp = run_ok(session.as_ref(), "SELECT n FROM scratch").await;
    let path = run_ok(session.as_ref(), "SHOW search_path").await;

    assert_eq!(texts(&temp), ["7"]);
    assert_eq!(texts(&path), ["app, public"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn create_function_with_dollar_body() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let events = run_ok(
        session.as_ref(),
        "CREATE FUNCTION add_one(i int) RETURNS int AS $body$ SELECT i + 1; $body$ LANGUAGE sql;\nSELECT add_one(41)",
    )
    .await;

    assert_eq!(texts(&events), ["42"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn create_function_begin_atomic_runs_as_one_statement() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let events = run_ok(
        session.as_ref(),
        "CREATE FUNCTION two() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT 1; SELECT 2; END;\nSELECT two()",
    )
    .await;

    assert_eq!(texts(&events), ["2"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn vacuum_after_select_in_same_script_succeeds() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE t (id int)"]).await;
    let session = session(connection.as_ref()).await;

    let (summary, _) = run(session.as_ref(), "SELECT 1; VACUUM t").await;

    assert_eq!(summary.end, RunEnd::Completed, "the cursor left a transaction open");
    assert_eq!(summary.transaction_state, TransactionState::Idle);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn select_inside_begin_uses_savepoint_cursor_row_limit() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    run_ok(session.as_ref(), "BEGIN").await;

    let (summary, events) = run_with(session.as_ref(), "SELECT generate_series(1, 2000000)", limited(100)).await;

    assert_eq!(summary.end, RunEnd::Completed);
    assert_eq!(events.rows().len(), 100);
    assert!(matches!(
        events.finished().as_slice(),
        [ResultEvent::ResultSetFinished {
            retained: 100,
            truncation: Truncation::ServerStopped,
            ..
        }]
    ));
    assert_eq!(summary.transaction_state, TransactionState::InTransaction);
    let (committed, _) = run(session.as_ref(), "COMMIT").await;
    assert_eq!(committed.end, RunEnd::Completed);
    assert_eq!(committed.transaction_state, TransactionState::Idle);
}

/// The cursor stops the statement at the limit, so a function it calls
/// per row ran for the rows fetched and no others, and the driver's
/// COMMIT keeps that. The result has to say the statement stopped, not
/// only that the grid shows part of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn select_with_side_effects_says_it_stopped_at_the_limit() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE orders AS SELECT generate_series(1, 5000) AS id",
            "CREATE TABLE archived (id int)",
            "CREATE FUNCTION archive_order(order_id int) RETURNS int LANGUAGE sql VOLATILE AS \
             'INSERT INTO archived VALUES (order_id) RETURNING order_id'",
        ],
    )
    .await;
    let session = session(connection.as_ref()).await;

    let (summary, events) = run_with(session.as_ref(), "SELECT archive_order(id) FROM orders", limited(100)).await;

    assert_eq!(summary.end, RunEnd::Completed);
    assert!(
        matches!(
            events.finished().as_slice(),
            [ResultEvent::ResultSetFinished {
                retained: 100,
                total_rows: None,
                truncation: Truncation::ServerStopped,
            }]
        ),
        "{:?}",
        events.finished()
    );
    let Value::Int(archived) = scalar(connection.as_ref(), "SELECT count(*) FROM archived").await else {
        panic!("a count");
    };
    assert!(
        (100..5000).contains(&archived),
        "the statement ran for {archived} rows, not only up to the limit"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn delete_returning_50000_limit_100_deletes_all() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &["CREATE TABLE d AS SELECT generate_series(1, 50000) AS n"],
    )
    .await;
    let session = session(connection.as_ref()).await;

    let (summary, events) = run_with(session.as_ref(), "DELETE FROM d RETURNING n", limited(100)).await;

    assert_eq!(summary.end, RunEnd::Completed);
    assert_eq!(events.rows().len(), 100);
    assert!(matches!(
        events.finished().as_slice(),
        [ResultEvent::ResultSetFinished {
            total_rows: Some(50_000),
            truncation: Truncation::ReadPastLimit,
            ..
        }]
    ));
    assert_eq!(
        scalar(connection.as_ref(), "SELECT count(*) FROM d").await,
        Value::Int(0)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn script_insert_select_insert_both_persist() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE t (id int)"]).await;
    let session = session(connection.as_ref()).await;

    run_ok(
        session.as_ref(),
        "INSERT INTO t VALUES (1); SELECT * FROM t; INSERT INTO t VALUES (2)",
    )
    .await;

    assert_eq!(
        scalar(connection.as_ref(), "SELECT count(*) FROM t").await,
        Value::Int(2)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn cursor_trailing_line_comment_still_fetches() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let events = run_ok(session.as_ref(), "SELECT 41 + 1 -- the answer").await;

    assert_eq!(texts(&events), ["42"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn data_modifying_with_falls_back_0a000() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &["CREATE TABLE t (id int)", "INSERT INTO t VALUES (1), (2), (3)"],
    )
    .await;
    let session = session(connection.as_ref()).await;

    let events = run_ok(
        session.as_ref(),
        "WITH gone AS (DELETE FROM t RETURNING id) SELECT count(*) FROM gone",
    )
    .await;

    assert_eq!(texts(&events), ["3"]);
    assert_eq!(
        scalar(connection.as_ref(), "SELECT count(*) FROM t").await,
        Value::Int(0)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn select_into_inside_block_falls_back_42601_and_block_survives() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    run_ok(session.as_ref(), "BEGIN").await;

    let (selected, _) = run(session.as_ref(), "SELECT 5 AS n INTO made").await;
    let (committed, _) = run(session.as_ref(), "COMMIT").await;

    assert_eq!(selected.end, RunEnd::Completed);
    assert_eq!(selected.transaction_state, TransactionState::InTransaction);
    assert_eq!(committed.end, RunEnd::Completed);
    assert_eq!(scalar(connection.as_ref(), "SELECT n FROM made").await, Value::Int(5));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn copy_from_stdin_refused_before_send() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), &["CREATE TABLE t (id int)"]).await;
    let session = session(connection.as_ref()).await;

    let (summary, _) = run(session.as_ref(), "COPY t FROM STDIN").await;

    assert!(
        matches!(summary.end, RunEnd::Failed(DriverError::Unsupported { .. })),
        "{:?}",
        summary.end
    );
    run_ok(session.as_ref(), "SELECT 1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn parse_error_leaves_session_idle() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let (summary, _) = run(session.as_ref(), "SELEC 1").await;

    let RunEnd::Failed(DriverError::Server(diagnostics)) = &summary.end else {
        panic!("a syntax error ended {:?}", summary.end);
    };
    assert_eq!(diagnostics.sqlstate(), Some("42601"));
    assert_eq!(diagnostics.position, Some(1));
    assert_eq!(summary.transaction_state, TransactionState::Idle);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_cursor_error_points_into_the_users_own_statement() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let (summary, _) = run(session.as_ref(), "SELECT nope FROM pg_class").await;

    let RunEnd::Failed(DriverError::Server(diagnostics)) = &summary.end else {
        panic!("a missing column ended {:?}", summary.end);
    };
    assert_eq!(diagnostics.sqlstate(), Some("42703"));
    assert_eq!(
        diagnostics.position,
        Some(8),
        "the DECLARE prefix leaked into the position"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_error_in_a_later_statement_counts_from_the_start_of_the_script() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    let script = "SELECT 'é';\nSELECT nope FROM pg_class";

    let (summary, _) = run(session.as_ref(), script).await;

    let RunEnd::Failed(DriverError::Server(diagnostics)) = &summary.end else {
        panic!("a missing column ended {:?}", summary.end);
    };
    assert_eq!(diagnostics.sqlstate(), Some("42703"));
    let position = usize::try_from(diagnostics.position.expect("a position")).expect("a small position");
    assert_eq!(script.chars().skip(position - 1).take(4).collect::<String>(), "nope");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn call_procedure_with_commit_probes_status() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE log (n int)",
            "CREATE PROCEDURE p() LANGUAGE plpgsql AS $$ \
             BEGIN INSERT INTO log VALUES (1); COMMIT; INSERT INTO log VALUES (2); END $$",
        ],
    )
    .await;
    let session = session(connection.as_ref()).await;

    let (summary, _) = run(session.as_ref(), "CALL p()").await;

    assert_eq!(summary.end, RunEnd::Completed);
    assert_eq!(summary.transaction_state, TransactionState::Idle);
    assert_eq!(
        scalar(connection.as_ref(), "SELECT count(*) FROM log").await,
        Value::Int(2)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn do_block_commit_probes_status() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let (summary, _) = run(
        session.as_ref(),
        "DO $$ BEGIN CREATE TABLE made_in_do (n int); COMMIT; END $$",
    )
    .await;

    assert_eq!(summary.end, RunEnd::Completed);
    assert_eq!(summary.transaction_state, TransactionState::Idle);
    assert_eq!(
        scalar(connection.as_ref(), "SELECT count(*) FROM made_in_do").await,
        Value::Int(0)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn commit_and_chain_stays_in_transaction() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    run_ok(session.as_ref(), "BEGIN").await;

    let (chained, _) = run(session.as_ref(), "COMMIT AND CHAIN").await;
    let (rolled_back, _) = run(session.as_ref(), "ROLLBACK").await;

    assert_eq!(chained.transaction_state, TransactionState::InTransaction);
    assert_eq!(rolled_back.transaction_state, TransactionState::Idle);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn savepoint_probe_25p01_idle_25p02_failed() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    run_ok(session.as_ref(), "BEGIN").await;

    let (failed, _) = run(session.as_ref(), "SELECT 1 / 0").await;
    let (refused, _) = run(session.as_ref(), "SELECT 1").await;
    let state = session.transaction_state(within(CALL)).await;
    let (ended, _) = run(session.as_ref(), "ROLLBACK").await;

    assert!(matches!(failed.end, RunEnd::Failed(_)));
    assert_eq!(failed.transaction_state, TransactionState::Failed);
    assert!(
        matches!(&refused.end, RunEnd::Failed(DriverError::Server(d)) if d.sqlstate() == Some("25P02")),
        "{:?}",
        refused.end
    );
    assert_eq!(state, Ok(TransactionState::Failed));
    assert_eq!(ended.transaction_state, TransactionState::Idle);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn slow_sink_receives_all_rows_in_order() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    let events = Events::default();

    let summary = session
        .run(
            tablepro_core::UserSql::new("SELECT generate_series(1, 1000)"),
            RunOptions::new(CancellationToken::new()),
            Box::new(EventSink::new(&events).slow(Duration::from_millis(5))),
        )
        .await
        .expect("the run");

    assert_eq!(summary.end, RunEnd::Completed);
    let expected: Vec<String> = (1..=1000).map(|n| n.to_string()).collect();
    assert_eq!(texts(&events), expected);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn consumer_gone_cancels_and_session_ready() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    let events = Events::default();

    let summary = session
        .run(
            tablepro_core::UserSql::new("SELECT g FROM generate_series(1, 100000) g; SELECT 2"),
            RunOptions::new(CancellationToken::new()),
            Box::new(EventSink::new(&events).gone_after(1)),
        )
        .await
        .expect("the run");

    assert_eq!(summary.end, RunEnd::Cancelled);
    assert_eq!(session.state(), EditorSessionState::Ready);
    assert_eq!(summary.transaction_state, TransactionState::Idle);
    run_ok(session.as_ref(), "SELECT 1").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn notices_reach_the_sink() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let events = run_ok(session.as_ref(), "DO $$ BEGIN RAISE NOTICE 'hello there'; END $$").await;

    assert!(
        events
            .all()
            .iter()
            .any(|event| matches!(event, ResultEvent::Notice(notice) if notice.message == "hello there")),
        "{:?}",
        events.all()
    );
}

fn notices(events: &Events) -> Vec<String> {
    events
        .all()
        .into_iter()
        .filter_map(|event| match event {
            ResultEvent::Notice(notice) => Some(notice.message),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn notices_past_the_run_limit_end_in_one_limit_event_and_the_next_run_starts_afresh() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let flood = run_ok(
        session.as_ref(),
        "DO $$ BEGIN FOR i IN 1..10005 LOOP RAISE NOTICE 'row %', i; END LOOP; END $$",
    )
    .await;
    let next = run_ok(session.as_ref(), "DO $$ BEGIN RAISE NOTICE 'after'; END $$").await;

    let all = flood.all();
    let is_limit = |event: &ResultEvent| matches!(event, ResultEvent::NoticeLimitReached { .. });
    let limit = all.iter().position(is_limit).expect("the limit event");
    assert_eq!(all[limit], ResultEvent::NoticeLimitReached { retained: 10_000 });
    assert_eq!(all.iter().filter(|event| is_limit(event)).count(), 1);
    assert!(
        !all[limit..].iter().any(|event| matches!(event, ResultEvent::Notice(_))),
        "a notice came after the limit"
    );
    assert_eq!(notices(&flood).len(), 10_000);
    assert_eq!(notices(&flood).last().map(String::as_str), Some("row 10000"));
    assert_eq!(notices(&next), ["after"]);
    assert!(!next.all().iter().any(is_limit));
}

/// A parse-time warning arrives on the cursor's DECLARE, not on the FETCH.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_row_limited_select_keeps_the_warning_its_declare_raised() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    run_ok(session.as_ref(), "SET standard_conforming_strings = off").await;

    let events = run_ok(session.as_ref(), "SELECT 'a\\\\b' AS x").await;

    let all = events.all();
    let warning = all
        .iter()
        .position(|event| matches!(event, ResultEvent::Notice(notice) if notice.message.starts_with("nonstandard use of \\\\")))
        .unwrap_or_else(|| panic!("no warning: {all:?}"));
    let started = all
        .iter()
        .position(|event| matches!(event, ResultEvent::ResultSetStarted { .. }))
        .expect("the result");
    assert!(warning < started, "{all:?}");
    assert_eq!(notices(&events).len(), 1, "{all:?}");
    assert_eq!(texts(&events), ["a\\b"]);
}

/// SELECT INTO cannot be a cursor, so it goes again as a plain statement,
/// which raises its warning a second time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_statement_that_falls_back_from_the_cursor_reports_its_warning_once() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    run_ok(session.as_ref(), "SET standard_conforming_strings = off").await;

    let events = run_ok(session.as_ref(), "SELECT 'a\\\\b' AS x INTO copied").await;

    assert_eq!(notices(&events).len(), 1, "{:?}", events.all());
}

/// A deferred constraint trigger fires at the COMMIT that ends the
/// cursor's own transaction, for the statement that wrote the row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_notice_raised_at_the_cursors_commit_reaches_the_sink() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(
        connection.as_ref(),
        &[
            "CREATE TABLE checked (id int)",
            "CREATE FUNCTION check_row() RETURNS trigger LANGUAGE plpgsql AS \
             $$ BEGIN RAISE NOTICE 'checked %', NEW.id; RETURN NULL; END $$",
            "CREATE CONSTRAINT TRIGGER check_at_commit AFTER INSERT ON checked \
             DEFERRABLE INITIALLY DEFERRED FOR EACH ROW EXECUTE FUNCTION check_row()",
            "CREATE FUNCTION add_row(n int) RETURNS int LANGUAGE sql AS \
             $$ INSERT INTO checked VALUES (n) RETURNING id $$",
        ],
    )
    .await;
    let session = session(connection.as_ref()).await;

    let events = run_ok(session.as_ref(), "SELECT add_row(7)").await;

    assert_eq!(texts(&events), ["7"]);
    assert_eq!(notices(&events), ["checked 7"], "{:?}", events.all());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn standard_conforming_strings_off_splits_with_backslash_escapes() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let events = run_ok(
        session.as_ref(),
        "SET standard_conforming_strings = off; SELECT 'a\\';b' AS quoted",
    )
    .await;

    assert_eq!(texts(&events), ["a';b"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn editor_deadline_times_out_with_the_server_acknowledging() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    let options = RunOptions::new(CancellationToken::new()).with_deadline(Some(Duration::from_secs(1)));

    let (summary, _) = run_with(session.as_ref(), "SELECT pg_sleep(60)", options).await;

    assert_eq!(summary.end, RunEnd::TimedOut { server_cancelled: true });
    assert!(summary.elapsed < Duration::from_secs(3), "{:?}", summary.elapsed);
    assert_eq!(session.state(), EditorSessionState::Ready);
    run_ok(session.as_ref(), "SELECT 1").await;
}

/// A tab moved to another database: the server lists it, and a session
/// opened there runs in it, since a connection never leaves the database
/// it opened in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_session_opened_in_another_database_runs_there() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;

    let databases = connection.list_databases(within(CALL)).await.expect("the databases");
    let own = databases
        .iter()
        .find(|database| database.is_default)
        .expect("the connection's database");
    assert!(!own.is_system, "{own:?}");
    let postgres = databases
        .iter()
        .find(|database| database.name == "postgres")
        .expect("postgres");
    assert!(postgres.is_system, "{postgres:?}");
    assert!(
        databases.iter().all(|database| database.name != "template0"),
        "{databases:?}"
    );

    let options = tablepro_core::EditorSessionOptions {
        statement_timeout: None,
        database: Some("postgres".to_owned()),
    };
    let elsewhere = connection
        .open_editor_session(options, CancellationToken::new())
        .await
        .expect("a session in postgres");
    let (_, events) = run(elsewhere.as_ref(), "SELECT current_database()").await;
    assert_eq!(texts(&events), ["postgres"]);
    assert_eq!(elsewhere.database().as_deref(), Some("postgres"));
    let moved = elsewhere.use_database("tablepro", within(CALL)).await;
    assert!(
        matches!(moved, Err(tablepro_core::DriverError::Unsupported { .. })),
        "a live session moved: {moved:?}"
    );
    elsewhere.close().await;
}

const TRACED_TABLES: &[&str] = &[
    "CREATE TYPE mood AS ENUM ('sad', 'happy')",
    "CREATE TABLE t (id int PRIMARY KEY, a text, b int, feeling mood)",
    "INSERT INTO t VALUES (1, 'x', 2, 'happy')",
    "CREATE TABLE u (id int PRIMARY KEY, t_id int, c text)",
    "CREATE VIEW v AS SELECT id, a FROM t",
    "CREATE SCHEMA other",
    "CREATE TABLE other.w (id int PRIMARY KEY, label text)",
    "CREATE TABLE \"MixedCase\" (\"Id\" int PRIMARY KEY)",
];

fn origins(events: &Events) -> Vec<Option<ColumnOrigin>> {
    events
        .all()
        .into_iter()
        .find_map(|event| match event {
            ResultEvent::ResultSetStarted { columns } => {
                Some(columns.iter().map(|column| column.origin.clone()).collect())
            }
            _ => None,
        })
        .expect("a result set")
}

fn origin(schema: &str, table: &str, column: &str) -> Option<ColumnOrigin> {
    Some(ColumnOrigin::new(TableRef::new(Some(schema.to_owned()), table), column))
}

fn of_t(columns: &[&str]) -> Vec<Option<ColumnOrigin>> {
    columns.iter().map(|column| origin("public", "t", column)).collect()
}

// The lookup projects built-in types only, so the enum column makes tokio-postgres prepare nothing under a name.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_whole_table_traces_every_column_and_prepares_nothing() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), TRACED_TABLES).await;
    let session = session(connection.as_ref()).await;

    let (summary, whole) = run(session.as_ref(), "SELECT * FROM t").await;
    let prepared = run_ok(session.as_ref(), "SELECT name FROM pg_prepared_statements").await;

    assert_eq!(summary.end, RunEnd::Completed);
    assert_eq!(summary.transaction_state, TransactionState::Idle);
    assert_eq!(origins(&whole), of_t(&["id", "a", "b", "feeling"]));
    assert_eq!(texts(&whole), ["1", "x", "2", "happy"]);
    assert!(prepared.rows().is_empty(), "{:?}", prepared.rows());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_renamed_column_traces_to_the_column_it_reads() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), TRACED_TABLES).await;
    let session = session(connection.as_ref()).await;

    let renamed = run_ok(session.as_ref(), "SELECT a AS x, id, b + 1 AS bumped, 'k' AS k FROM t").await;
    let swapped = run_ok(session.as_ref(), "SELECT id AS a, a AS id FROM t").await;
    let qualified = run_ok(session.as_ref(), "SELECT t.b, public.t.id FROM public.t").await;

    assert_eq!(
        origins(&renamed),
        vec![origin("public", "t", "a"), origin("public", "t", "id"), None, None]
    );
    assert_eq!(origins(&swapped), of_t(&["id", "a"]));
    assert_eq!(origins(&qualified), of_t(&["b", "id"]));
}

// A join is refused by the statement's shape before any lookup, so its columns carry no origin either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn views_temporary_tables_joins_and_catalogs_are_not_traced() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), TRACED_TABLES).await;
    let session = session(connection.as_ref()).await;
    run_ok(session.as_ref(), "CREATE TEMP TABLE scratch (id int PRIMARY KEY)").await;

    let view = run_ok(session.as_ref(), "SELECT * FROM v").await;
    let temporary = run_ok(session.as_ref(), "SELECT * FROM scratch").await;
    let joined = run_ok(session.as_ref(), "SELECT t.id, u.c FROM t JOIN u ON u.t_id = t.id").await;
    let catalog = run_ok(
        session.as_ref(),
        "SELECT oid, relname FROM pg_catalog.pg_class WHERE relname = 'pg_class'",
    )
    .await;
    run_ok(session.as_ref(), "CREATE TEMP TABLE t (id int PRIMARY KEY)").await;
    let shadowed = run_ok(session.as_ref(), "SELECT * FROM t").await;

    assert_eq!(origins(&view), vec![None, None]);
    assert_eq!(origins(&temporary), vec![None]);
    assert_eq!(origins(&joined), vec![None, None]);
    assert_eq!(origins(&catalog), vec![None, None]);
    assert_eq!(origins(&shadowed), vec![None]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_table_in_another_schema_traces_qualified() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), TRACED_TABLES).await;
    let session = session(connection.as_ref()).await;

    let named = run_ok(session.as_ref(), "SELECT * FROM other.w").await;
    let mixed = run_ok(session.as_ref(), "SELECT * FROM \"MixedCase\"").await;
    run_ok(session.as_ref(), "SET search_path TO other, public").await;
    let found = run_ok(session.as_ref(), "SELECT label FROM w").await;

    assert_eq!(
        origins(&named),
        vec![origin("other", "w", "id"), origin("other", "w", "label")]
    );
    assert_eq!(origins(&mixed), vec![origin("public", "MixedCase", "Id")]);
    assert_eq!(origins(&found), vec![origin("other", "w", "label")]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_select_inside_the_users_transaction_is_not_traced() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    setup(connection.as_ref(), TRACED_TABLES).await;
    let session = session(connection.as_ref()).await;

    let (summary, events) = run(session.as_ref(), "BEGIN; SELECT * FROM t").await;

    assert_eq!(summary.end, RunEnd::Completed);
    assert_eq!(summary.transaction_state, TransactionState::InTransaction);
    assert_eq!(origins(&events), vec![None; 4]);
    run_ok(session.as_ref(), "ROLLBACK").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_read_only_connection_traces_its_reads() {
    let fixture = start().await;
    setup(connect(&fixture, false).await.as_ref(), TRACED_TABLES).await;
    let reader = connect(&fixture, true).await;
    let session = session(reader.as_ref()).await;

    let (summary, events) = run(session.as_ref(), "SELECT id, a FROM t").await;

    assert_eq!(summary.end, RunEnd::Completed);
    assert_eq!(summary.transaction_state, TransactionState::Idle);
    assert_eq!(origins(&events), of_t(&["id", "a"]));
}

// A role that cannot read pg_locks fails the lookup inside the driver's own transaction.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_failed_lookup_leaves_the_rows_and_the_session_as_they_were() {
    let fixture = start().await;
    let admin = connect(&fixture, false).await;
    setup(admin.as_ref(), TRACED_TABLES).await;
    let granting = session(admin.as_ref()).await;
    run_ok(
        granting.as_ref(),
        "CREATE ROLE reader LOGIN PASSWORD 'reader'; GRANT SELECT ON t TO reader; \
         REVOKE SELECT ON pg_catalog.pg_locks FROM PUBLIC",
    )
    .await;
    let liveness = test_liveness();
    let reader = connect_with(options_over(
        direct(fixture.host(), fixture.port(), &liveness),
        Credentials::Password {
            username: "reader".to_owned(),
            password: SecretString::from("reader".to_owned()),
        },
        fixture.database(),
        TlsConfig::disabled(),
        WorkspaceSettings::workspace(false),
        liveness,
    ))
    .await;
    let session = session(reader.as_ref()).await;

    let (denied, _) = run(session.as_ref(), "SELECT 1 FROM pg_catalog.pg_locks").await;
    let (summary, events) = run(session.as_ref(), "SELECT id, a FROM t").await;
    let after = run_ok(session.as_ref(), "SELECT 1").await;

    assert!(matches!(denied.end, RunEnd::Failed(_)), "{:?}", denied.end);
    assert_eq!(summary.end, RunEnd::Completed);
    assert_eq!(summary.transaction_state, TransactionState::Idle);
    assert_eq!(origins(&events), vec![None, None]);
    assert_eq!(texts(&events), ["1", "x"]);
    assert_eq!(texts(&after), ["1"]);
}
