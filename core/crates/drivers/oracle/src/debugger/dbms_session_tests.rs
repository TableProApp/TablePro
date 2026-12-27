use std::sync::atomic::{AtomicU32, Ordering};

use tablepro_core::debug::{DebugFailure, DebugServerSession, DebugUnitKind};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::debugger::channel::ChannelError;
use crate::debugger::entry_point::EntryPoint;
use crate::debugger::invocation::Invocation;
use crate::debugger::payload::encode;
use crate::debugger::run::RunParts;
use crate::debugger::scripted_channel::{ScriptedChannel, answer, lost_connection, server_error};
use crate::debugger::unit::Entry;

const INVOCATION: &str = "BEGIN PROBE.RUN_CALC; END;";
const CALLER: [Option<&str>; 6] = [None, None, Some("0"), None, Some("1"), None];
const ROUTINE: [Option<&str>; 6] = [Some("PROBE"), Some("RUN_CALC"), Some("1"), Some("7"), Some("3"), None];
const ABORT: &str = "CONTINUE(l_info, 8192,";
const TO_BREAKPOINT: &str = "CONTINUE(l_info, 0,";

fn unit() -> Unit {
    Unit::new("PROBE", "RUN_CALC", DebugUnitKind::Procedure)
}

fn identity() -> DebugServerSession {
    support::session(42, Some(7), None)
}

fn entry_point() -> EntryPoint {
    EntryPoint {
        entry: Entry {
            unit: unit(),
            subprogram: "RUN_CALC".to_owned(),
            subprogram_id: 1,
        },
        parameters: Vec::new(),
        result: None,
    }
}

fn event(terminated: bool, line: Option<u32>, breakpoint: Option<u32>, frames: &[[Option<&str>; 6]]) -> Pieces {
    let (line, breakpoint) = (line.map(|n| n.to_string()), breakpoint.map(|n| n.to_string()));
    let count = frames.len().to_string();
    let mut fields = vec![
        Some("0"),
        Some(if terminated { "1" } else { "0" }),
        line.as_deref(),
        breakpoint.as_deref(),
        Some(&count),
    ];
    fields.extend(frames.iter().flatten());
    encode(&fields)
}

// Lines 3, 5 and 7 have code. The routine starts at its caller, then stops at its entry on line 3.
fn debugged(sql: &str) -> Result<Pieces, ChannelError> {
    Ok(if sql.contains("GET_LINE_MAP") {
        encode(&[Some("0"), Some("7"), Some("A8")])
    } else if sql.contains("SYNCHRONIZE") {
        event(false, Some(1), None, &[CALLER])
    } else if sql.contains("SET_BREAKPOINT(l_program, 3,") {
        encode(&[Some("0"), Some("1")])
    } else if sql.contains("SET_BREAKPOINT(l_program, 5,") {
        encode(&[Some("0"), Some("2")])
    } else if sql.contains(TO_BREAKPOINT) {
        event(false, Some(3), Some(1), &[CALLER, ROUTINE])
    } else {
        Vec::new()
    })
}

struct Peer {
    session: Arc<DbmsDebugSession>,
    target: Arc<ScriptedChannel>,
    supervisor: Arc<ScriptedChannel>,
}

// The routine's call lasts until the target is aborted, then fails with `ended_with`.
async fn start(
    ended_with: ChannelError,
    breakpoints: &[(Unit, u32)],
    respond: impl Fn(&str) -> Result<Pieces, ChannelError> + Send + Sync + 'static,
) -> Peer {
    let ended = CancellationToken::new();
    let aborted = ended.clone();
    let target = Arc::new(ScriptedChannel::new(move |sql| {
        if sql != INVOCATION {
            return answer(Ok(Vec::new()));
        }
        let (ended, error) = (ended.clone(), ended_with.clone());
        Box::pin(async move {
            ended.cancelled().await;
            Err(error)
        })
    }));
    let supervisor = Arc::new(ScriptedChannel::new(move |sql| {
        if sql.contains(ABORT) {
            aborted.cancel();
            return answer(Ok(event(true, None, None, &[])));
        }
        answer(respond(sql))
    }));
    let run = Run::new(RunParts {
        target: target.clone(),
        helper: supervisor.clone(),
        entry_point: entry_point(),
        invocation: Invocation {
            block: INVOCATION.to_owned(),
            binds: Vec::new(),
        },
        identity: Some(identity()),
        notices: Vec::new(),
        call_end_wait: Duration::from_millis(200),
    });
    let session = DbmsDebugSession::start(run, breakpoints).await.unwrap();
    Peer {
        session,
        target,
        supervisor,
    }
}

fn aborted() -> ChannelError {
    server_error(6_543, "ORA-06543: PL/SQL: execution aborted")
}

fn entry_missed() -> DebugError {
    DebugError::EntryMissed {
        name: "RUN_CALC".to_owned(),
    }
}

fn at_entry() -> Result<DebugStop, DebugError> {
    Ok(DebugStop::Paused(unit().at(3)))
}

// The first answer after the target paused does not read. The target still waits, so the abort ends it there, which
// needs no ALTER SYSTEM.
#[tokio::test(start_paused = true)]
async fn a_stop_aborts_a_target_that_a_failed_first_stop_left_paused() {
    let peer = start(aborted(), &[], |sql| match sql.contains("GET_LINE_MAP") {
        true => Ok(vec![Some("not a payload".to_owned())]),
        false => debugged(sql),
    })
    .await;
    assert_eq!(peer.session.first_stop().await, Err(DebugError::UnreadableAnswer));

    assert_eq!(peer.session.stop().await, DebugStopOutcome::Ended);

    assert!(peer.supervisor.was_sent(ABORT));
    assert!(!peer.supervisor.was_sent("ALTER SYSTEM KILL"));
}

#[tokio::test(start_paused = true)]
async fn only_an_answer_of_the_server_confirms_the_end() {
    for (ended_with, answered) in [(lost_connection(), false), (aborted(), true)] {
        let peer = start(ended_with, &[], debugged).await;
        assert_eq!(peer.session.first_stop().await, at_entry());

        let expected = match answered {
            true => DebugStopOutcome::Ended,
            false => DebugStopOutcome::Unconfirmed {
                session: Some(identity()),
            },
        };
        assert_eq!(peer.session.stop().await, expected);
        assert_eq!(peer.supervisor.was_sent("ALTER SYSTEM KILL SESSION '42,7'"), !answered);
    }
}

// The supervisor saw the end, but the call has not returned. A ROLLBACK would wait behind it without a limit.
#[tokio::test(start_paused = true)]
async fn a_run_whose_call_goes_on_ends_unconfirmed_without_a_rollback() {
    let peer = start(aborted(), &[], |sql| match sql.contains("SYNCHRONIZE") {
        true => Ok(event(true, None, None, &[])),
        false => debugged(sql),
    })
    .await;

    assert_eq!(
        peer.session.first_stop().await,
        Ok(DebugStop::Failed(DebugFailure::StillRunning {
            session: Some(identity())
        }))
    );
    assert!(!peer.target.was_sent("ROLLBACK"));
}

#[tokio::test(start_paused = true)]
async fn a_refused_delete_can_be_tried_again() {
    let refusals = AtomicU32::new(0);
    let peer = start(aborted(), &[(unit(), 5)], move |sql| {
        if sql.contains("DELETE_BREAKPOINT(2)") && refusals.fetch_add(1, Ordering::SeqCst) == 0 {
            return Err(server_error(20_000, "ORA-20000"));
        }
        debugged(sql)
    })
    .await;
    assert_eq!(peer.session.first_stop().await, at_entry());

    assert!(peer.session.remove_breakpoint(&unit(), 5).await.is_err());
    assert_eq!(peer.session.remove_breakpoint(&unit(), 5).await, Ok(()));

    let deletes = peer.supervisor.sent();
    let deletes = deletes.iter().filter(|sql| sql.contains("DELETE_BREAKPOINT(2)"));
    assert_eq!(deletes.count(), 2);
}

// Asked for on line 4, it lands on line 5, and nobody hears that at the start.
#[tokio::test(start_paused = true)]
async fn a_start_breakpoint_is_removed_by_the_line_it_was_asked_for() {
    let peer = start(aborted(), &[(unit(), 4)], debugged).await;
    assert_eq!(peer.session.first_stop().await, at_entry());

    assert_eq!(peer.session.remove_breakpoint(&unit(), 4).await, Ok(()));

    assert!(peer.supervisor.was_sent("DELETE_BREAKPOINT(2)"));
}

#[tokio::test(start_paused = true)]
async fn a_pause_is_kept_alive_until_the_session_ends() {
    let peer = start(aborted(), &[], debugged).await;
    assert_eq!(peer.session.first_stop().await, at_entry());

    tokio::time::sleep(PING_INTERVAL * 3 + Duration::from_secs(1)).await;
    let pings = || {
        peer.supervisor
            .sent()
            .iter()
            .filter(|sql| *sql == statements::PING)
            .count()
    };
    assert_eq!(pings(), 3);

    peer.session.stop().await;
    tokio::time::sleep(PING_INTERVAL * 3).await;
    assert_eq!(pings(), 3);
}

// Each wait of a real supervisor lasts a second. One that answers at once must not be asked faster than that.
#[tokio::test(start_paused = true)]
async fn a_supervisor_that_answers_at_once_is_not_asked_without_a_pause() {
    let peer = start(aborted(), &[], |sql| match sql.contains("SYNCHRONIZE") {
        true => Ok(encode(&[Some("31"), Some("0"), None, None, Some("0")])),
        false => debugged(sql),
    })
    .await;
    let session = peer.session.clone();
    let running = tokio::spawn(async move { session.first_stop().await });

    tokio::time::sleep(Duration::from_secs(60)).await;

    let asked = peer.supervisor.sent();
    let waits = asked.iter().filter(|sql| sql.contains("SYNCHRONIZE")).count();
    assert!((55..=62).contains(&waits), "{waits} waits in a minute");
    peer.session.stop().await;
    assert!(running.await.unwrap().is_ok());
}

#[tokio::test(start_paused = true)]
async fn stops_that_never_show_a_place_end_in_an_error_and_can_be_stopped() {
    let peer = start(aborted(), &[], |sql| match sql.contains(TO_BREAKPOINT) {
        true => Ok(event(false, Some(1), None, &[CALLER])),
        false => debugged(sql),
    })
    .await;

    assert_eq!(peer.session.first_stop().await, Err(entry_missed()));

    assert_eq!(peer.session.stop().await, DebugStopOutcome::Ended);
    assert!(peer.supervisor.was_sent(ABORT));
    assert!(peer.supervisor.is_closed() && peer.target.is_closed());
}

// The package's initialization calls the entry point on its way, one level below our own block.
#[tokio::test(start_paused = true)]
async fn a_call_from_elsewhere_is_not_the_entry() {
    let continued = AtomicU32::new(0);
    let peer = start(aborted(), &[], move |sql| {
        if sql.contains(TO_BREAKPOINT) && continued.fetch_add(1, Ordering::SeqCst) == 0 {
            return Ok(event(false, Some(3), Some(1), &[CALLER, ROUTINE, ROUTINE]));
        }
        debugged(sql)
    })
    .await;

    assert_eq!(peer.session.first_stop().await, at_entry());

    assert_eq!(peer.session.stack().await.unwrap().len(), 1);
}

// GET_LINE_MAP knows no line of a wrapped unit, and stepping never reaches it.
#[tokio::test(start_paused = true)]
async fn an_entry_that_is_never_reached_leaves_the_target_where_it_is() {
    let peer = start(aborted(), &[], |sql| {
        Ok(match sql {
            sql if sql.contains("GET_LINE_MAP") => encode(&[Some("1"), None]),
            sql if sql.contains("CONTINUE(") => event(false, Some(1), None, &[CALLER]),
            sql => return debugged(sql),
        })
    })
    .await;

    assert_eq!(peer.session.first_stop().await, Err(entry_missed()));

    assert!(!peer.supervisor.was_sent(TO_BREAKPOINT));
    assert_eq!(peer.session.stop().await, DebugStopOutcome::Ended);
}

#[tokio::test(start_paused = true)]
async fn an_empty_answer_is_an_error() {
    let peer = start(aborted(), &[], |_| Ok(Vec::new())).await;

    assert_eq!(peer.session.first_stop().await, Err(DebugError::UnreadableAnswer));
    assert_eq!(peer.session.stop().await, DebugStopOutcome::Ended);
}

// A target that does not listen, and a kill that is refused.
#[tokio::test(start_paused = true)]
async fn a_stop_that_cannot_end_the_routine_answers_within_its_budget() {
    let peer = start(aborted(), &[], |sql| match sql {
        sql if sql.contains("SYNCHRONIZE") => Ok(encode(&[Some("31"), Some("0"), None, None, Some("0")])),
        sql if sql.starts_with("ALTER SYSTEM") => Err(server_error(1_031, "ORA-01031: insufficient privileges")),
        sql => debugged(sql),
    })
    .await;
    let session = peer.session.clone();
    let running = tokio::spawn(async move { session.first_stop().await });
    tokio::task::yield_now().await;

    let asked = Instant::now();
    let outcome = peer.session.stop().await;

    let unconfirmed = Some(identity());
    assert_eq!(
        outcome,
        DebugStopOutcome::Unconfirmed {
            session: unconfirmed.clone()
        }
    );
    assert!(asked.elapsed() <= STOP_BUDGET);
    assert_eq!(
        running.await.unwrap(),
        Ok(DebugStop::Failed(DebugFailure::StillRunning { session: unconfirmed }))
    );
    assert!(!peer.target.was_sent("ROLLBACK"));
}
