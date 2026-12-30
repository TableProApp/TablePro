use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use tablepro_core::debug::{
    ConnectBackFailure, DebugArgument, DebugArgumentValue, DebugBreakpoint, DebugCommand, DebugError, DebugFailure,
    DebugLocation, DebugMechanism, DebugMember, DebugNotice, DebugPlan, DebugPreparationReason, DebugPrivilege,
    DebugRequest, DebugSession, DebugStop, DebugStopOutcome, DebugTarget, DebugUnitKind, DebugValue, MechanismReason,
    RoutineDebugger,
};
use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    ConnectTarget, Connection, DriverError, NetworkEndpoint, OracleEncryption, ReadOnlyRefusal, TlsConfig, Transport,
    WorkspaceSettings, WriteKind,
};
use tablepro_net::DirectTcpTransport;
use tablepro_test_fixtures::{OracleFixture, OracleVersion};
use tablepro_test_support::conformance::test_liveness;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::support::{
    CALL, OWNER, apply, connect, dial, fixture_options_as, options_over, password, rows, scalar, setup, start, text,
    within,
};

const PROTOCOL: &str = "oracleDebugProtocol";
const HOST: &str = "oracleDebuggerHost";
const PORTS: &str = "oracleDebuggerPorts";
const STOP_LIMIT: Duration = Duration::from_secs(4);

const UNITS: &[&str] = &[
    "CREATE TABLE dbg_log (note VARCHAR2(40))",
    "CREATE FUNCTION dbg_double(p NUMBER) RETURN NUMBER IS
  v NUMBER;
BEGIN
  v := p * 2;
  RETURN v;
END;",
    "CREATE PROCEDURE dbg_main(p_n IN NUMBER, p_out OUT VARCHAR2) IS
  v_text VARCHAR2(20) := 'abc';
  v_day DATE := DATE '2026-01-02';
  v_flag BOOLEAN := TRUE;
  v_none NUMBER;
  c_two CONSTANT NUMBER := 2;
  TYPE pair IS RECORD (a NUMBER, b VARCHAR2(5));
  v_pair pair;
  TYPE list IS TABLE OF NUMBER INDEX BY PLS_INTEGER;
  v_list list;
BEGIN
  v_pair.a := p_n;
  v_pair.b := 'x';
  v_list(1) := 5;
  v_none := dbg_double(p_n) + c_two;
  p_out := v_text || v_none;
  INSERT INTO dbg_log VALUES (p_out);
  DBMS_OUTPUT.PUT_LINE('said ' || p_out);
  IF v_flag AND v_day IS NULL THEN NULL; END IF;
END;",
    "CREATE PACKAGE dbg_pkg IS
  shown NUMBER := 7;
  FUNCTION add_up(p NUMBER) RETURN NUMBER;
  FUNCTION add_up(p NUMBER, q NUMBER) RETURN NUMBER;
END;",
    "CREATE PACKAGE BODY dbg_pkg IS
  hidden NUMBER := 1;
  FUNCTION add_up(p NUMBER) RETURN NUMBER IS
  BEGIN
    hidden := hidden + p;
    RETURN hidden;
  END;
  FUNCTION add_up(p NUMBER, q NUMBER) RETURN NUMBER IS
    v NUMBER;
  BEGIN
    v := p + q;
    RETURN v;
  END;
END;",
    "CREATE PROCEDURE dbg_raise IS
BEGIN
  INSERT INTO dbg_log VALUES ('raised');
  RAISE_APPLICATION_ERROR(-20001, 'on purpose');
END;",
    "CREATE PROCEDURE dbg_spin IS
  n NUMBER := 0;
BEGIN
  INSERT INTO dbg_log VALUES ('spun');
  LOOP
    n := n + 1;
  END LOOP;
END;",
];

const UNIT_NAMES: [(&str, DebugUnitKind); 5] = [
    ("DBG_DOUBLE", DebugUnitKind::Function),
    ("DBG_MAIN", DebugUnitKind::Procedure),
    ("DBG_PKG", DebugUnitKind::PackageBody),
    ("DBG_RAISE", DebugUnitKind::Procedure),
    ("DBG_SPIN", DebugUnitKind::Procedure),
];

// How this computer and the container reach each other. Docker on Linux joins the two on a bridge, and Docker Desktop
// gives the host a name.
pub async fn endpoint(fixture: &OracleFixture) -> NetworkEndpoint {
    let (host, port) = match cfg!(target_os = "linux") {
        true => {
            let address = fixture.container().get_bridge_ip_address().await;
            let address = address.expect("the container's address");
            (address.to_string(), OracleFixture::CONTAINER_PORT)
        }
        false => (fixture.host().to_owned(), fixture.port()),
    };
    NetworkEndpoint::new(host, port).expect("a valid endpoint")
}

pub async fn debugged(fixture: &OracleFixture) -> Arc<dyn Connection> {
    let transport = DirectTcpTransport::new(endpoint(fixture).await, &test_liveness());
    debugged_over(fixture, Arc::new(transport)).await
}

pub async fn debugged_over(fixture: &OracleFixture, transport: Arc<dyn Transport>) -> Arc<dyn Connection> {
    dial(options_over(
        transport,
        password(&fixture.password_credentials()),
        fixture.service(),
        TlsConfig::disabled(),
        WorkspaceSettings::workspace(false),
        test_liveness(),
    ))
    .await
    .expect("a connection")
}

pub async fn grant(fixture: &OracleFixture, statements: &[&str]) {
    let options = fixture_options_as(
        fixture,
        &fixture.admin_credentials(),
        WorkspaceSettings::workspace(false),
    );
    let admin = dial(options).await.expect("the administrator's connection");
    setup(admin.as_ref(), statements).await;
}

// Oracle 11.2 lets any session that may debug connect out. From 12.1 on it takes the jdwp privilege on the host.
pub async fn allow_connecting_back(fixture: &OracleFixture) {
    if fixture.version() == OracleVersion::V11 {
        return;
    }
    grant(
        fixture,
        &["BEGIN
  DBMS_NETWORK_ACL_ADMIN.APPEND_HOST_ACE(
    host => '*',
    ace => XS$ACE_TYPE(
      privilege_list => XS$NAME_LIST('jdwp'),
      principal_name => 'TABLEPRO',
      principal_type => XS_ACL.PTYPE_DB));
END;"],
    )
    .await;
}

pub fn debugger(connection: &Arc<dyn Connection>) -> &dyn RoutineDebugger {
    connection.routine_debugger().expect("Oracle debugs its routines")
}

async fn target(connection: &Arc<dyn Connection>, name: &str) -> DebugTarget {
    debugger(connection)
        .debug_targets(None, within(CALL))
        .await
        .expect("the targets")
        .into_iter()
        .find(|target| target.name == name)
        .expect("the unit is a target")
}

pub async fn plan(connection: &Arc<dyn Connection>, name: &str) -> DebugPlan {
    let target = target(connection, name).await;
    debugger(connection)
        .prepare_debug(&target, within(CALL))
        .await
        .expect("a plan")
}

// What the app runs before a start, once the person agrees.
pub async fn prepare(connection: &Arc<dyn Connection>, name: &str) {
    if let Some(preparation) = plan(connection, name).await.preparation {
        let statements: Vec<&str> = preparation.statements.iter().map(String::as_str).collect();
        setup(connection.as_ref(), &statements).await;
    }
}

async fn compile(connection: &Arc<dyn Connection>) {
    for (name, _) in UNIT_NAMES {
        let preparation = plan(connection, name)
            .await
            .preparation
            .expect("nothing is compiled for debug");
        let DebugPreparationReason::CompileForDebug {
            name: named,
            resets_package_state,
        } = preparation.reason;
        assert_eq!(named, name);
        assert_eq!(resets_package_state, name == "DBG_PKG");
        let statements: Vec<&str> = preparation.statements.iter().map(String::as_str).collect();
        setup(connection.as_ref(), &statements).await;
        assert_eq!(plan(connection, name).await.preparation, None);
    }
}

pub struct Protocol {
    name: &'static str,
    pub mechanism: DebugMechanism,
}

pub const DBMS_DEBUG: Protocol = Protocol {
    name: "dbmsDebug",
    mechanism: DebugMechanism::ServerSessions,
};

pub const JDWP: Protocol = Protocol {
    name: "jdwp",
    mechanism: DebugMechanism::ConnectBack,
};

impl Protocol {
    fn options(&self) -> BTreeMap<String, String> {
        options(self.name)
    }
}

fn options(protocol: &str) -> BTreeMap<String, String> {
    let mut options = BTreeMap::from([(PROTOCOL.to_owned(), protocol.to_owned())]);
    if !cfg!(target_os = "linux") {
        options.insert(HOST.to_owned(), "host.docker.internal".to_owned());
    }
    options
}

pub async fn unit(connection: &Arc<dyn Connection>, name: &str) -> String {
    target(connection, name).await.identity
}

fn argument(parameter: &str, value: &str) -> DebugArgument {
    DebugArgument {
        parameter: parameter.to_owned(),
        value: DebugArgumentValue::Text(value.to_owned()),
    }
}

pub async fn request(
    connection: &Arc<dyn Connection>,
    name: &str,
    entry: usize,
    arguments: &[(&str, &str)],
    protocol: &Protocol,
) -> DebugRequest {
    let plan = plan(connection, name).await;
    DebugRequest {
        entry_point: plan.entry_points[entry].identity.clone(),
        arguments: arguments.iter().map(|(name, value)| argument(name, value)).collect(),
        option_values: protocol.options(),
        ..DebugRequest::default()
    }
}

pub async fn begin(connection: &Arc<dyn Connection>, request: DebugRequest) -> Arc<dyn DebugSession> {
    debugger(connection)
        .start_debug(request, CancellationToken::new())
        .await
        .expect("a debug session")
}

#[track_caller]
pub fn paused(stop: Result<DebugStop, DebugError>) -> (String, u32) {
    match stop {
        Ok(DebugStop::Paused(DebugLocation { unit, line })) => Ok((unit.name, line)),
        other => Err(other),
    }
    .expect("a pause")
}

#[track_caller]
pub fn finished(stop: Result<DebugStop, DebugError>) -> Vec<(String, Option<String>)> {
    match stop {
        Ok(DebugStop::Finished(results)) => Ok(results.into_iter().map(|result| (result.name, result.value)).collect()),
        other => Err(other),
    }
    .expect("the end of the routine")
}

pub async fn values(session: &dyn DebugSession, level: u32) -> BTreeMap<String, DebugValue> {
    session
        .variables(level)
        .await
        .expect("the variables")
        .into_iter()
        .map(|variable| (variable.name, variable.value))
        .collect()
}

pub fn shown(value: &str) -> DebugValue {
    DebugValue::Text(Some(value.to_owned()))
}

fn member(name: &str, value: &str) -> DebugMember {
    DebugMember {
        name: name.to_owned(),
        value: Some(value.to_owned()),
    }
}

async fn logged(connection: &Arc<dyn Connection>) -> String {
    text(&scalar(connection.as_ref(), "SELECT COUNT(*) FROM dbg_log").await)
}

async fn debugs_a_procedure(connection: &Arc<dyn Connection>, protocol: &Protocol) {
    let double = unit(connection, "DBG_DOUBLE").await;
    let mut request = request(connection, "DBG_MAIN", 0, &[("P_N", "4")], protocol).await;
    request.breakpoints = vec![DebugBreakpoint {
        unit_identity: double.clone(),
        line: 5,
    }];
    let session = begin(connection, request).await;
    assert_eq!(session.mechanism(), protocol.mechanism);
    let (name, line) = paused(session.first_stop().await);
    assert_eq!(name, "DBG_MAIN");
    assert!(line <= 12, "the entry stops before the body, not on line {line}");

    let main = unit(connection, "DBG_MAIN").await;
    let source = session.source(&main).await.expect("the source");
    assert!(source.contains("v_pair.a := p_n;"));
    let placed = session
        .set_breakpoint(&DebugBreakpoint {
            unit_identity: main.clone(),
            line: 15,
        })
        .await
        .expect("a breakpoint");
    assert_eq!(placed.map(|placed| placed.line), Some(15));
    assert_eq!(
        paused(session.perform(DebugCommand::Continue).await),
        ("DBG_MAIN".to_owned(), 15)
    );

    let found = values(session.as_ref(), 0).await;
    assert_eq!(found["P_N"], shown("4"));
    assert_eq!(found["V_TEXT"], shown("abc"));
    assert_eq!(found["V_NONE"], DebugValue::Text(None));
    assert_eq!(found["C_TWO"], shown("2"));
    assert!(
        matches!(&found["V_DAY"], DebugValue::Text(Some(day)) if day.starts_with("02-JAN-26")),
        "{:?}",
        found["V_DAY"]
    );
    assert!(
        matches!(&found["V_FLAG"], DebugValue::Text(Some(flag)) if flag.eq_ignore_ascii_case("true")),
        "{:?}",
        found["V_FLAG"]
    );
    // DBMS_DEBUG reads no record, and does not count a table's rows.
    let (pair, list) = match protocol.mechanism {
        DebugMechanism::ServerSessions => (None, None),
        DebugMechanism::ConnectBack => (
            Some(DebugValue::Record(vec![member("A", "4"), member("B", "x")])),
            Some(1),
        ),
    };
    assert_eq!(found.get("V_PAIR"), pair.as_ref());
    assert_eq!(found["V_LIST"], DebugValue::Collection(list));

    // The function's breakpoint was set at the start, before the routine ran.
    assert_eq!(
        paused(session.perform(DebugCommand::Continue).await),
        ("DBG_DOUBLE".to_owned(), 5)
    );
    let stack = session.stack().await.expect("the stack");
    let places: Vec<(String, u32)> = stack
        .iter()
        .filter_map(|frame| frame.location.clone())
        .map(|location| (location.unit.name, location.line))
        .collect();
    assert_eq!(places, [("DBG_DOUBLE".to_owned(), 5), ("DBG_MAIN".to_owned(), 15)]);
    assert_eq!(values(session.as_ref(), 0).await["V"], shown("8"));
    assert_eq!(values(session.as_ref(), 1).await["V_TEXT"], shown("abc"));

    let (name, mut line) = paused(session.perform(DebugCommand::StepOut).await);
    assert_eq!(name, "DBG_MAIN");
    while line == 15 {
        line = paused(session.perform(DebugCommand::StepOver).await).1;
    }
    assert_eq!(line, 16);
    assert_eq!(logged(connection).await, "0");
    assert_eq!(
        finished(session.perform(DebugCommand::Continue).await),
        [("P_OUT".to_owned(), Some("abc10".to_owned()))]
    );
    assert_eq!(logged(connection).await, "1", "a routine that ends is committed");
    let mut said = Vec::new();
    while let Some(notice) = session.next_notice().await {
        said.push(notice);
    }
    assert!(
        said.iter()
            .any(|notice| matches!(notice, DebugNotice::ServerOutput { text } if text.contains("said abc10"))),
        "{said:?}"
    );
    assert_eq!(session.stop().await, DebugStopOutcome::Ended);
    setup(connection.as_ref(), &["TRUNCATE TABLE dbg_log"]).await;
}

async fn steps_into_a_function(connection: &Arc<dyn Connection>, protocol: &Protocol) {
    let request = request(connection, "DBG_MAIN", 0, &[("P_N", "1")], protocol).await;
    let session = begin(connection, request).await;
    let mut place = paused(session.first_stop().await);
    for _ in 0..40 {
        if place.0 == "DBG_DOUBLE" {
            break;
        }
        place = paused(session.perform(DebugCommand::StepInto).await);
    }
    assert_eq!(place.0, "DBG_DOUBLE");
    assert_eq!(session.stop().await, DebugStopOutcome::Ended);

    let request = self::request(connection, "DBG_DOUBLE", 0, &[("P", "21")], protocol).await;
    let session = begin(connection, request).await;
    assert_eq!(paused(session.first_stop().await).0, "DBG_DOUBLE");
    let results = finished(session.perform(DebugCommand::Continue).await);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].1.as_deref(), Some("42"));
}

async fn debugs_an_overload_of_a_package(connection: &Arc<dyn Connection>, protocol: &Protocol) {
    // A plan compiles the body alone, and the specification's variables show once it is compiled for debugging too.
    setup(
        connection.as_ref(),
        &["ALTER PACKAGE dbg_pkg COMPILE PLSQL_OPTIMIZE_LEVEL=1 REUSE SETTINGS"],
    )
    .await;
    let body = unit(connection, "DBG_PKG").await;
    let entry_points = plan(connection, "DBG_PKG").await.entry_points;
    let counts: Vec<usize> = entry_points.iter().map(|entry| entry.parameters.len()).collect();
    assert_eq!(counts, [1, 2]);

    for (entry, arguments, line, result) in [
        (0, &[("P", "4")][..], 6, "5"),
        (1, &[("P", "4"), ("Q", "5")][..], 12, "9"),
    ] {
        let mut request = request(connection, "DBG_PKG", entry, arguments, protocol).await;
        request.breakpoints = vec![DebugBreakpoint {
            unit_identity: body.clone(),
            line,
        }];
        let session = begin(connection, request).await;
        let (name, first) = paused(session.first_stop().await);
        assert_eq!(name, "DBG_PKG");
        assert_eq!(first >= 8, entry == 1, "stopped in the other overload, on line {first}");
        assert_eq!(
            paused(session.perform(DebugCommand::Continue).await),
            ("DBG_PKG".to_owned(), line)
        );
        let found = values(session.as_ref(), 0).await;
        assert_eq!(found["P"], shown("4"));
        assert_eq!(found["HIDDEN"], shown(if entry == 0 { "5" } else { "1" }));
        assert_eq!(found["SHOWN"], shown("7"));
        let results = finished(session.perform(DebugCommand::Continue).await);
        assert_eq!(results[0].1.as_deref(), Some(result));
    }
}

async fn reports_what_a_routine_raises(connection: &Arc<dyn Connection>, protocol: &Protocol) {
    let request = request(connection, "DBG_RAISE", 0, &[], protocol).await;
    let session = begin(connection, request).await;
    paused(session.first_stop().await);
    let stop = session.perform(DebugCommand::Continue).await;
    assert!(
        matches!(&stop, Ok(DebugStop::Failed(DebugFailure::RoutineFailed { message })) if message.contains("ORA-20001: on purpose")),
        "{stop:?}"
    );
    assert_eq!(logged(connection).await, "0", "a routine that raises is rolled back");
    assert!(matches!(
        session.variables(0).await,
        Err(DebugError::NotPaused | DebugError::Ended)
    ));
}

async fn stops(connection: &Arc<dyn Connection>, protocol: &Protocol) {
    let paused_request = request(connection, "DBG_SPIN", 0, &[], protocol).await;
    let session = begin(connection, paused_request.clone()).await;
    paused(session.first_stop().await);
    while paused(session.perform(DebugCommand::StepOver).await).1 < 6 {}
    let asked = Instant::now();
    assert_eq!(session.stop().await, DebugStopOutcome::Ended, "stopped at a pause");
    assert!(asked.elapsed() < STOP_LIMIT);
    assert_eq!(logged(connection).await, "0");

    let session = begin(connection, paused_request).await;
    paused(session.first_stop().await);
    let running = session.clone();
    let step = tokio::spawn(async move { running.perform(DebugCommand::Continue).await });
    tokio::time::sleep(Duration::from_secs(1)).await;
    let asked = Instant::now();
    assert_eq!(session.stop().await, DebugStopOutcome::Ended, "stopped while it ran");
    assert!(asked.elapsed() < STOP_LIMIT);
    let step = step.await.expect("the step ended");
    assert_eq!(step, Ok(DebugStop::Failed(DebugFailure::Stopped)));
    assert_eq!(logged(connection).await, "0");
    assert_eq!(left_running(connection).await, [""; 0]);
}

// What still runs the routine on the server, once it had time to end.
async fn left_running(connection: &Arc<dyn Connection>) -> Vec<String> {
    let sql = "SELECT s.sid || ' ' || s.state || ' ' || s.event || ' ' || q.sql_text FROM v$session s \
        JOIN v$sql q ON q.sql_id = s.sql_id AND q.child_number = s.sql_child_number \
        WHERE s.username = 'TABLEPRO' AND s.status = 'ACTIVE' AND q.sql_text LIKE '%DBG_SPIN%' \
        AND q.sql_text NOT LIKE '%v$session%'";
    let mut left = Vec::new();
    for _ in 0..10 {
        left = rows(connection.as_ref(), sql)
            .await
            .iter()
            .flatten()
            .map(text)
            .collect();
        if left.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    left
}

async fn debugs(protocol: &Protocol) {
    let fixture = start().await;
    grant(
        &fixture,
        &[
            "GRANT DEBUG CONNECT SESSION TO tablepro",
            "GRANT ALTER SYSTEM TO tablepro",
        ],
    )
    .await;
    allow_connecting_back(&fixture).await;
    let connection = debugged(&fixture).await;
    setup(connection.as_ref(), UNITS).await;
    compile(&connection).await;
    debugs_a_procedure(&connection, protocol).await;
    steps_into_a_function(&connection, protocol).await;
    debugs_an_overload_of_a_package(&connection, protocol).await;
    reports_what_a_routine_raises(&connection, protocol).await;
    stops(&connection, protocol).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_routine_is_debugged_over_dbms_debug() {
    debugs(&DBMS_DEBUG).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_routine_is_debugged_over_jdwp() {
    debugs(&JDWP).await;
}

async fn refused(connection: &Arc<dyn Connection>, request: DebugRequest) -> DebugError {
    let started = debugger(connection)
        .start_debug(request, CancellationToken::new())
        .await;
    started.err().expect("a refusal")
}

async fn needs_privileges(fixture: &OracleFixture, connection: &Arc<dyn Connection>) {
    let main = debugger(connection)
        .debug_target(None, "DBG_MAIN", ObjectKind::Procedure)
        .expect("a procedure is a target");
    assert_eq!(main, target(connection, "DBG_MAIN").await);
    grant(fixture, &["GRANT CREATE PROCEDURE TO tablepro_limited"]).await;
    setup(connection.as_ref(), &["GRANT EXECUTE ON dbg_main TO tablepro_limited"]).await;
    let limited = fixture_options_as(
        fixture,
        &fixture.limited_credentials(),
        WorkspaceSettings::workspace(false),
    );
    let limited = dial(limited).await.expect("the limited login");
    setup(limited.as_ref(), &["CREATE PROCEDURE mine IS BEGIN NULL; END;"]).await;

    let missing = |privilege| {
        Err(DebugError::PrivilegeMissing {
            privilege,
            message: None,
        })
    };
    let user = "TABLEPRO_LIMITED".to_owned();
    let mine = target(&limited, "MINE").await;
    assert_eq!(
        debugger(&limited).prepare_debug(&mine, within(CALL)).await,
        missing(DebugPrivilege::ConnectSession {
            user: Some(user.clone())
        })
    );
    grant(fixture, &["GRANT DEBUG CONNECT SESSION TO tablepro_limited"]).await;
    prepare(&limited, "MINE").await;
    let start = request(&limited, "MINE", 0, &[], &DBMS_DEBUG).await;
    assert_eq!(
        debugger(&limited).prepare_debug(&main, within(CALL)).await,
        missing(DebugPrivilege::OnUnit {
            schema: OWNER.to_owned(),
            name: "DBG_MAIN".to_owned(),
            user
        })
    );

    // The privilege goes away after the plan is read.
    grant(fixture, &["REVOKE DEBUG CONNECT SESSION FROM tablepro_limited"]).await;
    let refusal = refused(&limited, start.clone()).await;
    assert!(
        matches!(
            &refusal,
            DebugError::PrivilegeMissing {
                privilege: DebugPrivilege::ConnectSession { user: None },
                message: Some(message)
            } if message.contains("ORA-01031")
        ),
        "{refusal:?}"
    );
    let over_jdwp = DebugRequest {
        option_values: JDWP.options(),
        ..start
    };
    let refusal = refused(&limited, over_jdwp).await;
    assert!(
        matches!(
            &refusal,
            DebugError::ConnectBack(ConnectBackFailure::PrivilegeMissing | ConnectBackFailure::NotAllowedByServer)
        ),
        "{refusal:?}"
    );
}

fn with(start: &DebugRequest, changes: &[(&str, &str)]) -> DebugRequest {
    let mut changed = start.clone();
    for (option, value) in changes {
        changed.option_values.insert((*option).to_owned(), (*value).to_owned());
    }
    changed
}

async fn refuses_what_cannot_start(fixture: &OracleFixture, connection: &Arc<dyn Connection>, start: &DebugRequest) {
    assert_eq!(
        refused(connection, with(start, &[(PORTS, "9-1")])).await,
        DebugError::InvalidPorts { text: "9-1".to_owned() }
    );
    assert_eq!(
        refused(connection, with(start, &[(PROTOCOL, "jdwp"), (HOST, "")])).await,
        DebugError::ConnectBack(ConnectBackFailure::NoDebuggerHost)
    );
    let read_only = connect(fixture, true).await;
    assert_eq!(
        refused(&read_only, start.clone()).await,
        DebugError::Driver(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard))
    );
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let refusal = debugger(connection).start_debug(start.clone(), cancelled).await.err();
    assert_eq!(refusal, Some(DebugError::Driver(DriverError::Cancelled)));
}

async fn chooses_a_protocol(fixture: &OracleFixture, connection: &Arc<dyn Connection>, start: &DebugRequest) {
    let session = begin(connection, with(start, &[(PROTOCOL, "automatic"), (HOST, "")])).await;
    assert_eq!(
        session.next_notice().await,
        Some(DebugNotice::UsingServerSessions {
            reason: MechanismReason::NoDebuggerHost
        })
    );
    assert_eq!(session.stop().await, DebugStopOutcome::Ended);

    // From 12.1 on the server refuses the host before anything allows it. No server reaches one with no address.
    let automatic = with(start, &[(PROTOCOL, "automatic"), (HOST, "nowhere.invalid")]);
    let session = begin(connection, automatic).await;
    let notice = session.next_notice().await;
    assert!(
        matches!(
            &notice,
            Some(DebugNotice::FellBack {
                failure: ConnectBackFailure::NotAllowedByServer | ConnectBackFailure::Unreachable { .. },
                host,
                port: Some(_)
            }) if host == "nowhere.invalid"
        ),
        "{notice:?}"
    );
    assert_eq!(session.mechanism(), DebugMechanism::ServerSessions);
    paused(session.first_stop().await);
    finished(session.perform(DebugCommand::Continue).await);

    allow_connecting_back(fixture).await;
    let automatic = DebugRequest {
        option_values: options("automatic"),
        ..start.clone()
    };
    let session = begin(connection, automatic).await;
    let notice = session.next_notice().await;
    assert!(matches!(notice, Some(DebugNotice::ConnectedBack { .. })), "{notice:?}");
    assert_eq!(session.mechanism(), DebugMechanism::ConnectBack);
    assert_eq!(session.stop().await, DebugStopOutcome::Ended);
}

async fn offered_host(connection: &Arc<dyn Connection>) -> String {
    let plan = plan(connection, "DBG_DOUBLE").await;
    let host = plan.options.into_iter().find(|option| option.id == HOST);
    host.expect("the host's option").default_value
}

// JDWP is plain TCP, and carries the variables and the arguments.
async fn calls_back_from_an_encrypted_connection_only_when_asked(
    fixture: &OracleFixture,
    plain: &Arc<dyn Connection>,
    start: &DebugRequest,
) {
    let offered = offered_host(plain).await;
    assert_ne!(offered, "");
    let mut options = options_over(
        Arc::new(DirectTcpTransport::new(endpoint(fixture).await, &test_liveness())),
        password(&fixture.password_credentials()),
        fixture.service(),
        TlsConfig::disabled(),
        WorkspaceSettings::workspace(false),
        test_liveness(),
    );
    if let ConnectTarget::Network(target) = &mut options.target {
        target.options.oracle.encryption = OracleEncryption::Requested;
    }
    let encrypted = dial(options).await.expect("an encrypted connection");
    assert_eq!(offered_host(&encrypted).await, "");

    let unasked = DebugRequest {
        option_values: BTreeMap::from([(PROTOCOL.to_owned(), "automatic".to_owned())]),
        ..start.clone()
    };
    let session = begin(&encrypted, unasked).await;
    assert_eq!(session.mechanism(), DebugMechanism::ServerSessions);
    assert_eq!(session.stop().await, DebugStopOutcome::Ended);

    let mut option_values = self::options("automatic");
    option_values.entry(HOST.to_owned()).or_insert(offered);
    let asked = DebugRequest {
        option_values,
        ..start.clone()
    };
    let session = begin(&encrypted, asked).await;
    assert_eq!(session.mechanism(), DebugMechanism::ConnectBack);
    assert_eq!(session.stop().await, DebugStopOutcome::Ended);
}

// No ALTER SYSTEM was granted, so DBMS_DEBUG cannot end a routine that runs, and says so.
async fn admits_a_routine_it_cannot_end(fixture: &OracleFixture, connection: &Arc<dyn Connection>) {
    let spin = request(connection, "DBG_SPIN", 0, &[], &DBMS_DEBUG).await;
    let session = begin(connection, spin).await;
    paused(session.first_stop().await);
    let running = session.clone();
    let step = tokio::spawn(async move { running.perform(DebugCommand::Continue).await });
    tokio::time::sleep(Duration::from_secs(1)).await;
    let asked = Instant::now();
    let outcome = session.stop().await;
    assert!(asked.elapsed() < STOP_LIMIT);
    let left = match outcome {
        DebugStopOutcome::Unconfirmed { session } => session,
        DebugStopOutcome::Ended => None,
    }
    .expect("a session that may still run");
    assert_eq!(
        step.await.expect("the step ended"),
        Ok(DebugStop::Failed(DebugFailure::StillRunning {
            session: Some(left.clone())
        }))
    );
    let end = left.end_statement.expect("the statement that ends it");
    let admin = fixture_options_as(
        fixture,
        &fixture.admin_credentials(),
        WorkspaceSettings::workspace(false),
    );
    let admin = dial(admin).await.expect("the administrator's connection");
    // The server may have ended it already, because its connection is closed (26, 30), or ends it when it next looks (31).
    if let Err(error) = apply(admin.as_ref(), WriteKind::SchemaChanges, &[&end]).await {
        let text = error.to_string();
        assert!(
            ["ORA-00026", "ORA-00030", "ORA-00031"]
                .iter()
                .any(|code| text.contains(code)),
            "{text}"
        );
    }
    assert_eq!(left_running(connection).await, [""; 0]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires docker"]
async fn a_start_says_what_it_needs_and_which_protocol_it_took() {
    let fixture = start().await;
    let connection = debugged(&fixture).await;
    setup(connection.as_ref(), UNITS).await;
    needs_privileges(&fixture, &connection).await;
    grant(&fixture, &["GRANT DEBUG CONNECT SESSION TO tablepro"]).await;
    compile(&connection).await;
    let start = request(&connection, "DBG_DOUBLE", 0, &[("P", "1")], &DBMS_DEBUG).await;
    refuses_what_cannot_start(&fixture, &connection, &start).await;
    chooses_a_protocol(&fixture, &connection, &start).await;
    calls_back_from_an_encrypted_connection_only_when_asked(&fixture, &connection, &start).await;
    admits_a_routine_it_cannot_end(&fixture, &connection).await;
}
