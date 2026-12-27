use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tablepro_core::DriverError;
use tablepro_core::debug::{DebugError, DebugFailure, DebugNotice, DebugServerSession, DebugStop, DebugStopOutcome};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::channel::{ChannelError, DebugChannel, Pieces};
use super::entry_point::EntryPoint;
use super::invocation::{Invocation, Report};
use super::notices::Notices;
use super::payload::Payload;
use super::routine_call::{CallResult, RoutineCall, answered_by_server};
use super::support::STOP_CLEANUP;
use crate::errors::ends_connection;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Ready,
    Running,
    Paused,
    Ended,
}

struct State {
    phase: Phase,
    call: Option<RoutineCall<Pieces>>,
    // True once the routine was held at a line, so that a person saw it before it did anything.
    was_held: bool,
    stop_requested: bool,
    // The routine ended before a stop was asked for, and its own end commits or rolls back.
    is_settling: bool,
    outcome: DebugStopOutcome,
}

// One run of the routine, whichever way it is driven: where it stands, its call on the target, and how it ends.
pub(super) struct Run {
    pub(super) target: Arc<dyn DebugChannel>,
    // The second session: the one that drives the target over DBMS_DEBUG, or reads the source beside JDWP.
    pub(super) helper: Arc<dyn DebugChannel>,
    pub(super) entry_point: EntryPoint,
    pub(super) identity: Option<DebugServerSession>,
    pub(super) notices: Notices,
    invocation: Invocation,
    call_end_wait: Duration,
    state: Mutex<State>,
    // Set once the routine's own end is done with the sessions.
    settled: CancellationToken,
    // Set once `stop` is done with the sessions.
    stopped: CancellationToken,
}

pub(super) struct RunParts {
    pub(super) target: Arc<dyn DebugChannel>,
    pub(super) helper: Arc<dyn DebugChannel>,
    pub(super) entry_point: EntryPoint,
    pub(super) invocation: Invocation,
    pub(super) identity: Option<DebugServerSession>,
    pub(super) notices: Vec<DebugNotice>,
    pub(super) call_end_wait: Duration,
}

impl Run {
    pub(super) fn new(parts: RunParts) -> Self {
        Self {
            target: parts.target,
            helper: parts.helper,
            entry_point: parts.entry_point,
            invocation: parts.invocation,
            notices: Notices::new(parts.notices),
            call_end_wait: parts.call_end_wait,
            state: Mutex::new(State {
                phase: Phase::Ready,
                call: None,
                was_held: false,
                stop_requested: false,
                is_settling: false,
                outcome: DebugStopOutcome::Unconfirmed {
                    session: parts.identity.clone(),
                },
            }),
            identity: parts.identity,
            settled: CancellationToken::new(),
            stopped: CancellationToken::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn phase(&self) -> Phase {
        self.state().phase
    }

    pub(super) fn stop_requested(&self) -> bool {
        self.state().stop_requested
    }

    pub(super) fn is_stopped(&self) -> bool {
        self.stopped.is_cancelled()
    }

    // True once nothing is left to stop.
    pub(super) fn has_ended(&self) -> bool {
        self.stop_requested() || self.settled.is_cancelled()
    }

    // Whatever still runs on either connection ends with it.
    pub(super) fn close(&self) {
        self.target.close();
        self.helper.close();
    }

    pub(super) fn call(&self) -> Option<RoutineCall<Pieces>> {
        self.state().call.clone()
    }

    pub(super) fn start_call(&self) -> RoutineCall<Pieces> {
        let (target, invocation) = (self.target.clone(), self.invocation.clone());
        let call = RoutineCall::start(async move { target.read_pieces(&invocation.block, &invocation.binds).await });
        self.state().call = Some(call.clone());
        call
    }

    #[cfg(test)]
    pub(super) fn adopt_call(&self, call: RoutineCall<Pieces>) {
        self.state().call = Some(call);
    }

    // Lets one step run from `phase`. A session that was stopped answers the step instead.
    pub(super) fn begin(&self, phase: Phase) -> Result<Option<DebugStop>, DebugError> {
        let mut state = self.state();
        if state.stop_requested {
            return Ok(Some(DebugStop::Failed(DebugFailure::Stopped)));
        }
        if state.phase != phase {
            return Err(DebugError::NotPaused);
        }
        state.phase = Phase::Running;
        Ok(None)
    }

    // False when a stop came first.
    pub(super) fn pause(&self) -> bool {
        let mut state = self.state();
        if !state.stop_requested {
            state.phase = Phase::Paused;
            state.was_held = true;
        }
        !state.stop_requested
    }

    pub(super) fn require_pause(&self) -> Result<(), DebugError> {
        let state = self.state();
        match state.phase {
            _ if state.stop_requested => Err(DebugError::Ended),
            Phase::Paused => Ok(()),
            Phase::Ended => Err(DebugError::Ended),
            Phase::Ready | Phase::Running => Err(DebugError::NotPaused),
        }
    }

    // A read that the end overlaps ends with it, not with what it read from a closing connection.
    pub(super) async fn readable<T>(&self, read: impl Future<Output = Result<T, DebugError>>) -> Result<T, DebugError> {
        if self.is_over() {
            return Err(DebugError::Ended);
        }
        let read = read.await;
        match self.is_over() {
            true => Err(DebugError::Ended),
            false => read,
        }
    }

    fn is_over(&self) -> bool {
        let state = self.state();
        state.stop_requested || state.phase == Phase::Ended
    }

    // A step that a stop overlapped ends as stopped, whatever its own statements reported.
    pub(super) async fn finish_step(&self, step: Result<DebugStop, DebugError>) -> Result<DebugStop, DebugError> {
        match step {
            Err(_) if self.stop_requested() => Ok(self.outcome_of_stop().await),
            step => step,
        }
    }

    // The stop owns the cleanup, so a step it overlapped only reports the result.
    pub(super) async fn outcome_of_stop(&self) -> DebugStop {
        self.stopped.cancelled().await;
        DebugStop::Failed(match self.state().outcome.clone() {
            DebugStopOutcome::Ended => DebugFailure::Stopped,
            DebugStopOutcome::Unconfirmed { session } => DebugFailure::StillRunning { session },
        })
    }

    // The routine is over: its result, with its work committed or rolled back. `leave` lets the target go after that.
    // A routine that was never held is an error, and nothing it did is kept.
    pub(super) async fn conclude(&self, leave: impl Future<Output = ()>) -> Result<DebugStop, DebugError> {
        if self.stop_requested() {
            return Ok(self.outcome_of_stop().await);
        }
        let ended = match self.call() {
            Some(call) => tokio::select! {
                ended = call.ends_within(self.call_end_wait) => ended,
                () = self.stopped.cancelled() => return Ok(self.outcome_of_stop().await),
            },
            None => Some(Err(ChannelError::lost(DriverError::Cancelled))),
        };
        // A call the server did not answer may still run there, which leaves a stop something to end.
        let is_answered = ended.as_ref().is_some_and(answered_by_server);
        let Some(was_held) = self.claim_end(is_answered) else {
            return Ok(self.outcome_of_stop().await);
        };
        let (stop, outcome) = self.settle(ended, was_held).await;
        leave.await;
        if is_answered {
            self.close();
            self.state().outcome = outcome;
        }
        self.state().phase = Phase::Ended;
        self.notices.finish();
        if is_answered {
            self.settled.cancel();
        }
        stop
    }

    // Whether the routine was held, or None when a stop came first and owns the end.
    fn claim_end(&self, is_answered: bool) -> Option<bool> {
        let mut state = self.state();
        if state.stop_requested {
            return None;
        }
        state.is_settling = is_answered;
        Some(state.was_held)
    }

    async fn settle(
        &self,
        ended: Option<CallResult<Pieces>>,
        was_held: bool,
    ) -> (Result<DebugStop, DebugError>, DebugStopOutcome) {
        let target = self.target.as_ref();
        let failed = |failure| (Ok(DebugStop::Failed(failure)), DebugStopOutcome::Ended);
        let unconfirmed = |failure| {
            let session = self.identity.clone();
            (
                Ok(DebugStop::Failed(failure)),
                DebugStopOutcome::Unconfirmed { session },
            )
        };
        let result = match ended {
            Some(result) => result,
            // A ROLLBACK would wait behind the call without a limit.
            None => {
                return unconfirmed(DebugFailure::StillRunning {
                    session: self.identity.clone(),
                });
            }
        };
        let pieces = match result {
            Ok(pieces) => pieces,
            // Only the server's own error says the routine failed and rolled back.
            Err(error) if error.number.is_some() => {
                let _ = target.execute("ROLLBACK", &[]).await;
                return failed(DebugFailure::RoutineFailed { message: error.message });
            }
            Err(error) => return unconfirmed(lost(error)),
        };
        let Ok(report) = Payload::from_pieces(&pieces).and_then(Report::read) else {
            let _ = target.execute("ROLLBACK", &[]).await;
            return failed(DebugFailure::ConnectionLost { message: None });
        };
        for text in &report.lines {
            self.notices.send(DebugNotice::ServerOutput { text: text.clone() });
        }
        if let Some(message) = report.error {
            let _ = target.execute("ROLLBACK", &[]).await;
            return failed(DebugFailure::RoutineFailed { message });
        }
        if !was_held {
            let _ = target.execute("ROLLBACK", &[]).await;
            let name = self.entry_point.entry.subprogram.clone();
            return (Err(DebugError::EntryMissed { name }), DebugStopOutcome::Ended);
        }
        match target.execute("COMMIT", &[]).await {
            Ok(()) => (
                Ok(DebugStop::Finished(self.entry_point.results(report.outputs))),
                DebugStopOutcome::Ended,
            ),
            // A deferred constraint fails here. Nobody can say what a COMMIT without an answer did.
            Err(error) if error.number.is_some() && !ends_connection(&error.error) => {
                let _ = target.execute("ROLLBACK", &[]).await;
                failed(DebugFailure::RoutineFailed { message: error.message })
            }
            Err(error) => unconfirmed(lost(ChannelError::lost(DriverError::CommitOutcomeUnknown {
                token: None,
                source: error.error,
            }))),
        }
    }

    // What the routine's own end came to, for a stop that came after it. A COMMIT on its way is not undone: it gets
    // until the deadline to be answered.
    pub(super) async fn own_end(&self, deadline: Instant) -> Option<DebugStopOutcome> {
        if !self.state().is_settling {
            return None;
        }
        if tokio::time::timeout_at(deadline, self.settled.cancelled())
            .await
            .is_err()
        {
            self.close();
            let _ = tokio::time::timeout_at(deadline + STOP_CLEANUP, self.settled.cancelled()).await;
        }
        self.stopped.cancel();
        Some(self.state().outcome.clone())
    }

    // False for a second stop, which waits for the outcome of the first.
    pub(super) fn begin_stop(&self) -> bool {
        !std::mem::replace(&mut self.state().stop_requested, true)
    }

    pub(super) async fn stopped(&self) -> DebugStopOutcome {
        self.stopped.cancelled().await;
        self.state().outcome.clone()
    }

    pub(super) fn finish_stop(&self, has_ended: bool) -> DebugStopOutcome {
        self.close();
        let outcome = match has_ended {
            true => DebugStopOutcome::Ended,
            false => DebugStopOutcome::Unconfirmed {
                session: self.identity.clone(),
            },
        };
        {
            let mut state = self.state();
            state.outcome = outcome.clone();
            state.phase = Phase::Ended;
        }
        self.notices.finish();
        self.stopped.cancel();
        outcome
    }
}

fn lost(error: ChannelError) -> DebugFailure {
    DebugFailure::ConnectionLost {
        message: Some(error.message),
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
