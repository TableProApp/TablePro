use std::sync::Arc;
use std::time::Duration;

use tablepro_core::column::ResultColumn;
use tablepro_core::{
    DriverError, ErrorCategory, LossPhase, ResultBatch, ResultEvent, ResultSink, RowLimit, RunEnd, RunOptions,
    RunSummary, SinkFlow, TimeoutPhase, TransactionState, Truncation, UserSql, Value, deadline_elapsed,
};
use tablepro_net::http::RequestStage;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::cancel::TrinoStop;
use crate::client::TrinoClient;
use crate::dialect::TrinoDialect;
use crate::errors::acknowledges_stop;
use crate::result_stream::{QueryCycle, ReadEvent};

/// Why a run stopped before its query did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interrupt {
    Cancelled,
    DeadlineElapsed,
    ConsumerGone,
}

/// One run of user SQL on an editor session.
pub(crate) struct EditorRun {
    pub(crate) client: Arc<TrinoClient>,
    pub(crate) dialect: Arc<TrinoDialect>,
    pub(crate) statement_timeout: Option<Duration>,
    pub(crate) grace: Duration,
    pub(crate) shutdown: CancellationToken,
}

impl EditorRun {
    pub(crate) async fn run(
        self,
        sql: UserSql,
        options: RunOptions,
        sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        let started = Instant::now();
        if sql.is_empty() {
            return Ok(summary(started, RunEnd::Completed));
        }
        let bound = match (options.deadline, self.statement_timeout) {
            (Some(run), Some(statement)) => Some(run.min(statement)),
            (run, statement) => run.or(statement),
        };
        let deadline = bound.map(|bound| started + bound);
        let mut stop = Stop::new(options.cancel, self.shutdown.clone(), deadline, self.grace);
        let trino_stop = Arc::new(TrinoStop::new(self.client.clone()));
        let first = match self.client.start(sql.as_str(), RequestStage::Statement).await {
            Ok(first) => first,
            Err(error) => return Ok(summary(started, RunEnd::Failed(error))),
        };
        let mut cycle = match QueryCycle::new(&self.client, &trino_stop, &*self.dialect, first) {
            Ok(cycle) => cycle,
            Err(error) => return Ok(summary(started, RunEnd::Failed(error))),
        };
        let mut emitter = Emitter::new(sink, options.row_limit);
        let end = loop {
            let event = tokio::select! {
                biased;
                event = cycle.next_event() => event,
                interrupt = stop.triggered(), if stop.fired.is_none() => {
                    stop.fire(interrupt, &trino_stop);
                    continue;
                }
                () = stop.gave_up(), if stop.fired.is_some() => break Ok(stop.end(None)),
            };
            match event {
                Ok(ReadEvent::Columns(columns)) => emitter.start(columns).await,
                Ok(ReadEvent::Row(row)) => {
                    if emitter.row(row).await {
                        emitter.limit_reached().await;
                        trino_stop.cancel_now().await;
                        break Ok(stop.fired.map_or(RunEnd::Completed, |_| stop.end(None)));
                    }
                }
                Ok(ReadEvent::End) => {
                    emitter.finish(cycle.had_result_set(), cycle.written_rows()).await;
                    break Ok(stop.fired.map_or(RunEnd::Completed, |_| stop.end(None)));
                }
                Err(error) if stop.fired.is_some() => break Ok(stop.end(Some(&error))),
                Err(error) if lost(&error) => {
                    break Err(DriverError::ConnectionLost {
                        during: LossPhase::Statement,
                    });
                }
                Err(DriverError::Timeout {
                    phase: TimeoutPhase::Statement,
                    server_cancelled,
                }) => break Ok(RunEnd::TimedOut { server_cancelled }),
                Err(error) => break Ok(RunEnd::Failed(error)),
            }
            if emitter.consumer_gone && stop.fired.is_none() {
                stop.fire(Interrupt::ConsumerGone, &trino_stop);
            }
        };
        emitter.flush().await;
        end.map(|end| summary(started, end))
    }
}

fn summary(started: Instant, end: RunEnd) -> RunSummary {
    RunSummary {
        elapsed: started.elapsed(),
        end,
        // A START TRANSACTION the user ran is not tracked yet, so the
        // session reports autocommit.
        transaction_state: TransactionState::Idle,
    }
}

fn lost(error: &DriverError) -> bool {
    matches!(
        error.category(),
        ErrorCategory::Network | ErrorCategory::ConnectionLost | ErrorCategory::Tls
    )
}

/// What stops a run, and when the stop was sent.
struct Stop {
    cancel: CancellationToken,
    shutdown: CancellationToken,
    deadline: Option<Instant>,
    grace: Duration,
    fired: Option<Interrupt>,
    give_up: Option<Instant>,
}

impl Stop {
    fn new(cancel: CancellationToken, shutdown: CancellationToken, deadline: Option<Instant>, grace: Duration) -> Self {
        Self {
            cancel,
            shutdown,
            deadline,
            grace,
            fired: None,
            give_up: None,
        }
    }

    async fn triggered(&self) -> Interrupt {
        tokio::select! {
            () = self.cancel.cancelled() => Interrupt::Cancelled,
            () = self.shutdown.cancelled() => Interrupt::Cancelled,
            () = deadline_elapsed(self.deadline) => Interrupt::DeadlineElapsed,
        }
    }

    /// Record the stop and send the DELETE on a task of its own, so the
    /// run keeps reading the answer the coordinator ends with.
    fn fire(&mut self, interrupt: Interrupt, stop: &Arc<TrinoStop>) {
        self.fired = Some(interrupt);
        self.give_up = Some(Instant::now() + self.grace);
        let stop = stop.clone();
        tokio::spawn(async move { stop.cancel_now().await });
    }

    async fn gave_up(&self) {
        deadline_elapsed(self.give_up).await;
    }

    fn end(&self, error: Option<&DriverError>) -> RunEnd {
        match self.fired {
            Some(Interrupt::DeadlineElapsed) => RunEnd::TimedOut {
                server_cancelled: error.is_some_and(acknowledges_stop),
            },
            Some(Interrupt::Cancelled | Interrupt::ConsumerGone) | None => RunEnd::Cancelled,
        }
    }
}

/// The run's events, batched, with the row limit applied.
struct Emitter {
    sink: Box<dyn ResultSink>,
    limit: RowLimit,
    batch: ResultBatch,
    retained: u64,
    consumer_gone: bool,
}

impl Emitter {
    fn new(sink: Box<dyn ResultSink>, limit: RowLimit) -> Self {
        Self {
            sink,
            limit,
            batch: ResultBatch::new(0),
            retained: 0,
            consumer_gone: false,
        }
    }

    async fn start(&mut self, columns: Arc<[ResultColumn]>) {
        self.batch = ResultBatch::new(columns.len());
        self.send(ResultEvent::ResultSetStarted { columns }).await;
    }

    /// Keep a row, or say the limit was passed: the row past the limit is
    /// the proof there were more.
    async fn row(&mut self, row: Vec<Value>) -> bool {
        if self.retained >= self.limit.get() {
            return true;
        }
        let full = self.batch.push_row(row);
        self.retained += 1;
        if full {
            self.flush().await;
        }
        false
    }

    async fn limit_reached(&mut self) {
        self.flush().await;
        self.send(ResultEvent::RowLimitReached {
            retained: self.retained,
        })
        .await;
        self.send(ResultEvent::ResultSetFinished {
            retained: self.retained,
            total_rows: None,
            truncation: Truncation::ReadPastLimit,
        })
        .await;
    }

    async fn finish(&mut self, result_set: bool, written_rows: Option<u64>) {
        if !result_set {
            self.send(ResultEvent::CommandCompleted {
                rows_affected: written_rows.filter(|rows| *rows > 0),
            })
            .await;
            return;
        }
        self.flush().await;
        self.send(ResultEvent::ResultSetFinished {
            retained: self.retained,
            total_rows: Some(self.retained),
            truncation: Truncation::Complete,
        })
        .await;
    }

    async fn flush(&mut self) {
        if self.batch.is_empty() {
            return;
        }
        let rows = self.batch.take();
        self.send(ResultEvent::Rows(rows)).await;
    }

    async fn send(&mut self, event: ResultEvent) {
        if self.consumer_gone {
            return;
        }
        if self.sink.accept(event).await == SinkFlow::ConsumerGone {
            self.consumer_gone = true;
        }
    }
}
