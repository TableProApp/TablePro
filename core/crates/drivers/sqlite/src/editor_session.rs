use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use sqlx::Connection as _;
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection as SqlxConnection};
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState, LivenessPolicy,
    LossPhase, ResultSink, RunEnd, RunOptions, RunSummary, TimeoutPhase, TransactionState, UserSql, deadline_elapsed,
};
use tokio::sync::OwnedMutexGuard;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::autocommit::is_autocommit;
use crate::cipher::{Access, CipherVersion};
use crate::errors::{map_error, map_open_error};
use crate::interrupt::InterruptFlag;
use crate::result_stream::{StreamOutcome, run_script};

/// One editor tab's own connection to the file.
///
/// The tab's transaction and temporary tables live on this connection
/// and nowhere else, so it is never pooled and never reopened behind
/// the user's back.
#[derive(Debug)]
pub(crate) struct SqliteEditorSession {
    id: EditorSessionId,
    shared: Arc<Shared>,
}

/// What a run needs once its caller is gone. A run goes on a task of
/// its own, so a dropped caller is a cancel that still raises the
/// interrupt and settles the session, rather than a statement left
/// stepping for nobody.
#[derive(Debug)]
struct Shared {
    connection: Arc<tokio::sync::Mutex<Option<SqlxConnection>>>,
    running: AtomicBool,
    lost: AtomicBool,
    /// The settings an encrypted file was written with.
    cipher: Option<CipherVersion>,
    /// The running statement's stop, so closing the tab stops it.
    current: Mutex<Option<InterruptFlag>>,
    statement_timeout: Option<Duration>,
    lock_timeout: Duration,
    cancel_grace: Duration,
    close_timeout: Duration,
}

/// Why a run stopped before it finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    Cancelled,
    DeadlineElapsed,
}

impl SqliteEditorSession {
    pub(crate) async fn open(
        options: &SqliteConnectOptions,
        access: &Access,
        path: &Path,
        session: EditorSessionOptions,
        liveness: &LivenessPolicy,
        lock_timeout: Duration,
        cancel: CancellationToken,
    ) -> Result<Self, DriverError> {
        let connecting = async {
            let mut connection = SqlxConnection::connect_with(options)
                .await
                .map_err(|error| map_open_error(error, path))?;
            access.unlock(&mut connection).await?;
            crate::attach_guard::install(&mut connection).await?;
            Ok::<_, DriverError>(connection)
        };
        let connection = tokio::select! {
            biased;
            () = cancel.cancelled() => return Err(DriverError::Cancelled),
            opened = tokio::time::timeout(liveness.connect_timeout, connecting) => match opened {
                Ok(opened) => opened?,
                Err(_) => {
                    return Err(DriverError::Timeout {
                        phase: TimeoutPhase::Connect,
                        server_cancelled: false,
                    });
                }
            },
        };
        Ok(Self {
            id: EditorSessionId::new(),
            shared: Arc::new(Shared {
                connection: Arc::new(tokio::sync::Mutex::new(Some(connection))),
                running: AtomicBool::new(false),
                lost: AtomicBool::new(false),
                cipher: access.version(),
                current: Mutex::new(None),
                statement_timeout: session.statement_timeout,
                lock_timeout,
                cancel_grace: liveness.cancel_grace,
                close_timeout: liveness.close_timeout,
            }),
        })
    }
}

impl Shared {
    fn state(&self) -> EditorSessionState {
        if self.lost.load(Ordering::SeqCst) {
            EditorSessionState::Lost
        } else if self.running.load(Ordering::SeqCst) {
            EditorSessionState::Running
        } else {
            EditorSessionState::Ready
        }
    }

    /// One run on the connection `held` holds, which it gives up when
    /// the connection cannot take another.
    async fn run_held(
        &self,
        mut held: OwnedMutexGuard<Option<SqlxConnection>>,
        sql: UserSql,
        options: RunOptions,
        mut sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        // A run whose task died leaves its connection behind, in a state
        // nothing knows.
        let Some(connection) = held.as_mut().filter(|_| !self.lost.load(Ordering::SeqCst)) else {
            return Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            });
        };
        let started = Instant::now();
        self.running.store(true, Ordering::SeqCst);
        let flag = InterruptFlag::new();
        self.set_current(Some(flag.clone()));

        let ended = match flag.install(connection, self.lock_timeout).await {
            Ok(()) => self.supervise(connection, &flag, &sql, &options, sink.as_mut()).await,
            Err(error) => session_failure(error),
        };
        let transaction_state = match &ended {
            Ok(_) => self.state_after_run(connection).await,
            Err(_) => TransactionState::Unknown,
        };
        self.set_current(None);
        self.running.store(false, Ordering::SeqCst);
        let end = match ended {
            Ok(end) => end,
            Err(error) => {
                self.lost.store(true, Ordering::SeqCst);
                *held = None;
                return Err(error);
            }
        };
        Ok(RunSummary {
            elapsed: started.elapsed(),
            end,
            transaction_state,
        })
    }

    fn set_current(&self, flag: Option<InterruptFlag>) {
        *self.current.lock().unwrap_or_else(PoisonError::into_inner) = flag;
    }

    /// Run the script, stopping it on a cancel or at the deadline. A
    /// stopped statement gets the cancel grace to notice its flag; past
    /// that its read is dropped, which SQLite also takes as the end.
    async fn supervise(
        &self,
        connection: &mut SqlxConnection,
        flag: &InterruptFlag,
        sql: &UserSql,
        options: &RunOptions,
        sink: &mut dyn ResultSink,
    ) -> Result<RunEnd, DriverError> {
        let deadline = options
            .deadline
            .or(self.statement_timeout)
            .map(|limit| Instant::now() + limit);
        // Read before each statement, since the select below sees a stop
        // only once the run waits.
        let halt = || stop_due(options, flag, deadline).is_some();
        let running = run_script(
            connection,
            sql.as_str(),
            self.cipher,
            Some(options.row_limit),
            sink,
            halt,
        );
        tokio::pin!(running);
        let stop = tokio::select! {
            outcome = &mut running => {
                return match outcome {
                    Ok(outcome) if outcome.halted => {
                        Ok(halted_end(stop_due(options, flag, deadline).unwrap_or(Stop::Cancelled)))
                    }
                    outcome => finished(outcome),
                };
            }
            () = options.cancel.cancelled() => Stop::Cancelled,
            () = deadline_elapsed(deadline) => Stop::DeadlineElapsed,
        };
        flag.raise();
        let settled = tokio::time::timeout(self.cancel_grace, &mut running).await;
        Ok(match (stop, settled) {
            (_, Ok(Ok(outcome))) if outcome.halted => halted_end(stop),
            (_, Ok(Ok(outcome))) => completed(outcome),
            (Stop::Cancelled, Ok(Err(error))) if flag.stopped(&error) => RunEnd::Cancelled,
            (Stop::DeadlineElapsed, Ok(Err(error))) if flag.stopped(&error) => {
                RunEnd::TimedOut { server_cancelled: true }
            }
            (_, Ok(Err(error))) => return session_failure(error),
            (Stop::Cancelled, Err(_)) => RunEnd::Cancelled,
            (Stop::DeadlineElapsed, Err(_)) => RunEnd::TimedOut {
                server_cancelled: false,
            },
        })
    }

    /// Where the transaction stands after a run. A statement still
    /// winding down holds the connection, so the answer may not come in
    /// time, and then it is unknown rather than guessed.
    async fn state_after_run(&self, connection: &mut SqlxConnection) -> TransactionState {
        let asking = async {
            let mut handle = connection.lock_handle().await.map_err(map_error)?;
            Ok::<_, DriverError>(is_autocommit(&mut handle))
        };
        match tokio::time::timeout(self.cancel_grace, asking).await {
            Ok(Ok(true)) => TransactionState::Idle,
            Ok(Ok(false)) => TransactionState::InTransaction,
            Ok(Err(_)) | Err(_) => TransactionState::Unknown,
        }
    }
}

fn finished(outcome: Result<StreamOutcome, DriverError>) -> Result<RunEnd, DriverError> {
    match outcome {
        Ok(outcome) => Ok(completed(outcome)),
        Err(error) => session_failure(error),
    }
}

/// A close raises the flag too, and reads as a cancel.
fn stop_due(options: &RunOptions, flag: &InterruptFlag, deadline: Option<Instant>) -> Option<Stop> {
    if deadline.is_some_and(|at| Instant::now() >= at) && !options.cancel.is_cancelled() {
        Some(Stop::DeadlineElapsed)
    } else if options.cancel.is_cancelled() || flag.is_raised() {
        Some(Stop::Cancelled)
    } else {
        None
    }
}

/// The statement before the stop ended on its own, so SQLite stopped
/// nothing.
fn halted_end(stop: Stop) -> RunEnd {
    match stop {
        Stop::Cancelled => RunEnd::Cancelled,
        Stop::DeadlineElapsed => RunEnd::TimedOut {
            server_cancelled: false,
        },
    }
}

fn completed(outcome: StreamOutcome) -> RunEnd {
    match outcome.consumer_gone {
        true => RunEnd::Cancelled,
        false => RunEnd::Completed,
    }
}

/// A statement SQLite refused ends the run. A connection that is gone
/// ends the session.
fn session_failure(error: DriverError) -> Result<RunEnd, DriverError> {
    match error {
        DriverError::ConnectionLost { .. } => Err(error),
        other => Ok(RunEnd::Failed(other)),
    }
}

#[async_trait]
impl EditorSession for SqliteEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn state(&self) -> EditorSessionState {
        self.shared.state()
    }

    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        let Ok(held) = self.shared.connection.clone().try_lock_owned() else {
            return Err(DriverError::EditorSessionBusy);
        };
        // Dropping the caller is itself a cancel: the statement keeps
        // stepping on the connection's worker until it is interrupted.
        let cancel_on_drop = options.cancel.clone().drop_guard();
        let shared = self.shared.clone();
        let running = tokio::spawn(async move { shared.run_held(held, sql, options, sink).await });
        let outcome = running.await.unwrap_or_else(|_| {
            self.shared.running.store(false, Ordering::SeqCst);
            self.shared.lost.store(true, Ordering::SeqCst);
            Err(DriverError::ConnectionLost {
                during: LossPhase::Statement,
            })
        });
        drop(cancel_on_drop.disarm());
        outcome
    }

    async fn transaction_state(&self, options: CallOptions) -> Result<TransactionState, DriverError> {
        let shared = &self.shared;
        let mut held = tokio::select! {
            biased;
            () = options.cancel().cancelled() => return Err(DriverError::Cancelled),
            () = deadline_elapsed(options.deadline()) => {
                return Err(DriverError::Timeout { phase: TimeoutPhase::Statement, server_cancelled: false });
            }
            held = shared.connection.lock() => held,
        };
        let Some(connection) = held.as_mut() else {
            return Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            });
        };
        let mut handle = connection.lock_handle().await.map_err(map_error)?;
        Ok(match is_autocommit(&mut handle) {
            true => TransactionState::Idle,
            false => TransactionState::InTransaction,
        })
    }

    async fn close(&self) {
        let shared = &self.shared;
        shared.lost.store(true, Ordering::SeqCst);
        if let Some(flag) = shared.current.lock().unwrap_or_else(PoisonError::into_inner).take() {
            flag.raise();
        }
        // The run holds the connection until its statement ends and the
        // transaction state is read. When that outlasts this wait, the
        // connection closes once the session and its run are both gone.
        let Ok(mut held) = tokio::time::timeout(shared.cancel_grace, shared.connection.lock()).await else {
            return;
        };
        if let Some(connection) = held.take() {
            let _ = tokio::time::timeout(shared.close_timeout, connection.close()).await;
        }
    }
}
