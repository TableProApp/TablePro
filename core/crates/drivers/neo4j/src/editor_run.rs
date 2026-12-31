use std::sync::atomic::AtomicBool;
use std::time::Duration;

use neo4rs::Graph;
use tablepro_core::{DriverError, ResultSink, RunOptions, RunSummary, UnsupportedFeature, UserSql};
use tokio_util::sync::CancellationToken;

/// Run the tab's Cypher and stream each result set into the sink.
///
/// The shape, once the Cypher grammar lands:
///
/// - Split the text into statements with `sql_syntax::cypher`, run one per
///   round trip (`ScriptExecution::SingleStatement`), stop at the first
///   failure.
/// - Refuse a write before it is sent when the session is read-only, from
///   the same classifier the catalog uses.
/// - `BEGIN` / `COMMIT` / `ROLLBACK` move the Bolt transaction; track it in
///   `in_transaction` so the tab's banner is right and a stop is held back
///   over a commit.
/// - For each record stream: `ResultSetStarted` with the keys, `Rows` in
///   batches, each accepted before the next is read, `RowLimitReached` once
///   the run's limit cuts the set, then `ResultSetFinished`. A statement
///   with no records sends `CommandCompleted` with the counters Neo4j
///   reports.
/// - A dropped caller or `shutdown` ends the run; a stop reaches the server
///   over Bolt RESET.
#[expect(
    clippy::too_many_arguments,
    reason = "mirrors the other drivers' run signature; wired once the Cypher grammar lands"
)]
pub(crate) async fn run(
    _graph: &Graph,
    _database: Option<&str>,
    _read_only: bool,
    _statement_timeout: Option<Duration>,
    _shutdown: &CancellationToken,
    _in_transaction: &AtomicBool,
    _sql: UserSql,
    _options: RunOptions,
    _sink: Box<dyn ResultSink>,
) -> Result<RunSummary, DriverError> {
    // Blocked on the Cypher grammar; see the crate doc.
    Err(DriverError::Unsupported {
        feature: UnsupportedFeature::Tables,
    })
}
