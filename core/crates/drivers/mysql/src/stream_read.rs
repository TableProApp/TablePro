use std::sync::Arc;

use futures_util::TryStreamExt;
use sqlx::mysql::{MySqlConnection, MySqlDatabaseError};
use sqlx::{AssertSqlSafe, Either, Executor as _, Row as _, Statement as _};
use tablepro_core::app_sql::one_statement;
use tablepro_core::column::ResultColumn;
use tablepro_core::sql_syntax::{SqlGrammar, StatementAccess, statement_access};
use tablepro_core::{DriverError, ReadEmitter, ReadOnlyRefusal, ReadStatement, ResultSink, StreamSummary};

use crate::catalog::result_column;
use crate::decode::push_cells;
use crate::errors::map_error;
use crate::flavour::MySqlFlavour;
use crate::mysql_timestamp_mode::MySqlTimestampMode;
use crate::mysql_wire_format::MySqlWireFormat;
use crate::workspace_call::{describe, prepare_uncached, prepared, starrocks_text_sql};

/// Every row of a read, into the sink, inside a read-only transaction.
/// The connection has no statement timeout: an export can take minutes,
/// and the caller's deadline and cancel still stop it.
pub(crate) async fn stream(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    read: &ReadStatement,
    sink: &mut dyn ResultSink,
) -> Result<StreamSummary, DriverError> {
    let declared = match read {
        // StarRocks can't prepare reliably, so it never prepares to learn an empty result's columns;
        // the grid falls back to the table's own columns.
        ReadStatement::User(sql) => {
            // MySQL and MariaDB learn an empty result's columns by preparing, which refuses several statements
            // itself; StarRocks does not prepare, so it checks the count here instead.
            match flavour.is_starrocks() {
                true => {
                    refuse_several(sql.as_str(), flavour.grammar())?;
                    refuse_writes(sql.as_str(), flavour.grammar())?;
                    Vec::new()
                }
                false => {
                    refuse_writes(sql.as_str(), flavour.grammar())?;
                    prepare_as_one(connection, flavour, sql.as_str()).await?
                }
            }
        }
        ReadStatement::Generated(_) => Vec::new(),
    };
    // StarRocks rejects the READ ONLY modifier and gives no read snapshot over a stream; refuse_writes still guards writes.
    let snapshot = !flavour.is_starrocks();
    if snapshot {
        connection
            .execute("START TRANSACTION READ ONLY")
            .await
            .map_err(|error| map_error(&error, flavour))?;
    }
    let mut emitter = ReadEmitter::new(sink);
    let streamed = match read {
        ReadStatement::Generated(statement) if flavour.is_starrocks() => {
            let results = connection.fetch_many(sqlx::raw_sql(AssertSqlSafe(starrocks_text_sql(statement)?)));
            match (results_of(&mut emitter, results, flavour).await, emitter.is_open()) {
                (Ok(()), false) => {
                    emitter.start(Vec::new().into()).await?;
                    emitter.finish().await
                }
                (Ok(()), true) => emitter.finish().await,
                (Err(error), _) => Err(error),
            }
        }
        ReadStatement::Generated(statement) => {
            let query = prepared(statement)?;
            let streamed = rows_of(
                &mut emitter,
                query.fetch(&mut *connection),
                flavour,
                MySqlWireFormat::Binary,
            )
            .await;
            match (streamed, emitter.is_open()) {
                (Ok(()), false) => {
                    let columns = describe(connection, flavour, statement.sql()).await?;
                    emitter.start(columns.into()).await?;
                    emitter.finish().await
                }
                (Ok(()), true) => emitter.finish().await,
                (Err(error), _) => Err(error),
            }
        }
        ReadStatement::User(sql) => {
            let results = connection.fetch_many(sqlx::raw_sql(AssertSqlSafe(sql.as_str().to_owned())));
            match results_of(&mut emitter, results, flavour).await {
                // sqlx gives an empty set as its OK alone, so its columns come from the prepare.
                Ok(()) if emitter.rows() == 0 && !declared.is_empty() => {
                    emitter.start(declared.into()).await?;
                    emitter.finish().await
                }
                streamed => streamed,
            }
        }
    };
    let committed = match snapshot {
        true => connection
            .execute("COMMIT")
            .await
            .map(|_| ())
            .map_err(|error| map_error(&error, flavour)),
        false => Ok(()),
    };
    streamed?;
    committed?;
    Ok(StreamSummary::new(emitter.rows()))
}

/// User SQL that does anything but read is refused: a write fails in the
/// read-only transaction anyway, but a COMMIT or DDL would end it first,
/// and the server runs what a `/*! */` comment holds.
pub(crate) fn refuse_writes(sql: &str, grammar: SqlGrammar) -> Result<(), DriverError> {
    match statement_access(sql, grammar) {
        StatementAccess::Read => Ok(()),
        StatementAccess::Write | StatementAccess::Destructive => {
            Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard))
        }
    }
}

/// A read is one statement. StarRocks does not prepare, so the count is
/// checked here.
fn refuse_several(sql: &str, grammar: SqlGrammar) -> Result<(), DriverError> {
    match one_statement(sql, grammar) {
        Ok(()) => Ok(()),
        Err(_) => Err(DriverError::server("a read runs as a single statement")),
    }
}

/// MySQL's ER_UNSUPPORTED_PS: the statement parsed, as one, but the
/// prepared-statement protocol does not run its kind.
const UNSUPPORTED_IN_PREPARE: u16 = 1295;

// The text protocol runs every statement a text holds; a prepare fails one the server reads as several, whatever the client's lexer made of it.
async fn prepare_as_one(
    connection: &mut MySqlConnection,
    flavour: MySqlFlavour,
    sql: &str,
) -> Result<Vec<ResultColumn>, DriverError> {
    match prepare_uncached(connection, sql).await {
        Ok(statement) => Ok(statement
            .columns()
            .iter()
            .map(|column| result_column(column, MySqlWireFormat::Text, MySqlTimestampMode::WorkspaceUtc))
            .collect()),
        Err(sqlx::Error::Database(error))
            if error
                .try_downcast_ref::<MySqlDatabaseError>()
                .is_some_and(|mysql| mysql.number() == UNSUPPORTED_IN_PREPARE) =>
        {
            Ok(Vec::new())
        }
        Err(error) => Err(map_error(&error, flavour)),
    }
}

async fn rows_of<S>(
    emitter: &mut ReadEmitter<'_>,
    rows: S,
    flavour: MySqlFlavour,
    format: MySqlWireFormat,
) -> Result<(), DriverError>
where
    S: futures_util::Stream<Item = Result<sqlx::mysql::MySqlRow, sqlx::Error>>,
{
    let mut rows = std::pin::pin!(rows);
    while let Some(row) = rows.try_next().await.map_err(|error| map_error(&error, flavour))? {
        row_of(emitter, &row, format).await?;
    }
    Ok(())
}

async fn results_of<S>(emitter: &mut ReadEmitter<'_>, results: S, flavour: MySqlFlavour) -> Result<(), DriverError>
where
    S: futures_util::Stream<Item = Result<Either<sqlx::mysql::MySqlQueryResult, sqlx::mysql::MySqlRow>, sqlx::Error>>,
{
    let mut results = std::pin::pin!(results);
    while let Some(item) = results.try_next().await.map_err(|error| map_error(&error, flavour))? {
        match item {
            Either::Right(row) => row_of(emitter, &row, MySqlWireFormat::Text).await?,
            Either::Left(_) if emitter.is_open() => emitter.finish().await?,
            Either::Left(_) => {}
        }
    }
    Ok(())
}

async fn row_of(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_sql_that_would_end_the_read_only_transaction_is_refused() {
        assert!(
            refuse_writes(
                "SELECT 1; (SELECT 2); with x AS (SELECT 1) SELECT * FROM x; SHOW TABLES",
                SqlGrammar::MySql
            )
            .is_ok()
        );
        for sql in [
            "COMMIT; DELETE FROM t",
            "SELECT 1; ROLLBACK",
            "CALL p()",
            "BEGIN",
            "CREATE TABLE t (a int)",
            "SELECT 1 /*! ; COMMIT; DELETE FROM t */",
            "SELECT * FROM t INTO OUTFILE '/tmp/t.csv'",
        ] {
            assert_eq!(
                refuse_writes(sql, SqlGrammar::MySql),
                Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard)),
                "{sql}"
            );
        }
    }

    #[test]
    fn a_hash_opens_no_comment_on_starrocks() {
        let hidden = "SELECT 1 #; DELETE FROM t";
        assert!(refuse_writes(hidden, SqlGrammar::MySql).is_ok());
        assert_eq!(
            refuse_writes(hidden, SqlGrammar::StarRocks),
            Err(DriverError::ReadOnly(ReadOnlyRefusal::ClientGuard))
        );
    }

    #[test]
    fn a_bang_comment_does_not_run_on_starrocks() {
        let sealed = "SELECT 1 /*! ; COMMIT; DELETE FROM t */";
        assert!(refuse_writes(sealed, SqlGrammar::StarRocks).is_ok());
    }

    #[test]
    fn a_user_read_runs_as_a_single_statement() {
        for grammar in [SqlGrammar::MySql, SqlGrammar::StarRocks] {
            assert!(
                matches!(
                    refuse_several("SELECT 1; SELECT 2", grammar),
                    Err(DriverError::Server(_))
                ),
                "{grammar:?}"
            );
            assert!(refuse_several("SELECT 1", grammar).is_ok(), "{grammar:?}");
        }
        // StarRocks reads -- as a comment with no blank after it, so -- ; adds no statement.
        assert!(refuse_several("SELECT 1 --; SELECT 2", SqlGrammar::StarRocks).is_ok());
    }
}
