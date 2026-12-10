use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use sqlx::mysql::MySqlConnection;
use sqlx::{AssertSqlSafe, Connection as _, Executor as _};
use tablepro_core::sql_syntax::script::{TransactionControl, transaction_control};
use tablepro_core::sql_syntax::{SqlGrammar, may_change_database};
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionOptions, EditorSessionState, LivenessPolicy,
    LossPhase, ResultSink, RunEnd, RunOptions, RunSummary, TimeoutPhase, TransactionState, UserSql, Value,
    deadline_elapsed,
};
use tokio::sync::OwnedMutexGuard;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::cancel::ControlLink;
use crate::column_origins::{TracedSet, resolved_columns};
use crate::decode::decode_row;
use crate::dialect::quote;
use crate::editor_run::{EditorLink, RunOutcome, run_script};
use crate::errors::map_error;
use crate::flavour::MySqlFlavour;
use crate::mysql_timestamp_mode::MySqlTimestampMode;
use crate::mysql_wire_format::MySqlWireFormat;
use crate::physical::{MysqlEndpoint, SessionKind};
use crate::session_statements::SessionLimits;
use crate::transaction_probe::TransactionProbe;

/// One editor tab's own connection to the server.
///
/// The session runs on the server's default settings, as the mysql
/// client's would: its zone, its sql_mode and its collation. Only the
/// read-only default, the lock bounds and the row limit are its own.
pub(crate) struct MysqlEditorSession {
    id: EditorSessionId,
    shared: Arc<Shared>,
}

/// What a run needs once its caller is gone. A run goes on a task of
/// its own, so a dropped caller is a cancel that still sends the KILL
/// and settles the session, rather than a statement left running for
/// nobody.
struct Shared {
    held: Arc<tokio::sync::Mutex<Option<EditorLink>>>,
    connection_id: u64,
    flavour: MySqlFlavour,
    control: ControlLink,
    probe: TransactionProbe,
    /// Where a `USE` left the session, once one ran.
    database: Mutex<Option<String>>,
    running: AtomicBool,
    lost: AtomicBool,
    /// Cancelled when the session closes, so a running statement stops.
    closing: CancellationToken,
    liveness: LivenessPolicy,
}

/// Why a run stopped before it finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    Cancelled,
    DeadlineElapsed,
}

impl MysqlEditorSession {
    pub(crate) async fn open(
        endpoint: Arc<MysqlEndpoint>,
        limits: SessionLimits,
        options: EditorSessionOptions,
        cancel: CancellationToken,
    ) -> Result<Arc<Self>, DriverError> {
        let limits = SessionLimits {
            statement_timeout: options.statement_timeout,
            ..limits
        };
        let physical = endpoint.connect_physical(SessionKind::Editor, &limits, &cancel).await?;
        let liveness = *endpoint.liveness();
        Ok(Arc::new(Self {
            id: EditorSessionId::new(),
            shared: Arc::new(Shared {
                held: Arc::new(tokio::sync::Mutex::new(Some(EditorLink::new(
                    physical.connection,
                    limits.read_only,
                )))),
                connection_id: physical.connection_id,
                flavour: physical.flavour,
                control: ControlLink::new(endpoint),
                probe: TransactionProbe::new(physical.flavour),
                database: Mutex::new(None),
                running: AtomicBool::new(false),
                lost: AtomicBool::new(false),
                closing: CancellationToken::new(),
                liveness,
            }),
        }))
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

    // The connection `guard` holds is given up when it cannot take another run.
    async fn run_held(
        &self,
        mut guard: OwnedMutexGuard<Option<EditorLink>>,
        sql: UserSql,
        options: RunOptions,
        mut sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        // A run whose task died leaves its connection behind, in a state
        // nothing knows.
        let Some(held) = guard.as_mut().filter(|_| !self.lost.load(Ordering::SeqCst)) else {
            return Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            });
        };
        let started = Instant::now();
        self.running.store(true, Ordering::SeqCst);
        let mut traced = None;
        let supervised = self.supervise(held, &sql, &options, sink.as_mut(), &mut traced).await;
        // A session in a database nothing knows would run the next script
        // in the wrong one, so it ends instead.
        // Inside a script the question waits for its last statement, since it would take FOUND_ROWS() from the next.
        let continues = options.script_part.continues();
        let moved = may_change_database(sql.as_str(), SqlGrammar::MySql);
        let placed = match &supervised {
            Ok((_, true)) if continues => {
                held.follow_pending |= moved;
                true
            }
            Ok((_, true)) if moved || held.follow_pending => {
                held.follow_pending = false;
                self.follow_database(&mut held.connection).await
            }
            _ => true,
        };
        // The probe is a statement of its own, which would take ROW_COUNT() and the warnings from the next one, so
        // inside a script only a statement that begins or ends a transaction says where it left it.
        let transaction_state = match &supervised {
            Ok((RunEnd::Completed, true)) if placed && continues => {
                match transaction_control(sql.as_str(), SqlGrammar::MySql) {
                    Some(TransactionControl::Begin) => TransactionState::InTransaction,
                    Some(TransactionControl::Commit | TransactionControl::Rollback) => TransactionState::Idle,
                    None => TransactionState::Unknown,
                }
            }
            Ok((_, true)) if placed && !continues => {
                let asking = self.probe.state(&mut held.connection);
                tokio::time::timeout(self.liveness.cancel_grace, asking)
                    .await
                    .unwrap_or(TransactionState::Unknown)
            }
            _ => TransactionState::Unknown,
        };
        let settled = match (&supervised, placed, traced) {
            (Ok((RunEnd::Completed, true)), true, Some(set)) => {
                self.trace(&mut held.connection, set, transaction_state, sink.as_mut())
                    .await
            }
            _ => true,
        };
        self.running.store(false, Ordering::SeqCst);
        let end = match supervised {
            Ok((end, true)) if placed && settled => end,
            Ok((end, _)) => {
                self.lost.store(true, Ordering::SeqCst);
                *guard = None;
                end
            }
            Err(error) => {
                self.lost.store(true, Ordering::SeqCst);
                *guard = None;
                return Err(error);
            }
        };
        Ok(RunSummary {
            elapsed: started.elapsed(),
            end,
            transaction_state,
        })
    }

    /// End what a script that stopped before its last statement set up,
    /// each step within the cancel grace and never dropped halfway, since
    /// a question left on the wire leaves the session in a state nothing
    /// knows: it ends instead.
    async fn finish_script(&self) -> Result<(), DriverError> {
        // A run on the session now finishes what was left itself.
        let Ok(mut guard) = self.held.try_lock() else {
            return Ok(());
        };
        let Some(held) = guard.as_mut() else {
            return Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            });
        };
        let ended = matches!(
            tokio::time::timeout(self.liveness.cancel_grace, held.end_read_only(self.flavour)).await,
            Ok(Ok(()))
        );
        let followed =
            ended && (!std::mem::take(&mut held.follow_pending) || self.follow_database(&mut held.connection).await);
        if followed {
            return Ok(());
        }
        self.lost.store(true, Ordering::SeqCst);
        *guard = None;
        Err(DriverError::ConnectionLost {
            during: LossPhase::Idle,
        })
    }

    /// Ask where a `USE` left the session. False when the answer did not
    /// come.
    async fn follow_database(&self, connection: &mut MySqlConnection) -> bool {
        let asking = connection.fetch_one(sqlx::raw_sql("SELECT DATABASE()"));
        let Ok(Ok(row)) = tokio::time::timeout(self.liveness.cancel_grace, asking).await else {
            return false;
        };
        let current = match decode_row(&row, MySqlWireFormat::Text, MySqlTimestampMode::SessionLocal).first() {
            Some(Value::Text(name)) => Some(name.clone()),
            _ => None,
        };
        *self.database.lock().unwrap_or_else(PoisonError::into_inner) = current;
        true
    }

    // A stop is KILL QUERY on a connection of the session's own; the statement then has the cancel grace to end, and nothing after it is sent.
    async fn supervise(
        &self,
        held: &mut EditorLink,
        sql: &UserSql,
        options: &RunOptions,
        sink: &mut dyn ResultSink,
        traced: &mut Option<TracedSet>,
    ) -> Result<(RunEnd, bool), DriverError> {
        let deadline = options.deadline.map(|limit| Instant::now() + limit);
        let stopped = CancellationToken::new();
        // Read synchronously before each statement goes out, since the
        // select below sees a stop only once the run waits.
        let halt = || self.stop_due(options, deadline).is_some();
        let running = run_script(held, self.flavour, sql.as_str(), options, sink, &stopped, halt);
        let mut running = std::pin::pin!(running);
        let stop = tokio::select! {
            outcome = &mut running => {
                return match outcome {
                    // Stopped between statements: nothing runs to KILL.
                    Ok(RunOutcome { halted: true, .. }) => {
                        let stop = self.stop_due(options, deadline).unwrap_or(Stop::Cancelled);
                        Ok((stopped_end(stop, false), true))
                    }
                    mut outcome => {
                        *traced = outcome.as_mut().ok().and_then(|outcome| outcome.traced.take());
                        finished(outcome).map(|end| (end, true))
                    }
                };
            }
            () = options.cancel.cancelled() => Stop::Cancelled,
            () = self.closing.cancelled() => Stop::Cancelled,
            () = stopped.cancelled() => Stop::Cancelled,
            () = deadline_elapsed(deadline) => Stop::DeadlineElapsed,
        };
        stopped.cancel();
        let until = Instant::now() + self.liveness.cancel_grace;
        // Nothing more is read until the KILL has its answer, so it lands
        // while the statement it names is still the connection's last.
        let answered = tokio::time::timeout_at(until, self.control.kill_query(self.connection_id))
            .await
            .is_ok();
        let settled = tokio::time::timeout_at(until, &mut running).await.ok();
        let confirmed = matches!(&settled, Some(Err(error)) if confirms_stop(error));
        let end = stopped_end(stop, confirmed);
        match settled {
            Some(Err(DriverError::ConnectionLost { during })) => Err(DriverError::ConnectionLost { during }),
            // An unanswered KILL may still land, on whatever runs next here.
            _ if !answered => Ok((end, false)),
            Some(_) => Ok((end, true)),
            // The statement would not stop, so the connection still has
            // its answer coming and cannot take another run.
            None => Ok((end, false)),
        }
    }

    // Only a session known to be outside a transaction is traced, since the host edits no other. False when the lookup
    // did not finish: its answer may still be due on the connection, which then takes no other statement.
    async fn trace(
        &self,
        connection: &mut MySqlConnection,
        set: TracedSet,
        state: TransactionState,
        sink: &mut dyn ResultSink,
    ) -> bool {
        if state != TransactionState::Idle {
            return true;
        }
        let resolving = tokio::time::timeout(self.liveness.cancel_grace, resolved_columns(connection, set));
        let resolved = tokio::select! {
            biased;
            () = self.closing.cancelled() => return false,
            resolved = resolving => match resolved {
                Ok(resolved) => resolved,
                Err(_) => return false,
            },
        };
        if let Some(event) = resolved {
            sink.accept(event).await;
        }
        true
    }

    fn stop_due(&self, options: &RunOptions, deadline: Option<Instant>) -> Option<Stop> {
        if options.cancel.is_cancelled() || self.closing.is_cancelled() {
            Some(Stop::Cancelled)
        } else if deadline.is_some_and(|at| Instant::now() >= at) {
            Some(Stop::DeadlineElapsed)
        } else {
            None
        }
    }
}

/// A stopped run reads as stopped whatever its statement did after the
/// stop, since nothing after it ran.
fn stopped_end(stop: Stop, confirmed: bool) -> RunEnd {
    match stop {
        Stop::Cancelled => RunEnd::Cancelled,
        Stop::DeadlineElapsed => RunEnd::TimedOut {
            server_cancelled: confirmed,
        },
    }
}

/// The statement ended with the server's word that it was stopped: 1317
/// from the KILL, or the server's own statement timeout. An OK, or a
/// KILL that only returned OK, says nothing about it.
fn confirms_stop(error: &DriverError) -> bool {
    matches!(
        error,
        DriverError::Cancelled
            | DriverError::Timeout {
                phase: TimeoutPhase::Statement,
                server_cancelled: true,
            }
    )
}

fn finished(outcome: Result<RunOutcome, DriverError>) -> Result<RunEnd, DriverError> {
    match outcome {
        Ok(RunOutcome {
            consumer_gone: true, ..
        }) => Ok(RunEnd::Cancelled),
        Ok(RunOutcome { .. }) => Ok(RunEnd::Completed),
        // A connection that is gone ends the session; a statement the
        // server refused ends the run.
        Err(error @ DriverError::ConnectionLost { .. }) => Err(error),
        Err(error) => Ok(RunEnd::Failed(error)),
    }
}

#[async_trait]
impl EditorSession for MysqlEditorSession {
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
        let Ok(guard) = self.shared.held.clone().try_lock_owned() else {
            return Err(DriverError::EditorSessionBusy);
        };
        // Dropping the caller is itself a cancel: the statement is
        // already running on the server and has to be stopped.
        let cancel_on_drop = options.cancel.clone().drop_guard();
        let shared = self.shared.clone();
        let running = tokio::spawn(async move { shared.run_held(guard, sql, options, sink).await });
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

    fn database(&self) -> Option<String> {
        self.shared
            .database
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// `USE` carries any name: a backtick in it is doubled.
    async fn use_database(&self, database: &str, options: CallOptions) -> Result<(), DriverError> {
        let shared = &self.shared;
        let stopped = || match options.cancel().is_cancelled() {
            true => DriverError::Cancelled,
            false => DriverError::Timeout {
                phase: TimeoutPhase::Statement,
                server_cancelled: false,
            },
        };
        let mut guard = tokio::select! {
            biased;
            () = options.cancel().cancelled() => return Err(stopped()),
            () = deadline_elapsed(options.deadline()) => return Err(stopped()),
            guard = shared.held.lock() => guard,
        };
        let Some(held) = guard.as_mut().filter(|_| !shared.lost.load(Ordering::SeqCst)) else {
            return Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            });
        };
        let statement = format!("USE {}", quote(database));
        let using = held.connection.execute(sqlx::raw_sql(AssertSqlSafe(statement)));
        let used = tokio::select! {
            biased;
            () = options.cancel().cancelled() => None,
            () = deadline_elapsed(options.deadline()) => None,
            used = using => Some(used),
        };
        match used {
            Some(Ok(_)) => {
                *shared.database.lock().unwrap_or_else(PoisonError::into_inner) = Some(database.to_owned());
                Ok(())
            }
            Some(Err(error)) => {
                let error = map_error(&error, shared.flavour);
                if error.category() == tablepro_core::ErrorCategory::ConnectionLost {
                    shared.lost.store(true, Ordering::SeqCst);
                    *guard = None;
                }
                Err(error)
            }
            // The answer is still on the wire, so the connection is in no
            // state anything knows.
            None => {
                shared.lost.store(true, Ordering::SeqCst);
                *guard = None;
                Err(stopped())
            }
        }
    }

    async fn transaction_state(&self, options: CallOptions) -> Result<TransactionState, DriverError> {
        let shared = &self.shared;
        shared.finish_script().await?;
        let asking = async {
            let mut guard = shared.held.lock().await;
            match guard.as_mut() {
                Some(held) => Ok(shared.probe.state(&mut held.connection).await),
                None => Err(DriverError::ConnectionLost {
                    during: LossPhase::Idle,
                }),
            }
        };
        tokio::select! {
            biased;
            () = options.cancel().cancelled() => Err(DriverError::Cancelled),
            () = deadline_elapsed(options.deadline()) => Err(DriverError::Timeout {
                phase: TimeoutPhase::Statement,
                server_cancelled: false,
            }),
            state = asking => state,
        }
    }

    async fn close(&self) {
        let shared = &self.shared;
        shared.lost.store(true, Ordering::SeqCst);
        shared.closing.cancel();
        // A statement that will not stop keeps the connection until its
        // run gives it up at the end of the cancel grace.
        let grace = shared.liveness.cancel_grace + Duration::from_millis(100);
        if let Ok(mut guard) = tokio::time::timeout(grace, shared.held.lock()).await
            && let Some(held) = guard.take()
        {
            let _ = tokio::time::timeout(shared.liveness.close_timeout, held.connection.close()).await;
        }
        shared.control.close().await;
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::BusyReason;

    use super::*;

    #[test]
    fn a_timeout_reads_as_stopped_by_the_server_only_when_the_statement_said_so() {
        let server_timeout = DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: true,
        };

        assert!(confirms_stop(&DriverError::Cancelled));
        assert!(confirms_stop(&server_timeout));
        assert!(!confirms_stop(&DriverError::Busy(BusyReason::NoFreeConnection)));
        assert_eq!(
            stopped_end(Stop::DeadlineElapsed, false),
            RunEnd::TimedOut {
                server_cancelled: false
            }
        );
        assert_eq!(
            stopped_end(Stop::DeadlineElapsed, true),
            RunEnd::TimedOut { server_cancelled: true }
        );
        assert_eq!(stopped_end(Stop::Cancelled, false), RunEnd::Cancelled);
    }
}
