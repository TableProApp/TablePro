use std::time::{Duration, Instant};

use tablepro_ffi::{
    CancelToken, CoreError, EngineParameter, EngineSession, EngineValue, EngineValueKind, RunEvent, RunOutcome,
    RunSettings, TransactionStateTag, TruncationTag,
};

use crate::support::{Ended, cell, connect, ended, quiet, run, run_with, start, text, untyped};

const COUNT: &str = "SELECT COUNT(*) FROM kept";

async fn limited(session: &EngineSession, sql: &str, settings: RunSettings) -> Ended {
    ended(session.run(sql.to_owned(), Vec::new(), settings, quiet())).await
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_session_runs_what_the_person_wrote() {
    let fixture = start().await;
    let session = connect(&fixture).await;

    only_one_statement_runs(&session).await;
    rows_and_bytes_stop_at_their_limits(&session).await;
    parameters_reach_the_server_as_what_they_are(&session).await;
    the_server_speaks_in_notices(&session).await;
    a_failure_says_where(&session).await;
    a_transaction_is_the_persons_own(&session).await;
    a_run_stops(&session).await;
    a_plan_is_read(&session).await;

    session.close().await.unwrap();
    let after = run(&session, "SELECT 1 FROM dual").await;
    assert!(matches!(after.outcome().0, RunOutcome::Failed { .. }));

    // The first statement logs in, which the close comes before.
    let other = connect(&fixture).await;
    let counted = cell(&other, COUNT).await;
    let leaving = connect(&fixture).await;
    let insert = leaving.run(
        "INSERT INTO kept (id) VALUES (999)".to_owned(),
        Vec::new(),
        RunSettings::default(),
        quiet(),
    );
    leaving.close().await.unwrap();
    assert!(matches!(ended(insert).await.outcome().0, RunOutcome::Failed { .. }));
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(cell(&other, COUNT).await, counted);
}

async fn only_one_statement_runs(session: &EngineSession) {
    let table = "CREATE TABLE kept (id NUMBER(9) PRIMARY KEY, name VARCHAR2(40), body CLOB, raw_data BLOB);";
    assert_eq!(run(session, table).await.completed(), TransactionStateTag::Idle);
    let one = run(
        session,
        "INSERT INTO kept (id, name) VALUES (1, 'a;b'); -- one; no more\n",
    )
    .await;
    one.completed();
    assert_eq!(one.affected(), [Some(1)]);
    let more = "/* three; more */ INSERT INTO kept (id, name) SELECT LEVEL + 1, 'n' FROM dual CONNECT BY LEVEL <= 3\n/";
    let more = run(session, more).await;
    more.completed();
    assert_eq!(more.affected(), [Some(3)]);

    for sql in [
        "SELECT 1 FROM dual; DROP TABLE kept",
        "SELECT 1 FROM dual \u{ff0f}*'*/; DROP TABLE kept --'",
        "SELECT 1 FROM dual\n\u{c}/\nDROP TABLE kept",
        "BEGIN NULL; END;\n/\nDROP TABLE kept",
    ] {
        let refused = run(session, sql).await;
        assert_eq!(refused.failure().codes, ["app_sql.several_statements"], "{sql:?}");
    }

    let read = run(session, "SELECT id, name FROM kept ORDER BY id;").await;
    read.completed();
    assert_eq!(read.rows(0).len(), 4);
    assert_eq!(read.rows(0)[0], [Some("1".to_owned()), Some("a;b".to_owned())]);
}

async fn rows_and_bytes_stop_at_their_limits(session: &EngineSession) {
    let many = "SELECT LEVEL, RPAD('x', 1000, 'x') FROM dual CONNECT BY LEVEL <= 2000";

    let rows = limited(
        session,
        many,
        RunSettings {
            row_limit: Some(25),
            ..RunSettings::default()
        },
    )
    .await;
    let bytes = limited(
        session,
        many,
        RunSettings {
            byte_limit: Some(100_000),
            ..RunSettings::default()
        },
    )
    .await;

    rows.completed();
    assert_eq!(rows.rows(0).len(), 25);
    assert!(rows.events.iter().any(|event| matches!(
        event,
        RunEvent::ResultSetFinished {
            truncation: TruncationTag::ReadPastLimit,
            ..
        }
    )));
    bytes.completed();
    let kept = bytes.rows(0).len();
    assert!((1..200).contains(&kept), "{kept}");
    assert!(
        bytes
            .events
            .iter()
            .any(|event| matches!(event, RunEvent::ByteLimitReached { .. }))
    );
}

async fn parameters_reach_the_server_as_what_they_are(session: &EngineSession) {
    let long = "é'?".repeat(4_000);
    let typed = |value: &str, type_name: &str| EngineParameter {
        type_name: Some(type_name.to_owned()),
        ..untyped(text(value))
    };
    let written = run_with(
        session,
        "INSERT INTO kept (id, name, body, raw_data) VALUES (?, ?, ?, ?) -- which ones?",
        vec![
            typed("50", "NUMBER(9)"),
            typed("007", "VARCHAR2(40)"),
            typed(&long, "CLOB"),
            untyped(EngineValue::Bytes {
                bytes: vec![0, 1, 254, 255],
            }),
        ],
    )
    .await;
    written.completed();
    assert_eq!(written.affected(), [Some(1)]);

    let read = run_with(
        session,
        "SELECT name, body, RAWTOHEX(raw_data), '?' FROM kept WHERE id = ? AND name = ? AND name <> :1;",
        vec![untyped(text("50")), untyped(text("007"))],
    )
    .await;
    assert!(
        matches!(read.outcome().0, RunOutcome::Failed { .. }),
        "a marker of the person's own has no value"
    );

    let read = run_with(
        session,
        "SELECT name, body, RAWTOHEX(DBMS_LOB.SUBSTR(raw_data, 10, 1)), '?' FROM kept WHERE id = ? AND name = ?;",
        vec![untyped(text("50")), untyped(text("007"))],
    )
    .await;
    read.completed();
    assert_eq!(
        read.rows(0),
        [[
            Some("007".to_owned()),
            Some(long),
            Some("0001FEFF".to_owned()),
            Some("?".to_owned())
        ]]
    );

    let moment = run_with(
        session,
        "SELECT TO_CHAR(? + 1, 'YYYY-MM-DD HH24:MI:SS'), DUMP(?), NVL(TO_CHAR(?), 'none') FROM dual",
        vec![
            typed("2024-02-28 13:14:15", "DATE"),
            EngineParameter {
                kind: Some(EngineValueKind::Text),
                ..untyped(text("12"))
            },
            untyped(EngineValue::Null),
        ],
    )
    .await;
    moment.completed();
    let row = moment.rows(0).remove(0);
    assert_eq!(row[0].as_deref(), Some("2024-02-29 13:14:15"));
    assert!(
        row[1].as_deref().is_some_and(|dump| dump.starts_with("Typ=1 ")),
        "{row:?}"
    );
    assert_eq!(row[2].as_deref(), Some("none"));

    // A structure change takes no parameters, so its values are written into it.
    run_with(
        session,
        "CREATE TABLE defaulted (a NUMBER DEFAULT ?, b VARCHAR2(9) DEFAULT ?)",
        vec![untyped(text("7")), untyped(text("it's"))],
    )
    .await
    .completed();
    run(session, "INSERT INTO defaulted (a) VALUES (DEFAULT)")
        .await
        .completed();
    assert_eq!(
        cell(session, "SELECT a || b FROM defaulted").await.as_deref(),
        Some("7it's")
    );
}

async fn the_server_speaks_in_notices(session: &EngineSession) {
    let printed = run(
        session,
        "BEGIN DBMS_OUTPUT.PUT_LINE('one'); DBMS_OUTPUT.PUT_LINE('two'); END;\n/",
    )
    .await;
    printed.completed();
    assert_eq!(printed.notices(), [("NOTICE", "one\ntwo")]);

    let broken = run(
        session,
        "CREATE OR REPLACE PROCEDURE broken AS\nBEGIN\n  no_such_thing;\nEND;\n/",
    )
    .await;
    broken.completed();
    let units: Vec<_> = broken
        .events
        .iter()
        .filter_map(|event| match event {
            RunEvent::Notice { unit: Some(unit), .. } => Some(unit.name.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        !units.is_empty() && units.iter().all(|unit| *unit == "BROKEN"),
        "{units:?}"
    );
    let errors = broken.notices();
    assert!(
        errors.iter().any(|(severity, message)| *severity == "ERROR"
            && message.starts_with("3:3 ")
            && message.contains("PLS-00201")),
        "{errors:?}"
    );
}

async fn a_failure_says_where(session: &EngineSession) {
    let ended = run(session, "-- where is it\nSELECT nothing_here FROM dual").await;

    let server = ended.failure().server.as_ref().expect("the server's own words");
    assert_eq!(server.code.as_deref(), Some("ORA-00904"));
    assert_eq!(server.position, Some(23));
}

async fn a_transaction_is_the_persons_own(session: &EngineSession) {
    let before = cell(session, COUNT).await;
    session.begin(None).await.unwrap();
    assert_eq!(
        session.transaction_state(None).await.unwrap(),
        TransactionStateTag::InTransaction
    );

    // A block that writes nothing does not end what the person began.
    let empty = run(session, "BEGIN NULL; END;\n/").await;
    assert_eq!(empty.completed(), TransactionStateTag::InTransaction);
    run(session, "DELETE FROM kept").await.completed();
    session.roll_back(None).await.unwrap();
    assert_eq!(cell(session, COUNT).await, before);
    assert_eq!(
        session.transaction_state(None).await.unwrap(),
        TransactionStateTag::Idle
    );

    session.begin(None).await.unwrap();
    run(session, "DELETE FROM kept WHERE id = 1").await.completed();
    session.commit(None).await.unwrap();
    session.roll_back(None).await.unwrap();
    assert_ne!(cell(session, COUNT).await, before);

    session.begin(None).await.unwrap();
    run(session, "DELETE FROM kept WHERE id = 2").await.completed();
    let created = run(session, "CREATE TABLE ended_it (a NUMBER)").await;
    assert_eq!(created.completed(), TransactionStateTag::Idle);
}

async fn a_run_stops(session: &EngineSession) {
    let started = Instant::now();
    let running = session.run(
        "SELECT WORK_FOR(60) FROM dual".to_owned(),
        Vec::new(),
        RunSettings::default(),
        quiet(),
    );
    tokio::time::sleep(Duration::from_secs(1)).await;
    session.ping(None).await.unwrap();
    let waiting = CancelToken::new();
    waiting.cancel();
    assert!(matches!(
        session.transaction_state(Some(waiting)).await,
        Err(CoreError::Cancelled)
    ));
    running.cancel();
    assert!(matches!(ended(running).await.outcome().0, RunOutcome::Cancelled));

    session.set_statement_timeout(Some(1_500));
    let late = run(session, "SELECT WORK_FOR(60) FROM dual").await;
    assert!(
        matches!(late.outcome().0, RunOutcome::TimedOut { server_cancelled: true }),
        "{:?}",
        late.outcome()
    );
    session.set_statement_timeout(None);

    assert!(started.elapsed() < Duration::from_secs(40));
    assert!(!session.is_lost());
    assert_eq!(cell(session, "SELECT 1 FROM dual").await.as_deref(), Some("1"));
}

async fn a_plan_is_read(session: &EngineSession) {
    let plan = |variant: &str| {
        session.explain(
            variant.to_owned(),
            "SELECT * FROM kept WHERE id = 1".to_owned(),
            RunSettings::default(),
            quiet(),
        )
    };

    let estimated = ended(plan("estimated")).await;
    let unknown = ended(plan("none")).await;

    estimated.completed();
    assert!(!estimated.rows(0).is_empty());
    assert!(
        unknown
            .failure()
            .codes
            .iter()
            .any(|code| code == "unsupported.query_plan"),
        "{:?}",
        unknown.failure().codes
    );
}
