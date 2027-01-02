use std::sync::Arc;

use futures_util::TryStreamExt;
use futures_util::future::BoxFuture;
use sqlx::Either;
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

/// The SQL of a StarRocks statement for the text protocol. Every StarRocks builder inlines its values,
/// so a bound parameter here is a bug: fail loudly rather than drop it and read or write the wrong rows.
pub(crate) fn starrocks_text_sql(statement: &Statement) -> Result<String, DriverError> {
    match statement.params().is_empty() {
        true => Ok(statement.sql().to_owned()),
        false => Err(DriverError::Protocol(format!(
            "a StarRocks statement reached the text protocol with {} bound parameter(s); it must be built inlined",
            statement.params().len()
        ))),
    }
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
    let format = wire_format(flavour);
    let mut emitter = ReadEmitter::new(sink);
    let mut more = false;
    if flavour.is_starrocks() {
        // StarRocks loses about one fresh prepared statement in five per execution (allin1 4.2.1, a single
        // connection; no claim about other versions), so it runs over the text protocol. fetch_many mixes
        // the result ack with the rows; the statement is built inlined, so there is nothing to bind.
        let results = connection.fetch_many(sqlx::raw_sql(AssertSqlSafe(starrocks_text_sql(statement)?)));
        let mut results = std::pin::pin!(results);
        while let Some(item) = results.try_next().await.map_err(|error| map_error(&error, flavour))? {
            let Either::Right(row) = item else { continue };
            if emitter.rows() >= limit.get() {
                more = true;
                break;
            }
            emit_row(&mut emitter, &row, format).await?;
        }
    } else {
        let query = prepared(statement)?;
        let mut stream = query.fetch(&mut *connection);
        while let Some(row) = stream.try_next().await.map_err(|error| map_error(&error, flavour))? {
            if emitter.rows() >= limit.get() {
                more = true;
                break;
            }
            emit_row(&mut emitter, &row, format).await?;
        }
    }
    if !emitter.is_open() {
        // StarRocks can't name an empty result's columns without a prepare, so the grid falls back to the
        // table's own columns; every other engine reads them from the prepare.
        let columns = match flavour.is_starrocks() {
            true => Vec::new(),
            false => describe(connection, flavour, statement.sql()).await?,
        };
        emitter.start(columns.into()).await?;
    }
    emitter.finish_with(more).await
}

/// How the driver decodes a row: StarRocks reads over the text protocol, every other flavour over the
/// binary protocol of a prepared statement.
pub(crate) fn wire_format(flavour: MySqlFlavour) -> MySqlWireFormat {
    match flavour.is_starrocks() {
        true => MySqlWireFormat::Text,
        false => MySqlWireFormat::Binary,
    }
}

async fn emit_row(
    emitter: &mut ReadEmitter<'_>,
    row: &sqlx::mysql::MySqlRow,
    format: MySqlWireFormat,
) -> Result<(), DriverError> {
    if !emitter.is_open() {
        let columns: Arc<[ResultColumn]> = row
            .columns()
            .iter()
            .map(|column| result_column(column, format, MySqlTimestampMode::WorkspaceUtc))
            .collect();
        emitter.start(columns).await?;
    }
    push_cells(row, format, MySqlTimestampMode::WorkspaceUtc, emitter);
    emitter.end_row().await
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
    let row = match flavour.is_starrocks() {
        true => {
            connection
                .fetch_optional(sqlx::raw_sql(AssertSqlSafe(starrocks_text_sql(statement)?)))
                .await
        }
        false => prepared(statement)?.fetch_optional(&mut *connection).await,
    }
    .map_err(|error| map_error(&error, flavour))?
    .ok_or_else(|| DriverError::Protocol("the count returned no row".to_owned()))?;
    let values = decode_row(&row, wire_format(flavour), MySqlTimestampMode::WorkspaceUtc);
    let value = values
        .first()
        .ok_or_else(|| DriverError::Protocol("the count returned no column".to_owned()))?;
    value
        .as_exact_u64()
        .ok_or_else(|| DriverError::Protocol(format!("the count returned {value:?}")))
}
