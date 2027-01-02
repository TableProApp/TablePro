use std::sync::Arc;

use tablepro_core::ddl::{
    CharacterSetChoice, ColumnAlteration, ColumnRename, DdlOperation, DraftType, TableChanges, TableOptionsChange,
};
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
    OtherKind { in_source: bool },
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ColumnAttributeTag {
    Nullability,
    Default,
    AutoIncrement,
    Comment,
    Collation,
}

// One thing the script does to a table both sides have, as the target's table ends up.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TableChangeTag {
    TableRenamed {
        to: String,
    },
    ColumnAdded {
        column: String,
        type_text: String,
    },
    ColumnDropped {
        column: String,
    },
    ColumnRenamed {
        from: String,
        to: String,
    },
    ColumnTypeChanged {
        column: String,
        from: String,
        to: String,
    },
    ColumnChanged {
        column: String,
        attribute: ColumnAttributeTag,
    },
    // Empty for no key.
    PrimaryKeyChanged {
        columns: Vec<String>,
    },
    IndexAdded {
        index: String,
    },
    IndexDropped {
        index: String,
    },
    ForeignKeyAdded {
        key: String,
    },
    ForeignKeyDropped {
        key: String,
    },
    CharacterSetChanged {
        character_set: String,
        collation: String,
    },
    NextAutoIncrementChanged {
        value: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TableDiffSummary {
    pub source: Option<TableName>,
    pub target: Option<TableName>,
    pub status: TableDiffStatusTag,
    pub has_changes: bool,
    // What a table both sides have needs; empty for one that is only on one side.
    pub changes: Vec<TableChangeTag>,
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
    /// What the script does for this step, to read beside its table.
    pub script: String,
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
    // The source's login may not see every table.
    MayBeHidden,
    // The target's login may not see every table.
    MayExist,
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
    // Whether the script rolls all of itself back when a statement fails.
    pub script_undoes_itself: bool,
    pub has_changes: bool,
    pub requires_confirmation: bool,
}

#[uniffi::export]
impl DatabaseSession {
    // Whether the engine's tables can be compared, asked before a compare is offered.
    pub fn compares_schemas(&self) -> bool {
        self.session()
            .current_dialect()
            .is_some_and(|dialect| dialect.ddl().is_some())
    }

    // What makes `target`'s tables like this session's. It only reads, on both sides.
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
        Self {
            tables: comparison.diff.tables.iter().map(TableDiffSummary::from).collect(),
            steps: comparison
                .plan
                .steps
                .iter()
                .zip(comparison.step_scripts)
                .map(|(step, script)| SyncStepInfo::new(step, script))
                .collect(),
            refused: comparison
                .plan
                .refused
                .into_iter()
                .map(RefusedTableInfo::from)
                .collect(),
            script: comparison.script,
            script_undoes_itself: comparison.script_undoes_itself,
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
            changes: diff.changes.as_ref().map(change_tags).unwrap_or_default(),
            notes: diff.notes.iter().map(note_tag).collect(),
        }
    }
}

impl SyncStepInfo {
    fn new(step: &SyncStep, script: String) -> Self {
        Self {
            table: step.table.clone().into(),
            action: match step.action {
                SyncAction::DropForeignKeys => SyncActionTag::DropForeignKeys,
                SyncAction::Drop => SyncActionTag::Drop,
                SyncAction::Alter => SyncActionTag::Alter,
                SyncAction::Create => SyncActionTag::Create,
                SyncAction::AddForeignKeys => SyncActionTag::AddForeignKeys,
            },
            script,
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
            SyncRefusal::MayBeHidden => SyncRefusalTag::MayBeHidden,
            SyncRefusal::MayExist => SyncRefusalTag::MayExist,
        };
        Self {
            table: refused.table.into(),
            refusal: tag,
        }
    }
}

fn change_tags(changes: &TableChanges) -> Vec<TableChangeTag> {
    let TableChanges {
        renamed_table,
        dropped_foreign_keys,
        dropped_indexes,
        dropped_columns,
        renamed_columns,
        altered_columns,
        added_columns,
        primary_key,
        added_indexes,
        added_foreign_keys,
        options,
    } = changes;
    let mut tags = Vec::new();
    tags.extend(
        renamed_table
            .iter()
            .map(|to| TableChangeTag::TableRenamed { to: to.clone() }),
    );
    tags.extend(dropped_columns.iter().map(|column| TableChangeTag::ColumnDropped {
        column: column.name().to_owned(),
    }));
    tags.extend(
        renamed_columns
            .iter()
            .map(|ColumnRename { from, to }| TableChangeTag::ColumnRenamed {
                from: from.clone(),
                to: to.clone(),
            }),
    );
    tags.extend(added_columns.iter().map(|column| TableChangeTag::ColumnAdded {
        column: column.name.clone(),
        type_text: type_text(&column.column_type),
    }));
    tags.extend(altered_columns.iter().flat_map(column_tags));
    tags.extend(primary_key.iter().map(|key| TableChangeTag::PrimaryKeyChanged {
        columns: key.to.clone(),
    }));
    tags.extend(dropped_indexes.iter().map(|index| TableChangeTag::IndexDropped {
        index: index.name.clone(),
    }));
    tags.extend(added_indexes.iter().map(|index| TableChangeTag::IndexAdded {
        index: index.name.clone(),
    }));
    tags.extend(
        dropped_foreign_keys
            .iter()
            .map(|key| TableChangeTag::ForeignKeyDropped { key: key.name.clone() }),
    );
    tags.extend(
        added_foreign_keys
            .iter()
            .map(|key| TableChangeTag::ForeignKeyAdded { key: key.name.clone() }),
    );
    if let Some(TableOptionsChange {
        character_set,
        converts_columns: _,
        next_auto_increment,
    }) = options
    {
        tags.extend(character_set.iter().map(
            |CharacterSetChoice {
                 character_set,
                 collation,
             }| TableChangeTag::CharacterSetChanged {
                character_set: character_set.clone(),
                collation: collation.clone(),
            },
        ));
        tags.extend(next_auto_increment.map(|value| TableChangeTag::NextAutoIncrementChanged { value }));
    }
    tags
}

// The primary key flag is left out: the key's own change says it.
fn column_tags(alteration: &ColumnAlteration) -> Vec<TableChangeTag> {
    let column = alteration.original.name();
    let changed = &alteration.changed;
    let mut tags = Vec::new();
    if changed.column_type {
        tags.push(TableChangeTag::ColumnTypeChanged {
            column: column.to_owned(),
            from: type_text(&DraftType::Catalog(alteration.original.info.column_type.clone())),
            to: type_text(&alteration.draft.column_type),
        });
    }
    let attributes = [
        (changed.nullability, ColumnAttributeTag::Nullability),
        (changed.default, ColumnAttributeTag::Default),
        (changed.auto_increment, ColumnAttributeTag::AutoIncrement),
        (changed.comment, ColumnAttributeTag::Comment),
        (changed.collation, ColumnAttributeTag::Collation),
    ];
    tags.extend(
        attributes
            .into_iter()
            .filter(|(changed, _)| *changed)
            .map(|(_, attribute)| TableChangeTag::ColumnChanged {
                column: column.to_owned(),
                attribute,
            }),
    );
    tags
}

// A type the server didn't spell out goes by its name.
fn type_text(draft: &DraftType) -> String {
    match (draft.text(), draft) {
        ("", DraftType::Catalog(column_type)) => column_type.name.clone(),
        (text, _) => text.to_owned(),
    }
}

fn status_tag(status: TableDiffStatus) -> TableDiffStatusTag {
    match status {
        TableDiffStatus::OnlyInSource => TableDiffStatusTag::OnlyInSource,
        TableDiffStatus::OnlyInTarget => TableDiffStatusTag::OnlyInTarget,
        TableDiffStatus::Differs => TableDiffStatusTag::Differs,
        TableDiffStatus::Identical => TableDiffStatusTag::Identical,
        TableDiffStatus::OtherKind { in_source } => TableDiffStatusTag::OtherKind { in_source },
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
        SchemaDiffError::Source(operation) => of_side("schema_diff.source", operation),
        SchemaDiffError::Target(operation) => of_side("schema_diff.target", operation),
    }
}

// The error stays the side's own; the outermost code says whose it is.
fn of_side(side: &str, operation: tablepro_session::OperationError) -> CoreError {
    match CoreError::from(operation) {
        CoreError::Failed { mut info } => {
            info.codes.insert(0, side.to_owned());
            CoreError::Failed { info }
        }
        CoreError::Cancelled => CoreError::Cancelled,
    }
}

#[cfg(test)]
#[path = "schema_diff_tests.rs"]
mod tests;
