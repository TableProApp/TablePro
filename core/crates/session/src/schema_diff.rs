//! Schema loading, comparison and sync planning over live sessions.
//!
//! Reads go through `Session::run_cancellable` as pooled metadata operations.
//! Individual table definitions that fail to read are recorded in
//! [`LoadedSchema::unreadable`] so one inaccessible table does not hide the
//! rest of the schema. Cancellation, session shutdown and connection-level
//! failures stop immediately.

use std::sync::Arc;

use tablepro_core::DriverError;
use tablepro_core::ddl::TableDefinition;
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{ObjectScope, TableRef};
use tablepro_core::schema_diff::{
    SchemaDiff, SchemaDiffOptions, SchemaSide, SchemaSyncPlan, diff_schemas, plan_schema_sync,
};
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use crate::{OperationError, OperationKind, Session};

/// One schema's tables as read from a session.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedSchema {
    pub schema: Option<String>,
    pub tables: Vec<TableDefinition>,
    /// Tables listed by the server whose definitions could not be read.
    pub unreadable: Vec<TableRef>,
}

impl LoadedSchema {
    /// Borrow this loaded schema as a [`SchemaSide`] for `diff_schemas`.
    pub fn as_side(&self) -> SchemaSide<'_> {
        SchemaSide {
            schema: self.schema.as_deref(),
            tables: &self.tables,
            unreadable: &self.unreadable,
        }
    }
}

/// The diff between two schemas and the sync plan built for the target.
#[derive(Debug, Clone, PartialEq)]
pub struct SchemaComparison {
    pub diff: SchemaDiff,
    pub plan: SchemaSyncPlan,
}

/// Why loading schemas, comparing them, or planning a sync failed.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum SchemaDiffError {
    #[error("the session has no connection")]
    NotConnected,
    #[error("this engine does not support schema diff")]
    UnsupportedEngine,
    #[error("source and target use different engines: {source_engine} vs {target_engine}")]
    EngineMismatch {
        source_engine: String,
        target_engine: String,
    },
    #[error("cancelled")]
    Cancelled,
    #[error(transparent)]
    Operation(#[from] OperationError),
}

impl SchemaDiffError {
    /// A stable identifier for this failure kind.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotConnected => "schema_diff.not_connected",
            Self::UnsupportedEngine => "schema_diff.unsupported_engine",
            Self::EngineMismatch { .. } => "schema_diff.engine_mismatch",
            Self::Cancelled => "schema_diff.cancelled",
            Self::Operation(error) => error.code(),
        }
    }
}

/// Load the structure-editable tables of `schema`, or the default schema when `None`.
///
/// Tables are fetched one at a time in sorted order so the pool keeps room for
/// other views and cancellation stops cleanly between calls. Individual table
/// definitions that fail with a decode error or a non-cancel, non-connection
/// server error are collected in [`LoadedSchema::unreadable`] instead of
/// aborting the load.
pub async fn load_schema_side(
    session: &Session,
    schema: Option<&str>,
    cancel: &CancellationToken,
) -> Result<LoadedSchema, SchemaDiffError> {
    if cancel.is_cancelled() {
        return Err(SchemaDiffError::Cancelled);
    }
    let scope = match schema {
        Some(name) => ObjectScope::Schema(name.to_owned()),
        None => ObjectScope::DefaultSchema,
    };
    let objects = session
        .run_cancellable(OperationKind::Metadata, cancel, move |lease, options| {
            let scope = scope.clone();
            async move { Ok(lease.list_objects(&scope, options).await?) }
        })
        .await
        .map_err(map_operation_error)?;
    let mut refs: Vec<TableRef> = objects
        .into_iter()
        .filter(|object| object.kind.is_structure_editable())
        .map(|object| TableRef::new(object.schema, object.name))
        .collect();
    refs.sort_by(|left, right| (&left.schema, &left.name).cmp(&(&right.schema, &right.name)));
    refs.dedup();

    let mut tables = Vec::with_capacity(refs.len());
    let mut unreadable = Vec::new();
    for table in refs {
        if cancel.is_cancelled() {
            return Err(SchemaDiffError::Cancelled);
        }
        let target = table.clone();
        let fetched = session
            .run_cancellable(OperationKind::Metadata, cancel, move |lease, options| {
                let target = target.clone();
                async move { Ok(lease.fetch_table_definition(&target, options).await?) }
            })
            .await;
        match fetched {
            Ok(definition) => tables.push(definition),
            Err(error) if cancel.is_cancelled() || error == OperationError::Cancelled => {
                return Err(SchemaDiffError::Cancelled);
            }
            Err(error) if is_unreadable_error(&error) => {
                tracing::warn!(category = ?error.category(), "a table definition could not be read for schema diff");
                unreadable.push(table);
            }
            Err(error) => return Err(map_operation_error(error)),
        }
    }
    tables.sort_by(|left, right| (&left.table.schema, &left.table.name).cmp(&(&right.table.schema, &right.table.name)));
    Ok(LoadedSchema {
        schema: schema.map(str::to_owned),
        tables,
        unreadable,
    })
}

/// Load two schemas from `source` and `target`, diff them, and plan the target sync.
///
/// This only reads metadata and builds a plan. It does not write to `target`,
/// so read-only and Safe Mode targets are allowed.
pub async fn compare_schemas(
    source: &Session,
    target: &Session,
    source_schema: Option<&str>,
    target_schema: Option<&str>,
    options: &SchemaDiffOptions,
    cancel: &CancellationToken,
) -> Result<SchemaComparison, SchemaDiffError> {
    if cancel.is_cancelled() {
        return Err(SchemaDiffError::Cancelled);
    }
    let target_dialect = check_compatible(source, target)?;
    let source_side = load_schema_side(source, source_schema, cancel).await?;
    let target_side = load_schema_side(target, target_schema, cancel).await?;
    let ddl = target_dialect.ddl().ok_or(SchemaDiffError::UnsupportedEngine)?;
    let diff = diff_schemas(source_side.as_side(), target_side.as_side(), options, ddl);
    let plan = plan_schema_sync(&diff, ddl);
    Ok(SchemaComparison { diff, plan })
}

fn check_compatible(source: &Session, target: &Session) -> Result<Arc<dyn SqlDialect>, SchemaDiffError> {
    let source_dialect = source.current_dialect().ok_or(SchemaDiffError::NotConnected)?;
    let target_dialect = target.current_dialect().ok_or(SchemaDiffError::NotConnected)?;
    let source_driver = source.driver().id();
    let target_driver = target.driver().id();
    if source_driver != target_driver {
        return Err(SchemaDiffError::EngineMismatch {
            source_engine: source_driver.to_owned(),
            target_engine: target_driver.to_owned(),
        });
    }
    let source_grammar = source_dialect.grammar();
    let target_grammar = target_dialect.grammar();
    if source_grammar != target_grammar {
        return Err(SchemaDiffError::EngineMismatch {
            source_engine: format!("{source_grammar:?}"),
            target_engine: format!("{target_grammar:?}"),
        });
    }
    // Drivers such as postgres and mysql serve distinct engines (for example
    // PostgreSQL vs CockroachDB, MySQL vs MariaDB) under one driver id and grammar.
    let source_info = source.server_info().ok_or(SchemaDiffError::NotConnected)?;
    let target_info = target.server_info().ok_or(SchemaDiffError::NotConnected)?;
    if !source_info.product.eq_ignore_ascii_case(&target_info.product) {
        return Err(SchemaDiffError::EngineMismatch {
            source_engine: source_info.product,
            target_engine: target_info.product,
        });
    }
    if source_dialect.ddl().is_none() || target_dialect.ddl().is_none() {
        return Err(SchemaDiffError::UnsupportedEngine);
    }
    Ok(target_dialect)
}

// Keep fatal connection, cancel, timeout, unsupported and budget errors out of
// `unreadable` so the caller sees a real failure instead of a silently incomplete diff.
fn is_unreadable_error(error: &OperationError) -> bool {
    match error {
        OperationError::Driver(DriverError::Decode { .. }) => true,
        OperationError::Driver(DriverError::Server(diagnostics)) => !matches!(
            diagnostics.sqlstate(),
            Some(state) if state == "57014" || state.starts_with("08")
        ),
        _ => false,
    }
}

fn map_operation_error(error: OperationError) -> SchemaDiffError {
    match error {
        OperationError::Cancelled | OperationError::Driver(DriverError::Cancelled) => SchemaDiffError::Cancelled,
        OperationError::Closed => SchemaDiffError::NotConnected,
        other => SchemaDiffError::Operation(other),
    }
}

#[cfg(test)]
#[path = "schema_diff_tests.rs"]
mod tests;
