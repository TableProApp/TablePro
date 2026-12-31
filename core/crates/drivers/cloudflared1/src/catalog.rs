use std::sync::Arc;

use async_trait::async_trait;
use tablepro_core::{DriverError, Value};
use tablepro_net::http::RequestStage;
use tablepro_sqlite_dialect::{CatalogQuery, CatalogReader, CatalogRow, RowVisitor};

use crate::endpoint::D1Endpoint;
use crate::value::catalog_param;

/// Runs the shared catalog queries, one request each.
///
/// D1 keeps no session between requests, so unlike a stream-backed driver
/// the queries of one read are not a single snapshot: a schema change
/// between two of them can be seen by the later one.
pub(crate) struct D1Catalog {
    endpoint: Arc<D1Endpoint>,
}

impl D1Catalog {
    pub(crate) fn new(endpoint: Arc<D1Endpoint>) -> Self {
        Self { endpoint }
    }
}

#[async_trait]
impl CatalogReader for D1Catalog {
    async fn read(&mut self, query: CatalogQuery, visit: RowVisitor<'_>) -> Result<(), DriverError> {
        let CatalogQuery { sql, params } = query;
        let args: Vec<_> = params.into_iter().map(catalog_param).collect();
        let statement = self.endpoint.query_one(RequestStage::Statement, &sql, &args).await?;
        let names = statement.columns;
        for values in statement.rows {
            visit(&NamedRow { names: &names, values })?;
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
