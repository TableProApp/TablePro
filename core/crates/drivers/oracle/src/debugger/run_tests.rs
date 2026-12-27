use tablepro_core::debug::DebugUnitKind;

use super::*;
use crate::debugger::payload::encode;
use crate::debugger::scripted_channel::{ScriptedChannel, answer, lost_connection, server_error};
use crate::debugger::support::{self, STOP_BUDGET};
use crate::debugger::unit::{Entry, Unit};

const INVOCATION: &str = "BEGIN PROBE.RUN_CALC; END;";

fn identity() -> DebugServerSession {
    support::session(42, Some(7), None)
}

fn unconfirmed() -> DebugStopOutcome {
    DebugStopOutcome::Unconfirmed {
        session: Some(identity()),
    }
}

struct Peer {
    run: Arc<Run>,
    target: Arc<ScriptedChannel>,
    helper: Arc<ScriptedChannel>,
}

// A run whose call returned `returned` and whose COMMIT is answered by `commit`, or never.
fn ended(returned: CallResult<Pieces>, commit: Option<Result<(), ChannelError>>) -> Peer {
    let target = Arc::new(ScriptedChannel::new(move |sql| match (sql, &commit) {
        (INVOCATION, _) => answer(returned.clone()),
        ("COMMIT", Some(commit)) => answer(commit.clone().map(|()| Vec::new())),
        ("COMMIT", None) => Box::pin(std::future::pending()),
        _ => answer(Ok(Vec::new())),
    }));
    let helper = Arc::new(ScriptedChannel::silent());
    let run = Run::new(RunParts {
        target: target.clone(),
        helper: helper.clone(),
        entry_point: EntryPoint {
            entry: Entry {
                unit: Unit::new("PROBE", "RUN_CALC", DebugUnitKind::Procedure),
                subprogram: "RUN_CALC".to_owned(),
                subprogram_id: 1,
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
    assert_eq!(run.begin(Phase::Ready), Ok(None));
    Peer {
        run: Arc::new(run),
        target,
        helper,
    }
}

fn succeeded() -> CallResult<Pieces> {
    Ok(encode(&[Some("S"), None, Some("0")]))
}

impl Peer {
    async fn conclude(&self) -> Result<DebugStop, DebugError> {
        self.run.start_call();
        self.run.conclude(async {}).await
    }

    async fn stop(&self) -> DebugStopOutcome {
        assert!(self.run.begin_stop());
        let deadline = Instant::now() + STOP_BUDGET - STOP_CLEANUP;
        self.run.own_end(deadline).await.expect("the routine ended first")
    }

    fn holds_no_connection(&self) -> bool {
        self.target.is_closed() && self.helper.is_closed()
    }
}

#[tokio::test(start_paused = true)]
async fn a_routine_that_was_held_is_committed_and_its_connections_close() {
    let peer = ended(succeeded(), Some(Ok(())));
    peer.run.pause();

    assert_eq!(peer.conclude().await, Ok(DebugStop::Finished(Vec::new())));

    assert!(peer.target.was_sent("COMMIT"));
    assert!(peer.run.has_ended());
    assert!(peer.holds_no_connection());
    assert_eq!(peer.run.readable(async { Ok(()) }).await, Err(DebugError::Ended));
    assert_eq!(peer.stop().await, DebugStopOutcome::Ended);
}

#[tokio::test(start_paused = true)]
async fn a_routine_nobody_saw_is_rolled_back() {
    let peer = ended(succeeded(), Some(Ok(())));

    let name = "RUN_CALC".to_owned();
    assert_eq!(peer.conclude().await, Err(DebugError::EntryMissed { name }));

    assert!(peer.target.was_sent("ROLLBACK"));
    assert!(!peer.target.was_sent("COMMIT"));
    assert!(peer.holds_no_connection());
}

#[tokio::test(start_paused = true)]
async fn a_dropped_call_is_a_lost_connection_and_a_server_error_the_routines() {
    let peer = ended(Err(lost_connection()), None);
    let stop = peer.conclude().await;
    assert!(matches!(
        stop,
        Ok(DebugStop::Failed(DebugFailure::ConnectionLost { .. }))
    ));
    assert!(!peer.run.has_ended(), "the routine may still run on the server");
    assert!(!peer.helper.is_closed(), "which only the helper can end");

    let peer = ended(Err(server_error(1_476, "ORA-01476: divisor is equal to zero")), None);
    let message = "ORA-01476: divisor is equal to zero".to_owned();
    assert_eq!(
        peer.conclude().await,
        Ok(DebugStop::Failed(DebugFailure::RoutineFailed { message }))
    );
    assert!(peer.target.was_sent("ROLLBACK"));
}

// A deferred constraint is checked by the COMMIT, which then rolls back.
#[tokio::test(start_paused = true)]
async fn a_commit_the_server_refuses_is_the_routines_failure() {
    let refused = server_error(2_091, "ORA-02091: transaction rolled back");
    let peer = ended(succeeded(), Some(Err(refused)));
    peer.run.pause();

    let message = "ORA-02091: transaction rolled back".to_owned();
    assert_eq!(
        peer.conclude().await,
        Ok(DebugStop::Failed(DebugFailure::RoutineFailed { message }))
    );
    assert!(peer.target.was_sent("ROLLBACK"));
    assert_eq!(peer.stop().await, DebugStopOutcome::Ended);
}

#[tokio::test(start_paused = true)]
async fn a_commit_without_an_answer_is_never_called_ended() {
    let peer = ended(succeeded(), Some(Err(lost_connection())));
    peer.run.pause();

    let Ok(DebugStop::Failed(DebugFailure::ConnectionLost { message: Some(message) })) = peer.conclude().await else {
        panic!("the connection was lost");
    };

    assert!(message.contains("the outcome is unknown"), "{message}");
    assert_eq!(peer.stop().await, unconfirmed());
}

#[tokio::test(start_paused = true)]
async fn a_stop_gives_a_commit_on_its_way_until_its_deadline() {
    let peer = ended(succeeded(), None);
    peer.run.pause();
    peer.run.start_call();
    let run = peer.run.clone();
    let step = tokio::spawn(async move {
        let stop = run.conclude(async {}).await;
        run.finish_step(stop).await
    });
    while !peer.target.was_sent("COMMIT") {
        tokio::task::yield_now().await;
    }

    let asked = Instant::now();
    let outcome = peer.stop().await;

    assert_eq!(outcome, unconfirmed());
    assert!(asked.elapsed() <= STOP_BUDGET);
    assert!(!peer.target.was_sent("ROLLBACK"));
    assert!(matches!(
        step.await.unwrap(),
        Ok(DebugStop::Failed(DebugFailure::ConnectionLost { .. }))
    ));
}
