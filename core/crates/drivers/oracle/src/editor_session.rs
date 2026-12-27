use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::plan::ExplainVariant;
use tablepro_core::statement::Statement;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState, LossPhase,
    ResultEvent, ResultSink, RunEnd, RunOptions, RunSummary, SessionControl, SessionHeldState, SinkFlow, StopReason,
    StopRequest, TimeoutPhase, TransactionState, UnsupportedFeature, UserSql, deadline_elapsed,
};
use tokio::sync::{MutexGuard, OwnedMutexGuard, mpsc};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::call::forward;
use crate::editor_run::{EditorRun, RunOutcome, statements};
use crate::endpoint::OracleEndpoint;
use crate::errors::ends_connection;
use crate::explain::{PlanKind, PlanRun};
use crate::link::OracleLink;
use crate::principals;
use crate::server_output;
use crate::session::{Events, Session, commit_unknown};
use crate::session_state::{self, Ran, current_schema};
use crate::stop::StopGate;

const LOST_IDLE: DriverError = DriverError::ConnectionLost {
    during: LossPhase::Idle,
};
const TOO_LONG: DriverError = DriverError::Timeout {
    phase: TimeoutPhase::Statement,
    server_cancelled: false,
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
    endpoint: Arc<OracleEndpoint>,
    schema: Mutex<Option<String>>,
    ran: Mutex<Ran>,
    closed: AtomicBool,
    held: Arc<tokio::sync::Mutex<Option<Held>>>,
    running: AtomicBool,
    // The questions of the driver's own that wait for the connection or have it.
    asking: AtomicUsize,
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

async fn open_link<T, W>(
    endpoint: &OracleEndpoint,
    cancel: &CancellationToken,
    first: W,
) -> Result<(OracleLink, T), DriverError>
where
    T: Send + 'static,
    W: FnOnce(&Session<'_>) -> Result<T, DriverError> + Send + 'static,
{
    let link = endpoint.open_workspace(cancel).await?;
    let answer = set_up(&link, endpoint, cancel, first).await?;
    Ok((link, answer))
}

async fn set_up<T, W>(
    link: &OracleLink,
    endpoint: &OracleEndpoint,
    cancel: &CancellationToken,
    first: W,
) -> Result<T, DriverError>
where
    T: Send + 'static,
    W: FnOnce(&Session<'_>) -> Result<T, DriverError> + Send + 'static,
{
    let gate = Arc::new(link.gate()?);
    let setting_up = link.work(gate, move |session: &Session<'_>| {
        server_output::enable(session)?;
        first(session)
    });
    endpoint.within_login(cancel, setting_up).await
}

impl OracleEditorSession {
    pub(crate) async fn open(
        endpoint: &Arc<OracleEndpoint>,
        options: &EditorSessionOptions,
        cancel: &CancellationToken,
    ) -> Result<Arc<Self>, DriverError> {
        let (link, schema) = open_link(endpoint, cancel, current_schema).await?;
        Ok(Self::holding(link, schema, endpoint, options))
    }

    pub(crate) async fn open_on(
        link: OracleLink,
        endpoint: &Arc<OracleEndpoint>,
        options: &EditorSessionOptions,
        cancel: &CancellationToken,
    ) -> Result<Arc<Self>, DriverError> {
        let schema = set_up(&link, endpoint, cancel, current_schema).await?;
        Ok(Self::holding(link, schema, endpoint, options))
    }

    fn holding(
        link: OracleLink,
        schema: Option<String>,
        endpoint: &Arc<OracleEndpoint>,
        options: &EditorSessionOptions,
    ) -> Arc<Self> {
        let liveness = endpoint.liveness();
        Arc::new(Self {
            id: EditorSessionId::new(),
            shared: Arc::new(Shared {
                endpoint: endpoint.clone(),
                schema: Mutex::new(schema),
                ran: Mutex::new(Ran::default()),
                closed: AtomicBool::new(false),
                held: Arc::new(tokio::sync::Mutex::new(Some(Held {
                    link,
                    transaction: TransactionState::Idle,
                }))),
                running: AtomicBool::new(false),
                asking: AtomicUsize::new(0),
                lost: AtomicBool::new(false),
                current: Mutex::new(None),
                statement_timeout: options.statement_timeout,
                cancel_grace: liveness.cancel_grace,
                break_grace: liveness.cancel_grace * 2,
                close_timeout: liveness.close_timeout,
                probe_timeout: liveness.probe_timeout,
            }),
        })
    }

    pub(crate) async fn read<T, W>(&self, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(&Session<'_>) -> Result<T, DriverError> + Send + 'static,
    {
        self.shared.ask(options, work).await
    }

    // On a task of its own, so a dropped caller still stops the statement and settles the session.
    async fn start(
        &self,
        work: Work,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        let held = self.shared.take(&options.cancel).await?;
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

struct Counted<'a>(&'a AtomicUsize);

impl<'a> Counted<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count)
    }
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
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
    // Waits for a question of the driver's own, and not for another statement.
    async fn take(&self, cancel: &CancellationToken) -> Result<OwnedMutexGuard<Option<Held>>, DriverError> {
        if let Ok(held) = self.held.clone().try_lock_owned() {
            return Ok(held);
        }
        if self.running.load(Ordering::SeqCst) || self.asking.load(Ordering::SeqCst) == 0 {
            return Err(DriverError::EditorSessionBusy);
        }
        cancel
            .run_until_cancelled(self.held.clone().lock_owned())
            .await
            .ok_or(DriverError::Cancelled)
    }

    // Waits for the statement that runs now.
    async fn turn(&self, options: &CallOptions) -> Result<MutexGuard<'_, Option<Held>>, DriverError> {
        tokio::select! {
            biased;
            () = options.cancel().cancelled() => Err(DriverError::Cancelled),
            () = deadline_elapsed(options.deadline()) => Err(TOO_LONG),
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
        // Nothing is sent on a connection the server has closed meanwhile, and the error says so.
        if session.link.is_closed() {
            self.lost.store(true, Ordering::SeqCst);
            let failure = session.link.failure();
            *held = None;
            return Err(failure.unwrap_or(LOST_IDLE));
        }
        self.note(&work);
        let started = Instant::now();
        self.running.store(true, Ordering::SeqCst);
        let request = StopRequest::new();
        let outcome = self.supervise(session, &request, work, &options, sink.as_mut()).await;
        self.set_current(None);
        self.running.store(false, Ordering::SeqCst);
        let (end, transaction_state) = match outcome {
            Some(Ok(outcome)) => {
                session.transaction = outcome.transaction;
                self.moved_to(outcome.schema);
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

    fn note(&self, work: &Work) {
        let mut ran = self.ran.lock().unwrap_or_else(PoisonError::into_inner);
        match work {
            Work::Script(sql) => statements(sql.as_str()).iter().for_each(|(_, text)| ran.note(text)),
            Work::Bound(statement) => statements(statement.sql()).iter().for_each(|(_, text)| ran.note(text)),
            Work::Plan(PlanKind::Actual, sql) => ran.note(sql.as_str()),
            Work::Plan(PlanKind::Estimated, _) => {}
        }
    }

    fn moved_to(&self, schema: Option<String>) {
        if schema.is_some() {
            *self.schema.lock().unwrap_or_else(PoisonError::into_inner) = schema;
        }
    }

    async fn replacement(
        &self,
        schema: Option<String>,
        options: &CallOptions,
    ) -> Result<Option<OracleLink>, DriverError> {
        let ran = self.ran.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if ran.is_beyond_reads() || self.closed.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let opening = open_link(&self.endpoint, options.cancel(), move |session| {
            let Some(schema) = schema else { return Ok(false) };
            session_state::use_schema(session, &schema)?;
            Ok(!ran.may_have_called_code(session, &schema)?)
        });
        let (link, same) = tokio::select! {
            opened = opening => opened?,
            () = deadline_elapsed(options.deadline()) => return Err(TOO_LONG),
        };
        Ok(same.then_some(link))
    }

    // A question of the driver's own, on a task of its own like a run, so a dropped caller leaves no statement behind.
    async fn ask<T, W>(self: &Arc<Self>, options: CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(&Session<'_>) -> Result<T, DriverError> + Send + 'static,
    {
        let cancel_on_drop = options.cancel().clone().drop_guard();
        let shared = self.clone();
        let asking = tokio::spawn(async move { shared.ask_held(&options, work).await });
        let answer = asking.await.unwrap_or(Err(LOST_RUNNING));
        drop(cancel_on_drop.disarm());
        answer
    }

    async fn ask_held<T, W>(&self, options: &CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(&Session<'_>) -> Result<T, DriverError> + Send + 'static,
    {
        let _asking = Counted::new(&self.asking);
        let mut held = self.turn(options).await?;
        let Some(session) = held.as_ref().filter(|_| !self.lost.load(Ordering::SeqCst)) else {
            return Err(LOST_IDLE);
        };
        let answer = self.answered(&session.link, options, work).await;
        if answer.as_ref().is_err_and(ends_connection) {
            self.lost.store(true, Ordering::SeqCst);
            *held = None;
        }
        answer
    }

    async fn answered<T, W>(&self, link: &OracleLink, options: &CallOptions, work: W) -> Result<T, DriverError>
    where
        T: Send + 'static,
        W: FnOnce(&Session<'_>) -> Result<T, DriverError> + Send + 'static,
    {
        let gate = Arc::new(link.gate()?);
        let asking = link.work(gate.clone(), move |session: &Session<'_>| {
            let answer = work(session);
            session.gate().hold();
            session.settle()?;
            answer
        });
        tokio::pin!(asking);
        let stopped = tokio::select! {
            biased;
            answer = &mut asking => return answer,
            () = options.cancel().cancelled() => DriverError::Cancelled,
            () = deadline_elapsed(options.deadline()) => TOO_LONG,
        };
        gate.stop();
        match tokio::time::timeout(self.break_grace, asking).await {
            Ok(Err(error)) if ends_connection(&error) => Err(error),
            Ok(_) => Err(stopped),
            Err(_) => Err(LOST_RUNNING),
        }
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
        if self.shared.lost.load(Ordering::SeqCst) || self.shared.closed.load(Ordering::SeqCst) {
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

    fn schema(&self) -> Option<String> {
        self.shared
            .schema
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    async fn use_schema(&self, schema: &str, options: CallOptions) -> Result<(), DriverError> {
        let (wanted, shared) = (schema.to_owned(), self.shared.clone());
        let moving = self.shared.ask(options, move |session| {
            let moved = session_state::use_schema(session, &wanted);
            if moved.as_ref().is_err_and(ends_connection) {
                return moved;
            }
            // A stop that comes now is too late for the move, and one on its way may have come too late.
            session.gate().hold();
            session.settle()?;
            // Where the server won't say, nobody knows which table the next statement writes to.
            let schema = current_schema(session).ok().flatten().ok_or(LOST_RUNNING)?;
            shared.moved_to(Some(schema));
            moved
        });
        moving.await
    }

    async fn held_state(&self, options: CallOptions) -> Result<SessionHeldState, DriverError> {
        self.shared.ask(options, session_state::held_state).await
    }

    async fn principal_database(&self, options: CallOptions) -> Result<Option<String>, DriverError> {
        self.shared.ask(options, principals::container).await
    }

    async fn reopen(&self, options: CallOptions) -> Result<bool, DriverError> {
        let shared = &self.shared;
        let mut held = shared.turn(&options).await?;
        let alive = held.as_ref().is_some_and(|held| !held.link.is_closed());
        if alive && !shared.lost.load(Ordering::SeqCst) {
            return Ok(true);
        }
        let Some(link) = shared.replacement(self.schema(), &options).await? else {
            return Ok(false);
        };
        // The tab may have been closed meanwhile.
        if shared.closed.load(Ordering::SeqCst) {
            return Ok(false);
        }
        *held = Some(Held {
            link,
            transaction: TransactionState::Idle,
        });
        shared.lost.store(false, Ordering::SeqCst);
        Ok(true)
    }

    fn control(&self) -> Option<&dyn SessionControl> {
        Some(self)
    }

    async fn close(&self) {
        let shared = &self.shared;
        shared.closed.store(true, Ordering::SeqCst);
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
        let mut ran = self.shared.ran.lock().unwrap_or_else(PoisonError::into_inner);
        ran.begin_transaction();
        Ok(())
    }

    async fn commit(&self, options: CallOptions) -> Result<(), DriverError> {
        self.end_transaction("COMMIT", options).await
    }

    async fn roll_back(&self, options: CallOptions) -> Result<(), DriverError> {
        self.end_transaction("ROLLBACK", options).await
    }
}
