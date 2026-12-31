use std::time::Duration;

use tablepro_core::sql_syntax::script::{LexicalSettings, ScriptPlan};
use tablepro_core::sql_syntax::{SqlGrammar, StatementAccess, statement_access};
use tablepro_core::{
    DriverError, ReadOnlyRefusal, ResultSink, RunEnd, RunOptions, StopReason, StopRequest, UserSql, deadline_elapsed,
    send_query_result,
};
use tablepro_net::http::RequestStage;
use tokio::time::Instant;

use crate::connection::query_result;
use crate::endpoint::SnowflakeEndpoint;

const GRAMMAR: SqlGrammar = SqlGrammar::PostgreSql;

/// Run the editor's text as one statement. A script of several
/// statements is a follow-up: the first pass runs one and refuses more.
pub(crate) async fn run(
    endpoint: &SnowflakeEndpoint,
    read_only: bool,
    statement_timeout: Option<Duration>,
    sql: &UserSql,
    options: &RunOptions,
    sink: &mut dyn ResultSink,
) -> RunEnd {
    if read_only && !reads_only(sql.as_str()) {
        return RunEnd::Failed(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard));
    }
    let deadline = options
        .deadline
        .or(statement_timeout)
        .map(|limit| Instant::now() + limit);
    let request = StopRequest::new();
    let watcher = {
        let request = request.clone();
        let cancel = options.cancel.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = cancel.cancelled() => request.request(StopReason::Cancelled),
                () = deadline_elapsed(deadline) => request.request(StopReason::DeadlineElapsed),
            }
        })
    };
    let body = endpoint.request(sql.as_str(), deadline);
    let outcome = endpoint
        .run(
            RequestStage::Statement,
            &body,
            Some(options.row_limit.get() + 1),
            &request,
        )
        .await;
    watcher.abort();
    match outcome {
        Ok(result) => {
            // A sink that is gone stops the sending; the statement itself
            // already ran.
            let _ = send_query_result(query_result(result, Some(options.row_limit)), sink).await;
            RunEnd::Completed
        }
        Err(DriverError::Cancelled) => RunEnd::Cancelled,
        Err(DriverError::Timeout { server_cancelled, .. }) => RunEnd::TimedOut { server_cancelled },
        Err(error) => RunEnd::Failed(error),
    }
}

/// Snowflake has no read-only session, so a read-only connection's editor
/// refuses anything but a single plain read.
fn reads_only(sql: &str) -> bool {
    let plan = ScriptPlan::build(sql, GRAMMAR, LexicalSettings::default_for(GRAMMAR));
    plan.batches().len() <= 1 && statement_access(sql, GRAMMAR) == StatementAccess::Read
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_reads_pass_the_guard() {
        for read in ["SELECT 1", "WITH c AS (SELECT 1 AS a) SELECT a FROM c"] {
            assert!(reads_only(read), "{read}");
        }
        for write in [
            "DELETE FROM t",
            "DROP TABLE t",
            "UPDATE t SET a = 1",
            "SELECT 1; DELETE FROM t",
        ] {
            assert!(!reads_only(write), "{write}");
        }
    }
}
