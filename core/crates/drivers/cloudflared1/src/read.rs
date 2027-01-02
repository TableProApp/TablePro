//! The rows of one read, into the sink or held. D1 sends a whole result
//! set in one answer, so the row limit and the cut are worked out from
//! what arrived rather than by stopping the server.

use tablepro_core::statement::Statement;
use tablepro_core::{DriverError, QueryResult, ReadEmitter, ReadStatement, ResultSink, RowLimit, StreamSummary, Value};
use tablepro_net::http::RequestStage;
use tablepro_sqlite_dialect::{PendingColumns, split_statements};

use crate::endpoint::{D1Endpoint, D1Statement};
use crate::read_only;
use crate::value::{LargeNumber, encode_params};

pub(crate) fn pending(columns: Vec<String>) -> PendingColumns {
    // `/raw` names no declared type, so the columns resolve from the first
    // row's values.
    PendingColumns::new(columns.into_iter().map(|name| (name, None)))
}

fn keep_count(limit: RowLimit) -> usize {
    usize::try_from(limit.get()).unwrap_or(usize::MAX)
}

/// A read the app built, kept to `limit` rows.
pub(crate) async fn collect(
    endpoint: &D1Endpoint,
    statement: &Statement,
    limit: RowLimit,
) -> Result<QueryResult, DriverError> {
    let result = endpoint
        .query_one(
            RequestStage::Statement,
            statement.sql(),
            &encode_params(statement)?,
            LargeNumber::Marked,
        )
        .await?;
    let mut columns = pending(result.columns);
    let mut rows = result.rows;
    let keep = keep_count(limit);
    let truncated = rows.len() > keep;
    rows.truncate(keep);
    if let Some(first) = rows.first() {
        columns.resolve(first);
    }
    Ok(QueryResult::new(columns.finish(), rows).truncated(truncated))
}

/// The single number a count returned.
pub(crate) async fn count(endpoint: &D1Endpoint, statement: &Statement) -> Result<u64, DriverError> {
    let limit = RowLimit::new(1).unwrap_or(RowLimit::EDITOR_DEFAULT);
    let result = collect(endpoint, statement, limit).await?;
    count_of(result.cell(0, 0))
}

pub(crate) fn count_of(value: Option<&Value>) -> Result<u64, DriverError> {
    match value {
        Some(Value::Int(count)) => {
            u64::try_from(*count).map_err(|_| DriverError::Protocol(format!("a row count of {count}")))
        }
        other => Err(DriverError::Protocol(format!("a row count read as {other:?}"))),
    }
}

/// A generated read kept to `limit` rows (`Connection::stream_bound`).
pub(crate) async fn stream_bound(
    endpoint: &D1Endpoint,
    statement: &Statement,
    limit: RowLimit,
    sink: &mut dyn ResultSink,
) -> Result<(), DriverError> {
    let result = endpoint
        .query_one(
            RequestStage::Statement,
            statement.sql(),
            &encode_params(statement)?,
            LargeNumber::Marked,
        )
        .await?;
    emit(result, Some(limit), sink).await.map(|_| ())
}

/// Every row of a read. SQL a user wrote runs only once the driver calls
/// it a read.
pub(crate) async fn stream_read(
    endpoint: &D1Endpoint,
    read: &ReadStatement,
    sink: &mut dyn ResultSink,
) -> Result<StreamSummary, DriverError> {
    let (sql, args, large) = match read {
        ReadStatement::Generated(statement) => (
            statement.sql().to_owned(),
            encode_params(statement)?,
            LargeNumber::Marked,
        ),
        ReadStatement::User(sql) => {
            let statements = split_statements(sql.as_str());
            let [statement] = statements[..] else {
                return Err(DriverError::Protocol(format!(
                    "a read runs one statement, not {}",
                    statements.len()
                )));
            };
            read_only::ensure_read(statement)?;
            (statement.to_owned(), Vec::new(), LargeNumber::Unmarked)
        }
    };
    let result = endpoint.query_one(RequestStage::Statement, &sql, &args, large).await?;
    emit(result, None, sink).await.map(StreamSummary::new)
}

async fn emit(result: D1Statement, limit: Option<RowLimit>, sink: &mut dyn ResultSink) -> Result<u64, DriverError> {
    let mut columns = pending(result.columns);
    let mut emitter = ReadEmitter::new(sink);
    let total = result.rows.len();
    let keep = limit.map_or(total, keep_count);
    let more = total > keep;
    let mut rows = result.rows;
    rows.truncate(keep);
    for row in rows {
        if !emitter.is_open() {
            columns.resolve(&row);
            emitter.start(columns.shared()).await?;
        }
        emitter.row(row).await?;
    }
    if !emitter.is_open() && !columns.is_empty() {
        emitter.start(columns.shared()).await?;
    }
    if emitter.is_open() {
        emitter.finish_with(more).await?;
    }
    Ok(emitter.rows())
}
