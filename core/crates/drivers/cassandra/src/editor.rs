//! One editor tab's CQL session.
//!
//! A tab keeps a scylla session of its own, so a `USE` in one tab moves
//! only that tab, as cqlsh moves only its own connection. CQL keeps no
//! other state on a connection: no transaction, no temporary table.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use scylla::response::PagingState;
use scylla::statement::unprepared::Statement as CqlStatement;
use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan};
use tablepro_core::sql_syntax::{SqlGrammar, StatementAccess, statement_access};
use tablepro_core::{
    CallOptions, DriverError, EditorSession, EditorSessionId, EditorSessionState, EditorSessionStatus, ErrorCategory,
    LossPhase, ReadOnlyRefusal, ResultBatch, ResultEvent, ResultSink, RowLimit, RunEnd, RunOptions, RunSummary,
    ServerNotice, SinkFlow, TransactionState, Truncation, UserSql, deadline_elapsed,
};
use tokio::time::Instant;
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

use crate::errors::{execution_error, use_keyspace_error};
use crate::result_origin::SpecTable;
use crate::rows::{ColumnsRead, MAX_PAGE_ROWS, next_state, page_size};
use crate::session::{CqlLink, LinkSlot};

pub(crate) struct CqlEditorSession {
    id: EditorSessionId,
    link: LinkSlot,
    read_only: bool,
    statement_timeout: Option<Duration>,
    status: Arc<EditorSessionStatus>,
    shutdown: CancellationToken,
    /// The keyspace the server confirmed. The driver records one it is
    /// still moving to, or failed to.
    keyspace: Arc<Mutex<Option<String>>>,
}

impl CqlEditorSession {
    pub(crate) fn new(link: CqlLink, read_only: bool, statement_timeout: Option<Duration>) -> Self {
        let keyspace = link.session().get_keyspace().map(|keyspace| keyspace.to_string());
        Self {
            id: EditorSessionId::new(),
            keyspace: Arc::new(Mutex::new(keyspace)),
            link: LinkSlot::new(link),
            read_only,
            statement_timeout,
            status: Arc::new(EditorSessionStatus::new()),
            shutdown: CancellationToken::new(),
        }
    }
}

#[async_trait]
impl EditorSession for CqlEditorSession {
    fn id(&self) -> EditorSessionId {
        self.id
    }

    fn database(&self) -> Option<String> {
        self.keyspace.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The driver checks the name, which CQL takes as letters, digits and
    /// `_` alone, and moves every connection of the session. A move that
    /// does not finish leaves them in keyspaces nothing knows, so the
    /// session ends.
    async fn use_database(&self, database: &str, options: CallOptions) -> Result<(), DriverError> {
        let link = self.link.get()?;
        self.status.begin()?;
        let using = link.session().use_keyspace(database, true);
        let used = tokio::select! {
            biased;
            () = options.cancel().cancelled() => Err(DriverError::Cancelled),
            () = deadline_elapsed(options.deadline()) => Err(DriverError::Timeout {
                phase: tablepro_core::TimeoutPhase::Statement,
                server_cancelled: false,
            }),
            used = using => used.map_err(|error| use_keyspace_error(error, LossPhase::Statement)),
        };
        match used {
            Ok(()) => {
                *self.keyspace.lock().unwrap_or_else(PoisonError::into_inner) = Some(database.to_owned());
                self.status.finish();
                Ok(())
            }
            Err(error) => {
                self.status.lose();
                self.link.release();
                Err(error)
            }
        }
    }

    fn state(&self) -> EditorSessionState {
        self.status.state()
    }

    fn lost(&self) -> Option<WaitForCancellationFutureOwned> {
        Some(self.status.lost())
    }

    /// The run goes on a task of its own, so a dropped caller is a
    /// cancel that still settles the session.
    async fn run(
        &self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        let link = self.link.get()?;
        self.status.begin()?;
        let guard = options.cancel.clone().drop_guard();
        let run = Run {
            link,
            read_only: self.read_only,
            statement_timeout: self.statement_timeout,
            shutdown: self.shutdown.clone(),
        };
        let status = self.status.clone();
        let (keyspace, link) = (self.keyspace.clone(), run.link.clone());
        let follows = tablepro_core::sql_syntax::may_change_database(sql.as_str(), SqlGrammar::Cql);
        let running = tokio::spawn(async move {
            let outcome = run.run(sql, options, sink).await;
            // The driver records a keyspace once the server confirms it.
            if outcome.is_ok() && follows {
                *keyspace.lock().unwrap_or_else(PoisonError::into_inner) =
                    link.session().get_keyspace().map(|keyspace| keyspace.to_string());
            }
            match &outcome {
                Ok(_) => status.finish(),
                Err(_) => status.lose(),
            }
            outcome
        });
        let outcome = running.await.unwrap_or_else(|_| {
            self.status.lose();
            Err(DriverError::ConnectionLost {
                during: LossPhase::Statement,
            })
        });
        drop(guard.disarm());
        outcome
    }

    async fn transaction_state(&self, _options: CallOptions) -> Result<TransactionState, DriverError> {
        match self.state() {
            EditorSessionState::Lost => Err(DriverError::ConnectionLost {
                during: LossPhase::Idle,
            }),
            EditorSessionState::Ready | EditorSessionState::Running => Ok(TransactionState::Idle),
        }
    }

    /// A run still going stops waiting for its statement, which the
    /// server runs to its own timeout.
    async fn close(&self) {
        self.shutdown.cancel();
        self.status.lose();
        self.link.release();
    }
}

/// Why a run stopped before its statement did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interrupt {
    Cancelled,
    DeadlineElapsed,
    ConsumerGone,
}

impl Interrupt {
    /// The server was never told, so a deadline never reads as a
    /// statement the server cancelled.
    fn end(self) -> RunEnd {
        match self {
            Self::DeadlineElapsed => RunEnd::TimedOut {
                server_cancelled: false,
            },
            Self::Cancelled | Self::ConsumerGone => RunEnd::Cancelled,
        }
    }
}

struct Run {
    link: Arc<CqlLink>,
    read_only: bool,
    statement_timeout: Option<Duration>,
    shutdown: CancellationToken,
}

/// What a statement left for the script: carry on, or end the run here.
enum StatementEnd {
    Done,
    Stopped(RunEnd),
}

impl Run {
    /// Each statement of the script in turn, as cqlsh splits it. A failed
    /// or stopped statement is the last.
    async fn run(
        self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        let started = Instant::now();
        let plan = ScriptPlan::build(
            sql.as_str(),
            SqlGrammar::Cql,
            LexicalSettings::default_for(SqlGrammar::Cql),
        );
        let mut emitter = Emitter {
            sink,
            consumer_gone: false,
        };
        let run_deadline = options.deadline.map(|deadline| started + deadline);
        let mut end = RunEnd::Completed;
        for statement in plan.statements() {
            let text = statement.text(sql.as_str());
            if self.read_only && statement_access(text, SqlGrammar::Cql) != StatementAccess::Read {
                end = RunEnd::Failed(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard));
                break;
            }
            let statement_deadline = self.statement_timeout.map(|timeout| Instant::now() + timeout);
            let deadline = match (run_deadline, statement_deadline) {
                (Some(run), Some(statement)) => Some(run.min(statement)),
                (run, statement) => run.or(statement),
            };
            let stop = Stop {
                cancel: &options.cancel,
                shutdown: &self.shutdown,
                deadline,
            };
            match self.statement(text, options.row_limit, &stop, &mut emitter).await {
                Ok(StatementEnd::Done) => {}
                Ok(StatementEnd::Stopped(stopped)) => {
                    end = stopped;
                    break;
                }
                Err(error) if lost(&error) => return Err(error),
                Err(error) => {
                    end = RunEnd::Failed(error);
                    break;
                }
            }
        }
        Ok(RunSummary {
            elapsed: started.elapsed(),
            end,
            transaction_state: TransactionState::Idle,
        })
    }

    // A page is asked for once the sink took the last, and none past the row limit, so the server never reads past it.
    async fn statement(
        &self,
        text: &str,
        limit: RowLimit,
        stop: &Stop<'_>,
        emitter: &mut Emitter,
    ) -> Result<StatementEnd, DriverError> {
        let mut statement = CqlStatement::new(text);
        let mut paging = PagingState::start();
        let mut read: Option<ColumnsRead> = None;
        let mut batch = ResultBatch::new(0);
        let mut retained: u64 = 0;
        loop {
            let wanted = (limit.get().saturating_sub(retained) + 1).min(MAX_PAGE_ROWS);
            statement.set_page_size(page_size(wanted));
            let page = self.link.session().query_single_page(statement.clone(), (), paging);
            let (result, response) = tokio::select! {
                biased;
                interrupt = stop.triggered() => return Ok(StatementEnd::Stopped(interrupt.end())),
                page = page => page.map_err(|error| execution_error(error, LossPhase::Statement))?,
            };
            for warning in result.warnings() {
                emitter
                    .send(ResultEvent::Notice(ServerNotice {
                        severity: "WARNING".to_owned(),
                        message: warning.to_owned(),
                        code: None,
                        unit: None,
                    }))
                    .await;
            }
            if !result.is_rows() {
                emitter
                    .send(ResultEvent::CommandCompleted { rows_affected: None })
                    .await;
                return Ok(self.settled(emitter));
            }
            let rows = result
                .into_rows_result()
                .map_err(|error| DriverError::Protocol(error.to_string()))?;
            if read.is_none() {
                let mut columns = ColumnsRead::of(rows.column_specs());
                if let Some(spec) = SpecTable::of(text, rows.column_specs()) {
                    tokio::select! {
                        biased;
                        interrupt = stop.triggered() => return Ok(StatementEnd::Stopped(interrupt.end())),
                        traced = spec.columns(&self.link, columns.columns.clone()) => columns.columns = traced,
                    }
                }
                emitter
                    .send(ResultEvent::ResultSetStarted {
                        columns: columns.columns.clone(),
                    })
                    .await;
                batch = ResultBatch::new(columns.columns.len());
                read = Some(columns);
            }
            let decoded = read.as_ref().map_or(Ok(Vec::new()), |columns| columns.decode(&rows))?;
            let room = usize::try_from(limit.get().saturating_sub(retained)).unwrap_or(usize::MAX);
            let past_limit = decoded.len() > room;
            for row in decoded.into_iter().take(room) {
                retained += 1;
                if batch.push_row(row) {
                    emitter.send(ResultEvent::Rows(batch.take())).await;
                }
            }
            // A page's last rows go before the next page is asked for, so a stop or an error there keeps them.
            if !batch.is_empty() {
                emitter.send(ResultEvent::Rows(batch.take())).await;
            }
            if past_limit {
                emitter.send(ResultEvent::RowLimitReached { retained }).await;
                emitter
                    .send(ResultEvent::ResultSetFinished {
                        retained,
                        total_rows: None,
                        truncation: Truncation::ServerStopped,
                    })
                    .await;
                return Ok(self.settled(emitter));
            }
            if emitter.consumer_gone {
                return Ok(StatementEnd::Stopped(Interrupt::ConsumerGone.end()));
            }
            match next_state(response) {
                Some(next) => paging = next,
                None => {
                    emitter
                        .send(ResultEvent::ResultSetFinished {
                            retained,
                            total_rows: Some(retained),
                            truncation: Truncation::Complete,
                        })
                        .await;
                    return Ok(self.settled(emitter));
                }
            }
        }
    }

    fn settled(&self, emitter: &Emitter) -> StatementEnd {
        match emitter.consumer_gone {
            true => StatementEnd::Stopped(Interrupt::ConsumerGone.end()),
            false => StatementEnd::Done,
        }
    }
}

struct Stop<'a> {
    cancel: &'a CancellationToken,
    shutdown: &'a CancellationToken,
    deadline: Option<Instant>,
}

impl Stop<'_> {
    async fn triggered(&self) -> Interrupt {
        tokio::select! {
            () = self.cancel.cancelled() => Interrupt::Cancelled,
            () = self.shutdown.cancelled() => Interrupt::Cancelled,
            () = deadline_elapsed(self.deadline) => Interrupt::DeadlineElapsed,
        }
    }
}

struct Emitter {
    sink: Box<dyn ResultSink>,
    consumer_gone: bool,
}

impl Emitter {
    async fn send(&mut self, event: ResultEvent) {
        if self.consumer_gone {
            return;
        }
        if self.sink.accept(event).await == SinkFlow::ConsumerGone {
            self.consumer_gone = true;
        }
    }
}

/// A failure of the session's link rather than of the statement.
fn lost(error: &DriverError) -> bool {
    matches!(
        error.category(),
        ErrorCategory::Network | ErrorCategory::ConnectionLost | ErrorCategory::Tls
    )
}
