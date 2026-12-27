use std::sync::Arc;

use tablepro_core::meta::ObjectKind;
use tablepro_core::{
    CatalogDetails, Connection, PartitionInfo, RoutineSummary, SchemaSummary, TableColumns, TableForeignKeys,
    TableSummary, TriggerScope, TriggerSummary, TriggerTarget, TriggerTiming,
};

use super::session::EngineSession;
use crate::cancel_token::CancelToken;
use crate::catalog::{ObjectKindTag, TableName};
use crate::error::CoreError;
use crate::structure::{StructureColumn, StructureForeignKey, structure_column};

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineSchemaSummary {
    pub name: String,
    pub tables: u64,
    // None where the login may not read the size.
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineTableSummary {
    pub schema: String,
    pub name: String,
    pub kind: ObjectKindTag,
    pub comment: Option<String>,
    // None where the server makes partitions as rows come, and where the count could not be read.
    pub partitions: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineTableColumns {
    pub table: String,
    pub columns: Vec<StructureColumn>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineTableForeignKeys {
    pub table: String,
    pub foreign_keys: Vec<StructureForeignKey>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineRoutineSummary {
    pub schema: String,
    pub name: String,
    pub is_function: bool,
    // Whether it compiled, or still does after what it uses changed.
    pub valid: bool,
}

// The two answer differently for a trigger one schema owns on another's table.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineTriggerScope {
    OwnedBy { schema: String },
    OnTable { table: TableName },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineTriggerTiming {
    Before,
    After,
    InsteadOf,
    // It has sections for more than one time.
    Compound,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineTriggerTarget {
    Relation { table: TableName },
    Schema,
    Database,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineTriggerSummary {
    pub schema: String,
    pub name: String,
    pub target: EngineTriggerTarget,
    pub timing: EngineTriggerTiming,
    pub for_each_row: bool,
    // As the server lists them: INSERT OR UPDATE, LOGON.
    pub events: String,
    pub enabled: bool,
    pub condition: Option<String>,
    // The statement that makes it, then the one that turns it off where it is. None where the login may not read it.
    pub definition: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EnginePartition {
    pub name: String,
    // From 1.
    pub position: u64,
    // As of the last statistics.
    pub rows: Option<u64>,
    // The partition this one divides. Each comes after the partition it is in.
    pub parent: Option<String>,
}

// `engine.no_catalog_details` from an engine whose driver reads one table at a time.
#[uniffi::export]
impl EngineSession {
    pub async fn schema_summaries(
        &self,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<EngineSchemaSummary>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let found = details(&*connection)?.schema_summaries(options).await?;
            Ok(found.into_iter().map(Into::into).collect())
        })
        .await
    }

    // Tables and views, each with its comment.
    pub async fn table_summaries(
        &self,
        schemas: Vec<String>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<EngineTableSummary>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let found = details(&*connection)?.table_summaries(&schemas, options).await?;
            Ok(found.into_iter().map(Into::into).collect())
        })
        .await
    }

    // The columns of every table and view of the schema, in one read.
    pub async fn schema_columns(
        &self,
        schema: String,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<EngineTableColumns>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let tables = details(&*connection)?.schema_columns(&schema, options).await?;
            let dialect = connection.dialect();
            let table = |table: TableColumns| EngineTableColumns {
                table: table.table,
                columns: table
                    .columns
                    .iter()
                    .map(|column| structure_column(column, &*dialect))
                    .collect(),
            };
            Ok(tables.into_iter().map(table).collect())
        })
        .await
    }

    pub async fn schema_foreign_keys(
        &self,
        schema: String,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<EngineTableForeignKeys>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let found = details(&*connection)?.schema_foreign_keys(&schema, options).await?;
            Ok(found.into_iter().map(Into::into).collect())
        })
        .await
    }

    // Functions and procedures of their own; one in a package is not listed.
    pub async fn routines(
        &self,
        schema: String,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<EngineRoutineSummary>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let found = details(&*connection)?.routines(&schema, options).await?;
            Ok(found.into_iter().map(Into::into).collect())
        })
        .await
    }

    pub async fn triggers(
        &self,
        scope: EngineTriggerScope,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<EngineTriggerSummary>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let found = details(&*connection)?.triggers(&scope.into(), options).await?;
            Ok(found.into_iter().map(Into::into).collect())
        })
        .await
    }

    // Empty for a table that has none.
    pub async fn partitions(
        &self,
        table: TableName,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Vec<EnginePartition>, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let mut listed = Vec::new();
            for partition in details(&*connection)?.partitions(&table.into(), options).await? {
                list(partition, None, &mut listed);
            }
            Ok(listed)
        })
        .await
    }
}

fn details(connection: &dyn Connection) -> Result<&dyn CatalogDetails, CoreError> {
    connection
        .catalog_details()
        .ok_or_else(|| CoreError::failed("engine.no_catalog_details", "the engine reads one table at a time"))
}

fn list(partition: PartitionInfo, parent: Option<&str>, listed: &mut Vec<EnginePartition>) {
    listed.push(EnginePartition {
        name: partition.name.clone(),
        position: partition.position,
        rows: partition.rows,
        parent: parent.map(str::to_owned),
    });
    for part in partition.subpartitions {
        list(part, Some(&partition.name), listed);
    }
}

impl From<SchemaSummary> for EngineSchemaSummary {
    fn from(schema: SchemaSummary) -> Self {
        Self {
            name: schema.name,
            tables: schema.tables,
            bytes: schema.bytes,
        }
    }
}

impl From<TableSummary> for EngineTableSummary {
    fn from(table: TableSummary) -> Self {
        Self {
            schema: table.schema,
            name: table.name,
            kind: table.kind.into(),
            comment: table.comment,
            partitions: table.partitions,
        }
    }
}

impl From<TableForeignKeys> for EngineTableForeignKeys {
    fn from(table: TableForeignKeys) -> Self {
        Self {
            table: table.table,
            foreign_keys: table.foreign_keys.iter().map(Into::into).collect(),
        }
    }
}

impl From<RoutineSummary> for EngineRoutineSummary {
    fn from(routine: RoutineSummary) -> Self {
        Self {
            schema: routine.schema,
            name: routine.name,
            is_function: routine.kind == ObjectKind::Function,
            valid: routine.valid,
        }
    }
}

impl From<EngineTriggerScope> for TriggerScope {
    fn from(scope: EngineTriggerScope) -> Self {
        match scope {
            EngineTriggerScope::OwnedBy { schema } => Self::OwnedBy(schema),
            EngineTriggerScope::OnTable { table } => Self::OnTable(table.into()),
        }
    }
}

impl From<TriggerSummary> for EngineTriggerSummary {
    fn from(trigger: TriggerSummary) -> Self {
        Self {
            schema: trigger.schema,
            name: trigger.name,
            target: match trigger.target {
                TriggerTarget::Table(table) => EngineTriggerTarget::Relation { table: table.into() },
                TriggerTarget::Schema => EngineTriggerTarget::Schema,
                TriggerTarget::Database => EngineTriggerTarget::Database,
            },
            timing: match trigger.timing {
                TriggerTiming::Before => EngineTriggerTiming::Before,
                TriggerTiming::After => EngineTriggerTiming::After,
                TriggerTiming::InsteadOf => EngineTriggerTiming::InsteadOf,
                TriggerTiming::Compound => EngineTriggerTiming::Compound,
            },
            for_each_row: trigger.for_each_row,
            events: trigger.events,
            enabled: trigger.enabled,
            condition: trigger.condition,
            definition: trigger.definition,
        }
    }
}
