use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::plan::ExplainVariant;
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState, LossPhase,
    ResultEvent, ResultSink, RunEnd, RunOptions, RunSummary, SessionControl, SinkFlow, StopReason, StopRequest,
    TimeoutPhase, TransactionState, UnsupportedFeature, UserSql, deadline_elapsed,
};
use tokio::sync::{MutexGuard, OwnedMutexGuard, mpsc};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::call::forward;
use crate::editor_run::{EditorRun, RunOutcome};
use crate::endpoint::OracleEndpoint;
use crate::explain::{PlanKind, PlanRun};
use crate::link::OracleLink;
use crate::server_output;
use crate::session::{Events, Session, commit_unknown};
use crate::stop::StopGate;

const LOST_IDLE: DriverError = DriverError::ConnectionLost {
    during: LossPhase::Idle,
};
const LOST_RUNNING: DriverError = DriverError::ConnectionLost {
    during: LossPhase::Statement,
};

// One editor tab's own connection. Its transaction and session settings live there and nowhere else, so it is never
// pooled, and never opened again behind the person's back.
pub(crate) struct OracleEditorSession {
    id: EditorSessionId,
    shared: Arc<Shared>,
}

struct Held {
    link: OracleLink,
    transaction: TransactionState,
}

struct Shared {
    held: Arc<tokio::sync::Mutex<Option<Held>>>,
    running: AtomicBool,
    lost: AtomicBool,
    // The running statement's stop, so closing the tab stops it.
    current: Mutex<Option<(StopRequest, Arc<StopGate>)>>,
    statement_timeout: Option<Duration>,
    cancel_grace: Duration,
    // Losing the connection loses the transaction, and a session that waits for a lock looks for a break every 3 seconds
    // and may answer at the second look.
    break_grace: Duration,
    close_timeout: Duration,
    probe_timeout: Duration,
}

enum Work {
    Script(UserSql),
    Bound(Statement),
    Plan(PlanKind, UserSql),
}

impl OracleEditorSession {
    pub(crate) async fn open(
        endpoint: &OracleEndpoint,
        options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<Self>, DriverError> {
        let link = endpoint.open_workspace(&cancel).await?;
        let gate = Arc::new(link.gate()?);
        endpoint
            .within_login(&cancel, link.work(gate, server_output::enable))
            .await?;
        let liveness = endpoint.liveness();
        Ok(Arc::new(Self {
            id: EditorSessionId::new(),
            shared: Arc::new(Shared {
                held: Arc::new(tokio::sync::Mutex::new(Some(Held {
                    link,
                    transaction: TransactionState::Idle,
                }))),
                running: AtomicBool::new(false),
                lost: AtomicBool::new(false),
                current: Mutex::new(None),
                statement_timeout: options.statement_timeout,
                cancel_grace: liveness.cancel_grace,
                break_grace: liveness.cancel_grace * 2,
                close_timeout: liveness.close_timeout,
                probe_timeout: liveness.probe_timeout,
            }),
        }))
    }

    // On a task of its own, so a dropped caller still stops the statement and settles the session.
    async fn start(
        &self,
        work: Work,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        let Ok(held) = self.shared.held.clone().try_lock_owned() else {
            return Err(DriverError::EditorSessionBusy);
        };
        let cancel_on_drop = options.cancel.clone().drop_guard();
        let shared = self.shared.clone();
        let running = tokio::spawn(async move { shared.run_held(held, work, options, sink).await });
        let outcome = running.await.unwrap_or_else(|_| {
            self.shared.running.store(false, Ordering::SeqCst);
            self.shared.lost.store(true, Ordering::SeqCst);
            Err(LOST_RUNNING)
        });
        drop(cancel_on_drop.disarm());
        outcome
    }

    async fn end_transaction(&self, sql: &str, options: CallOptions) -> Result<(), DriverError> {
        let limit = options
            .deadline()
            .map(|at| at.saturating_duration_since(Instant::now()));
        let run = RunOptions::new(options.cancel().clone()).with_deadline(limit);
        let ended = self
            .start(Work::Script(UserSql::new(sql)), run, Box::new(Unheard))
            .await?;
        match ended.end {
            RunEnd::Completed => Ok(()),
            RunEnd::Failed(error) => Err(error),
            RunEnd::Cancelled => Err(DriverError::Cancelled),
            RunEnd::TimedOut { server_cancelled } => Err(DriverError::Timeout {
                phase: TimeoutPhase::Statement,
                server_cancelled,
            }),
        }
    }
}

// Drops what a statement with no rows says.
struct Unheard;

#[async_trait]
impl ResultSink for Unheard {
    async fn accept(&mut self, _event: ResultEvent) -> SinkFlow {
        SinkFlow::Continue
    }
}

impl Shared {
    // Waits for the statement that runs now.
    async fn turn(&self, options: &CallOptions) -> Result<MutexGuard<'_, Option<Held>>, DriverError> {
        tokio::select! {
            biased;
            () = options.cancel().cancelled() => Err(DriverError::Cancelled),
            () = deadline_elapsed(options.deadline()) => {
                Err(DriverError::Timeout { phase: TimeoutPhase::Statement, server_cancelled: false })
            }
            held = self.held.lock() => Ok(held),
        }
    }

    async fn run_held(
        &self,
        mut held: OwnedMutexGuard<Option<Held>>,
        work: Work,
        options: RunOptions,
        mut sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        // A run whose task died leaves its connection behind, in a state nothing knows.
        let Some(session) = held.as_mut().filter(|_| !self.lost.load(Ordering::SeqCst)) else {
            return Err(LOST_IDLE);
        };
        let started = Instant::now();
        self.running.store(true, Ordering::SeqCst);
        let request = StopRequest::new();
        let outcome = self.supervise(session, &request, work, &options, sink.as_mut()).await;
        self.set_current(None);
        self.running.store(false, Ordering::SeqCst);
        let (end, transaction_state) = match outcome {
            Some(Ok(outcome)) => {
                session.transaction = outcome.transaction;
                (Ok(outcome.end), outcome.transaction)
            }
            lost => {
                self.lost.store(true, Ordering::SeqCst);
                *held = None;
                let end = match (lost, request.reason()) {
                    (Some(Err(error)), _) => Err(error),
                    (_, Some(StopReason::DeadlineElapsed)) => Ok(RunEnd::TimedOut {
                        server_cancelled: false,
                    }),
                    _ => Ok(RunEnd::Cancelled),
                };
                (end, TransactionState::Unknown)
            }
        };
        Ok(RunSummary {
            elapsed: started.elapsed(),
            end: end?,
            transaction_state,
        })
    }

    // Stops the run on a cancel or at the deadline, and gives it the cancel grace to end. None once that passed.
    async fn supervise(
        &self,
        held: &mut Held,
        request: &StopRequest,
        work: Work,
        options: &RunOptions,
        sink: &mut dyn ResultSink,
    ) -> Option<Result<RunOutcome, DriverError>> {
        let gate = match held.link.gate() {
            Ok(gate) => Arc::new(gate),
            Err(error) => return Some(Err(error)),
        };
        self.set_current(Some((request.clone(), gate.clone())));
        let deadline = options
            .deadline
            .or(self.statement_timeout)
            .map(|limit| Instant::now() + limit);
        let (sender, receiver) = mpsc::channel(1);
        let (limit, open) = (options.row_limit, held.transaction != TransactionState::Idle);
        let run_request = request.clone();
        let running = async {
            let working = held.link.work(gate.clone(), move |session: &Session<'_>| {
                let events = &Events::new(sender);
                let run = EditorRun {
                    session,
                    events,
                    request: &run_request,
                    limit,
                    open,
                    queried: false,
                };
                match work {
                    Work::Script(sql) => run.script(sql.as_str()),
                    Work::Bound(statement) => run.bound(&statement),
                    Work::Plan(kind, sql) => PlanRun {
                        session,
                        events,
                        request: &run_request,
                        open,
                    }
                    .explain(kind, sql.as_str()),
                }
            });
            tokio::join!(working, forward(receiver, sink, &gate)).0
        };
        tokio::pin!(running);
        let reason = tokio::select! {
            biased;
            outcome = &mut running => return Some(outcome),
            () = options.cancel.cancelled() => StopReason::Cancelled,
            () = request.requested() => StopReason::Shutdown,
            () = deadline_elapsed(deadline) => StopReason::DeadlineElapsed,
        };
        request.request(reason);
        gate.stop();
        match tokio::time::timeout(self.break_grace, running).await {
            Ok(outcome) => Some(outcome),
            Err(_) if gate.is_committing() => Some(Err(commit_unknown(LOST_RUNNING))),
            Err(_) => None,
        }
    }

    fn set_current(&self, current: Option<(StopRequest, Arc<StopGate>)>) {
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = current;
    }
}

#[async_trait]
impl EditorSession for OracleEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn state(&self) -> EditorSessionState {
        if self.shared.lost.load(Ordering::SeqCst) {
            EditorSessionState::Lost
        } else if self.shared.running.load(Ordering::SeqCst) {
            EditorSessionState::Running
        } else {
            EditorSessionState::Ready
        }
    }

    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.start(Work::Script(sql), options, sink).await
    }

    async fn explain_plan(
        &self,
        variant: &ExplainVariant,
        statement: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        let kind = PlanKind::of(variant).ok_or(DriverError::Unsupported {
            feature: UnsupportedFeature::QueryPlan,
        })?;
        self.start(Work::Plan(kind, statement), options, sink).await
    }

    // Every run ends by asking the server, and nothing else uses this connection.
    async fn transaction_state(&self, options: CallOptions) -> Result<TransactionState, DriverError> {
        let held = self.shared.turn(&options).await?;
        held.as_ref().map(|held| held.transaction).ok_or(LOST_IDLE)
    }

    fn control(&self) -> Option<&dyn SessionControl> {
        Some(self)
    }

    async fn close(&self) {
        let shared = &self.shared;
        shared.lost.store(true, Ordering::SeqCst);
        if let Some((request, gate)) = shared.current.lock().unwrap_or_else(PoisonError::into_inner).take() {
            request.request(StopReason::Shutdown);
            gate.stop();
        }
        // A run still stopping holds the connection until it ends or gives it up.
        let Ok(mut held) = tokio::time::timeout(shared.cancel_grace, shared.held.lock()).await else {
            return;
        };
        if let Some(held) = held.take() {
            let _ = tokio::time::timeout(shared.close_timeout, held.link.roll_back()).await;
        }
    }
}

#[async_trait]
impl SessionControl for OracleEditorSession {
    async fn probe(&self, options: CallOptions) -> Result<(), DriverError> {
        let shared = &self.shared;
        let Ok(mut held) = shared.held.try_lock() else {
            return Err(DriverError::EditorSessionBusy);
        };
        let Some(session) = held.as_mut().filter(|_| !shared.lost.load(Ordering::SeqCst)) else {
            return Err(LOST_IDLE);
        };
        let deadline = options
            .deadline()
            .unwrap_or_else(|| Instant::now() + shared.probe_timeout);
        let answer = tokio::time::timeout_at(deadline, session.link.ping()).await;
        let outcome = answer.unwrap_or(Err(DriverError::Timeout {
            phase: TimeoutPhase::Probe,
            server_cancelled: false,
        }));
        // An answer that comes later would be read as the next statement's.
        if outcome.is_err() {
            shared.lost.store(true, Ordering::SeqCst);
            *held = None;
        }
        outcome
    }

    async fn run_statement(
        &self,
        statement: Statement,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.start(Work::Bound(statement), options, sink).await
    }

    // Oracle opens a transaction at the first write and has no statement for it.
    async fn begin(&self, options: CallOptions) -> Result<(), DriverError> {
        let mut held = self.shared.turn(&options).await?;
        held.as_mut().ok_or(LOST_IDLE)?.transaction = TransactionState::InTransaction;
        Ok(())
    }

    async fn commit(&self, options: CallOptions) -> Result<(), DriverError> {
        self.end_transaction("COMMIT", options).await
    }

    async fn roll_back(&self, options: CallOptions) -> Result<(), DriverError> {
        self.end_transaction("ROLLBACK", options).await
    }
}
