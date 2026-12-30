//! An export: every row of a read, with no row limit, into a sink.
//!
//! SurrealDB holds one reply in memory, so a read is held whole and sent
//! in one result set, the document-engine exception the contract allows.

use std::sync::Arc;

use tablepro_core::{DriverError, QueryResult, ReadStatement, ResultSink, StreamSummary, send_query_result};
use tablepro_net::http::RequestStage;

use crate::endpoint::SurrealEndpoint;
use crate::execute::{run_sql, run_statement};
use crate::rows::flatten;
use crate::scope::Scope;

pub(crate) async fn run(
    endpoint: Arc<SurrealEndpoint>,
    scope: Scope,
    read: &ReadStatement,
    sink: &mut dyn ResultSink,
) -> Result<StreamSummary, DriverError> {
    let result = match read {
        ReadStatement::Generated(statement) => {
            run_statement(&endpoint, &scope, statement, RequestStage::Statement).await?
        }
        ReadStatement::User(sql) => run_sql(&endpoint, &scope, sql.as_str(), RequestStage::Statement).await?,
    };
    let (columns, rows) = flatten(result);
    let total = rows.len() as u64;
    send_query_result(QueryResult::new(columns, rows), sink).await?;
    Ok(StreamSummary::new(total))
}
