use std::sync::Arc;

use futures_util::TryStreamExt;
use futures_util::future::BoxFuture;
use sqlx::mysql::{MySqlConnection, MySqlStatement};
use sqlx::{AssertSqlSafe, Connection as _, Executor as _, Row as _, SqlSafeStr as _, Statement as _};
use tablepro_core::column::ResultColumn;
use tablepro_core::statement::Statement;
use tablepro_core::{DriverError, ReadEmitter, ResultSink, RowLimit};

use crate::catalog::result_column;
use crate::decode::{decode_row, push_cells};
use crate::encode::{MySqlQuery, bind_all};
use crate::errors::map_error;
use crate::flavour::MySqlFlavour;
use crate::mysql_timestamp_mode::MySqlTimestampMode;
use crate::mysql_wire_format::MySqlWireFormat;

/// What one workspace call does once it holds a connection.
pub(crate) type ReadOp<T> =
    Box<dyn for<'c> FnOnce(&'c mut MySqlConnection, MySqlFlavour) -> BoxFuture<'c, Result<T, DriverError>> + Send>;

pub(crate) fn read_op<T, F>(op: F) -> ReadOp<T>
where
    F: for<'c> FnOnce(&'c mut MySqlConnection, MySqlFlavour) -> BoxFuture<'c, Result<T, DriverError>> + Send + 'static,
{
    Box::new(op)
}

/// A generated statement as a prepared statement, never cached: it is
/// closed on the server as soon as it has run.
pub(crate) fn prepared(statement: &Statement) -> Result<MySqlQuery<'static>, DriverError> {
    bind_all(
        sqlx::query(AssertSqlSafe(statement.sql().to_owned())).persistent(false),
        statement.params(),
    )
}

// At most `limit` rows, a batch at a time, and one more, left undecoded, to learn whether the result was cut short.
// The rest stays unread on the wire and sqlx drains it before the connection's next command.
pub(crate) fn stream_bound_op(statement: Statement, limit: RowLimit, mut sink: Box<dyn ResultSink>) -> ReadOp<()> {
    read_op(move |connection, flavour| {
        Box::pin(async move { stream_bound(connection, flavour, &statement, limit, sink.as_mut()).await })
    })
}

async fn stream_bound(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    statement: &Statement,
    limit: RowLimit,
    sink: &mut dyn ResultSink,
) -> Result<(), DriverError> {
    let query = prepared(statement)?;
    let mut emitter = ReadEmitter::new(sink);
    let mut more = false;
    {
        let mut stream = query.fetch(&mut *connection);
        while let Some(row) = stream.try_next().await.map_err(|error| map_error(&error, flavour))? {
            if emitter.rows() >= limit.get() {
                more = true;
                break;
            }
            if !emitter.is_open() {
                let columns: Arc<[ResultColumn]> = row
                    .columns()
                    .iter()
                    .map(|column| result_column(column, MySqlWireFormat::Binary, MySqlTimestampMode::WorkspaceUtc))
                    .collect();
                emitter.start(columns).await?;
            }
            push_cells(
                &row,
                MySqlWireFormat::Binary,
                MySqlTimestampMode::WorkspaceUtc,
                &mut emitter,
            );
            emitter.end_row().await?;
        }
    }
    if !emitter.is_open() {
        let columns = describe(connection, flavour, statement.sql()).await?;
        emitter.start(columns.into()).await?;
    }
    emitter.finish_with(more).await
}

/// The columns of a statement that returned no rows: the prepare
/// carries them.
pub(crate) async fn describe(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    sql: &str,
) -> Result<Vec<ResultColumn>, DriverError> {
    let prepared = prepare_uncached(connection, sql)
        .await
        .map_err(|error| map_error(&error, flavour))?;
    Ok(prepared
        .columns()
        .iter()
        .map(|column| result_column(column, MySqlWireFormat::Binary, MySqlTimestampMode::WorkspaceUtc))
        .collect())
}

// The cache keys a statement by its text alone and keeps the columns of its first PREPARE, and after a schema change
// the same text has other columns. sqlx can only empty the whole cache, so the catalog's statements go with it and are
// prepared again on their next read.
pub(crate) async fn prepare_uncached(
    connection: &mut MySqlConnection,
    sql: &str,
) -> Result<MySqlStatement, sqlx::Error> {
    let prepared = (&mut *connection)
        .prepare(AssertSqlSafe(sql.to_owned()).into_sql_str())
        .await;
    connection.clear_cached_statements().await?;
    prepared
}

pub(crate) fn count_op(statement: Statement) -> ReadOp<u64> {
    read_op(move |connection, flavour| Box::pin(async move { count(connection, flavour, &statement).await }))
}

pub(crate) async fn count(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    statement: &Statement,
) -> Result<u64, DriverError> {
    let row = prepared(statement)?
        .fetch_optional(&mut *connection)
        .await
        .map_err(|error| map_error(&error, flavour))?
        .ok_or_else(|| DriverError::Protocol("the count returned no row".to_owned()))?;
    let values = decode_row(&row, MySqlWireFormat::Binary, MySqlTimestampMode::WorkspaceUtc);
    let value = values
        .first()
        .ok_or_else(|| DriverError::Protocol("the count returned no column".to_owned()))?;
    value
        .as_exact_u64()
        .ok_or_else(|| DriverError::Protocol(format!("the count returned {value:?}")))
}
