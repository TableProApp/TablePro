use std::collections::HashMap;
use std::time::Duration;

use secrecy::SecretString;
use tablepro_ffi::{
    EngineDebugArgument, EngineDebugArgumentValue, EngineDebugBreakpoint, EngineDebugCommand, EngineDebugError,
    EngineDebugLocation, EngineDebugMechanism, EngineDebugMechanismReason, EngineDebugNotice, EngineDebugPlan,
    EngineDebugRequest, EngineDebugResultValue, EngineDebugSession, EngineDebugStop, EngineDebugStopOutcome,
    EngineDebugUnitKind, EngineDebugValue, EngineOptions, EngineSession, ObjectKindTag, connect_engine,
};
use tablepro_test_fixtures::OracleFixture;

use crate::support::{OWNER, as_admin, cell, fixture_options, password, run, run_each, start};

const UNITS: &str = "\
CREATE TABLE debug_log (note VARCHAR2(40));
CREATE FUNCTION doubled(p NUMBER) RETURN NUMBER IS
  v NUMBER;
BEGIN
  v := p * 2;
  RETURN v;
END;
/
CREATE PROCEDURE writes(p_n IN NUMBER, p_out OUT VARCHAR2) IS
  v_text VARCHAR2(20) := 'abc';
  v_none NUMBER;
BEGIN
  INSERT INTO debug_log VALUES (v_text);
  v_none := doubled(p_n);
  p_out := v_text || v_none;
  DBMS_OUTPUT.PUT_LINE('said ' || p_out);
END;
/";

const LOGGED: &str = "SELECT TO_CHAR(COUNT(*)) FROM debug_log";

async fn plan(session: &EngineSession, name: &str) -> EngineDebugPlan {
    let targets = session.debug_targets(None, None).await.unwrap();
    let target = targets.into_iter().find(|target| target.name == name).unwrap();
    session.prepare_debug(target, None).await.unwrap()
}

async fn compiled(session: &EngineSession, name: &str) -> EngineDebugPlan {
    let preparation = plan(session, name).await.preparation.expect("a compile for debug");
    for statement in preparation.statements {
        run(session, &statement).await.completed();
    }
    let plan = plan(session, name).await;
    assert_eq!(plan.preparation, None);
    plan
}

fn request(plan: &EngineDebugPlan) -> EngineDebugRequest {
    EngineDebugRequest {
        entry_point: plan.entry_points[0].identity.clone(),
        arguments: vec![EngineDebugArgument {
            parameter: "P_N".to_owned(),
            value: EngineDebugArgumentValue::Text { text: "4".to_owned() },
        }],
        breakpoints: Vec::new(),
        option_values: HashMap::new(),
        schema: None,
        startup: Vec::new(),
    }
}

#[track_caller]
fn paused(stop: Result<EngineDebugStop, EngineDebugError>) -> (String, u32) {
    match stop {
        Ok(EngineDebugStop::Paused {
            location: EngineDebugLocation { unit, line },
        }) => (unit.name, line),
        other => panic!("not a pause: {other:?}"),
    }
}

async fn value(session: &EngineDebugSession, level: u32, name: &str) -> EngineDebugValue {
    let variables = session.variables(level).await.unwrap();
    let found = variables.iter().find(|variable| variable.name == name);
    found
        .unwrap_or_else(|| panic!("no {name} in {variables:?}"))
        .value
        .clone()
}

fn shown(text: &str) -> EngineDebugValue {
    EngineDebugValue::Text {
        text: Some(text.to_owned()),
    }
}

#[tokio::test]
#[ignore = "requires docker"]
async fn a_routine_is_debugged_through_the_apps_tunnel() {
    let fixture = start().await;
    let tunnelled = EngineOptions {
        host: "database.behind.the.tunnel".to_owned(),
        port: 1521,
        tunnel_port: Some(fixture.port()),
        ..fixture_options(&fixture)
    };
    let session = connect_engine(tunnelled, password(&fixture), None, None).await.unwrap();
    run_each(&session, UNITS).await;
    assert!(session.debugs_routines());
    let named = session
        .debug_target(None, "WRITES".to_owned(), ObjectKindTag::Procedure)
        .unwrap();
    assert_eq!(
        (named.schema.as_deref(), named.kind),
        (Some(OWNER), EngineDebugUnitKind::Procedure)
    );
    assert_eq!(
        session.debug_target(None, "DEBUG_LOG".to_owned(), ObjectKindTag::Table),
        None
    );

    let admin = as_admin(&fixture).await;
    a_login_without_the_privilege_is_told(&fixture, &admin).await;
    run(&admin, "GRANT DEBUG CONNECT SESSION TO tablepro").await.completed();

    let double = compiled(&session, "DOUBLED").await.target.identity;
    let plan = compiled(&session, "WRITES").await;
    assert_eq!(plan.target, named);
    assert!(plan.commits_when_finished);
    let host = plan
        .options
        .iter()
        .find(|option| option.id == "oracleDebuggerHost")
        .unwrap();
    assert_eq!(
        host.default_value, "",
        "the server sees the tunnel's end, not this computer"
    );

    runs_to_its_end(&session, &plan, &double).await;
    stops_and_rolls_back(&session, &plan).await;

    a_session_let_go_of_ends(&session, &admin, &plan).await;

    startup_statements_reach_the_routine(&session, &plan).await;

    let unknown = EngineDebugRequest {
        entry_point: "nothing".to_owned(),
        ..request(&plan)
    };
    let refused = session.start_debug(unknown, None).await.unwrap_err();
    assert!(
        matches!(refused, EngineDebugError::UnitUnreadable { .. }),
        "{refused:?}"
    );
}

async fn a_login_without_the_privilege_is_told(fixture: &OracleFixture, admin: &EngineSession) {
    let login = fixture.limited_credentials();
    run(admin, "CREATE PROCEDURE tablepro_limited.mine IS BEGIN NULL; END;")
        .await
        .completed();
    let options = EngineOptions {
        username: login.username,
        ..fixture_options(fixture)
    };
    let limited = connect_engine(options, SecretString::from(login.password), None, None)
        .await
        .unwrap();
    let mine = limited
        .debug_target(None, "MINE".to_owned(), ObjectKindTag::Procedure)
        .unwrap();
    let refused = limited.prepare_debug(mine, None).await.unwrap_err();
    assert!(
        matches!(&refused, EngineDebugError::SessionPrivilegeMissing { user: Some(user), .. } if user == "TABLEPRO_LIMITED"),
        "{refused:?}"
    );
}

async fn logins(admin: &EngineSession) -> Option<String> {
    let count = format!("SELECT TO_CHAR(COUNT(*)) FROM v$session WHERE username = '{OWNER}'");
    cell(admin, &count).await
}

// The server drops a closed connection's session a moment later.
async fn only_the_apps_own_remain(admin: &EngineSession) {
    let catalog_and_editor = Some("2".to_owned());
    for _ in 0..40 {
        if logins(admin).await == catalog_and_editor {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(logins(admin).await, catalog_and_editor);
}

async fn a_session_let_go_of_ends(session: &EngineSession, admin: &EngineSession, plan: &EngineDebugPlan) {
    only_the_apps_own_remain(admin).await;
    let let_go = session.start_debug(request(plan), None).await.unwrap();
    paused(let_go.first_stop().await);
    assert_eq!(logins(admin).await.as_deref(), Some("4"));
    std::thread::spawn(move || drop(let_go)).join().unwrap();
    only_the_apps_own_remain(admin).await;
}

async fn runs_to_its_end(session: &EngineSession, plan: &EngineDebugPlan, double: &str) {
    let debug = session
        .start_debug(
            EngineDebugRequest {
                breakpoints: vec![EngineDebugBreakpoint {
                    unit_identity: double.to_owned(),
                    line: 5,
                }],
                ..request(plan)
            },
            None,
        )
        .await
        .unwrap();
    assert_eq!(debug.mechanism(), EngineDebugMechanism::ServerSessions);
    assert_eq!(debug.commands().len(), 4);
    assert_eq!(paused(debug.first_stop().await).0, "WRITES");

    let source = debug.source(plan.target.identity.clone()).await.unwrap();
    let insert = source.lines().position(|line| line.contains("INSERT INTO")).unwrap();
    let breakpoint = EngineDebugBreakpoint {
        unit_identity: plan.target.identity.clone(),
        line: u32::try_from(insert).unwrap() + 1,
    };
    assert_eq!(
        debug.set_breakpoint(breakpoint.clone()).await.unwrap(),
        Some(breakpoint.clone())
    );
    let at = ("WRITES".to_owned(), breakpoint.line);
    assert_eq!(paused(debug.perform(EngineDebugCommand::Continue).await), at);
    assert_eq!(value(&debug, 0, "P_N").await, shown("4"));
    assert_eq!(value(&debug, 0, "V_TEXT").await, shown("abc"));
    assert_eq!(value(&debug, 0, "V_NONE").await, EngineDebugValue::Text { text: None });
    debug.remove_breakpoint(breakpoint.clone()).await.unwrap();

    let next = ("WRITES".to_owned(), breakpoint.line + 1);
    assert_eq!(paused(debug.perform(EngineDebugCommand::StepOver).await), next);
    let inside = ("DOUBLED".to_owned(), 5);
    assert_eq!(paused(debug.perform(EngineDebugCommand::Continue).await), inside);
    let stack = debug.stack().await.unwrap();
    let lines: Vec<u32> = stack
        .iter()
        .filter_map(|frame| Some(frame.location.as_ref()?.line))
        .collect();
    assert_eq!(lines, [5, next.1]);
    assert_eq!(value(&debug, 0, "V").await, shown("8"));
    assert_eq!(value(&debug, 1, "V_TEXT").await, shown("abc"));

    let finished = debug.perform(EngineDebugCommand::Continue).await.unwrap();
    let EngineDebugStop::Finished { values } = finished else {
        panic!("{finished:?}");
    };
    let result = |value: &EngineDebugResultValue| (value.name.clone(), value.value.clone());
    assert_eq!(
        values.iter().map(result).collect::<Vec<_>>(),
        [("P_OUT".to_owned(), Some("abc8".to_owned()))]
    );
    let mut notices = Vec::new();
    while let Some(notice) = debug.next_notice().await {
        notices.push(notice);
    }
    assert!(notices.contains(&EngineDebugNotice::UsingServerSessions {
        reason: EngineDebugMechanismReason::NoDebuggerHost
    }));
    assert!(
        notices
            .iter()
            .any(|notice| matches!(notice, EngineDebugNotice::ServerOutput { text } if text.contains("said abc8"))),
        "{notices:?}"
    );
    assert_eq!(cell(session, LOGGED).await.as_deref(), Some("1"));
}

// The number is written with the separator the session was started with, and what the server refuses is left out.
async fn startup_statements_reach_the_routine(session: &EngineSession, plan: &EngineDebugPlan) {
    let started = EngineDebugRequest {
        startup: vec![
            "ALTER SESSION SET no_such_setting = 1".to_owned(),
            "ALTER SESSION SET NLS_NUMERIC_CHARACTERS = ',.'".to_owned(),
        ],
        arguments: vec![EngineDebugArgument {
            parameter: "P_N".to_owned(),
            value: EngineDebugArgumentValue::Text {
                text: "1,25".to_owned(),
            },
        }],
        ..request(plan)
    };
    let debug = session.start_debug(started, None).await.unwrap();
    paused(debug.first_stop().await);
    let finished = debug.perform(EngineDebugCommand::Continue).await.unwrap();
    let EngineDebugStop::Finished { values } = finished else {
        panic!("{finished:?}");
    };
    assert_eq!(values[0].value.as_deref(), Some("abc2,5"));
}

async fn stops_and_rolls_back(session: &EngineSession, plan: &EngineDebugPlan) {
    let debug = session.start_debug(request(plan), None).await.unwrap();
    paused(debug.first_stop().await);
    let source = debug.source(plan.target.identity.clone()).await.unwrap();
    let insert = source.lines().position(|line| line.contains("INSERT INTO")).unwrap();
    let after_insert = u32::try_from(insert).unwrap() + 2;
    while paused(debug.perform(EngineDebugCommand::StepOver).await).1 < after_insert {}

    assert_eq!(debug.stop().await, EngineDebugStopOutcome::Ended);

    assert!(matches!(debug.stack().await, Err(EngineDebugError::Ended)));
    assert_eq!(
        cell(session, LOGGED).await.as_deref(),
        Some("1"),
        "a stop commits nothing"
    );
}
