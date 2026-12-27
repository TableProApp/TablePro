use std::time::Duration;

use tablepro_core::statement::{BoundParam, ParamType, StatementBuilder};
use tablepro_core::{
    ConnectTarget, DriverError, EditorSession, EditorSessionState, LivenessPolicy, OracleRole, ResultEvent, RowLimit,
    RunEnd, RunOptions, ServerCode, TlsConfig, TransactionState, Truncation, UnsupportedFeature, Value,
    WorkspaceSettings,
};
use tablepro_test_fixtures::FixtureCredentials;
use tokio_util::sync::CancellationToken;

use crate::support::{
    CALL, Events, connect, dial, fixture_options, fixture_options_as, run, run_ok, run_with, scalar, session, start,
    within,
};

fn notices(events: &Events) -> Vec<(String, String)> {
    events
        .all()
        .into_iter()
        .filter_map(|event| match event {
            ResultEvent::Notice(notice) => Some((notice.severity, notice.message)),
            _ => None,
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_statement_is_saved_as_it_ends_unless_a_transaction_was_opened() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    let count = "SELECT COUNT(*) FROM saved";

    run_ok(session.as_ref(), "CREATE TABLE saved (id NUMBER(5))").await;
    let (plain, _) = run(session.as_ref(), "INSERT INTO saved VALUES (1)").await;
    assert_eq!(plain.transaction_state, TransactionState::Idle);
    assert_eq!(
        scalar(connection.as_ref(), count).await,
        Value::Decimal("1".parse().expect("a number"))
    );

    let (opened, _) = run(session.as_ref(), "SAVEPOINT here; INSERT INTO saved VALUES (2)").await;
    assert_eq!(opened.transaction_state, TransactionState::InTransaction);
    assert_eq!(
        scalar(connection.as_ref(), count).await,
        Value::Decimal("1".parse().expect("a number"))
    );

    let (failed, _) = run(session.as_ref(), "INSERT INTO saved VALUES ('x')").await;
    assert!(!failed.succeeded());
    assert_eq!(failed.transaction_state, TransactionState::InTransaction);

    let (closed, _) = run(session.as_ref(), "COMMIT").await;
    assert_eq!(closed.transaction_state, TransactionState::Idle);
    assert_eq!(
        scalar(connection.as_ref(), count).await,
        Value::Decimal("2".parse().expect("a number"))
    );

    run_ok(
        session.as_ref(),
        "SET TRANSACTION READ WRITE; DELETE FROM saved; ROLLBACK",
    )
    .await;
    assert_eq!(
        scalar(connection.as_ref(), count).await,
        Value::Decimal("2".parse().expect("a number"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn rows_locked_outside_a_transaction_are_let_go() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let (first, second) = (session(connection.as_ref()).await, session(connection.as_ref()).await);
    run_ok(
        first.as_ref(),
        "CREATE TABLE locked (id NUMBER(5)); INSERT INTO locked VALUES (1)",
    )
    .await;

    let (locked, events) = run(first.as_ref(), "SELECT id FROM locked FOR UPDATE").await;
    assert_eq!(locked.transaction_state, TransactionState::Idle);
    assert_eq!(events.rows(), vec![vec![Value::Int(1)]]);

    run_ok(second.as_ref(), "SELECT id FROM locked FOR UPDATE NOWAIT").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_script_stops_at_its_first_error_and_places_it() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    let script = "SELECT 'é' FROM dual;\nSELECT nope FROM dual;\nSELECT 3 FROM dual";

    let (summary, events) = run(session.as_ref(), script).await;

    let RunEnd::Failed(DriverError::Server(diagnostics)) = summary.end else {
        unreachable!("{summary:?}");
    };
    assert_eq!(diagnostics.code, Some(ServerCode::Oracle { number: 904 }));
    let at = script.find("nope").map(|byte| script[..byte].chars().count() + 1);
    assert_eq!(diagnostics.position.map(|position| position as usize), at);
    assert_eq!(events.rows(), vec![vec![Value::Text("é".to_owned())]]);

    let labelled = "SELECT 1 FROM dual;\n/* é */ <<outer>> BEGIN nope; END;\n/";
    let (summary, _) = run(session.as_ref(), labelled).await;
    let RunEnd::Failed(DriverError::Server(diagnostics)) = summary.end else {
        unreachable!("{summary:?}");
    };
    assert_eq!(diagnostics.code, Some(ServerCode::Oracle { number: 6550 }));
    let at = labelled.find("nope").map(|byte| labelled[..byte].chars().count() + 1);
    assert_eq!(diagnostics.position.map(|position| position as usize), at);
    run_ok(session.as_ref(), "<<outer>> BEGIN NULL; END outer;\n/").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn printed_lines_and_compile_errors_arrive_as_notices() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let printed = run_ok(
        session.as_ref(),
        "BEGIN\n  DBMS_OUTPUT.PUT_LINE('one');\n  DBMS_OUTPUT.PUT_LINE('');\n  DBMS_OUTPUT.PUT_LINE('Grüße 東京');\nEND;\n/",
    )
    .await;
    assert_eq!(
        notices(&printed),
        [("NOTICE".to_owned(), "one\n\nGrüße 東京".to_owned())]
    );

    let long = run_ok(
        session.as_ref(),
        "BEGIN DBMS_OUTPUT.PUT_LINE(RPAD('x', 32000, 'x')); DBMS_OUTPUT.PUT_LINE(''); DBMS_OUTPUT.PUT_LINE('tail'); END;\n/",
    )
    .await;
    let long: Vec<String> = notices(&long).into_iter().map(|(_, message)| message).collect();
    assert_eq!(long.join("\n"), format!("{}\n\ntail", "x".repeat(32_000)));

    // Four bytes a character, and the longest line there is.
    for (sign, count) in [("😀", 8_000), ("x", 32_767)] {
        let sql = format!(
            "DECLARE t VARCHAR2(32767); BEGIN FOR i IN 1..{count} LOOP t := t || '{sign}'; END LOOP; \
             DBMS_OUTPUT.PUT_LINE(t); END;\n/"
        );
        let printed = run_ok(session.as_ref(), &sql).await;
        assert_eq!(notices(&printed), [("NOTICE".to_owned(), sign.repeat(count))]);
    }

    let flooded = run_ok(
        session.as_ref(),
        "BEGIN FOR i IN 1..10005 LOOP DBMS_OUTPUT.PUT_LINE(i); END LOOP; END;\n/",
    )
    .await;
    let lines: Vec<String> = notices(&flooded)
        .iter()
        .flat_map(|(_, message)| message.lines().map(str::to_owned).collect::<Vec<_>>())
        .collect();
    assert_eq!((lines.len(), lines.last().map(String::as_str)), (10_000, Some("10000")));
    assert!(
        flooded
            .all()
            .iter()
            .any(|event| matches!(event, ResultEvent::NoticeLimitReached { retained: 10_000 }))
    );

    let broken = run_ok(
        session.as_ref(),
        "CREATE OR REPLACE PROCEDURE broken IS\nBEGIN\n  nowhere();\nEND;\n/",
    )
    .await;
    let errors = notices(&broken);
    assert!(
        errors.iter().any(|(_, message)| message.contains("NOWHERE")),
        "{errors:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_row_limit_keeps_the_first_rows_and_says_more_were_left() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    let limited = RunOptions::new(CancellationToken::new()).with_row_limit(RowLimit::new(250).expect("a limit"));

    let (_, events) = run_with(
        session.as_ref(),
        "SELECT LEVEL FROM dual CONNECT BY LEVEL <= 100000",
        limited,
    )
    .await;

    assert_eq!(events.rows().len(), 250);
    assert!(
        matches!(
            events.finished().as_slice(),
            [ResultEvent::ResultSetFinished { retained: 250, truncation, .. }] if *truncation != Truncation::Complete
        ),
        "{:?}",
        events.finished()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_schema_change_of_the_session_lasts_across_runs() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    run_ok(session.as_ref(), "ALTER SESSION SET CURRENT_SCHEMA = SYS").await;
    let seen = run_ok(
        session.as_ref(),
        "SELECT SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') FROM dual",
    )
    .await;

    assert_eq!(seen.rows(), vec![vec![Value::Text("SYS".to_owned())]]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_bind_variable_is_refused_and_the_session_stays() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let (summary, _) = run(session.as_ref(), "SELECT :who FROM dual").await;

    assert!(
        matches!(
            summary.end,
            RunEnd::Failed(DriverError::Unsupported {
                feature: UnsupportedFeature::EditorCommand { .. }
            })
        ),
        "{summary:?}"
    );
    assert_eq!(session.state(), EditorSessionState::Ready);
    run_ok(session.as_ref(), "SELECT 1 FROM dual").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_stopped_statement_keeps_the_session_and_its_transaction() {
    let fixture = start().await;
    // Long enough for a server that looks for a break every 3 seconds while a session waits for a lock.
    let mut options = fixture_options(&fixture, TlsConfig::disabled(), WorkspaceSettings::workspace(false));
    options.liveness.cancel_grace = LivenessPolicy::DESKTOP.cancel_grace;
    let connection = dial(options).await.expect("a connection");
    let (session, other) = (session(connection.as_ref()).await, session(connection.as_ref()).await);
    run_ok(
        other.as_ref(),
        "CREATE TABLE held (id NUMBER(5)); INSERT INTO held VALUES (1); \
         SAVEPOINT here; SELECT id FROM held FOR UPDATE",
    )
    .await;
    run_ok(
        session.as_ref(),
        "CREATE TABLE kept (id NUMBER(5)); SAVEPOINT here; INSERT INTO kept VALUES (1)",
    )
    .await;

    for sql in [
        "SELECT COUNT(*) FROM all_objects a, all_objects b, all_objects c",
        "BEGIN LOOP NULL; END LOOP; END;",
        "DELETE FROM held",
        "DELETE FROM held",
        "DELETE FROM held",
    ] {
        let cancel = CancellationToken::new();
        let stopping = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(700)).await;
            stopping.cancel();
        });
        let (stopped, _) = run_with(session.as_ref(), sql, RunOptions::new(cancel)).await;
        assert_eq!(stopped.end, RunEnd::Cancelled, "{sql}");
        assert!(stopped.elapsed < Duration::from_secs(9), "{sql}: {:?}", stopped.elapsed);
        assert_eq!(stopped.transaction_state, TransactionState::InTransaction, "{sql}");
    }

    run_ok(session.as_ref(), "COMMIT").await;
    let kept = run_ok(session.as_ref(), "SELECT id FROM kept").await;
    assert_eq!(kept.rows(), vec![vec![Value::Int(1)]]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_table_function_a_cte_and_xml_run_in_the_editor() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let cte = run_ok(
        session.as_ref(),
        "WITH n (v) AS (SELECT 1 FROM dual UNION ALL SELECT v + 1 FROM n WHERE v < 3) SELECT SUM(v) AS total FROM n",
    )
    .await;
    assert_eq!(cte.rows().len(), 1);

    let xml = run_ok(session.as_ref(), "SELECT 1 AS id, XMLTYPE('<a>1</a>') AS doc FROM dual").await;
    assert_eq!(
        xml.rows()
            .first()
            .and_then(|row| row.get(1))
            .map(crate::support::text)
            .as_deref(),
        Some("<a>1</a>")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_object_beside_a_large_value_is_read() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    run_ok(
        session.as_ref(),
        "CREATE TYPE \"Spot\" AS OBJECT (x NUMBER, y NUMBER);\n/\n\
         CREATE TYPE tags AS VARRAY(3) OF VARCHAR2(10);\n/\n\
         CREATE TABLE places (id NUMBER, spot \"Spot\", labels tags, note CLOB, photo BLOB);\n\
         INSERT INTO places VALUES (1, \"Spot\"(1, 2), tags('a', 'b'), 'here', HEXTORAW('00ff'));",
    )
    .await;

    let shown = run_ok(session.as_ref(), "SELECT * FROM places").await.rows();
    let browsed = crate::support::rows(connection.as_ref(), "SELECT spot, labels, note FROM places").await;
    let none = run_ok(session.as_ref(), "SELECT spot, note FROM places WHERE id = 2")
        .await
        .rows();

    assert_eq!(shown.len(), 1);
    assert_eq!(crate::support::text(&shown[0][3]), "here");
    assert!(!shown[0][1].is_null() && !shown[0][2].is_null(), "{shown:?}");
    assert_eq!(crate::support::text(&browsed[0][2]), "here");
    assert!(none.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_document_is_read_beside_an_object_and_under_a_with() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let making = session(connection.as_ref()).await;
    run_ok(
        making.as_ref(),
        "CREATE TYPE spot_t AS OBJECT (x NUMBER);\n/\n\
         CREATE TABLE placed (a NUMBER(5), b NUMBER(5), spot spot_t, PRIMARY KEY (a, b));\n\
         INSERT INTO placed SELECT TRUNC(LEVEL / 3), MOD(LEVEL, 3), spot_t(LEVEL) FROM dual CONNECT BY LEVEL < 9;",
    )
    .await;

    // A session that has not met the type yet.
    let fresh = session(connection.as_ref()).await;
    let beside = run_ok(fresh.as_ref(), "SELECT spot_t(1) p, XMLTYPE('<a/>') x FROM dual")
        .await
        .rows();
    let under = run_ok(
        fresh.as_ref(),
        "WITH src AS (SELECT 1 id FROM dual) SELECT id, XMLTYPE('<b/>') doc FROM src",
    )
    .await
    .rows();

    assert_eq!(crate::support::text(&beside[0][1]), "<a/>");
    assert_eq!(crate::support::text(&under[0][1]), "<b/>");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_query_that_locks_rows_lets_them_go_before_the_next_statement() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    run_ok(
        session.as_ref(),
        "CREATE TABLE lockable (id NUMBER(5)); INSERT INTO lockable VALUES (1)",
    )
    .await;

    // ORA-01453 where the lock's transaction is still open.
    let (summary, _) = run(
        session.as_ref(),
        "SELECT id FROM lockable FOR UPDATE; SET TRANSACTION READ WRITE; ROLLBACK",
    )
    .await;

    assert_eq!(summary.end, RunEnd::Completed);
    assert_eq!(summary.transaction_state, TransactionState::Idle);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_commit_the_server_refuses_leaves_no_transaction_open() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    run_ok(
        session.as_ref(),
        "CREATE TABLE late (id NUMBER(5) CONSTRAINT late_id UNIQUE DEFERRABLE INITIALLY DEFERRED); \
         SAVEPOINT here; INSERT INTO late VALUES (1); INSERT INTO late VALUES (1)",
    )
    .await;

    let (summary, _) = run(session.as_ref(), "COMMIT").await;

    assert!(matches!(summary.end, RunEnd::Failed(_)), "{summary:?}");
    assert_eq!(summary.transaction_state, TransactionState::Idle);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn an_open_quote_fails_the_statement_and_keeps_the_transaction() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    run_ok(
        session.as_ref(),
        "CREATE TABLE pending (id NUMBER(5)); SAVEPOINT here; INSERT INTO pending VALUES (1)",
    )
    .await;

    let (summary, _) = run(session.as_ref(), "SELECT 'oops FROM dual").await;

    assert!(
        matches!(summary.end, RunEnd::Failed(DriverError::Server(_))),
        "{summary:?}"
    );
    assert_eq!(summary.transaction_state, TransactionState::InTransaction);
    run_ok(session.as_ref(), "COMMIT").await;
    let kept = scalar(connection.as_ref(), "SELECT COUNT(*) FROM pending").await;
    assert_eq!(crate::support::text(&kept), "1");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_unit_that_compiles_again_brings_no_old_warning() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;

    let warned = run_ok(
        session.as_ref(),
        "ALTER SESSION SET PLSQL_WARNINGS = 'ENABLE:ALL';\n\
         CREATE OR REPLACE PROCEDURE p IS BEGIN RETURN; NULL; END;\n/\n\
         ALTER SESSION SET PLSQL_WARNINGS = 'DISABLE:ALL';",
    )
    .await;
    let warned = notices(&warned);
    assert!(!warned.is_empty());
    assert!(
        warned
            .iter()
            .all(|(severity, message)| severity == "WARNING" && message.contains("PLW-")),
        "{warned:?}"
    );

    let broken = run_ok(
        session.as_ref(),
        "CREATE OR REPLACE PROCEDURE p IS BEGIN nothing_here; END;\n/",
    )
    .await;
    let fixed = run_ok(session.as_ref(), "CREATE OR REPLACE PROCEDURE p IS BEGIN NULL; END;\n/").await;

    assert!(notices(&broken).len() > 1, "{:?}", notices(&broken));
    assert!(notices(&fixed).is_empty(), "{:?}", notices(&fixed));
}

// As on a server whose administrator took the packages from PUBLIC.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_login_without_the_packages_still_reads_and_lets_go_of_its_locks() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let making = session(connection.as_ref()).await;
    run_ok(
        making.as_ref(),
        "CREATE TYPE spot_t AS OBJECT (x NUMBER);\n/\n\
         CREATE TYPE loose_t AS OBJECT (y NUMBER);\n/\n\
         CREATE TABLE marked (id NUMBER(5), spot spot_t, note CLOB);\n\
         INSERT INTO marked VALUES (1, spot_t(2), 'here');",
    )
    .await;
    // Only who granted it takes it back.
    let sys = FixtureCredentials {
        username: "sys".to_owned(),
        ..fixture.admin_credentials()
    };
    let mut options = fixture_options_as(&fixture, &sys, WorkspaceSettings::workspace(false));
    if let ConnectTarget::Network(target) = &mut options.target {
        target.options.oracle.role = OracleRole::SysDba;
    }
    let admin = dial(options).await.expect("a login as SYSDBA");
    let revoking = session(admin.as_ref()).await;
    run_ok(revoking.as_ref(), "REVOKE EXECUTE ON sys.DBMS_TRANSACTION FROM PUBLIC").await;
    let printed = run_ok(
        making.as_ref(),
        "SAVEPOINT here;\nCREATE TABLE after_it (id NUMBER(5));\nINSERT INTO after_it VALUES (1);\n\
         BEGIN DBMS_OUTPUT.PUT_LINE('hello'); END;\n/",
    )
    .await;
    assert_eq!(notices(&printed), [("NOTICE".to_owned(), "hello".to_owned())]);
    assert_eq!(making.transaction_state(within(CALL)).await, Ok(TransactionState::Idle));
    let kept = scalar(connection.as_ref(), "SELECT COUNT(*) FROM after_it").await;
    assert_eq!(crate::support::text(&kept), "1");
    // 11.2 reads a line this long in a block alone.
    let line = "x".repeat(5_000);
    let printed = run_ok(
        making.as_ref(),
        "BEGIN DBMS_OUTPUT.PUT_LINE(RPAD('x', 5000, 'x')); END;\n/",
    )
    .await;
    assert_eq!(notices(&printed), [("NOTICE".to_owned(), line)]);
    // Private temporary tables came with 18.
    if fixture.version().major() >= 18 {
        private_tables_leave_the_transaction_open(making.as_ref()).await;
        let kept = scalar(connection.as_ref(), "SELECT COUNT(*) FROM after_it").await;
        assert_eq!(crate::support::text(&kept), "1");
    }
    run_ok(
        revoking.as_ref(),
        "REVOKE EXECUTE ON sys.DBMS_SQL FROM PUBLIC; REVOKE EXECUTE ON sys.DBMS_OUTPUT FROM PUBLIC",
    )
    .await;

    let fresh = session(connection.as_ref()).await;
    let read = run_ok(fresh.as_ref(), "SELECT spot, note FROM marked FOR UPDATE").await;

    assert_eq!(crate::support::text(&read.rows()[0][1]), "here");
    // No column has this type, so only the query names it.
    for made in ["loose_t(1)", "sys.odcinumberlist(1, 2)"] {
        let read = run_ok(fresh.as_ref(), &format!("SELECT {made}, TO_CLOB('note') FROM dual")).await;
        assert_eq!(crate::support::text(&read.rows()[0][1]), "note", "{made}");
    }
    assert_eq!(fresh.transaction_state(within(CALL)).await, Ok(TransactionState::Idle));
    // ORA-00054 where the lock is still held.
    run_ok(making.as_ref(), "SELECT id FROM marked FOR UPDATE NOWAIT").await;
}

async fn private_tables_leave_the_transaction_open(session: &dyn EditorSession) {
    run_ok(session, "SAVEPOINT here; INSERT INTO after_it VALUES (2)").await;
    for sql in [
        "CREATE PRIVATE TEMPORARY TABLE ora$ptt_t (id NUMBER) ON COMMIT DROP DEFINITION",
        "INSERT INTO ora$ptt_t VALUES (1)",
        "DROP TABLE ora$ptt_t",
        "CREATE PRIVATE TEMPORARY TABLE ora$ptt_u AS SELECT 1 AS id FROM dual",
        "SELECT id FROM ora$ptt_u",
        "TRUNCATE TABLE ora$ptt_u",
    ] {
        run_ok(session, sql).await;
        assert_eq!(
            session.transaction_state(within(CALL)).await,
            Ok(TransactionState::InTransaction),
            "{sql}"
        );
    }
    run_ok(session, "ROLLBACK").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_value_that_cannot_be_sent_leaves_the_transaction_open() {
    let fixture = start().await;
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    run_ok(
        session.as_ref(),
        "CREATE TABLE pending (id NUMBER); SAVEPOINT here; INSERT INTO pending VALUES (1)",
    )
    .await;
    let too_wide = Value::Decimal("9".repeat(41).parse().expect("a number"));
    let mut insert = StatementBuilder::new();
    insert.push_sql("INSERT INTO pending VALUES (:1)");
    insert.push_bound(BoundParam::new(too_wide, ParamType::Decimal).expect("a parameter"));

    let ended = session
        .control()
        .expect("a session that takes parameters")
        .run_statement(
            insert.finish(),
            RunOptions::new(CancellationToken::new()),
            Box::new(Events::default()),
        )
        .await
        .expect("the session outlives it");

    assert_eq!(
        ended.end,
        RunEnd::Failed(DriverError::Unsupported {
            feature: UnsupportedFeature::NumberWiderThan { digits: 38 }
        })
    );
    assert_eq!(ended.transaction_state, TransactionState::InTransaction);
    run_ok(session.as_ref(), "COMMIT").await;
    let kept = scalar(connection.as_ref(), "SELECT COUNT(*) FROM pending").await;
    assert_eq!(crate::support::text(&kept), "1");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_private_temporary_table_leaves_the_transaction_open() {
    let fixture = start().await;
    // Private temporary tables came with 18.
    if fixture.version().major() < 18 {
        return;
    }
    let connection = connect(&fixture, false).await;
    let session = session(connection.as_ref()).await;
    run_ok(session.as_ref(), "CREATE TABLE kept (id NUMBER(5))").await;

    run_ok(
        session.as_ref(),
        "SAVEPOINT here; INSERT INTO kept VALUES (1); \
         CREATE PRIVATE TEMPORARY TABLE ora$ptt_t (id NUMBER) ON COMMIT DROP DEFINITION; \
         TRUNCATE TABLE ora$ptt_t",
    )
    .await;

    assert_eq!(
        session.transaction_state(within(CALL)).await,
        Ok(TransactionState::InTransaction)
    );
    run_ok(session.as_ref(), "ROLLBACK").await;
    let left = scalar(connection.as_ref(), "SELECT COUNT(*) FROM kept").await;
    assert_eq!(crate::support::text(&left), "0");
}
