use std::time::{Duration, Instant as StdInstant};

use tablepro_core::{
    DriverError, ReadOnlyRefusal, ResultSink, RunEnd, RunOptions, RunSummary, StopRequest, TimeoutPhase,
    TransactionState, UserSql, deadline_elapsed, send_query_result,
};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::console;
use crate::endpoint::QdrantEndpoint;
use crate::reads;

/// Run one editor statement: a REST console request. A run ends in a
/// `RunSummary`; an `Err` is the session itself breaking, which the tab
/// then reopens on its next run.
pub(crate) async fn run(
    endpoint: &QdrantEndpoint,
    read_only: bool,
    statement_timeout: Option<Duration>,
    shutdown: &CancellationToken,
    sql: UserSql,
    options: RunOptions,
    mut sink: Box<dyn ResultSink>,
) -> Result<RunSummary, DriverError> {
    let started = StdInstant::now();
    let summary = |end: RunEnd| RunSummary {
        elapsed: started.elapsed(),
        end,
        // Qdrant has no transaction, so a tab is never left mid-one.
        transaction_state: TransactionState::Idle,
    };

    let Some(request) = console::parse(sql.as_str()) else {
        return Ok(summary(RunEnd::Failed(DriverError::Protocol(
            "enter a request like GET /collections or POST /collections/docs/points/scroll".to_owned(),
        ))));
    };
    if read_only && !request.is_read() {
        return Ok(summary(RunEnd::Failed(DriverError::ReadOnly(
            ReadOnlyRefusal::ClientGuard,
        ))));
    }

    let stop = StopRequest::new();
    let deadline = nearer(options.deadline, statement_timeout);
    let outcome = tokio::select! {
        biased;
        () = options.cancel.cancelled() => Err(DriverError::Cancelled),
        () = shutdown.cancelled() => Err(DriverError::Cancelled),
        () = deadline_elapsed(deadline) => Err(DriverError::Timeout {
            phase: TimeoutPhase::Statement,
            server_cancelled: false,
        }),
        answered = reads::execute(endpoint.http(), &request, Some(options.row_limit), &stop) => answered,
    };

    match outcome {
        Ok(result) => match send_query_result(result, sink.as_mut()).await {
            Ok(()) => Ok(summary(RunEnd::Completed)),
            Err(DriverError::Cancelled) => Ok(summary(RunEnd::Cancelled)),
            Err(error) => Err(error),
        },
        Err(DriverError::Cancelled) => Ok(summary(RunEnd::Cancelled)),
        Err(DriverError::Timeout { server_cancelled, .. }) => Ok(summary(RunEnd::TimedOut { server_cancelled })),
        // The link itself is gone, so the session breaks and the tab reopens.
        Err(error @ (DriverError::ConnectionLost { .. } | DriverError::Transport(_))) => {
            Err(endpoint.explain(error).await)
        }
        Err(error) => Ok(summary(RunEnd::Failed(error))),
    }
}

/// The nearer of the run's deadline and the statement timeout, as a tokio
/// instant, or none when neither is set.
fn nearer(deadline: Option<Duration>, statement_timeout: Option<Duration>) -> Option<Instant> {
    let now = Instant::now();
    [deadline, statement_timeout]
        .into_iter()
        .flatten()
        .map(|bound| now + bound)
        .min()
}
