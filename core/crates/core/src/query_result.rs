use std::sync::Arc;

use async_trait::async_trait;

use crate::column::ResultColumn;
use crate::error::DriverError;
use crate::result_batch::ResultBatch;
use crate::result_event::{ResultEvent, Truncation};
use crate::result_sink::{ResultSink, SinkFlow};
use crate::value::Value;

/// What a query returned.
///
/// The columns are shared rather than cloned: every cell renderer and
/// every exporter reads the same slice, and a wide result is copied
/// once however many views look at it.
#[derive(Debug, Clone)]
pub struct QueryResult {
    pub columns: Arc<[ResultColumn]>,
    pub rows: Vec<Vec<Value>>,
    /// The driver stopped at the row limit, so the user is looking at
    /// a prefix and the status line has to say so.
    pub truncated: bool,
}

impl QueryResult {
    pub fn new(columns: impl Into<Arc<[ResultColumn]>>, rows: Vec<Vec<Value>>) -> Self {
        Self {
            columns: columns.into(),
            rows,
            truncated: false,
        }
    }

    pub fn empty() -> Self {
        Self {
            columns: Arc::from([]),
            rows: Vec::new(),
            truncated: false,
        }
    }

    pub fn truncated(mut self, truncated: bool) -> Self {
        self.truncated = truncated;
        self
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The value at a position, or `None` past the end. Ragged rows
    /// are a driver bug, so this reports rather than panicking.
    pub fn cell(&self, row: usize, column: usize) -> Option<&Value> {
        self.rows.get(row)?.get(column)
    }
}

/// The rows of a read's first result set, held whole: what
/// `Connection::query_bound` returns.
#[derive(Debug)]
pub struct QueryResultSink {
    result: QueryResult,
    sets: usize,
}

impl Default for QueryResultSink {
    fn default() -> Self {
        Self {
            result: QueryResult::empty(),
            sets: 0,
        }
    }
}

impl QueryResultSink {
    pub fn into_result(self) -> QueryResult {
        self.result
    }
}

#[async_trait]
impl ResultSink for QueryResultSink {
    async fn accept(&mut self, event: ResultEvent) -> SinkFlow {
        match event {
            ResultEvent::ResultSetStarted { columns } => {
                self.sets += 1;
                if self.sets == 1 {
                    self.result.columns = columns;
                }
            }
            ResultEvent::ColumnsResolved { set_index: 0, columns } => self.result.columns = columns,
            ResultEvent::Rows(batch) if self.sets == 1 => self.result.rows.extend(batch.into_rows()),
            ResultEvent::ResultSetFinished { truncation, .. } if self.sets == 1 => {
                self.result.truncated = truncation != Truncation::Complete;
            }
            _ => {}
        }
        SinkFlow::Continue
    }
}

/// A read a driver holds whole, sent as `stream_bound` sends one: the
/// engines whose client decodes a page before handing it over.
pub async fn send_query_result(result: QueryResult, sink: &mut dyn ResultSink) -> Result<(), DriverError> {
    let QueryResult {
        columns,
        rows,
        truncated,
    } = result;
    let width = columns.len();
    send(sink, ResultEvent::ResultSetStarted { columns }).await?;
    let mut batch = ResultBatch::new(width);
    let mut retained = 0_u64;
    for row in rows {
        retained += 1;
        if batch.push_row(row) {
            send(sink, ResultEvent::Rows(batch.take())).await?;
        }
    }
    if !batch.is_empty() {
        send(sink, ResultEvent::Rows(batch)).await?;
    }
    send(
        sink,
        ResultEvent::ResultSetFinished {
            retained,
            total_rows: (!truncated).then_some(retained),
            truncation: match truncated {
                true => Truncation::ReadPastLimit,
                false => Truncation::Complete,
            },
        },
    )
    .await
}

async fn send(sink: &mut dyn ResultSink, event: ResultEvent) -> Result<(), DriverError> {
    match sink.accept(event).await {
        SinkFlow::Continue => Ok(()),
        SinkFlow::ConsumerGone => Err(DriverError::Cancelled),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::column::{ColumnKind, ColumnType, IntegerKind, IntegerWidth, ReadForm};

    fn columns() -> Vec<ResultColumn> {
        vec![ResultColumn::new(
            "id",
            ColumnType {
                name: "integer".to_owned(),
                kind: ColumnKind::Integer(IntegerKind {
                    width: IntegerWidth::W32,
                    signed: true,
                }),
                catalog: None,
                dynamic_storage: false,
                read_form: ReadForm::Native,
            },
        )]
    }

    #[test]
    fn a_result_reports_its_shape() {
        let result = QueryResult::new(columns(), vec![vec![Value::Int(1)], vec![Value::Int(2)]]);

        assert_eq!(result.row_count(), 2);
        assert_eq!(result.columns.len(), 1);
        assert_eq!(result.cell(1, 0), Some(&Value::Int(2)));
        assert_eq!(result.cell(2, 0), None);
        assert_eq!(result.cell(0, 1), None);
        assert!(!result.truncated);
    }

    #[test]
    fn cloning_a_result_shares_its_columns() {
        let result = QueryResult::new(columns(), Vec::new());

        let copy = result.clone();

        assert!(Arc::ptr_eq(&result.columns, &copy.columns));
    }

    #[test]
    fn an_empty_result_has_no_columns() {
        let empty = QueryResult::empty();

        assert_eq!(empty.row_count(), 0);
        assert!(empty.columns.is_empty());
    }
}
