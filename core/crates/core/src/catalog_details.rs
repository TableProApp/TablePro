use async_trait::async_trait;

use crate::call_options::CallOptions;
use crate::ddl::ColumnDefinition;
use crate::error::DriverError;
use crate::foreign_key_info::ForeignKeyInfo;
use crate::meta::{ObjectKind, TableRef};

// More of the catalogue than the sidebar asks for, from an engine that reads it in a few statements. An empty answer is
// an empty schema or a table without partitions, never one that could not be read.
#[async_trait]
pub trait CatalogDetails: Send + Sync {
    async fn schema_summaries(&self, options: CallOptions) -> Result<Vec<SchemaSummary>, DriverError>;

    // Tables, views and materialized views. No schema means the one names without one resolve in.
    async fn table_summaries(&self, schemas: &[String], options: CallOptions)
    -> Result<Vec<TableSummary>, DriverError>;

    // With what an identity, a computed column and DEFAULT ON NULL say, which `Connection::fetch_columns` leaves out.
    async fn table_columns(&self, table: &TableRef, options: CallOptions)
    -> Result<Vec<ColumnDefinition>, DriverError>;

    async fn schema_columns(&self, schema: &str, options: CallOptions) -> Result<Vec<TableColumns>, DriverError>;

    async fn schema_foreign_keys(
        &self,
        schema: &str,
        options: CallOptions,
    ) -> Result<Vec<TableForeignKeys>, DriverError>;

    async fn routines(&self, schema: &str, options: CallOptions) -> Result<Vec<RoutineSummary>, DriverError>;

    async fn triggers(&self, scope: &TriggerScope, options: CallOptions) -> Result<Vec<TriggerSummary>, DriverError>;

    async fn partitions(&self, table: &TableRef, options: CallOptions) -> Result<Vec<PartitionInfo>, DriverError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaSummary {
    pub name: String,
    pub tables: u64,
    // `None` where the login may not read the size.
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableSummary {
    pub schema: String,
    pub name: String,
    pub kind: ObjectKind,
    pub comment: Option<String>,
    // `None` where the server makes partitions as rows come, and where the count could not be read.
    pub partitions: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TableColumns {
    pub table: String,
    pub columns: Vec<ColumnDefinition>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableForeignKeys {
    pub table: String,
    pub foreign_keys: Vec<ForeignKeyInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineSummary {
    pub schema: String,
    pub name: String,
    pub kind: ObjectKind,
    // Whether it compiled, or still does after what it uses changed.
    pub valid: bool,
}

// The two answer differently for a trigger one schema owns on another's table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerScope {
    OwnedBy(String),
    OnTable(TableRef),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerTiming {
    Before,
    After,
    InsteadOf,
    // It has sections for more than one time.
    Compound,
}

impl TriggerTiming {
    pub fn sql(self) -> &'static str {
        match self {
            Self::Before => "BEFORE",
            Self::After => "AFTER",
            Self::InsteadOf => "INSTEAD OF",
            Self::Compound => "COMPOUND",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TriggerTarget {
    Table(TableRef),
    Schema,
    Database,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerSummary {
    pub schema: String,
    pub name: String,
    pub target: TriggerTarget,
    pub timing: TriggerTiming,
    pub for_each_row: bool,
    // As the server lists them: INSERT OR UPDATE, LOGON.
    pub events: String,
    pub enabled: bool,
    pub condition: Option<String>,
    // The statement that makes it, and turns it off where it is. `None` where the login may not read it.
    pub definition: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartitionInfo {
    pub name: String,
    pub position: u64,
    // As of the last statistics.
    pub rows: Option<u64>,
    pub subpartitions: Vec<PartitionInfo>,
}
