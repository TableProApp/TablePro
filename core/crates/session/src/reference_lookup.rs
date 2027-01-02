use std::sync::Arc;

use tablepro_core::browse::{
    FK_LOOKUP_LIMIT, ForeignKeyLookupPlan, build_fk_lookup, filter_text, fk_label_columns, supports_pattern_match,
    typed_key,
};
use tablepro_core::export::value_to_text;
use tablepro_core::{ColumnInfo, QueryResult, RowLimit, TableRef, Value};
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use crate::{OperationError, OperationKind, Session};

// One past the rows shown says whether the table holds more.
const READ_LIMIT: u64 = FK_LOOKUP_LIMIT + 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceLookup {
    pub table: TableRef,
    pub key: String,
    pub term: String,
    // None picks a likely name; an empty list shows the keys alone.
    pub labels: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceMatches {
    pub rows: Vec<ReferenceMatch>,
    // Every column that can be shown beside the key.
    pub columns: Vec<LabelColumn>,
    pub labels: Vec<String>,
    // The term as a value of the key, where it could be one.
    pub typed_key: Option<Value>,
    // False when no column shown can match the term, which then was not sent.
    pub term_searched: bool,
    pub has_more: bool,
    // Rows whose key has no text that names it exactly, such as a BLOB in a SQLite text column.
    pub left_out: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceMatch {
    // The text an edit of the cell takes.
    pub key: String,
    // The key as read, whose type a cell of any type has to keep.
    pub value: Value,
    // In the order of `ReferenceMatches::labels`; None is NULL.
    pub labels: Vec<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelColumn {
    pub name: String,
    pub type_name: String,
    pub searchable: bool,
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum ReferenceLookupError {
    #[error("{table} has no column named {column}")]
    MissingKeyColumn { table: String, column: String },
    #[error(transparent)]
    Operation(#[from] OperationError),
}

impl ReferenceLookupError {
    // Stable across releases, for an app outside Rust that words the error itself.
    pub fn code(&self) -> &'static str {
        match self {
            Self::MissingKeyColumn { .. } => "reference.missing_key_column",
            Self::Operation(error) => error.code(),
        }
    }
}

// The rows a foreign key's value can be picked from, the first by key where no term is given.
pub async fn look_up_references(
    session: &Session,
    lookup: &ReferenceLookup,
    cancel: &CancellationToken,
) -> Result<ReferenceMatches, ReferenceLookupError> {
    let columns = key_table_columns(session, lookup, cancel).await?;
    let key = columns.iter().find(|column| column.name == lookup.key).ok_or_else(|| {
        ReferenceLookupError::MissingKeyColumn {
            table: lookup.table.name.clone(),
            column: lookup.key.clone(),
        }
    })?;
    let labels = fk_label_columns(&columns, &key.name, lookup.labels.as_deref());
    let read = session
        .run_cancellable(OperationKind::Page, cancel, |lease, options| {
            let plan = build_fk_lookup(
                lease.dialect().as_ref(),
                &lookup.table,
                key,
                &labels,
                &lookup.term,
                READ_LIMIT,
            );
            async move {
                match plan? {
                    ForeignKeyLookupPlan::TermNotSearchable => Ok(None),
                    // The statement holds its own limit.
                    ForeignKeyLookupPlan::Query(statement) => {
                        let read = lease.query_bound(&statement, RowLimit::EDITOR_DEFAULT, options);
                        Ok(Some(read.await?))
                    }
                }
            }
        })
        .await
        .inspect_err(|error| {
            // The columns may have changed since they were cached, so the next try reads them again.
            if *error != OperationError::Cancelled {
                session.catalog().invalidate_table(&lookup.table);
            }
        })?;
    let term_searched = read.is_some();
    let (rows, has_more, left_out) = read.map(|read| matches(read, key, labels.len())).unwrap_or_default();
    Ok(ReferenceMatches {
        rows,
        columns: columns
            .iter()
            .filter(|column| column.name != key.name)
            .map(|column| LabelColumn {
                name: column.name.clone(),
                type_name: column.column_type.name.clone(),
                searchable: supports_pattern_match(column),
            })
            .collect(),
        labels: labels.iter().map(|column| column.name.clone()).collect(),
        typed_key: typed_key(&lookup.term, key),
        term_searched,
        has_more,
        left_out,
    })
}

// A cached list without the key column is read again before the key counts as missing. A cancel leaves the shared read
// running for whoever else waits on it.
async fn key_table_columns(
    session: &Session,
    lookup: &ReferenceLookup,
    cancel: &CancellationToken,
) -> Result<Arc<[ColumnInfo]>, OperationError> {
    let read = async {
        let catalog = session.catalog();
        let cached = catalog.cached_columns(&lookup.table).is_some();
        let columns = catalog.columns(lookup.table.clone()).await?;
        match cached && !columns.iter().any(|column| column.name == lookup.key) {
            true => catalog.refresh_columns(lookup.table.clone()).await,
            false => Ok(columns),
        }
    };
    tokio::select! {
        biased;
        () = cancel.cancelled() => Err(OperationError::Cancelled),
        columns = read => columns.map_err(|error| error.as_ref().clone()),
    }
}

fn matches(read: QueryResult, key: &ColumnInfo, labels: usize) -> (Vec<ReferenceMatch>, bool, usize) {
    let has_more = read.rows.len() as u64 > FK_LOOKUP_LIMIT;
    let shown = read.rows.into_iter().take(FK_LOOKUP_LIMIT as usize);
    let mut left_out = 0;
    let mut rows = Vec::new();
    for row in shown {
        let mut values = row.into_iter();
        let named = values
            .next()
            .and_then(|value| Some((filter_text(&value, &key.column_type)?, value)));
        let Some((text, value)) = named else {
            left_out += 1;
            continue;
        };
        rows.push(ReferenceMatch {
            key: text,
            value,
            labels: (0..labels)
                .map(|_| values.next().as_ref().and_then(value_to_text))
                .collect(),
        });
    }
    (rows, has_more, left_out)
}

#[cfg(test)]
#[path = "reference_lookup_tests.rs"]
mod tests;
