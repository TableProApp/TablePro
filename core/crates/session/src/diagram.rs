use std::sync::Arc;

use futures::StreamExt;
use tablepro_core::diagram::{SchemaDiagram, TableRead};
use tablepro_core::meta::{ObjectScope, TableRef};
use tokio_util::sync::CancellationToken;

use crate::{OperationError, OperationKind, Session};

// The pool has four connections, so a schema of hundreds of tables leaves the others for the tabs and the object tree.
pub const READS_AT_ONCE: usize = 2;

// Tables read, of how many; `total` is 0 while the list itself is read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadProgress {
    pub done: usize,
    pub total: usize,
}

// Every table of `schema`, or of the connection's default one with None, as an engine without schemas names its own:
// each table's columns, keys and indexes from one connection lease, `READS_AT_ONCE` at a time. The list is read here
// rather than through the catalog, whose reads `cancel` cannot end, and since a change made while no diagram was open
// marks no list stale. One table that fails fails the whole read, rather than draw the schema as if it were not there.
pub async fn read_diagram(
    session: Arc<Session>,
    schema: Option<String>,
    cancel: CancellationToken,
    report: impl Fn(ReadProgress) + Send,
) -> Result<SchemaDiagram, OperationError> {
    let scope = match schema {
        Some(schema) => ObjectScope::Schema(schema),
        None => ObjectScope::DefaultSchema,
    };
    let objects = session
        .run_cancellable(OperationKind::Metadata, &cancel, move |lease, options| {
            let scope = scope.clone();
            async move { Ok(lease.list_objects(&scope, options).await?) }
        })
        .await?;
    let tables: Vec<TableRef> = objects
        .iter()
        .filter(|object| object.kind.is_structure_editable())
        .map(|object| TableRef::new(object.schema.clone(), object.name.clone()))
        .collect();
    let total = tables.len();
    report(ReadProgress { done: 0, total });
    let mut reads = futures::stream::iter(
        tables
            .into_iter()
            .map(|table| read_table(session.clone(), table, &cancel)),
    )
    .buffer_unordered(READS_AT_ONCE);
    let mut found = Vec::with_capacity(total);
    while let Some(read) = reads.next().await {
        found.push(read?);
        report(ReadProgress {
            done: found.len(),
            total,
        });
    }
    Ok(SchemaDiagram::build(found))
}

async fn read_table(
    session: Arc<Session>,
    table: TableRef,
    cancel: &CancellationToken,
) -> Result<TableRead, OperationError> {
    session
        .run_cancellable(OperationKind::Metadata, cancel, move |lease, options| {
            let table = table.clone();
            async move {
                let columns = lease.fetch_columns(&table, options.clone()).await?;
                let foreign_keys = lease.fetch_foreign_keys(&table, options.clone()).await?;
                let indexes = lease.fetch_indexes(&table, options).await?;
                Ok(TableRead {
                    table,
                    columns,
                    foreign_keys,
                    indexes,
                })
            }
        })
        .await
        .inspect_err(|error| {
            if *error != OperationError::Cancelled {
                tracing::warn!(category = ?error.category(), "a table of the diagram could not be read");
            }
        })
}

#[cfg(test)]
#[path = "diagram_tests.rs"]
mod tests;
