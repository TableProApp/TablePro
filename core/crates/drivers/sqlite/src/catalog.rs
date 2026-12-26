use async_trait::async_trait;
use futures::TryStreamExt;
use sqlx::sqlite::{SqliteConnection as SqlxConnection, SqliteRow};
use sqlx::{AssertSqlSafe, Row};
use tablepro_core::DriverError;
use tablepro_sqlite_dialect::{CatalogParam, CatalogQuery, CatalogReader, CatalogRow, RowVisitor};

use crate::errors::map_error;

/// The shared catalog reads on a connection sqlx holds.
pub(crate) struct SqlxCatalog<'c> {
    connection: &'c mut SqlxConnection,
}

impl<'c> SqlxCatalog<'c> {
    pub(crate) fn new(connection: &'c mut SqlxConnection) -> Self {
        Self { connection }
    }
}

#[async_trait]
impl CatalogReader for SqlxCatalog<'_> {
    async fn read(&mut self, query: CatalogQuery, visit: RowVisitor<'_>) -> Result<(), DriverError> {
        let mut asked = sqlx::query(AssertSqlSafe(query.sql.into_owned()));
        for param in query.params {
            asked = match param {
                CatalogParam::Text(text) => asked.bind(text),
                CatalogParam::Integer(integer) => asked.bind(integer),
                CatalogParam::Null => asked.bind(None::<String>),
            };
        }
        let mut rows = asked.fetch(&mut *self.connection);
        while let Some(row) = rows.try_next().await.map_err(map_error)? {
            visit(&SqlxRow(&row))?;
        }
        Ok(())
    }
}

struct SqlxRow<'r>(&'r SqliteRow);

impl CatalogRow for SqlxRow<'_> {
    fn text(&self, column: &str) -> Result<Option<&str>, DriverError> {
        self.0.try_get(column).map_err(map_error)
    }

    fn integer(&self, column: &str) -> Result<Option<i64>, DriverError> {
        self.0.try_get(column).map_err(map_error)
    }
}
