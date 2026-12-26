//! The rows of one read, into the sink or held.

use tablepro_core::statement::Statement;
use tablepro_core::{DriverError, QueryResult, ReadEmitter, ReadStatement, ResultSink, RowLimit, StreamSummary, Value};
use tablepro_sqlite_dialect::{PendingColumns, declared_result_type, split_statements};

use crate::check::{Require, check};
use crate::cursor_reader::CursorEntry;
use crate::encode::query;
use crate::hrana::{Batch, Step, Stmt, WireColumn};
use crate::stream::HranaStream;

pub(crate) fn pending(columns: Vec<WireColumn>) -> PendingColumns {
    PendingColumns::new(columns.into_iter().map(|column| {
        let declared = column.decltype.as_deref().and_then(declared_result_type);
        (column.name.unwrap_or_default(), declared)
    }))
}

/// A read the app built, kept to `limit` rows.
pub(crate) async fn collect(
    stream: &mut HranaStream,
    statement: &Statement,
    limit: RowLimit,
) -> Result<QueryResult, DriverError> {
    let mut columns = PendingColumns::default();
    let mut rows = Vec::new();
    let mut truncated = false;
    let batch = Batch {
        steps: vec![Step::new(query(statement)?)],
    };
    let mut cursor = stream.cursor(&batch).await?;
    while let Some(entry) = cursor.entry().await? {
        match entry {
            CursorEntry::StepBegin { columns: begun, .. } => columns = pending(begun),
            CursorEntry::Row(_) if u64::try_from(rows.len()).is_ok_and(|kept| kept >= limit.get()) => {
                truncated = true;
                break;
            }
            CursorEntry::Row(row) => rows.push(row),
            CursorEntry::StepEnd { .. } => {}
            CursorEntry::StepError { error, .. } => return Err(error),
        }
    }
    if let Some(first) = rows.first() {
        columns.resolve(first);
    }
    Ok(QueryResult::new(columns.finish(), rows).truncated(truncated))
}

/// The single number a count returned.
pub(crate) async fn count(stream: &mut HranaStream, statement: &Statement) -> Result<u64, DriverError> {
    let limit = RowLimit::new(1).unwrap_or(RowLimit::EDITOR_DEFAULT);
    let result = collect(stream, statement, limit).await?;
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

/// A generated read kept to `limit` rows, whose cut the sink reads from
/// the finish (`Connection::stream_bound`).
pub(crate) async fn stream_bound(
    stream: &mut HranaStream,
    statement: &Statement,
    limit: RowLimit,
    sink: &mut dyn ResultSink,
) -> Result<(), DriverError> {
    emit(stream, query(statement)?, Some(limit), sink).await.map(|_| ())
}

/// Every row of a read. SQL a user wrote runs only once the server says
/// it writes nothing.
pub(crate) async fn stream_read(
    stream: &mut HranaStream,
    read: &ReadStatement,
    sink: &mut dyn ResultSink,
) -> Result<StreamSummary, DriverError> {
    let stmt = match read {
        ReadStatement::Generated(statement) => query(statement)?,
        ReadStatement::User(sql) => {
            // The server describes only the first statement, and passes
            // over one that is empty where a cursor would not.
            let statements = split_statements(sql.as_str());
            let [statement] = statements[..] else {
                return Err(DriverError::Protocol(format!(
                    "a read runs one statement, not {}",
                    statements.len()
                )));
            };
            check(stream, statement, Require::ReadOnly).await?;
            Stmt::query(statement)
        }
    };
    emit(stream, stmt, None, sink).await.map(StreamSummary::new)
}

async fn emit(
    stream: &mut HranaStream,
    stmt: Stmt,
    limit: Option<RowLimit>,
    sink: &mut dyn ResultSink,
) -> Result<u64, DriverError> {
    let batch = Batch {
        steps: vec![Step::new(stmt)],
    };
    let mut cursor = stream.cursor(&batch).await?;
    let mut emitter = ReadEmitter::new(sink);
    let mut columns = PendingColumns::default();
    let mut more = false;
    while let Some(entry) = cursor.entry().await? {
        match entry {
            CursorEntry::StepBegin { columns: begun, .. } => columns = pending(begun),
            CursorEntry::Row(_) if limit.is_some_and(|limit| emitter.rows() >= limit.get()) => {
                more = true;
                break;
            }
            CursorEntry::Row(row) => {
                if !emitter.is_open() {
                    columns.resolve(&row);
                    emitter.start(columns.shared()).await?;
                }
                emitter.row(row).await?;
            }
            CursorEntry::StepEnd { .. } => {}
            CursorEntry::StepError { error, .. } => return Err(error),
        }
    }
    if !emitter.is_open() && !columns.is_empty() {
        emitter.start(columns.shared()).await?;
    }
    if emitter.is_open() {
        emitter.finish_with(more).await?;
    }
    Ok(emitter.rows())
}
