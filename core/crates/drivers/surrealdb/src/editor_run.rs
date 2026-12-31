//! One run of an editor tab's SurrealQL.
//!
//! SurrealDB answers a whole script in one RPC, one entry per statement,
//! so the driver sends the text as it was typed and lays out each entry as
//! a result set. The run keeps at most the row limit per set.

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tablepro_core::sql_syntax::StatementAccess;
use tablepro_core::{
    DriverError, QueryResult, ReadOnlyRefusal, ResultSink, RunEnd, RunOptions, RunSummary, TransactionState, UserSql,
    deadline_elapsed, send_query_result,
};
use tablepro_net::http::RequestStage;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::endpoint::SurrealEndpoint;
use crate::errors::{is_statement_failure, statement_error};
use crate::rows::flatten;
use crate::scope::Scope;

pub(crate) struct EditorRun {
    pub(crate) endpoint: Arc<SurrealEndpoint>,
    pub(crate) scope: Scope,
    pub(crate) read_only: bool,
    pub(crate) statement_timeout: Option<Duration>,
    pub(crate) shutdown: CancellationToken,
}

impl EditorRun {
    /// The run's outcome, and whether the session is still usable. An `Err`
    /// is the session itself failing; a statement the server refused ends
    /// `Failed`.
    pub(crate) async fn run(
        self,
        sql: UserSql,
        options: RunOptions,
        mut sink: Box<dyn ResultSink>,
    ) -> (Result<RunSummary, DriverError>, bool) {
        let started = Instant::now();
        // ClientGuard: SurrealDB over HTTP has no read-only session, so a
        // script that writes is refused before it is sent. `script_access`
        // is a core addition this driver depends on.
        if self.read_only && tablepro_core::sql_syntax::surreal::script_access(sql.as_str()) != StatementAccess::Read {
            let end = RunEnd::Failed(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard));
            return (Ok(summary(started, end)), true);
        }
        let deadline = options
            .deadline
            .map(|bound| started + bound)
            .or_else(|| self.statement_timeout.map(|bound| Instant::now() + bound));
        #[expect(
            clippy::disallowed_types,
            reason = "empty bindings object; the query takes no parameters"
        )]
        let sending = self
            .endpoint
            .client()
            .query(RequestStage::Statement, &self.scope, sql.as_str(), json!({}));
        let results = tokio::select! {
            biased;
            outcome = sending => outcome,
            () = options.cancel.cancelled() => return (Ok(summary(started, RunEnd::Cancelled)), true),
            () = self.shutdown.cancelled() => return (Ok(summary(started, RunEnd::Cancelled)), true),
            () = deadline_elapsed(deadline) => {
                return (Ok(summary(started, RunEnd::TimedOut { server_cancelled: false })), true);
            }
        };
        let results = match results {
            Ok(results) => results,
            Err(error) if is_statement_failure(&error) => return (Ok(summary(started, RunEnd::Failed(error))), true),
            Err(error) => return (Err(error), false),
        };
        for result in results {
            if result.is_failure() {
                return (Ok(summary(started, RunEnd::Failed(statement_error(&result)))), true);
            }
            let (columns, mut rows) = flatten(result.result);
            let keep = usize::try_from(options.row_limit.get()).unwrap_or(usize::MAX);
            let truncated = rows.len() > keep;
            rows.truncate(keep);
            if let Err(error) =
                send_query_result(QueryResult::new(columns, rows).truncated(truncated), sink.as_mut()).await
            {
                return match error {
                    DriverError::Cancelled => (Ok(summary(started, RunEnd::Cancelled)), true),
                    other => (Err(other), false),
                };
            }
        }
        (Ok(summary(started, RunEnd::Completed)), true)
    }
}

fn summary(started: Instant, end: RunEnd) -> RunSummary {
    RunSummary {
        elapsed: started.elapsed(),
        end,
        // SurrealDB over HTTP holds no transaction between requests.
        transaction_state: TransactionState::Idle,
    }
}
