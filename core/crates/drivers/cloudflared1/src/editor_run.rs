use std::future::Future;
use std::sync::Arc;

use tablepro_core::{
    DriverError, ErrorCategory, ReadEmitter, ResultEvent, ResultSink, RowLimit, RunOptions, UserSql, deadline_elapsed,
};
use tablepro_net::http::RequestStage;
use tablepro_sqlite_dialect::{reports_changes, split_statements};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::endpoint::D1Endpoint;
use crate::read::pending;
use crate::read_only;

/// Why a run stopped before its statements did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Interrupt {
    Cancelled,
    DeadlineElapsed,
}

pub(crate) struct Stop {
    pub cancel: CancellationToken,
    pub shutdown: CancellationToken,
    pub deadline: Option<Instant>,
}

impl Stop {
    async fn triggered(&self) -> Interrupt {
        tokio::select! {
            biased;
            () = self.cancel.cancelled() => Interrupt::Cancelled,
            () = self.shutdown.cancelled() => Interrupt::Cancelled,
            () = deadline_elapsed(self.deadline) => Interrupt::DeadlineElapsed,
        }
    }

    /// `work`, or the stop that came first. The stop is looked at first,
    /// so an answer that keeps coming cannot hold it off.
    async fn or<T>(&self, work: impl Future<Output = Result<T, DriverError>>) -> Result<T, Halt> {
        tokio::select! {
            biased;
            interrupt = self.triggered() => Err(Halt::Stopped(interrupt)),
            done = work => done.map_err(Halt::from),
        }
    }
}

/// What ended a run before its last statement.
#[derive(Debug)]
pub(crate) enum Halt {
    Stopped(Interrupt),
    /// The server refused a statement.
    Failed(DriverError),
    /// The route failed, so the session is gone.
    Lost(DriverError),
}

impl From<DriverError> for Halt {
    fn from(error: DriverError) -> Self {
        match error.category() {
            ErrorCategory::Network | ErrorCategory::ConnectionLost | ErrorCategory::Tls => Self::Lost(error),
            _ => Self::Failed(error),
        }
    }
}

pub(crate) struct EditorRun {
    pub endpoint: Arc<D1Endpoint>,
    pub read_only: bool,
    pub stop: Stop,
}

impl EditorRun {
    /// Run the text's statements in order, up to the first that fails.
    pub(crate) async fn run(
        &self,
        sql: &UserSql,
        options: &RunOptions,
        sink: &mut dyn ResultSink,
    ) -> Result<(), Halt> {
        let mut emitter = ReadEmitter::new(sink);
        for statement in split_statements(sql.as_str()) {
            let ran = self.run_one(statement, options.row_limit, &mut emitter).await;
            if ran.is_err() {
                // Rows read before an error or a stop still go, in a set
                // that gets no end.
                let _ = emitter.flush().await;
            }
            ran?;
        }
        Ok(())
    }

    async fn run_one(&self, statement: &str, limit: RowLimit, emitter: &mut ReadEmitter<'_>) -> Result<(), Halt> {
        if self.read_only {
            read_only::ensure_read(statement).map_err(Halt::Failed)?;
        }
        let result = self
            .stop
            .or(self.endpoint.query_one(RequestStage::Statement, statement, &[]))
            .await?;
        let mut columns = pending(result.columns);
        if columns.is_empty() {
            let rows_affected = reports_changes(statement).then_some(result.changes);
            emitter.send(ResultEvent::CommandCompleted { rows_affected }).await?;
            return Ok(());
        }
        let keep = usize::try_from(limit.get()).unwrap_or(usize::MAX);
        let total = result.rows.len();
        let past_limit = total > keep;
        let mut rows = result.rows;
        rows.truncate(keep);
        let retained = u64::try_from(rows.len()).unwrap_or(u64::MAX);
        for row in rows {
            if !emitter.is_open() {
                columns.resolve(&row);
                emitter.start(columns.shared()).await?;
            }
            emitter.row(row).await?;
        }
        if !emitter.is_open() {
            emitter.start(columns.shared()).await?;
        }
        if past_limit {
            emitter.flush().await?;
            emitter.send(ResultEvent::RowLimitReached { retained }).await?;
        }
        emitter.finish_with(past_limit).await?;
        Ok(())
    }
}
