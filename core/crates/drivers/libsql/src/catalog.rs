use std::borrow::BorrowMut;

use async_trait::async_trait;
use tablepro_core::{DriverError, Value};
use tablepro_sqlite_dialect::{CatalogQuery, CatalogReader, CatalogRow, RowVisitor};

use crate::cursor_reader::CursorEntry;
use crate::encode::catalog_arg;
use crate::hrana::{Batch, Condition, Step, Stmt};
use crate::stream::HranaStream;

/// Runs the shared catalog queries on one stream.
pub(crate) struct StreamCatalog<S> {
    stream: S,
    begin: bool,
}

impl StreamCatalog<HranaStream> {
    /// Every query in one read transaction, so a schema change between
    /// two of them cannot make a read miss a table. Closing the stream
    /// ends it.
    pub(crate) fn snapshot(stream: HranaStream) -> Self {
        Self { stream, begin: true }
    }
}

impl<'a> StreamCatalog<&'a mut HranaStream> {
    /// In the transaction the stream is already in.
    pub(crate) fn within(stream: &'a mut HranaStream) -> Self {
        Self { stream, begin: false }
    }
}

#[async_trait]
impl<S: BorrowMut<HranaStream> + Send> CatalogReader for StreamCatalog<S> {
    async fn read(&mut self, query: CatalogQuery, visit: RowVisitor<'_>) -> Result<(), DriverError> {
        let CatalogQuery { sql, params } = query;
        let args = params.into_iter().map(catalog_arg).collect();
        let query = Step::new(Stmt::query(sql).with_args(args));
        let batch = match std::mem::take(&mut self.begin) {
            true => Batch {
                steps: vec![Step::new(Stmt::command("BEGIN")), query.when(Condition::Ok { step: 0 })],
            },
            false => Batch { steps: vec![query] },
        };
        let mut cursor = self.stream.borrow_mut().cursor(&batch).await?;
        let mut names = Vec::new();
        while let Some(entry) = cursor.entry().await? {
            match entry {
                CursorEntry::StepBegin { columns, .. } => {
                    names = columns
                        .into_iter()
                        .map(|column| column.name.unwrap_or_default())
                        .collect();
                }
                CursorEntry::Row(values) => visit(&NamedRow { names: &names, values })?,
                CursorEntry::StepEnd { .. } => {}
                CursorEntry::StepError { error, .. } => {
                    // Read on to the end, since the next query may run on this stream.
                    while cursor.entry().await?.is_some() {}
                    return Err(error);
                }
            }
        }
        Ok(())
    }
}

struct NamedRow<'a> {
    names: &'a [String],
    values: Vec<Value>,
}

impl NamedRow<'_> {
    fn value(&self, column: &str) -> Result<&Value, DriverError> {
        self.names
            .iter()
            .position(|name| name == column)
            .and_then(|index| self.values.get(index))
            .ok_or_else(|| unexpected(column, "it is not in the row"))
    }
}

impl CatalogRow for NamedRow<'_> {
    fn text(&self, column: &str) -> Result<Option<&str>, DriverError> {
        match self.value(column)? {
            Value::Null => Ok(None),
            Value::Text(text) => Ok(Some(text)),
            _ => Err(unexpected(column, "it is not text")),
        }
    }

    fn integer(&self, column: &str) -> Result<Option<i64>, DriverError> {
        match self.value(column)? {
            Value::Null => Ok(None),
            Value::Int(value) => Ok(Some(*value)),
            _ => Err(unexpected(column, "it is not an integer")),
        }
    }
}

fn unexpected(column: &str, detail: &str) -> DriverError {
    DriverError::Decode {
        column: column.to_owned(),
        detail: detail.to_owned(),
    }
}
