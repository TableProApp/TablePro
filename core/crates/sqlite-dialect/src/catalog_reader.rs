use std::borrow::Cow;

use async_trait::async_trait;
use tablepro_core::DriverError;

/// A value bound to one catalog query, in the order of its `?N`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogParam {
    Text(String),
    Integer(i64),
    Null,
}

/// One query of the catalog, with the names it asks about bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogQuery {
    pub sql: Cow<'static, str>,
    pub params: Vec<CatalogParam>,
}

impl CatalogQuery {
    pub(crate) fn new(sql: impl Into<Cow<'static, str>>) -> Self {
        Self {
            sql: sql.into(),
            params: Vec::new(),
        }
    }

    pub(crate) fn text(mut self, value: &str) -> Self {
        self.params.push(CatalogParam::Text(value.to_owned()));
        self
    }

    pub(crate) fn optional_text(mut self, value: Option<&str>) -> Self {
        self.params
            .push(value.map_or(CatalogParam::Null, |value| CatalogParam::Text(value.to_owned())));
        self
    }

    pub(crate) fn integer(mut self, value: i64) -> Self {
        self.params.push(CatalogParam::Integer(value));
        self
    }
}

/// A row of a catalog query, its columns read by name. `None` is NULL.
pub trait CatalogRow {
    fn text(&self, column: &str) -> Result<Option<&str>, DriverError>;

    fn integer(&self, column: &str) -> Result<Option<i64>, DriverError>;
}

/// What is done with each row as it arrives. An error ends the read.
pub type RowVisitor<'a> = &'a mut (dyn FnMut(&dyn CatalogRow) -> Result<(), DriverError> + Send);

/// Runs one catalog query. Rows go to the visitor one at a time and are
/// never held together, since a crafted file's catalog has no bound.
#[async_trait]
pub trait CatalogReader: Send {
    async fn read(&mut self, query: CatalogQuery, visit: RowVisitor<'_>) -> Result<(), DriverError>;

    /// Whether the queries go to Cloudflare D1, which refuses a few that
    /// SQLite answers.
    fn is_d1(&self) -> bool {
        false
    }
}

pub(crate) fn text(row: &dyn CatalogRow, column: &str) -> Result<String, DriverError> {
    optional_text(row, column)?.ok_or_else(|| unexpected_null(column))
}

pub(crate) fn optional_text(row: &dyn CatalogRow, column: &str) -> Result<Option<String>, DriverError> {
    Ok(row.text(column)?.map(str::to_owned))
}

pub(crate) fn integer(row: &dyn CatalogRow, column: &str) -> Result<i64, DriverError> {
    row.integer(column)?.ok_or_else(|| unexpected_null(column))
}

pub(crate) fn unexpected_null(column: &str) -> DriverError {
    DriverError::Decode {
        column: column.to_owned(),
        detail: "the catalog holds NULL where SQLite always has a value".to_owned(),
    }
}

/// The first row of a query, as `read` makes it.
pub(crate) async fn first<T: Send>(
    reader: &mut dyn CatalogReader,
    query: CatalogQuery,
    read: impl Fn(&dyn CatalogRow) -> Result<T, DriverError> + Send + Sync,
) -> Result<Option<T>, DriverError> {
    let mut found = None;
    reader
        .read(query, &mut |row| {
            if found.is_none() {
                found = Some(read(row)?);
            }
            Ok(())
        })
        .await?;
    Ok(found)
}
