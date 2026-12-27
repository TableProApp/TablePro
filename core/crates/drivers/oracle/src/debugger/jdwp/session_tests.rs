use tablepro_core::debug::{DebugFailure, DebugServerSession};
use tokio_util::sync::CancellationToken;

use super::super::connection::{Connection, REPLY_TIMEOUT};
use super::super::packet::{IdKind, IdSizes, Writer};
use super::super::recording;
use super::super::requests::{self};
use super::super::responding_peer::{Answer, RespondingPeer, Sent};
use super::*;
use crate::debugger::channel::ChannelError;
use crate::debugger::entry_point::EntryPoint;
use crate::debugger::invocation::Invocation;
use crate::debugger::payload::encode;
use crate::debugger::run::RunParts;
use crate::debugger::scripted_channel::{ScriptedChannel, answer, lost_connection, server_error};
use crate::debugger::unit::Entry;

const INVOCATION: &str = "BEGIN PROBE.PKG_CALC.RUN; END;";
const SIZES: IdSizes = IdSizes::ORACLE;
const CLASS: u64 = 2;
const RUN_METHOD: u64 = 5;

fn body_unit() -> Unit {
    Unit::new("PROBE", "PKG_CALC", DebugUnitKind::PackageBody)
}

fn identity() -> DebugServerSession {
    support::session(42, Some(7), None)
}

// A server whose PKG_CALC body has one subprogram, RUN, with code on `lines`. It suspends in RUN once it is told to go
// on after the routine was called.
struct Server {
    lines: Vec<u32>,
    is_loaded: Arc<Mutex<bool>>,
    refuse_clear: Arc<Mutex<bool>>,
    refuse_breakpoint: bool,
    // How deep each stop in RUN is, the last for every later one.
    depths: Vec<usize>,
    // The line each breakpoint request is on.
    breakpoints: Arc<Mutex<Vec<(i32, i64)>>>,
    requests: i32,
}

impl Server {
    fn new(lines: &[u32], is_loaded: bool) -> Self {
        Self {
            lines: lines.to_vec(),
            is_loaded: Arc::new(Mutex::new(is_loaded)),
            refuse_clear: Arc::default(),
            refuse_breakpoint: false,
            depths: vec![2],
            breakpoints: Arc::default(),
            requests: 0,
        }
    }

    fn respond(&mut self, sent: &Sent) -> Option<Answer> {
        let mut writer = Writer::new(SIZES);
        match sent.command {
            requests::ID_SIZES => return Some(greeting()),
            requests::CLASSES_BY_SIGNATURE => {
                let is_loaded = *self.is_loaded.lock().unwrap();
                writer.i32(is_loaded.into());
                if is_loaded {
                    writer.u8(1);
                    writer.id(CLASS, IdKind::ReferenceType);
                    writer.i32(7);
                }
            }
            requests::METHODS => {
                writer.i32(1);
                writer.id(RUN_METHOD, IdKind::Method);
                writer.string("RUN");
                writer.string("()V");
                writer.i32(9);
            }
            requests::LINE_TABLE => {
                writer.i64(0);
                writer.i64(0);
                writer.count(self.lines.len());
                for line in &self.lines {
                    writer.i64(i64::from(*line));
                    writer.i32(i32::try_from(*line).unwrap());
                }
            }
            // INVALID_EVENT_TYPE, with the session still up.
            requests::CLEAR_EVENT if std::mem::take(&mut *self.refuse_clear.lock().unwrap()) => {
                return Some(Answer::refused(102));
            }
            requests::FRAMES => {
                let depth = match self.depths.len() {
                    1 => self.depths[0],
                    _ => self.depths.remove(0),
                };
                writer.count(depth);
                for frame in 0..depth {
                    writer.id(u64::try_from(frame).unwrap() + 1, IdKind::Frame);
                    writer.location(Location::new(CLASS, RUN_METHOD, 3));
                }
            }
            requests::SET_EVENT
                if self.refuse_breakpoint && sent.body.first() == Some(&(EventKind::Breakpoint as u8)) =>
            {
                return Some(Answer::refused(35));
            }
            requests::SET_EVENT => {
                self.requests += 1;
                if sent.body.first() == Some(&(EventKind::Breakpoint as u8)) {
                    // A breakpoint request ends with its code index, which is the line.
                    let index = sent.body.last_chunk().copied().map(i64::from_be_bytes).unwrap();
                    self.breakpoints.lock().unwrap().push((self.requests, index));
                }
                writer.i32(self.requests);
            }
            _ => {}
        }
        Some(Answer::reply(writer.data))
    }
}

fn greeting() -> Answer {
    Answer {
        before: vec![recording::body(recording::VM_START_EVENT)],
        ..Answer::reply(recording::body(recording::ID_SIZES_REPLY))
    }
}

fn stopped(request: i32, line: i64) -> Vec<u8> {
    let mut writer = Writer::new(SIZES);
    writer.u8(2);
    writer.i32(1);
    writer.u8(EventKind::Breakpoint as u8);
    writer.i32(request);
    writer.id(1, IdKind::Object);
    writer.location(Location::new(CLASS, RUN_METHOD, line));
    writer.data
}

fn prepared() -> Vec<u8> {
    let mut writer = Writer::new(SIZES);
    writer.u8(2);
    writer.i32(1);
    writer.u8(EventKind::ClassPrepare as u8);
    writer.i32(1);
    writer.id(1, IdKind::Object);
    writer.u8(1);
    writer.id(CLASS, IdKind::ReferenceType);
    writer.string(&body_unit().class_signature());
    writer.i32(7);
    writer.data
}

struct Peer {
    session: Arc<JdwpSession>,
    server: RespondingPeer,
    target: Arc<ScriptedChannel>,
    helper: Arc<ScriptedChannel>,
}

// The routine's call fails with `ended_with` once the socket closes, as a real one does.
async fn open(ended_with: ChannelError, respond: impl FnMut(&Sent) -> Option<Answer> + Send + 'static) -> Peer {
    let (server, stream) = RespondingPeer::start(respond);
    let accepted = Connection::open(stream, REPLY_TIMEOUT).await.unwrap();
    let closed = server.closed.clone();
    let target = Arc::new(ScriptedChannel::new(move |sql| {
        if sql != INVOCATION {
            return answer(Ok(Vec::new()));
        }
        let (closed, error) = (closed.clone(), ended_with.clone());
        Box::pin(async move {
            closed.cancelled().await;
            Err(error)
        })
    }));
    // Lines 3, 5 and 6 have code in DBMS_DEBUG's line map.
    let helper = Arc::new(ScriptedChannel::new(|sql| {
        answer(Ok(match sql.contains("GET_LINE_MAP") {
            true => encode(&[Some("0"), Some("6"), Some("68")]),
            false => Vec::new(),
        }))
    }));
    let run = Run::new(RunParts {
        target: target.clone(),
        helper: helper.clone(),
        entry_point: EntryPoint {
            entry: Entry {
                unit: body_unit(),
                subprogram: "RUN".to_owned(),
                subprogram_id: 3,
            },
            parameters: Vec::new(),
            result: None,
        },
        invocation: Invocation {
            block: INVOCATION.to_owned(),
            binds: Vec::new(),
        },
        identity: Some(identity()),
        notices: Vec::new(),
        call_end_wait: Duration::from_millis(200),
    });
    let session = JdwpSession::open(JdwpParts {
        run,
        accepted,
        connect_call: RoutineCall::start(async { Ok(()) }),
    })
    .await
    .unwrap();
    Peer {
        session,
        server,
        target,
        helper,
    }
}

fn ended_by_server() -> ChannelError {
    server_error(30_687, "ORA-30687: session terminated by debugger")
}

fn clears(peer: &Peer) -> Vec<Vec<u8>> {
    peer.server
        .sent()
        .into_iter()
        .filter(|sent| sent.command == requests::CLEAR_EVENT)
        .map(|sent| sent.body)
        .collect()
}

fn clear_of(breakpoints: &Mutex<Vec<(i32, i64)>>, line: i64) -> Vec<u8> {
    let breakpoints = breakpoints.lock().unwrap();
    let (request, _) = breakpoints.iter().rfind(|(_, on)| *on == line).unwrap();
    requests::clear(EventKind::Breakpoint, *request, SIZES)
}

// Line 4 has no code, so the breakpoint sent at the start lands on line 5, and nobody hears that.
#[tokio::test(start_paused = true)]
async fn a_start_breakpoint_is_removed_by_the_line_it_was_asked_for() {
    let mut server = Server::new(&[3, 5, 6], true);
    let placed = server.breakpoints.clone();
    let peer = open(ended_by_server(), move |sent| server.respond(sent)).await;
    peer.session.start(&[(body_unit(), 4)]).await.unwrap();

    peer.session.remove_breakpoint(&body_unit(), 4).await.unwrap();

    assert_eq!(clears(&peer), [clear_of(&placed, 5)]);
    assert_eq!(peer.session.stop().await, DebugStopOutcome::Ended);
}

// The line map places line 4 on line 5. The class's own table then moves it to line 6 when the unit loads.
#[tokio::test(start_paused = true)]
async fn a_waiting_breakpoint_is_removed_by_its_line_after_its_unit_loads() {
    let mut server = Server::new(&[3, 6], false);
    let (placed, loaded) = (server.breakpoints.clone(), server.is_loaded.clone());
    let peer = open(ended_by_server(), move |sent| server.respond(sent)).await;
    peer.session.start(&[(body_unit(), 4)]).await.unwrap();

    *loaded.lock().unwrap() = true;
    assert_eq!(peer.session.set_breakpoint(&body_unit(), 3).await, Ok(Some(3)));
    peer.session.remove_breakpoint(&body_unit(), 4).await.unwrap();

    assert_eq!(clears(&peer), [clear_of(&placed, 6)]);
    assert_eq!(
        peer.session.notices().next().await,
        Some(DebugNotice::BreakpointMoved {
            unit: body_unit().described(),
            from: 5,
            to: 6
        })
    );
}

#[tokio::test(start_paused = true)]
async fn a_breakpoint_two_lines_landed_on_stays_until_both_are_removed() {
    let mut server = Server::new(&[3, 5, 6], true);
    let placed = server.breakpoints.clone();
    let peer = open(ended_by_server(), move |sent| server.respond(sent)).await;
    peer.session.start(&[(body_unit(), 4), (body_unit(), 5)]).await.unwrap();

    peer.session.remove_breakpoint(&body_unit(), 4).await.unwrap();
    assert!(clears(&peer).is_empty());
    peer.session.remove_breakpoint(&body_unit(), 5).await.unwrap();
    assert_eq!(clears(&peer), [clear_of(&placed, 5)]);
}

#[tokio::test(start_paused = true)]
async fn a_refused_clear_can_be_tried_again() {
    let mut server = Server::new(&[3, 5, 6], true);
    let (placed, refuse) = (server.breakpoints.clone(), server.refuse_clear.clone());
    let peer = open(ended_by_server(), move |sent| server.respond(sent)).await;
    peer.session.start(&[]).await.unwrap();
    assert_eq!(peer.session.set_breakpoint(&body_unit(), 4).await, Ok(Some(5)));
    *refuse.lock().unwrap() = true;

    assert_eq!(
        peer.session.remove_breakpoint(&body_unit(), 5).await,
        Err(DebugError::DebuggerRefused { number: 102 })
    );
    peer.session.remove_breakpoint(&body_unit(), 5).await.unwrap();

    assert_eq!(clears(&peer), [clear_of(&placed, 5), clear_of(&placed, 5)]);
}

// A logon trigger that ran the package loads it before CONNECT_TCP, and then no event announces it.
#[tokio::test(start_paused = true)]
async fn a_unit_loaded_before_gets_its_entry_breakpoint_before_the_target_goes_on() {
    let mut server = Server::new(&[3, 5, 6], true);
    let peer = open(ended_by_server(), move |sent| server.respond(sent)).await;
    peer.session.start(&[]).await.unwrap();

    let sent = peer.server.sent();
    let breakpoint = sent.iter().position(|sent| {
        sent.command == requests::SET_EVENT && sent.body.first() == Some(&(EventKind::Breakpoint as u8))
    });
    let resume = sent.iter().position(|sent| sent.command == requests::RESUME);
    assert!(breakpoint.unwrap() < resume.unwrap());
}

#[tokio::test(start_paused = true)]
async fn the_first_stop_is_the_entry_point_and_the_next_a_breakpoint() {
    let mut server = Server::new(&[3, 5, 6], true);
    let placed = server.breakpoints.clone();
    let hits = placed.clone();
    let mut resumes = 0;
    let peer = open(ended_by_server(), move |sent| {
        let mut answer = server.respond(sent)?;
        if sent.command == requests::RESUME {
            resumes += 1;
            let line = match resumes {
                1 => 3,
                2 => 5,
                _ => return Some(answer),
            };
            let request = hits
                .lock()
                .unwrap()
                .iter()
                .find(|(_, on)| *on == line)
                .map(|(id, _)| *id)?;
            answer.after.push(stopped(request, line));
        }
        Some(answer)
    })
    .await;
    peer.session.start(&[(body_unit(), 5)]).await.unwrap();

    assert_eq!(
        peer.session.first_stop().await,
        Ok(DebugStop::Paused(body_unit().at(3)))
    );
    assert_eq!(
        clears(&peer),
        [clear_of(&placed, 3)],
        "the entry's own breakpoint is gone"
    );
    assert_eq!(
        peer.session.perform(DebugCommand::Continue).await,
        Ok(DebugStop::Paused(body_unit().at(5)))
    );
    assert_eq!(peer.session.stop().await, DebugStopOutcome::Ended);
}

fn resumes(peer: &Peer) -> usize {
    let sent = peer.server.sent();
    sent.iter().filter(|sent| sent.command == requests::RESUME).count()
}

// Nothing would hold the routine, so a target that is already past CONNECT_TCP must not be told to go on.
#[tokio::test(start_paused = true)]
async fn an_entry_that_takes_no_breakpoint_is_never_run() {
    let refusing = Server {
        refuse_breakpoint: true,
        ..Server::new(&[3], true)
    };
    let missed = DebugError::EntryMissed { name: "RUN".to_owned() };
    for (mut server, expected) in [
        (Server::new(&[], true), missed),
        (refusing, DebugError::DebuggerRefused { number: 35 }),
    ] {
        let peer = open(ended_by_server(), move |sent| server.respond(sent)).await;

        assert_eq!(peer.session.start(&[]).await, Err(expected));

        assert_eq!(resumes(&peer), 0);
        peer.session.stop().await;
        assert!(peer.target.is_closed() && peer.helper.is_closed());
    }
}

// The unit loads as the routine is called, and only then does its line table turn out empty.
#[tokio::test(start_paused = true)]
async fn an_entry_that_loads_without_lines_is_left_suspended() {
    let mut server = Server::new(&[], false);
    let mut resumed = 0;
    let peer = open(ended_by_server(), move |sent| {
        let mut answer = server.respond(sent)?;
        if sent.command == requests::RESUME {
            resumed += 1;
            if resumed == 1 {
                answer.after.push(prepared());
            }
        }
        Some(answer)
    })
    .await;
    peer.session.start(&[]).await.unwrap();

    assert_eq!(
        peer.session.first_stop().await,
        Err(DebugError::EntryMissed { name: "RUN".to_owned() })
    );

    assert_eq!(resumes(&peer), 1);
    assert_eq!(peer.session.stop().await, DebugStopOutcome::Ended);
    assert!(!peer.target.was_sent("COMMIT"));
}

// The package's initialization calls the entry point on its way, one level below our own block.
#[tokio::test(start_paused = true)]
async fn a_call_from_elsewhere_is_not_the_entry() {
    let mut server = Server {
        depths: vec![3, 2],
        ..Server::new(&[3], true)
    };
    let placed = server.breakpoints.clone();
    let peer = open(ended_by_server(), move |sent| {
        let mut answer = server.respond(sent)?;
        if sent.command == requests::RESUME {
            let request = placed.lock().unwrap().first().map(|(request, _)| *request)?;
            answer.after.push(stopped(request, 3));
        }
        Some(answer)
    })
    .await;
    peer.session.start(&[]).await.unwrap();

    assert_eq!(
        peer.session.first_stop().await,
        Ok(DebugStop::Paused(body_unit().at(3)))
    );

    assert_eq!(resumes(&peer), 2);
    peer.session.stop().await;
}

// A server that stops for ever where nothing can be shown.
#[tokio::test(start_paused = true)]
async fn stops_that_never_show_a_place_end_the_session() {
    let mut server = Server::new(&[3, 5, 6], true);
    let peer = open(ended_by_server(), move |sent| {
        let mut answer = server.respond(sent)?;
        if sent.command == requests::RESUME {
            answer.after.push(stopped(9_999, 3));
        }
        Some(answer)
    })
    .await;
    peer.session.start(&[]).await.unwrap();

    assert_eq!(peer.session.first_stop().await, Err(DebugError::MalformedReply));
    peer.server.closed.cancelled().await;
}

#[tokio::test(start_paused = true)]
async fn a_command_the_server_refuses_fails_the_start_with_its_number() {
    let peer = open(ended_by_server(), |sent| {
        Some(match sent.command {
            requests::ID_SIZES => greeting(),
            _ => Answer::refused(99),
        })
    })
    .await;

    assert_eq!(
        peer.session.start(&[]).await,
        Err(DebugError::DebuggerRefused { number: 99 })
    );
}

#[tokio::test(start_paused = true)]
async fn a_start_against_a_silent_server_ends_and_closes_the_socket() {
    let peer = open(ended_by_server(), |sent| {
        (sent.command == requests::ID_SIZES).then(greeting)
    })
    .await;

    assert_eq!(peer.session.start(&[]).await, Err(DebugError::DebuggerSilent));

    peer.server.closed.cancelled().await;
}

// The routine sleeps on the server and never sees the socket close. A ROLLBACK would wait for the sleep.
#[tokio::test(start_paused = true)]
async fn a_socket_that_closes_during_a_long_call_ends_the_run_unconfirmed() {
    let mut server = Server::new(&[3], true);
    let peer = open(ended_by_server(), move |sent| server.respond(sent)).await;
    peer.session.start(&[]).await.unwrap();
    let sleeping = CancellationToken::new();
    let still = sleeping.clone();
    let call = RoutineCall::start(async move {
        still.cancelled().await;
        Ok(Vec::new())
    });
    assert!(matches!(peer.session.run.begin(Phase::Ready), Ok(None)));
    peer.session.run.adopt_call(call.clone());
    let closing = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        peer.server.close();
    };

    let (stop, ()) = tokio::join!(peer.session.run_on(&call, true), closing);

    assert_eq!(
        stop,
        Ok(DebugStop::Failed(DebugFailure::StillRunning {
            session: Some(identity())
        }))
    );
    assert!(!peer.target.was_sent("ROLLBACK"));
    sleeping.cancel();
}

#[tokio::test(start_paused = true)]
async fn only_an_answer_of_the_server_confirms_the_end() {
    for (ended_with, answered) in [(lost_connection(), false), (ended_by_server(), true)] {
        let mut server = Server::new(&[3], true);
        let peer = open(ended_with, move |sent| server.respond(sent)).await;
        peer.session.start(&[]).await.unwrap();
        let session = peer.session.clone();
        let running = tokio::spawn(async move { session.first_stop().await });
        tokio::time::sleep(Duration::from_secs(1)).await;

        let session = Some(identity());
        let (outcome, failure) = match answered {
            true => (DebugStopOutcome::Ended, DebugFailure::Stopped),
            false => (
                DebugStopOutcome::Unconfirmed {
                    session: session.clone(),
                },
                DebugFailure::StillRunning { session },
            ),
        };
        assert_eq!(peer.session.stop().await, outcome);
        assert_eq!(running.await.unwrap(), Ok(DebugStop::Failed(failure)));
        assert_eq!(peer.helper.was_sent("ALTER SYSTEM KILL SESSION '42,7'"), !answered);
    }
}

#[tokio::test(start_paused = true)]
async fn a_stop_ends_a_call_that_still_waits_for_its_reply() {
    let peer = open(ended_by_server(), |sent| {
        (sent.command == requests::ID_SIZES).then(greeting)
    })
    .await;
    let session = peer.session.clone();
    let waiting = tokio::spawn(async move { session.set_breakpoint(&body_unit(), 4).await });
    tokio::time::sleep(Duration::from_millis(100)).await;

    let asked = Instant::now();
    assert_eq!(peer.session.stop().await, DebugStopOutcome::Ended);

    assert_eq!(waiting.await.unwrap(), Err(DebugError::Ended));
    assert!(asked.elapsed() < STOP_BUDGET);
}

#[tokio::test(start_paused = true)]
async fn two_stops_share_one_outcome_and_nothing_is_sent_after_them() {
    let mut server = Server::new(&[3], true);
    let peer = open(ended_by_server(), move |sent| server.respond(sent)).await;
    let before = peer.server.sent().len();

    let outcomes = tokio::join!(peer.session.stop(), peer.session.stop());

    assert_eq!(outcomes, (DebugStopOutcome::Ended, DebugStopOutcome::Ended));
    assert_eq!(
        peer.session.set_breakpoint(&body_unit(), 4).await,
        Err(DebugError::Ended)
    );
    assert_eq!(peer.session.source(&body_unit()).await, Err(DebugError::Ended));
    assert_eq!(peer.server.sent().len(), before);
}

// One slot the server cannot read fails the whole request. Each is then read alone.
#[tokio::test(start_paused = true)]
async fn a_slot_that_does_not_read_costs_only_itself() {
    let mut table = Writer::new(SIZES);
    table.i32(0);
    table.i32(3);
    for slot in 0..3 {
        table.i64(3);
        table.string(["A", "B", "C"][slot]);
        table.string("L$Oracle/Builtin/NUMBER;");
        table.i32(9);
        table.i32(i32::try_from(slot).unwrap());
    }
    let peer = open(ended_by_server(), move |sent| {
        if sent.command == requests::VARIABLE_TABLE {
            return Some(Answer::reply(table.data.clone()));
        }
        if sent.command != requests::FRAME_VALUES {
            return Some(greeting());
        }
        // The thread, the frame and the count come first, then each slot with its tag.
        let slots: Vec<u8> = sent.body[16..].chunks(5).map(|slot| slot[3]).collect();
        if slots.contains(&1) {
            return Some(Answer::refused(35));
        }
        let mut values = Writer::new(SIZES);
        values.count(slots.len());
        for slot in slots {
            values.u8(b'L');
            values.id(u64::from(slot) + 10, IdKind::Object);
        }
        Some(Answer::reply(values.data))
    })
    .await;
    let slots = peer.session.vm.slots(CLASS, RUN_METHOD).await.unwrap();
    let slots: Vec<_> = slots.iter().collect();

    let values = peer.session.vm.frame_values(1, 1, &slots).await.unwrap();

    use super::super::packet::JdwpValue::Object;
    assert_eq!(values, [Some(Object(10)), None, Some(Object(12))]);
}
