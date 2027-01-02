use futures::StreamExt;
use tablepro_core::DriverError;
use tablepro_core::ddl::TableDefinition;
use tablepro_core::meta::{ObjectKind, ObjectScope, TableRef};
use tablepro_core::schema_diff::{
    SchemaDiff, SchemaDiffOptions, SchemaSide, SchemaSyncPlan, diff_schemas, plan_schema_sync,
};
use thiserror::Error;
use tokio_util::sync::CancellationToken;

use crate::diagram::READS_AT_ONCE;
use crate::{OperationError, OperationKind, Session};

// A schema's tables in name order. One whose definition could not be read, or not all of it, is in `unreadable`, so a
// sync leaves it alone instead of taking it, or a part of it, for missing.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedSchema {
    pub schema: Option<String>,
    pub tables: Vec<TableDefinition>,
    pub unreadable: Vec<TableRef>,
    pub other_kinds: Vec<TableRef>,
    // Whether the login is known to see every table there is.
    pub complete: bool,
}

impl LoadedSchema {
    pub fn as_side(&self) -> SchemaSide<'_> {
        SchemaSide {
            schema: self.schema.as_deref(),
            tables: &self.tables,
            unreadable: &self.unreadable,
            other_kinds: &self.other_kinds,
            complete: self.complete,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SchemaComparison {
    pub diff: SchemaDiff,
    pub plan: SchemaSyncPlan,
    /// The plan as one script for the target's engine.
    pub script: String,
    /// What that script does for each step of the plan.
    pub step_scripts: Vec<String>,
    /// Whether that script undoes all of itself when a statement fails.
    pub script_undoes_itself: bool,
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum SchemaDiffError {
    #[error("TablePro can't compare schemas on {0}")]
    UnsupportedEngine(String),
    #[error("{source_engine} can't be compared with {target_engine}")]
    EngineMismatch {
        source_engine: String,
        target_engine: String,
    },
    #[error(transparent)]
    Operation(#[from] OperationError),
    #[error("the source could not be read: {0}")]
    Source(#[source] OperationError),
    #[error("the target could not be read: {0}")]
    Target(#[source] OperationError),
}

impl SchemaDiffError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedEngine(..) => "schema_diff.unsupported_engine",
            Self::EngineMismatch { .. } => "schema_diff.engine_mismatch",
            Self::Operation(error) | Self::Source(error) | Self::Target(error) => error.code(),
        }
    }
}

// The tables of `schema`, or of the connection's default one with None.
pub async fn load_schema(
    session: &Session,
    schema: Option<&str>,
    cancel: &CancellationToken,
) -> Result<LoadedSchema, OperationError> {
    let scope = match schema {
        Some(schema) => ObjectScope::Schema(schema.to_owned()),
        None => ObjectScope::DefaultSchema,
    };
    let asked = scope.clone();
    let objects = session
        .run_cancellable(OperationKind::Metadata, cancel, move |lease, options| {
            let scope = scope.clone();
            async move { Ok(lease.list_objects(&scope, options).await?) }
        })
        .await?;
    let complete = lists_every_table(session, asked, cancel).await?;
    let (tables, others): (Vec<_>, Vec<_>) = objects
        .into_iter()
        .partition(|object| object.kind.is_structure_editable());
    let other_kinds = others
        .into_iter()
        .filter(|object| shares_names_with_tables(object.kind))
        .map(|object| TableRef::new(object.schema, object.name))
        .collect();
    let mut listed: Vec<TableRef> = tables
        .into_iter()
        .map(|object| TableRef::new(object.schema, object.name))
        .collect();
    listed.sort_by(|left, right| (&left.schema, &left.name).cmp(&(&right.schema, &right.name)));

    let mut loaded = LoadedSchema {
        schema: schema.map(str::to_owned),
        tables: Vec::with_capacity(listed.len()),
        unreadable: Vec::new(),
        other_kinds,
        complete,
    };
    let mut reads = futures::stream::iter(
        listed
            .into_iter()
            .map(|table| read_table(session, table, complete, cancel)),
    )
    .buffered(READS_AT_ONCE);
    while let Some((table, read)) = reads.next().await {
        match read {
            Ok(Some(definition)) => loaded.tables.push(definition),
            Ok(None) => {
                tracing::warn!("the login may not see all of a table to compare");
                loaded.unreadable.push(table);
            }
            Err(_) if cancel.is_cancelled() => return Err(OperationError::Cancelled),
            Err(error) if concerns_one_table(&error) => {
                tracing::warn!(category = ?error.category(), "a table to compare could not be read");
                loaded.unreadable.push(table);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(loaded)
}

// What would make `target_schema` like `source_schema`. It only reads, so a read-only target is fine.
pub async fn compare_schemas(
    source: &Session,
    target: &Session,
    source_schema: Option<&str>,
    target_schema: Option<&str>,
    options: &SchemaDiffOptions,
    cancel: &CancellationToken,
) -> Result<SchemaComparison, SchemaDiffError> {
    let source_engine = source.server_info().ok_or(OperationError::Closed)?.product;
    let target_engine = target.server_info().ok_or(OperationError::Closed)?.product;
    // PostgreSQL and CockroachDB share a driver, as MySQL and MariaDB do, but one's DDL doesn't run on the other.
    if source_engine != target_engine {
        return Err(SchemaDiffError::EngineMismatch {
            source_engine,
            target_engine,
        });
    }
    let dialect = target.current_dialect().ok_or(OperationError::Closed)?;
    let ddl = dialect.ddl().ok_or(SchemaDiffError::UnsupportedEngine(target_engine))?;
    let source = load_schema(source, source_schema, cancel)
        .await
        .map_err(SchemaDiffError::Source)?;
    let target = load_schema(target, target_schema, cancel)
        .await
        .map_err(SchemaDiffError::Target)?;
    let diff = diff_schemas(source.as_side(), target.as_side(), options, ddl);
    let plan = plan_schema_sync(&diff, ddl);
    Ok(SchemaComparison {
        script: plan.script(ddl),
        step_scripts: plan.step_scripts(ddl),
        script_undoes_itself: plan.script_undoes_itself(ddl),
        diff,
        plan,
    })
}

fn shares_names_with_tables(kind: ObjectKind) -> bool {
    matches!(
        kind,
        ObjectKind::View
            | ObjectKind::MaterializedView
            | ObjectKind::ForeignTable
            | ObjectKind::Sequence
            | ObjectKind::Dictionary
    )
}

// A server that refuses the question leaves the answer open.
async fn lists_every_table(
    session: &Session,
    scope: ObjectScope,
    cancel: &CancellationToken,
) -> Result<bool, OperationError> {
    let asked = session
        .run_cancellable(OperationKind::Metadata, cancel, move |lease, options| {
            let scope = scope.clone();
            async move { Ok(lease.lists_every_table(&scope, options).await?) }
        })
        .await;
    match asked {
        Err(error) if !cancel.is_cancelled() && concerns_one_table(&error) => Ok(false),
        asked => asked,
    }
}

async fn read_table(
    session: &Session,
    table: TableRef,
    complete: bool,
    cancel: &CancellationToken,
) -> (TableRef, Result<Option<TableDefinition>, OperationError>) {
    let wanted = table.clone();
    let read = session
        .run_cancellable(OperationKind::Metadata, cancel, move |lease, options| {
            let wanted = wanted.clone();
            async move {
                if !complete && lease.hides_parts_of(&wanted, options.clone()).await? {
                    return Ok(None);
                }
                let definition = lease.fetch_table_definition(&wanted, options).await?;
                Ok(definition.unseen.is_empty().then_some(definition))
            }
        })
        .await;
    (table, read)
}

fn concerns_one_table(error: &OperationError) -> bool {
    match error {
        OperationError::Driver(DriverError::Decode { .. }) => true,
        // A statement the server stopped and a broken connection would fail the next table too.
        OperationError::Driver(DriverError::Server(reported)) => !reported
            .sqlstate()
            .is_some_and(|state| state == "57014" || state.starts_with("08")),
        _ => false,
    }
}

#[cfg(test)]
#[path = "schema_diff_tests.rs"]
mod tests;
