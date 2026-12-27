use tablepro_core::debug::DebugUnitKind;

use super::*;
use crate::debugger::payload::encode;

fn payload(fields: &[Option<&str>]) -> Payload {
    Payload::from_pieces(&encode(fields)).unwrap()
}

fn event(fields: &[Option<&str>]) -> Event {
    Event::read(payload(fields)).unwrap()
}

fn body(name: &str) -> Unit {
    Unit::new("PROBE", name, DebugUnitKind::PackageBody)
}

// A stop at the breakpoint on ADD_TAX line 6, called from RUN line 14.
#[test]
fn a_pause_reads_the_place_and_the_backtrace() {
    let paused = event(&[
        Some("0"),
        Some("0"),
        Some("6"),
        Some("1"),
        Some("3"),
        None,
        None,
        Some("0"),
        Some("0"),
        Some("1"),
        None,
        Some("PROBE"),
        Some("PKG_CALC"),
        Some("2"),
        Some("11"),
        Some("14"),
        Some("RUN"),
        Some("PROBE"),
        Some("PKG_CALC"),
        Some("2"),
        Some("11"),
        Some("6"),
        Some("ADD_TAX"),
    ]);

    assert!(paused.is_pause() && !paused.timed_out());
    assert_eq!(paused.breakpoint, Some(1));
    assert_eq!(paused.location(), Some((&body("PKG_CALC"), 6)));
    assert_eq!(paused.backtrace.len(), 3);
    assert_eq!(paused.backtrace[0].unit, None);
    assert_eq!(paused.backtrace[1].subprogram.as_deref(), Some("RUN"));
}

#[test]
fn an_end_and_a_timeout_are_no_pause() {
    let ended = event(&[Some("0"), Some("1"), None, None, Some("0")]);
    assert!(!ended.is_pause() && !ended.timed_out());
    let waiting = event(&[Some("31"), Some("0"), None, None, Some("0")]);
    assert!(waiting.timed_out() && !waiting.is_pause());
}

#[test]
fn an_answer_cut_short_is_unreadable() {
    let cut = payload(&[Some("0"), Some("0"), Some("6"), Some("1"), Some("2"), Some("PROBE")]);
    assert_eq!(Event::read(cut), Err(DebugError::UnreadableAnswer));
}

#[test]
fn each_way_to_go_on_has_the_break_flags_that_were_measured() {
    for (how, call) in [
        (Resume::OutOfCall, "SYS.DBMS_DEBUG.CONTINUE(l_info, 512, 14)"),
        (Resume::ToNextLine, "SYS.DBMS_DEBUG.CONTINUE(l_info, 32, 14)"),
        (Resume::IntoCall, "SYS.DBMS_DEBUG.CONTINUE(l_info, 12, 14)"),
        (Resume::Abort, "SYS.DBMS_DEBUG.CONTINUE(l_info, 8192, 14)"),
        (Resume::Synchronize, "SYS.DBMS_DEBUG.SYNCHRONIZE(l_info, 14)"),
    ] {
        assert!(resume(how).contains(call), "{how:?}");
    }
}

// Otherwise an app that went away leaves its target waiting for good.
#[test]
fn a_target_aborts_when_its_supervisor_goes_quiet_and_is_pinged_before() {
    let setup = target_setup();
    assert!(setup.contains("SET_TIMEOUT_BEHAVIOUR(3)"));
    assert!(setup.contains("SET_TIMEOUT(30)"));
    assert!(setup.contains("'CALL SYS.DBMS_DEBUG.DEBUG_ON()'"));
    assert!(PING_INTERVAL.as_secs() * 2 < TARGET_TIMEOUT_SECONDS);
    assert!(SUPERVISOR_TIMEOUT < PING_INTERVAL);
}

#[test]
fn a_line_map_names_the_lines_with_code() {
    let lines = |fields: &[Option<&str>]| read_line_map(payload(fields)).unwrap().map(|(lines, _)| lines);

    let measured: Vec<u32> = (1..=21).filter(|line| *line != 4).collect();
    assert_eq!(lines(&[Some("0"), Some("22"), Some("EEFF3F")]), Some(measured));
    assert_eq!(lines(&[Some("0"), Some("8"), Some("FE")]), Some((1..=7).collect()));
    assert_eq!(
        lines(&[Some("0"), Some("16"), Some("02"), Some("01")]),
        Some(vec![1, 8]),
        "a long map comes in several fields"
    );
    assert_eq!(lines(&[Some("0"), Some("0"), None]), Some(Vec::new()));
    assert_eq!(lines(&[Some("16"), None]), None);
}

#[test]
fn a_status_says_what_a_value_is() {
    let fields =
        ["0", "1", "32", "", "18", "", "3", "", "40", "", "33", ""].map(|field| Some(field).filter(|f| !f.is_empty()));
    assert_eq!(
        read_values(payload(&fields), 6).unwrap(),
        [
            Some(DebugValue::Text(Some("1".to_owned()))),
            Some(DebugValue::Text(None)),
            Some(DebugValue::Collection(None)),
            None,
            Some(DebugValue::Text(None)),
            Some(DebugValue::Unreadable),
        ]
    );
}

#[test]
fn a_breakpoint_the_server_refused_has_no_number() {
    assert_eq!(read_breakpoint(payload(&[Some("0"), Some("4")])), Ok(Some(4)));
    assert_eq!(read_breakpoint(payload(&[Some("12"), Some("0")])), Ok(None));
}

#[test]
fn a_unit_is_quoted_and_a_variable_is_bound() {
    let set = set_breakpoint(&body("O'NEIL"), 6);
    assert!(set.contains("l_program.Namespace := 2;"));
    assert!(set.contains("l_program.Name := 'O''NEIL';"));
    assert!(set.contains("SET_BREAKPOINT(l_program, 6, l_number)"));

    let (block, binds) = values(&[
        ValueRequest {
            name: "\"a.b\"".to_owned(),
            scope: Scope::Frame(0),
        },
        ValueRequest {
            name: "G_RATE".to_owned(),
            scope: Scope::Package(body("PKG_CALC")),
        },
    ]);
    assert!(block.contains("GET_VALUE(:1, 0, l_value, NULL)"));
    assert!(block.contains("GET_VALUE(:2, l_handle, l_value, NULL)"));
    assert!(!block.contains("a.b") && !block.contains("G_RATE"));
    assert_eq!(binds, ["\"a.b\"", "G_RATE"]);
}

// PL/SQL wants a block's variables before its subprograms.
#[test]
fn the_payload_helper_is_declared_last() {
    let request = ValueRequest {
        name: "X".to_owned(),
        scope: Scope::Frame(0),
    };
    for block in [
        resume(Resume::ToBreakpoint),
        set_breakpoint(&body("P"), 1),
        line_map(&body("P")),
        values(&[request]).0,
    ] {
        let helper = block.find("PROCEDURE put").unwrap();
        assert!(block.find("l_status BINARY_INTEGER;").unwrap() < helper);
    }
}

// On 11.2 a paused target takes up to 2 seconds to answer now and then.
#[test]
fn a_question_gets_longer_than_a_wait() {
    let block = resume(Resume::ToNextLine);
    let at = |text: &str| block.find(text).unwrap();

    let short = at("SET_TIMEOUT(1)");
    let long = at("SET_TIMEOUT(10)");
    assert!(short < at("CONTINUE(") && at("CONTINUE(") < long && long < at("PRINT_BACKTRACE"));
    assert!(attach().contains("SET_TIMEOUT(10)"));
}
