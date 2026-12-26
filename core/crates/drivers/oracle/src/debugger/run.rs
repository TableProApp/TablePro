use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tablepro_core::DriverError;
use tablepro_core::debug::{DebugError, DebugFailure, DebugNotice, DebugServerSession, DebugStop, DebugStopOutcome};
use tokio_util::sync::CancellationToken;

use super::channel::{ChannelError, DebugChannel, Pieces};
use super::entry_point::EntryPoint;
use super::invocation::Invocation;
use super::notices::Notices;
use super::routine_call::RoutineCall;
use super::support;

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
    stop_requested: bool,
    outcome: DebugStopOutcome,
}

// One run of the routine, whichever way it is driven: where it stands, its call on the target, and how it ends.
pub(super) struct Run {
    pub(super) target: Arc<dyn DebugChannel>,
    pub(super) entry_point: EntryPoint,
    pub(super) identity: Option<DebugServerSession>,
    pub(super) notices: Notices,
    invocation: Invocation,
    call_end_wait: Duration,
    state: Mutex<State>,
    // Set once `stop` is done with the sessions.
    stopped: CancellationToken,
}

pub(super) struct RunParts {
    pub(super) target: Arc<dyn DebugChannel>,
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
            entry_point: parts.entry_point,
            invocation: parts.invocation,
            notices: Notices::new(parts.notices),
            call_end_wait: parts.call_end_wait,
            state: Mutex::new(State {
                phase: Phase::Ready,
                call: None,
                stop_requested: false,
                outcome: DebugStopOutcome::Unconfirmed {
                    session: parts.identity.clone(),
                },
            }),
            identity: parts.identity,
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
        let state = self.state();
        state.stop_requested
            || (state.phase == Phase::Ended && state.call.as_ref().is_none_or(RoutineCall::ended_on_server))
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

    // A read that a stop overlaps ends with the stop, not with what it read from a closing connection.
    pub(super) async fn readable<T>(&self, read: impl Future<Output = Result<T, DebugError>>) -> Result<T, DebugError> {
        if self.stop_requested() {
            return Err(DebugError::Ended);
        }
        let read = read.await;
        match self.stop_requested() {
            true => Err(DebugError::Ended),
            false => read,
        }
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
    pub(super) async fn conclude(&self, leave: impl Future<Output = ()>) -> DebugStop {
        if self.stop_requested() {
            return self.outcome_of_stop().await;
        }
        let ended = match self.call() {
            Some(call) => tokio::select! {
                ended = call.ends_within(self.call_end_wait) => ended,
                () = self.stopped.cancelled() => return self.outcome_of_stop().await,
            },
            None => Some(Err(ChannelError::lost(DriverError::Cancelled))),
        };
        if self.stop_requested() {
            return self.outcome_of_stop().await;
        }
        let stop = support::conclude(
            ended,
            &self.entry_point,
            self.target.as_ref(),
            self.identity.clone(),
            &self.notices,
        )
        .await;
        if self.stop_requested() {
            // The routine ended by itself before the stop came, and its own result is what happened.
            let stopped = self.outcome_of_stop().await;
            return match stop {
                DebugStop::Finished(_) | DebugStop::Failed(DebugFailure::RoutineFailed { .. }) => stop,
                _ => stopped,
            };
        }
        leave.await;
        self.state().phase = Phase::Ended;
        self.notices.finish();
        stop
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
