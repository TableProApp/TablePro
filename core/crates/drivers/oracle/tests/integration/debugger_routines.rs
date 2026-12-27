use std::sync::Arc;

use tablepro_core::Connection;
use tablepro_core::debug::{
    DebugCommand, DebugLocation, DebugMechanism, DebugNotice, DebugRequest, DebugSession, DebugStop, DebugValue,
};
use tablepro_test_fixtures::OracleFixture;
use tokio_util::sync::CancellationToken;

use crate::debugger::{
    DBMS_DEBUG, JDWP, Protocol, allow_connecting_back, begin, debugged, debugger, finished, grant, paused, prepare,
    request, shown, values,
};
use crate::support::{rows, setup, start, text};

const UNITS: &[&str] = &[
    "CREATE TABLE dbg_note (note VARCHAR2(40))",
    "CREATE PROCEDURE dbg_changes(x NUMBER) IS
BEGIN
  INSERT INTO dbg_note VALUES ('x is ' || NVL(TO_CHAR(x), 'null'));
END;",
    "CREATE FUNCTION dbg_schema RETURN VARCHAR2 AUTHID CURRENT_USER IS
BEGIN
  RETURN SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA');
END;",
    "CREATE PACKAGE dbg_init IS
  FUNCTION p(a NUMBER) RETURN NUMBER;
  FUNCTION p(a NUMBER, b NUMBER) RETURN NUMBER;
END;",
    "CREATE PACKAGE BODY dbg_init IS
  n NUMBER;
  FUNCTION p(a NUMBER) RETURN NUMBER IS
  BEGIN
    RETURN a;
  END;
  FUNCTION p(a NUMBER, b NUMBER) RETURN NUMBER IS
  BEGIN
    RETURN a + b;
  END;
BEGIN
  n := p(1);
  n := p(n, 1);
END;",
    "CREATE FUNCTION dbg_long(p_wide OUT NVARCHAR2) RETURN CLOB IS
  v_long VARCHAR2(32767) := RPAD('v', 9000, 'v') || 'end';
  v_clob CLOB;
BEGIN
  FOR i IN 1 .. 9 LOOP
    v_clob := v_clob || RPAD('c', 2997 + i, 'c') || UNISTR('\\D83D\\DE00');
  END LOOP;
  -- Each of these takes two columns, which is what RPAD counts.
  p_wide := RPAD(UNISTR('\\6F22'), 24000, UNISTR('\\6F22'));
  DBMS_OUTPUT.PUT_LINE(RPAD('o', 5000, 'o'));
  RETURN v_clob;
END;",
    "CREATE FUNCTION dbg_bytes RETURN RAW IS
  v_bytes RAW(5000);
BEGIN
  FOR i IN 1 .. 5000 LOOP
    v_bytes := v_bytes || HEXTORAW('AB');
  END LOOP;
  DBMS_OUTPUT.PUT_LINE('made');
  RETURN v_bytes;
END;",
    "CREATE TRIGGER dbg_trigger
  BEFORE INSERT ON dbg_note
  FOR EACH ROW
DECLARE
  v_length NUMBER;
BEGIN
  v_length := LENGTH(:NEW.note);
  :NEW.note := :NEW.note || v_length;
END;",
];

const NAMED_SYS: &[&str] = &[
    "CREATE TYPE dbg_supplied AS OBJECT (
  n NUMBER,
  MEMBER FUNCTION length(r RAW) RETURN NUMBER,
  MEMBER FUNCTION substr(r RAW, a NUMBER, b NUMBER) RETURN RAW,
  MEMBER PROCEDURE get_line(l OUT VARCHAR2, s OUT INTEGER)
);",
    "CREATE TYPE BODY dbg_supplied IS
  MEMBER FUNCTION length(r RAW) RETURN NUMBER IS BEGIN RETURN 1; END;
  MEMBER FUNCTION substr(r RAW, a NUMBER, b NUMBER) RETURN RAW IS BEGIN RETURN HEXTORAW('EE'); END;
  MEMBER PROCEDURE get_line(l OUT VARCHAR2, s OUT INTEGER) IS BEGIN s := 1; END;
END;",
    "CREATE PACKAGE sys IS
  utl_raw dbg_supplied := dbg_supplied(1);
  dbms_output dbg_supplied := dbg_supplied(1);
END;",
];

async fn noted(connection: &Arc<dyn Connection>) -> Vec<String> {
    rows(connection.as_ref(), "SELECT note FROM dbg_note")
        .await
        .iter()
        .flatten()
        .map(text)
        .collect()
}

async fn refusal(connection: &Arc<dyn Connection>, request: DebugRequest) -> String {
    let started = debugger(connection)
        .start_debug(request, CancellationToken::new())
        .await;
    started.err().expect("a refusal").code().to_owned()
}

// The start sheet can stay open for as long as a person likes.
async fn a_routine_that_changed_is_not_started(connection: Arc<dyn Connection>, protocol: &'static Protocol) {
    let create = |parameter: &str| {
        format!(
            "CREATE OR REPLACE PROCEDURE dbg_changes({parameter}) IS\nBEGIN\n  \
             INSERT INTO dbg_note VALUES ('changed');\nEND;"
        )
    };
    let asked = request(&connection, "DBG_CHANGES", 0, &[("X", "42")], protocol).await;
    for parameter in ["y NUMBER", "x VARCHAR2", "x NUMBER, y NUMBER"] {
        setup(connection.as_ref(), &[&create(parameter)]).await;
        prepare(&connection, "DBG_CHANGES").await;
        assert_eq!(
            refusal(&connection, asked.clone()).await,
            "debug.plan_outdated",
            "{parameter}"
        );
    }
    setup(connection.as_ref(), &[&create("x NUMBER")]).await;
    assert_eq!(
        refusal(&connection, asked).await,
        "debug.plan_outdated",
        "no longer compiled for debugging"
    );
    assert_eq!(noted(&connection).await, [""; 0]);
}

async fn a_startup_statement_does_not_move_the_routine(connection: Arc<dyn Connection>, protocol: &'static Protocol) {
    prepare(&connection, "DBG_SCHEMA").await;
    let asked = DebugRequest {
        startup: vec!["ALTER SESSION SET CURRENT_SCHEMA = SYSTEM".to_owned()],
        ..request(&connection, "DBG_SCHEMA", 0, &[], protocol).await
    };
    let session = begin(&connection, asked.clone()).await;
    paused(session.first_stop().await);
    let results = finished(session.perform(DebugCommand::Continue).await);
    assert_eq!(results[0].1.as_deref(), Some("TABLEPRO"));

    let session = begin(
        &connection,
        DebugRequest {
            schema: Some("SYSTEM".to_owned()),
            ..asked
        },
    )
    .await;
    paused(session.first_stop().await);
    let results = finished(session.perform(DebugCommand::Continue).await);
    assert_eq!(results[0].1.as_deref(), Some("SYSTEM"));
}

// The package's initialization calls both overloads before the one that was asked for runs.
async fn the_first_stop_is_the_call_that_was_asked_for(connection: Arc<dyn Connection>, protocol: &'static Protocol) {
    prepare(&connection, "DBG_INIT").await;
    for (entry, arguments, result) in [
        (0, &[("A", "20")][..], "20"),
        (1, &[("A", "20"), ("B", "22")][..], "42"),
    ] {
        let asked = request(&connection, "DBG_INIT", entry, arguments, protocol).await;
        let session = begin(&connection, asked).await;
        let (_, line) = paused(session.first_stop().await);
        assert_eq!(line >= 7, entry == 1, "stopped in the other overload, on line {line}");
        assert_eq!(values(session.as_ref(), 0).await["A"], shown("20"));
        let results = finished(session.perform(DebugCommand::Continue).await);
        assert_eq!(results[0].1.as_deref(), Some(result));
    }
}

async fn long_values_come_whole(connection: Arc<dyn Connection>, protocol: &'static Protocol) {
    prepare(&connection, "DBG_LONG").await;
    let asked = request(&connection, "DBG_LONG", 0, &[], protocol).await;
    let session = begin(&connection, asked).await;
    paused(session.first_stop().await);
    while paused(session.perform(DebugCommand::StepOver).await).1 < 5 {}
    let long = &values(session.as_ref(), 0).await["V_LONG"];
    // DBMS_DEBUG does not read a string this long on every server. It is never shown cut.
    let is_whole = *long == shown(&("v".repeat(9_000) + "end"));
    let is_unread = protocol.mechanism == DebugMechanism::ServerSessions && *long == DebugValue::Unreadable;
    assert!(is_whole || is_unread, "{long:?}");
    let results = finished(session.perform(DebugCommand::Continue).await);
    let clob: String = (1..=9).map(|i| "c".repeat(2_997 + i) + "😀").collect();
    assert_eq!(results[0].1.as_deref(), Some(clob.as_str()));
    assert_eq!(results[1].1.as_deref(), Some("漢".repeat(12_000).as_str()));
    let mut said = Vec::new();
    while let Some(notice) = session.next_notice().await {
        if let DebugNotice::ServerOutput { text } = notice {
            said.push(text);
        }
    }
    assert_eq!(said, ["o".repeat(5_000)]);
}

// In a block, `sys` is first a package of that name, and what it holds would answer for the supplied packages.
async fn a_package_named_sys_answers_nothing(connection: Arc<dyn Connection>, protocol: &'static Protocol) {
    setup(connection.as_ref(), NAMED_SYS).await;
    prepare(&connection, "DBG_BYTES").await;
    let asked = request(&connection, "DBG_BYTES", 0, &[], protocol).await;
    let session = begin(&connection, asked).await;
    paused(session.first_stop().await);
    let results = finished(session.perform(DebugCommand::Continue).await);
    assert_eq!(results[0].1.as_deref(), Some("AB".repeat(5_000).as_str()));
    let mut said = Vec::new();
    while let Some(notice) = session.next_notice().await {
        if let DebugNotice::ServerOutput { text } = notice {
            said.push(text);
        }
    }
    assert_eq!(said, ["made"]);
    setup(connection.as_ref(), &["DROP PACKAGE sys", "DROP TYPE dbg_supplied"]).await;
}

// Steps until the source at the stop reads `code`.
async fn step_into(session: &dyn DebugSession, name: &str, code: &str) -> Option<DebugLocation> {
    for _ in 0..40 {
        let stop = session.perform(DebugCommand::StepInto).await.expect("a step");
        let DebugStop::Paused(location) = stop else { break };
        if location.unit.name == name {
            let source = session.source(&location.unit.identity).await.expect("the source");
            let line = usize::try_from(location.line).expect("a line");
            if source.lines().nth(line - 1).is_some_and(|line| line.trim() == code) {
                return Some(location);
            }
        }
    }
    None
}

async fn a_trigger_shows_its_lines_and_locals(connection: Arc<dyn Connection>, protocol: &'static Protocol) {
    setup(
        connection.as_ref(),
        &[
            "CREATE OR REPLACE PROCEDURE dbg_fires IS\nBEGIN\n  INSERT INTO dbg_note VALUES ('four');\nEND;",
            "ALTER TRIGGER dbg_trigger COMPILE PLSQL_OPTIMIZE_LEVEL=1 REUSE SETTINGS",
        ],
    )
    .await;
    prepare(&connection, "DBG_FIRES").await;
    let asked = request(&connection, "DBG_FIRES", 0, &[], protocol).await;
    let session = begin(&connection, asked).await;
    paused(session.first_stop().await);
    let code = ":NEW.note := :NEW.note || v_length;";
    let reached = step_into(session.as_ref(), "DBG_TRIGGER", code).await;
    assert!(reached.is_some(), "no stop at the line");
    assert_eq!(values(session.as_ref(), 0).await["V_LENGTH"], shown("4"));
    session.stop().await;
}

pub async fn ready(fixture: &OracleFixture, units: &[&str]) -> Arc<dyn Connection> {
    grant(
        fixture,
        &[
            "GRANT DEBUG CONNECT SESSION TO tablepro",
            "GRANT ALTER SYSTEM TO tablepro",
        ],
    )
    .await;
    allow_connecting_back(fixture).await;
    let connection = debugged(fixture).await;
    setup(connection.as_ref(), units).await;
    connection
}

async fn debugs(protocol: &'static Protocol) {
    let fixture = start().await;
    let connection = ready(&fixture, UNITS).await;
    a_startup_statement_does_not_move_the_routine(connection.clone(), protocol).await;
    the_first_stop_is_the_call_that_was_asked_for(connection.clone(), protocol).await;
    long_values_come_whole(connection.clone(), protocol).await;
    a_package_named_sys_answers_nothing(connection.clone(), protocol).await;
    a_trigger_shows_its_lines_and_locals(connection.clone(), protocol).await;
    a_routine_that_changed_is_not_started(connection.clone(), protocol).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn what_a_routine_is_and_holds_shows_whole_over_dbms_debug() {
    debugs(&DBMS_DEBUG).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn what_a_routine_is_and_holds_shows_whole_over_jdwp() {
    debugs(&JDWP).await;
}
