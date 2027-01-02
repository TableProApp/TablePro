use std::future::Future;
use std::sync::Arc;

use tablepro_core::value::UndecodableReason;
use tablepro_core::{
    DriverError, ErrorCategory, ReadEmitter, ResultEvent, ResultSink, RowLimit, RunOptions, ServerNotice, UserSql,
    Value, deadline_elapsed,
};
use tablepro_net::http::RequestStage;
use tablepro_sqlite_dialect::{reports_changes, split_statements};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::endpoint::D1Endpoint;
use crate::read::pending;
use crate::read_only;
use crate::value::LargeNumber;

/// Why a run stopped before its statements did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Interrupt {
    Cancelled,
    DeadlineElapsed,
}

pub(crate) struct Stop {
    pub cancel: CancellationToken,
    pub shutdown: CancellationToken,
    pub deadline: Option<Instant>,
}

impl Stop {
    async fn triggered(&self) -> Interrupt {
        tokio::select! {
            biased;
            () = self.cancel.cancelled() => Interrupt::Cancelled,
            () = self.shutdown.cancelled() => Interrupt::Cancelled,
            () = deadline_elapsed(self.deadline) => Interrupt::DeadlineElapsed,
        }
    }

    /// `work`, or the stop that came first. The stop is looked at first,
    /// so an answer that keeps coming cannot hold it off.
    async fn or<T>(&self, work: impl Future<Output = Result<T, DriverError>>) -> Result<T, Halt> {
        tokio::select! {
            biased;
            interrupt = self.triggered() => Err(Halt::Stopped(interrupt)),
            done = work => done.map_err(Halt::from),
        }
    }
}

/// What ended a run before its last statement.
#[derive(Debug)]
pub(crate) enum Halt {
    Stopped(Interrupt),
    /// The server refused a statement.
    Failed(DriverError),
    /// The route failed, so the session is gone.
    Lost(DriverError),
}

impl From<DriverError> for Halt {
    fn from(error: DriverError) -> Self {
        match error.category() {
            ErrorCategory::Network | ErrorCategory::ConnectionLost | ErrorCategory::Tls => Self::Lost(error),
            _ => Self::Failed(error),
        }
    }
}

pub(crate) struct EditorRun {
    pub endpoint: Arc<D1Endpoint>,
    pub read_only: bool,
    pub stop: Stop,
}

impl EditorRun {
    /// Run the text's statements in order, up to the first that fails.
    pub(crate) async fn run(&self, sql: &UserSql, options: &RunOptions, sink: &mut dyn ResultSink) -> Result<(), Halt> {
        let mut emitter = ReadEmitter::new(sink);
        for statement in split_statements(sql.as_str()) {
            let ran = self.run_one(statement, options.row_limit, &mut emitter).await;
            if ran.is_err() {
                // Rows read before an error or a stop still go, in a set
                // that gets no end.
                let _ = emitter.flush().await;
            }
            ran?;
        }
        Ok(())
    }

    async fn run_one(&self, statement: &str, limit: RowLimit, emitter: &mut ReadEmitter<'_>) -> Result<(), Halt> {
        if self.read_only {
            read_only::ensure_read(statement).map_err(Halt::Failed)?;
        }
        let result = self
            .stop
            .or(self
                .endpoint
                .query_one(RequestStage::Statement, statement, &[], LargeNumber::Unmarked))
            .await?;
        let rounded = rounded_notice(&result.columns, &result.rows);
        let mut columns = pending(result.columns);
        if columns.is_empty() {
            let rows_affected = reports_changes(statement).then_some(result.changes);
            emitter.send(ResultEvent::CommandCompleted { rows_affected }).await?;
            return Ok(());
        }
        let keep = usize::try_from(limit.get()).unwrap_or(usize::MAX);
        let total = result.rows.len();
        let past_limit = total > keep;
        let mut rows = result.rows;
        rows.truncate(keep);
        let retained = u64::try_from(rows.len()).unwrap_or(u64::MAX);
        for row in rows {
            if !emitter.is_open() {
                columns.resolve(&row);
                emitter.start(columns.shared()).await?;
            }
            emitter.row(row).await?;
        }
        if !emitter.is_open() {
            emitter.start(columns.shared()).await?;
        }
        if past_limit {
            emitter.flush().await?;
            emitter.send(ResultEvent::RowLimitReached { retained }).await?;
        }
        emitter.finish_with(past_limit).await?;
        if let Some(notice) = rounded {
            emitter.send(ResultEvent::Notice(notice)).await?;
        }
        Ok(())
    }
}

/// Says why a cell of the result can't be read: D1 rounded its number.
fn rounded_notice(columns: &[String], rows: &[Vec<Value>]) -> Option<ServerNotice> {
    let is_rounded =
        |cell: &Value| matches!(cell, Value::Undecodable(why) if why.reason == UndecodableReason::OutOfRange);
    let names: Vec<&str> = columns
        .iter()
        .enumerate()
        .filter(|(index, _)| rows.iter().any(|row| row.get(*index).is_some_and(is_rounded)))
        .map(|(_, name)| name.as_str())
        .collect();
    let first = names.first()?;
    Some(ServerNotice {
        severity: "WARNING".to_owned(),
        message: format!(
            "D1 rounds whole numbers past 9007199254740991, so the ones in {} are not shown. \
             CAST({first} AS TEXT) shows such a number whole.",
            names.join(", ")
        ),
        code: None,
        unit: None,
    })
}

#[cfg(test)]
mod tests {
    use tablepro_core::value::UndecodedValue;

    use super::*;

    #[test]
    fn a_rounded_number_is_explained_and_an_exact_one_is_not() {
        let columns = ["id".to_owned(), "total".to_owned()];
        let rounded = Value::Undecodable(Box::new(UndecodedValue {
            type_name: "INTEGER".to_owned(),
            reason: UndecodableReason::OutOfRange,
        }));

        let notice = rounded_notice(&columns, &[vec![Value::Int(1), rounded]]).expect("a notice");
        assert!(notice.message.contains("the ones in total are"), "{}", notice.message);
        assert!(notice.message.contains("CAST(total AS TEXT)"), "{}", notice.message);
        assert!(rounded_notice(&columns, &[vec![Value::Int(1), Value::Null]]).is_none());
    }
}
