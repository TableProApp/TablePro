use std::sync::Arc;

use tablepro_core::ddl::DdlOperation;
use tablepro_core::schema_diff::{
    ColumnFacet, RefusedTable, SchemaDiffNote, SchemaDiffOptions, SyncAction, SyncRefusal, SyncStep, TableDiff,
    TableDiffStatus, UnreadableSide,
};
use tablepro_session::schema_diff::{SchemaComparison, SchemaDiffError, compare_schemas};

use crate::cancel_token::{CancelToken, token};
use crate::catalog::TableName;
use crate::designer::{DestructiveChangeTag, SaveBlockerTag, destructive_tag, refused_build, session_ddl_writes};
use crate::error::CoreError;
use crate::runtime::on_runtime;
use crate::session::DatabaseSession;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SchemaDiffOptionsArg {
    pub ignore_identifier_case: bool,
    pub ignore_column_order: bool,
    pub ignore_comments: bool,
    pub ignore_collation: bool,
    pub ignore_auto_increment_seed: bool,
}

impl Default for SchemaDiffOptionsArg {
    fn default() -> Self {
        let options = SchemaDiffOptions::default();
        Self {
            ignore_identifier_case: options.ignore_identifier_case,
            ignore_column_order: options.ignore_column_order,
            ignore_comments: options.ignore_comments,
            ignore_collation: options.ignore_collation,
            ignore_auto_increment_seed: options.ignore_auto_increment_seed,
        }
    }
}

impl From<SchemaDiffOptionsArg> for SchemaDiffOptions {
    fn from(arg: SchemaDiffOptionsArg) -> Self {
        Self {
            ignore_identifier_case: arg.ignore_identifier_case,
            ignore_column_order: arg.ignore_column_order,
            ignore_comments: arg.ignore_comments,
            ignore_collation: arg.ignore_collation,
            ignore_auto_increment_seed: arg.ignore_auto_increment_seed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum UnreadableSideTag {
    Source,
    Target,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum TableDiffStatusTag {
    OnlyInSource,
    OnlyInTarget,
    Differs,
    Identical,
    Unreadable { side: UnreadableSideTag },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ColumnFacetTag {
    Generated,
    Numbering,
    OnUpdate,
    TypeValues,
    Collation,
    Visibility,
    SpatialReference,
    Sparse,
    Masking,
    Check,
    Storage,
    Compression,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SchemaDiffNoteTag {
    IndexNameDiffers { source: String, target: String },
    ForeignKeyNameDiffers { source: String, target: String },
    ForeignKeyValidationDiffers { name: String },
    PrimaryKeyOptionsDiffer,
    IndexUnreadable { name: String },
    ColumnDiffers { column: String, facet: ColumnFacetTag },
    ColumnOrderDiffers,
    PartitioningDiffers,
    EngineDiffers { source: String, target: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TableDiffSummary {
    pub source: Option<TableName>,
    pub target: Option<TableName>,
    pub status: TableDiffStatusTag,
    pub has_changes: bool,
    pub change_count: u64,
    pub notes: Vec<SchemaDiffNoteTag>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SyncActionTag {
    DropForeignKeys,
    Drop,
    Alter,
    Create,
    AddForeignKeys,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SyncStepInfo {
    pub table: TableName,
    pub action: SyncActionTag,
    pub statements: Vec<String>,
    pub destructive: Vec<DestructiveChangeTag>,
    pub operations: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SyncRefusalTag {
    Build { blocker: SaveBlockerTag },
    ReferencedBy { keys: Vec<String> },
    DependsOn { table: TableName },
    Partitioned,
    ForeignKeyClause { key: String, clause: String },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RefusedTableInfo {
    pub table: TableName,
    pub refusal: SyncRefusalTag,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SchemaComparisonResult {
    pub tables: Vec<TableDiffSummary>,
    pub steps: Vec<SyncStepInfo>,
    pub refused: Vec<RefusedTableInfo>,
    pub script: String,
    pub has_changes: bool,
    pub requires_confirmation: bool,
}

#[uniffi::export]
impl DatabaseSession {
    /// Read-only comparison of this session's schema against `target`'s schema, plus the DDL sync preview.
    pub async fn compare_schemas(
        &self,
        target: Arc<DatabaseSession>,
        source_schema: Option<String>,
        target_schema: Option<String>,
        options: SchemaDiffOptionsArg,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<SchemaComparisonResult, CoreError> {
        let source = self.session().clone();
        let target = target.session().clone();
        let options: SchemaDiffOptions = options.into();
        let cancel = token(cancel);
        let ddl_writes = session_ddl_writes(&target);
        on_runtime(self.tasks(), async move {
            let comparison = compare_schemas(
                &source,
                &target,
                source_schema.as_deref(),
                target_schema.as_deref(),
                &options,
                &cancel,
            )
            .await
            .map_err(schema_diff_error)?;
            Ok(SchemaComparisonResult::from_comparison(comparison, ddl_writes))
        })
        .await
    }
}

impl SchemaComparisonResult {
    fn from_comparison(comparison: SchemaComparison, ddl_writes: tablepro_core::WriteAtomicity) -> Self {
        let has_changes = comparison.diff.has_changes();
        let requires_confirmation = comparison.plan.requires_confirmation(ddl_writes);
        let script = comparison.plan.script();
        Self {
            tables: comparison.diff.tables.iter().map(TableDiffSummary::from).collect(),
            steps: comparison.plan.steps.iter().map(SyncStepInfo::from).collect(),
            refused: comparison
                .plan
                .refused
                .into_iter()
                .map(RefusedTableInfo::from)
                .collect(),
            script,
            has_changes,
            requires_confirmation,
        }
    }
}

impl From<&TableDiff> for TableDiffSummary {
    fn from(diff: &TableDiff) -> Self {
        Self {
            source: diff.source.clone().map(Into::into),
            target: diff.target.clone().map(Into::into),
            status: status_tag(diff.status),
            has_changes: diff.has_changes(),
            change_count: diff.changes.as_ref().map_or(0, |changes| changes.change_count() as u64),
            notes: diff.notes.iter().map(note_tag).collect(),
        }
    }
}

impl From<&SyncStep> for SyncStepInfo {
    fn from(step: &SyncStep) -> Self {
        Self {
            table: step.table.clone().into(),
            action: match step.action {
                SyncAction::DropForeignKeys => SyncActionTag::DropForeignKeys,
                SyncAction::Drop => SyncActionTag::Drop,
                SyncAction::Alter => SyncActionTag::Alter,
                SyncAction::Create => SyncActionTag::Create,
                SyncAction::AddForeignKeys => SyncActionTag::AddForeignKeys,
            },
            statements: step.review.statements.clone(),
            destructive: step.review.destructive.iter().map(destructive_tag).collect(),
            operations: step.review.operations as u64,
        }
    }
}

impl From<RefusedTable> for RefusedTableInfo {
    fn from(refused: RefusedTable) -> Self {
        let tag = match refused.refusal {
            SyncRefusal::Build(error) => SyncRefusalTag::Build {
                blocker: refused_build(error, DdlOperation::AlterTable),
            },
            SyncRefusal::ReferencedBy(keys) => SyncRefusalTag::ReferencedBy { keys },
            SyncRefusal::DependsOn(table) => SyncRefusalTag::DependsOn { table: table.into() },
            SyncRefusal::Partitioned => SyncRefusalTag::Partitioned,
            SyncRefusal::ForeignKeyClause { key, clause } => SyncRefusalTag::ForeignKeyClause { key, clause },
        };
        Self {
            table: refused.table.into(),
            refusal: tag,
        }
    }
}

fn status_tag(status: TableDiffStatus) -> TableDiffStatusTag {
    match status {
        TableDiffStatus::OnlyInSource => TableDiffStatusTag::OnlyInSource,
        TableDiffStatus::OnlyInTarget => TableDiffStatusTag::OnlyInTarget,
        TableDiffStatus::Differs => TableDiffStatusTag::Differs,
        TableDiffStatus::Identical => TableDiffStatusTag::Identical,
        TableDiffStatus::Unreadable(side) => TableDiffStatusTag::Unreadable {
            side: match side {
                UnreadableSide::Source => UnreadableSideTag::Source,
                UnreadableSide::Target => UnreadableSideTag::Target,
                UnreadableSide::Both => UnreadableSideTag::Both,
            },
        },
    }
}

fn note_tag(note: &SchemaDiffNote) -> SchemaDiffNoteTag {
    match note {
        SchemaDiffNote::IndexNameDiffers { source, target } => SchemaDiffNoteTag::IndexNameDiffers {
            source: source.clone(),
            target: target.clone(),
        },
        SchemaDiffNote::ForeignKeyNameDiffers { source, target } => SchemaDiffNoteTag::ForeignKeyNameDiffers {
            source: source.clone(),
            target: target.clone(),
        },
        SchemaDiffNote::ForeignKeyValidationDiffers(name) => {
            SchemaDiffNoteTag::ForeignKeyValidationDiffers { name: name.clone() }
        }
        SchemaDiffNote::PrimaryKeyOptionsDiffer => SchemaDiffNoteTag::PrimaryKeyOptionsDiffer,
        SchemaDiffNote::IndexUnreadable(name) => SchemaDiffNoteTag::IndexUnreadable { name: name.clone() },
        SchemaDiffNote::ColumnDiffers { column, facet } => SchemaDiffNoteTag::ColumnDiffers {
            column: column.clone(),
            facet: facet_tag(*facet),
        },
        SchemaDiffNote::ColumnOrderDiffers => SchemaDiffNoteTag::ColumnOrderDiffers,
        SchemaDiffNote::PartitioningDiffers => SchemaDiffNoteTag::PartitioningDiffers,
        SchemaDiffNote::EngineDiffers { source, target } => SchemaDiffNoteTag::EngineDiffers {
            source: source.clone(),
            target: target.clone(),
        },
    }
}

fn facet_tag(facet: ColumnFacet) -> ColumnFacetTag {
    match facet {
        ColumnFacet::Generated => ColumnFacetTag::Generated,
        ColumnFacet::Numbering => ColumnFacetTag::Numbering,
        ColumnFacet::OnUpdate => ColumnFacetTag::OnUpdate,
        ColumnFacet::TypeValues => ColumnFacetTag::TypeValues,
        ColumnFacet::Collation => ColumnFacetTag::Collation,
        ColumnFacet::Visibility => ColumnFacetTag::Visibility,
        ColumnFacet::SpatialReference => ColumnFacetTag::SpatialReference,
        ColumnFacet::Sparse => ColumnFacetTag::Sparse,
        ColumnFacet::Masking => ColumnFacetTag::Masking,
        ColumnFacet::Check => ColumnFacetTag::Check,
        ColumnFacet::Storage => ColumnFacetTag::Storage,
        ColumnFacet::Compression => ColumnFacetTag::Compression,
    }
}

fn schema_diff_error(error: SchemaDiffError) -> CoreError {
    match error {
        SchemaDiffError::UnsupportedEngine(_) | SchemaDiffError::EngineMismatch { .. } => {
            CoreError::failed(error.code(), error.to_string())
        }
        SchemaDiffError::Operation(operation) => CoreError::from(operation),
    }
}

#[cfg(test)]
#[path = "schema_diff_tests.rs"]
mod tests;
