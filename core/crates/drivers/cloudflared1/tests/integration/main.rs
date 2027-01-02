//! Cloudflare D1 against a real database.
//!
//! D1 has no local server to run in a container, so these tests reach a
//! real database and are ignored unless `TABLEPRO_D1_*` name one
//! (see docs/drivers/cloudflared1.md). Each makes the tables it needs,
//! named `tablepro-throwaway-...`, and drops them again.

#![expect(
    clippy::expect_used,
    reason = "a setup helper fails a test the way the test functions themselves do"
)]

mod reads;
mod support;
mod writes;

use std::time::Duration;

use tablepro_core::{DatabaseDriver, DriverError, ErrorCategory, RowLimit, RunEnd, RunOptions, Value};
use tablepro_driver_cloudflared1::CloudflareD1Driver;
use tokio_util::sync::CancellationToken;

use support::{CALL, Live, close, connect, live, rows, run, run_with, session, statement, within};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Cloudflare D1 credentials in TABLEPRO_D1_*"]
async fn a_wrong_token_and_a_wrong_database_say_which_it_is() {
    let Some(live) = live() else {
        return;
    };
    let refused = async |live: Live| {
        CloudflareD1Driver
            .connect(live.options(false), CancellationToken::new())
            .await
            .err()
            .expect("the connect was accepted")
    };

    let error = refused(live.with_token("not-a-token")).await;
    assert_eq!(error.category(), ErrorCategory::Authentication, "{error:?}");

    let error = refused(live.with_database("tablepro-throwaway-by-name")).await;
    let DriverError::Server(diagnostics) = &error else {
        panic!("{error:?}");
    };
    assert!(diagnostics.hint.is_some(), "{diagnostics:?}");

    let error = refused(live.with_database("00000000-0000-4000-8000-000000000000")).await;
    assert!(
        matches!(&error, DriverError::Server(diagnostics) if diagnostics.message.contains("could not be found")),
        "{error:?}"
    );
}

/// D1 sends no session, so a script runs up to the statement that fails.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Cloudflare D1 credentials in TABLEPRO_D1_*"]
async fn a_script_keeps_what_ran_before_the_statement_that_failed() {
    let Some(live) = live() else {
        return;
    };
    let connection = connect(&live, false).await;
    let session = session(connection.as_ref()).await;

    let (summary, _) = run(
        session.as_ref(),
        "DROP TABLE IF EXISTS \"tablepro-throwaway-script\";\n\
         CREATE TABLE \"tablepro-throwaway-script\" (id INTEGER PRIMARY KEY, note TEXT); -- a ; in a comment\n\
         INSERT INTO \"tablepro-throwaway-script\" VALUES (1, 'a;b');\n\
         INSERT INTO nope VALUES (1);\n\
         INSERT INTO \"tablepro-throwaway-script\" VALUES (2, 'never');",
    )
    .await;
    let RunEnd::Failed(DriverError::Server(diagnostics)) = &summary.end else {
        panic!("{summary:?}");
    };
    assert_eq!(diagnostics.message, "no such table: nope");

    let (summary, events) = run(session.as_ref(), "SELECT id, note FROM \"tablepro-throwaway-script\"").await;
    assert!(summary.succeeded(), "{summary:?}");
    assert_eq!(events.rows(), vec![vec![Value::Int(1), Value::Text("a;b".to_owned())]]);

    let (summary, _) = run(session.as_ref(), "DROP TABLE \"tablepro-throwaway-script\"").await;
    assert!(summary.succeeded(), "{summary:?}");
    close(connection).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Cloudflare D1 credentials in TABLEPRO_D1_*"]
async fn a_read_only_connection_reads_and_refuses_a_write() {
    let Some(live) = live() else {
        return;
    };
    let connection = connect(&live, true).await;
    let session = session(connection.as_ref()).await;

    let (summary, events) = run(session.as_ref(), "SELECT 'read'").await;
    assert!(summary.succeeded(), "{summary:?}");
    assert_eq!(events.rows(), vec![vec![Value::Text("read".to_owned())]]);

    for write in [
        "CREATE TABLE \"tablepro-throwaway-refused\" (id INTEGER)",
        "WITH x AS (SELECT 1) INSERT INTO \"tablepro-throwaway-refused\" SELECT * FROM x",
        "/* SELECT */ DROP TABLE \"tablepro-throwaway-refused\"",
    ] {
        let (summary, _) = run(session.as_ref(), write).await;
        assert!(
            matches!(summary.end, RunEnd::Failed(DriverError::ReadOnly(_))),
            "{write}: {summary:?}"
        );
    }
    let made = rows(
        connection.as_ref(),
        "SELECT count(*) FROM sqlite_schema WHERE name = 'tablepro-throwaway-refused'",
    )
    .await;
    assert_eq!(made, vec![vec![Value::Int(0)]]);
    close(connection).await;
}

/// D1 has no cancel, so a statement past its time is dropped and the
/// connection stays usable.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Cloudflare D1 credentials in TABLEPRO_D1_*"]
async fn a_statement_past_its_time_ends_and_leaves_the_connection_usable() {
    let Some(live) = live() else {
        return;
    };
    let connection = connect(&live, false).await;
    let slow = "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 6000000) \
                SELECT count(*) FROM c";

    let outcome = connection
        .query_bound(
            &statement(slow),
            RowLimit::EDITOR_DEFAULT,
            within(Duration::from_millis(300)),
        )
        .await;
    assert!(matches!(outcome, Err(DriverError::Timeout { .. })), "{outcome:?}");

    let session = session(connection.as_ref()).await;
    let limited = RunOptions::new(CancellationToken::new()).with_deadline(Some(Duration::from_millis(300)));
    let (summary, _) = run_with(session.as_ref(), slow, limited).await;
    assert_eq!(
        summary.end,
        RunEnd::TimedOut {
            server_cancelled: false
        }
    );

    // D1 answers "overloaded" until the work of the last ten seconds is light again.
    let patience = std::time::Instant::now() + Duration::from_secs(40);
    let answer = loop {
        let answer = connection
            .query_bound(&statement("SELECT 1"), RowLimit::EDITOR_DEFAULT, within(CALL))
            .await;
        match &answer {
            Err(DriverError::Server(refusal))
                if refusal.message.contains("overloaded") && std::time::Instant::now() < patience =>
            {
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
            _ => break answer,
        }
    };
    assert_eq!(
        answer.expect("the connection still reads").rows,
        vec![vec![Value::Int(1)]]
    );
    close(connection).await;
}
