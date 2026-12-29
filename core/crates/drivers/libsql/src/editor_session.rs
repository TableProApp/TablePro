use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use async_trait::async_trait;
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState,
    EditorSessionStatus, LossPhase, ResultSink, RunEnd, RunOptions, RunSummary, TimeoutPhase, TransactionState,
    UserSql, deadline_elapsed,
};
use tokio::sync::OwnedMutexGuard;
use tokio::task::AbortHandle;
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::editor_run::{EditorRun, Halt, Interrupt, SessionStream, Stop};
use crate::endpoint::LibsqlEndpoint;
use crate::hrana::StreamRequest;
use crate::stream::HranaStream;

/// The server lets a stream go after ten seconds without a request, and
/// rolls its transaction back.
const KEEP_ALIVE: Duration = Duration::from_secs(4);

/// One editor tab's session.
///
/// It keeps a stream only while the stream holds something of the tab's:
/// an open transaction, or a setting a PRAGMA made. A stream takes one of
/// the server's connections, and nothing else of a tab lives on it, since
/// the server takes no temporary table.
pub(crate) struct LibsqlEditorSession {
    id: EditorSessionId,
    shared: Arc<Shared>,
}

/// What a run needs once its caller is gone. A run goes on a task of its
/// own, so a dropped caller is a cancel that still stops the statement
/// and settles the session.
struct Shared {
    endpoint: Arc<LibsqlEndpoint>,
    status: EditorSessionStatus,
    held: Arc<tokio::sync::Mutex<Option<SessionStream>>>,
    keeper: Mutex<Option<AbortHandle>>,
    statement_timeout: Option<Duration>,
    read_only: bool,
    shutdown: CancellationToken,
}

impl LibsqlEditorSession {
    /// Asks the server one trivial question, so a server that will not
    /// answer fails here rather than on the first run.
    pub(crate) async fn open(
        endpoint: Arc<LibsqlEndpoint>,
        options: EditorSessionOptions,
        read_only: bool,
        cancel: CancellationToken,
    ) -> Result<Self, DriverError> {
        let bound = endpoint.liveness().connect_timeout + endpoint.liveness().login_timeout;
        let opened = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            opened = endpoint.check(bound) => opened,
        };
        if let Err(error) = opened {
            return Err(endpoint.explain(error).await);
        }
        Ok(Self {
            id: EditorSessionId::new(),
            shared: Arc::new(Shared {
                endpoint,
                status: EditorSessionStatus::new(),
                held: Arc::new(tokio::sync::Mutex::new(None)),
                keeper: Mutex::new(None),
                statement_timeout: options.statement_timeout,
                read_only,
                shutdown: CancellationToken::new(),
            }),
        })
    }
}

impl Shared {
    async fn run(
        self: &Arc<Self>,
        mut held: OwnedMutexGuard<Option<SessionStream>>,
        sql: UserSql,
        options: RunOptions,
        mut sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.still_there()?;
        self.keep(None);
        let started = Instant::now();
        let mut session = held
            .take()
            .unwrap_or_else(|| SessionStream::new(HranaStream::new(self.endpoint.clone())));
        let deadline = options.deadline.or(self.statement_timeout).map(|limit| started + limit);
        let mut run = EditorRun {
            session: &mut session,
            read_only: self.read_only,
            stop: Stop {
                cancel: options.cancel.clone(),
                shutdown: self.shutdown.clone(),
                deadline,
            },
        };
        let end = match run.run(&sql, &options, sink.as_mut()).await {
            Ok(()) => RunEnd::Completed,
            Err(Halt::Failed(error)) => RunEnd::Failed(error),
            // The sink says it has gone with a cancel.
            Err(Halt::Stopped(Interrupt::Cancelled)) => RunEnd::Cancelled,
            Err(Halt::Stopped(Interrupt::DeadlineElapsed)) => self.timed_out().await?,
            Err(Halt::Lost(error)) => return Err(self.endpoint.explain(error).await),
        };
        let end = match end {
            RunEnd::Failed(DriverError::Cancelled) => RunEnd::Cancelled,
            end => end,
        };
        let transaction_state = match session.in_transaction {
            true => TransactionState::InTransaction,
            false => TransactionState::Idle,
        };
        let continues = options.script_part.continues() && session.stream.is_open();
        if (session.holds_state() || continues) && !self.shutdown.is_cancelled() {
            *held = Some(session);
            let kept = tokio::spawn(keep_alive(Arc::downgrade(self)));
            self.keep(Some(kept.abort_handle()));
        }
        Ok(RunSummary {
            elapsed: started.elapsed(),
            end,
            transaction_state,
        })
    }

    /// Asked with the stream's lock held: the keep-alive can lose the
    /// session while a caller waits for it, and what the caller sends was
    /// meant for the transaction that went with it.
    fn still_there(&self) -> Result<(), DriverError> {
        match self.status.state() {
            EditorSessionState::Lost => Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            }),
            EditorSessionState::Ready | EditorSessionState::Running => Ok(()),
        }
    }

    /// The server stops a statement whose request closed. One that
    /// answers saw it close; one that does not is gone.
    async fn timed_out(&self) -> Result<RunEnd, DriverError> {
        match self.endpoint.check(self.endpoint.liveness().cancel_grace).await {
            Err(error) if error.means_link_lost() => Err(DriverError::ConnectionLost {
                during: LossPhase::Statement,
            }),
            checked => Ok(RunEnd::TimedOut {
                server_cancelled: checked.is_ok(),
            }),
        }
    }

    /// Replace the task that keeps the held stream. It is only ever
    /// between two requests here, since it holds the stream for each.
    fn keep(&self, keeper: Option<AbortHandle>) {
        let mut current = self.keeper.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(previous) = std::mem::replace(&mut *current, keeper) {
            previous.abort();
        }
    }

    /// Ask the held stream where its transaction stands, which is also
    /// what keeps it. The server may have ended the transaction for
    /// another writer. Says whether the stream is still there.
    async fn refresh(&self) -> bool {
        let mut held = self.held.lock().await;
        let Some(session) = held.as_mut() else {
            return false;
        };
        let asking = session.stream.pipeline(&[StreamRequest::GetAutocommit]);
        let answer = tokio::time::timeout(KEEP_ALIVE, asking).await;
        let autocommit = match answer {
            Ok(Ok(results)) => results
                .into_iter()
                .next()
                .and_then(|result| result.response)
                .and_then(|response| response.is_autocommit),
            Ok(Err(_)) | Err(_) => None,
        };
        match autocommit {
            Some(autocommit) if session.stream.is_open() => {
                session.in_transaction = !autocommit;
                true
            }
            _ => {
                tracing::warn!("an editor's stream was lost, and what it held with it");
                *held = None;
                self.status.lose();
                false
            }
        }
    }
}

async fn keep_alive(shared: Weak<Shared>) {
    loop {
        tokio::time::sleep(KEEP_ALIVE).await;
        let Some(shared) = shared.upgrade() else {
            return;
        };
        if !shared.refresh().await {
            return;
        }
    }
}

#[async_trait]
impl EditorSession for LibsqlEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn state(&self) -> EditorSessionState {
        self.shared.status.state()
    }

    fn lost(&self) -> Option<WaitForCancellationFutureOwned> {
        Some(self.shared.status.lost())
    }

    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        self.shared.status.begin()?;
        let guard = options.cancel.clone().drop_guard();
        let shared = self.shared.clone();
        let running = tokio::spawn(async move {
            // Held only for one request of the keep-alive, if at all.
            let held = shared.held.clone().lock_owned().await;
            let outcome = shared.run(held, sql, options, sink).await;
            match &outcome {
                Ok(_) => shared.status.finish(),
                Err(_) => shared.status.lose(),
            }
            outcome
        });
        let outcome = running.await.unwrap_or_else(|_| {
            self.shared.status.lose();
            Err(DriverError::ConnectionLost {
                during: LossPhase::Statement,
            })
        });
        drop(guard.disarm());
        outcome
    }

    async fn transaction_state(&self, options: CallOptions) -> Result<TransactionState, DriverError> {
        let held = tokio::select! {
            biased;
            () = options.cancel().cancelled() => return Err(DriverError::Cancelled),
            () = deadline_elapsed(options.deadline()) => {
                return Err(DriverError::Timeout { phase: TimeoutPhase::Statement, server_cancelled: false });
            }
            held = self.shared.held.lock() => held,
        };
        self.shared.still_there()?;
        Ok(match held.as_ref().is_some_and(|session| session.in_transaction) {
            true => TransactionState::InTransaction,
            false => TransactionState::Idle,
        })
    }

    async fn close(&self) {
        let shared = &self.shared;
        shared.shutdown.cancel();
        shared.status.lose();
        let liveness = shared.endpoint.liveness();
        // The run holds the stream until it has stopped. When that
        // outlasts this wait, the run drops the stream itself.
        let Ok(mut held) = tokio::time::timeout(liveness.cancel_grace, shared.held.lock()).await else {
            return;
        };
        if let Some(session) = held.take() {
            let _ = tokio::time::timeout(liveness.close_timeout, session.stream.close()).await;
        }
    }
}
