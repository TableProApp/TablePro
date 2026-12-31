use std::sync::Arc;
use std::time::Duration;

use tablepro_core::{
    DriverError, ReadEmitter, ReadOnlyRefusal, ResultEvent, ResultSink, RowLimit, RunEnd, RunOptions, RunSummary,
    SinkFlow, TransactionState, UserSql, deadline_elapsed,
};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::endpoint::InfluxEndpoint;
use crate::errors::statement_error;
use crate::response::{QueryResponse, StatementResult};

/// One run of an editor tab's text as a single InfluxQL request. InfluxDB
/// runs a `;`-separated script server-side and answers one result per
/// statement, so the whole text goes in one request and each result comes
/// back as its own set.
pub(crate) struct EditorRun {
    pub(crate) endpoint: Arc<InfluxEndpoint>,
    pub(crate) read_only: bool,
    pub(crate) statement_timeout: Option<Duration>,
    pub(crate) shutdown: CancellationToken,
}

impl EditorRun {
    pub(crate) async fn run(
        self,
        sql: UserSql,
        options: RunOptions,
        mut sink: Box<dyn ResultSink>,
    ) -> Result<RunSummary, DriverError> {
        let started = Instant::now();
        if self.read_only && writes(sql.as_str()) {
            return Ok(summary(
                started,
                RunEnd::Failed(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard)),
            ));
        }
        let deadline = match (options.deadline, self.statement_timeout) {
            (Some(run), Some(statement)) => Some(started + run.min(statement)),
            (run, statement) => run.or(statement).map(|bound| started + bound),
        };
        let response = tokio::select! {
            biased;
            answered = self.endpoint.run("", sql.as_str()) => answered,
            () = options.cancel.cancelled() => return Ok(summary(started, RunEnd::Cancelled)),
            () = self.shutdown.cancelled() => return Ok(summary(started, RunEnd::Cancelled)),
            // A dropped request stops the query on the server.
            () = deadline_elapsed(deadline) => return Ok(summary(started, RunEnd::TimedOut { server_cancelled: true })),
        };
        let response = match response {
            Ok(response) => response,
            // A refused statement ends the run; a lost link fails the session.
            Err(error) if is_statement_failure(&error) => return Ok(summary(started, RunEnd::Failed(error))),
            Err(error) => return Err(error),
        };
        match self.deliver(response, &options, sink.as_mut()).await {
            Ok(end) => Ok(summary(started, end)),
            Err(error) if is_statement_failure(&error) => Ok(summary(started, RunEnd::Failed(error))),
            Err(error) => Err(error),
        }
    }

    async fn deliver(
        &self,
        response: QueryResponse,
        options: &RunOptions,
        sink: &mut dyn ResultSink,
    ) -> Result<RunEnd, DriverError> {
        if let Some(error) = response.error {
            return Ok(RunEnd::Failed(statement_error(&error)));
        }
        for result in response.results {
            if let Some(error) = &result.error {
                return Ok(RunEnd::Failed(statement_error(error)));
            }
            match self.emit(&result, options.row_limit, sink).await? {
                SinkFlow::ConsumerGone => return Ok(RunEnd::Cancelled),
                SinkFlow::Continue => {}
            }
        }
        Ok(RunEnd::Completed)
    }

    /// One statement's answer as one result set, or a command's completion
    /// where it returned no series, as `CREATE` and `DROP` do.
    async fn emit(
        &self,
        result: &StatementResult,
        limit: RowLimit,
        sink: &mut dyn ResultSink,
    ) -> Result<SinkFlow, DriverError> {
        if result.columns().is_empty() {
            return match sink.accept(ResultEvent::CommandCompleted { rows_affected: None }).await {
                SinkFlow::Continue => Ok(SinkFlow::Continue),
                SinkFlow::ConsumerGone => Ok(SinkFlow::ConsumerGone),
            };
        }
        let columns = Arc::from(result.columns());
        let rows = result.rows();
        let cap = usize::try_from(limit.get()).unwrap_or(usize::MAX);
        let more = rows.len() > cap;
        let mut emitter = ReadEmitter::new(sink);
        emitter.start(columns).await?;
        for row in rows.into_iter().take(cap) {
            emitter.row(row).await?;
        }
        emitter.finish_with(more).await?;
        Ok(SinkFlow::Continue)
    }
}

fn summary(started: Instant, end: RunEnd) -> RunSummary {
    RunSummary {
        elapsed: started.elapsed(),
        end,
        transaction_state: TransactionState::Idle,
    }
}

/// A statement the server ran and refused, as opposed to a link that
/// dropped: the run reports the first as a failed result and fails the
/// session on the second.
fn is_statement_failure(error: &DriverError) -> bool {
    matches!(
        error,
        DriverError::Server(_) | DriverError::Auth { .. } | DriverError::ReadOnly(_)
    )
}

/// A first-pass read-only guard: refuse a script any of whose statements
/// opens with a verb that changes the server. The proper guard is the
/// `influxql` grammar's read/write classifier, added to core with the
/// grammar module.
fn writes(sql: &str) -> bool {
    sql.split(';').any(|statement| {
        let verb = statement
            .trim_start()
            .split(|ch: char| ch.is_whitespace() || ch == '(')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        matches!(
            verb.as_str(),
            "CREATE" | "DROP" | "DELETE" | "ALTER" | "GRANT" | "REVOKE" | "KILL" | "INSERT" | "SET"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_write_verb_anywhere_in_the_script_is_a_write() {
        assert!(writes("DROP MEASUREMENT cpu"));
        assert!(writes("SELECT * FROM cpu; DELETE FROM cpu"));
        assert!(!writes("SELECT * FROM cpu"));
        assert!(!writes("SHOW MEASUREMENTS"));
    }
}
