use super::{
    BuildDdlError, ColumnAlteration, ColumnDefinition, ColumnRename, DdlCapabilities, DdlDialect, DdlOperation,
    DraftColumn, Permission, PrimaryKeyChange, ReferentialAction, RefusalReason, TableDefinition, TableOptionsChange,
    order_renames, primary_key_permission,
};
use crate::column::ColumnDefault;
use crate::foreign_key_info::ForeignKeyInfo;
use crate::meta::{IndexInfo, IndexKey, TableRef};

/// Everything an edit changed about an existing table, which a DDL
/// dialect turns into its own statements in its own order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TableChanges {
    pub renamed_table: Option<String>,
    pub dropped_foreign_keys: Vec<ForeignKeyInfo>,
    pub dropped_indexes: Vec<IndexInfo>,
    pub dropped_columns: Vec<ColumnDefinition>,
    pub renamed_columns: Vec<ColumnRename>,
    pub altered_columns: Vec<ColumnAlteration>,
    pub added_columns: Vec<DraftColumn>,
    /// Follows from the columns' primary-key flags, so it is not a change
    /// of its own in `change_count`.
    pub primary_key: Option<PrimaryKeyChange>,
    pub added_indexes: Vec<IndexInfo>,
    pub added_foreign_keys: Vec<ForeignKeyInfo>,
    pub options: Option<TableOptionsChange>,
}

impl TableChanges {
    pub fn is_empty(&self) -> bool {
        self.change_count() == 0 && self.primary_key.is_none()
    }

    /// One per edit the user made: a column renamed and retyped is two,
    /// and so are a new character set and a new AUTO_INCREMENT value.
    pub fn change_count(&self) -> usize {
        let options = self.options.as_ref().map_or(0, |options| {
            usize::from(options.character_set.is_some()) + usize::from(options.next_auto_increment.is_some())
        });
        usize::from(self.renamed_table.is_some())
            + self.dropped_foreign_keys.len()
            + self.dropped_indexes.len()
            + self.dropped_columns.len()
            + self.renamed_columns.len()
            + self.altered_columns.len()
            + self.added_columns.len()
            + self.added_indexes.len()
            + self.added_foreign_keys.len()
            + options
    }

    /// The table as it is named once the changes have run.
    pub fn target(&self, original: &TableRef) -> TableRef {
        match &self.renamed_table {
            Some(name) => TableRef::new(original.schema.clone(), name.clone()),
            None => original.clone(),
        }
    }

    /// The column renames as single statements run them, for an engine
    /// that drops columns before it renames and adds columns after.
    pub fn ordered_renames(&self, original: &TableDefinition) -> Vec<ColumnRename> {
        let occupied = original
            .columns
            .iter()
            .map(ColumnDefinition::name)
            .filter(|name| !self.dropped_columns.iter().any(|column| column.name() == *name));
        let added = self.added_columns.iter().map(|column| column.name.as_str());
        order_renames(&self.renamed_columns, occupied, added)
    }

    /// The name of the primary key this change drops, for an engine that
    /// drops it by name. A key the catalogue gave no name cannot be
    /// dropped that way, and adding the new one beside it would fail.
    pub fn dropped_primary_key_name(&self) -> Result<Option<&str>, BuildDdlError> {
        let Some(key) = self.primary_key.as_ref().and_then(|change| change.from.as_ref()) else {
            return Ok(None);
        };
        match &key.name {
            Some(name) => Ok(Some(name)),
            None => Err(BuildDdlError::Refused {
                column: key.columns.first().cloned().unwrap_or_default(),
                operation: DdlOperation::AlterPrimaryKey,
                reason: RefusalReason::UnreadableDefinition,
            }),
        }
    }

    /// Refuse a change the dialect says it cannot make, before any SQL
    /// is written. The structure tab gates its controls on the same
    /// answers, so this only fires for a caller that skipped them.
    pub fn check(&self, ddl: &dyn DdlDialect, original: &TableDefinition) -> Result<(), BuildDdlError> {
        let capabilities = ddl.capabilities();
        if self.renamed_table.is_some() {
            require(capabilities.rename_table, DdlOperation::RenameTable)?;
        }
        if let Some(options) = &self.options {
            require(
                ddl.table_capabilities(original).table_options,
                DdlOperation::AlterTableOptions,
            )?;
            if options.converts_columns {
                self.check_convert()?;
            }
        }
        if !self.dropped_foreign_keys.is_empty() {
            require(capabilities.drop_foreign_key, DdlOperation::DropForeignKey)?;
        }
        if !self.dropped_indexes.is_empty() {
            require(capabilities.drop_index, DdlOperation::DropIndex)?;
        }
        for index in &self.dropped_indexes {
            if !ddl.index_removal(original, index).is_allowed() {
                return Err(BuildDdlError::Unsupported(DdlOperation::DropIndex));
            }
        }
        for column in &self.dropped_columns {
            let permission = ddl.column_capabilities(original, column).drop;
            permit(permission, column.name(), DdlOperation::DropColumn)?;
        }
        for rename in &self.renamed_columns {
            if let Some(column) = original.column(&rename.from) {
                let permission = ddl.column_capabilities(original, column).rename;
                permit(permission, &rename.from, DdlOperation::RenameColumn)?;
            }
        }
        for alteration in &self.altered_columns {
            check_alteration(ddl, original, alteration)?;
        }
        for column in &self.added_columns {
            require(capabilities.add_column, DdlOperation::AddColumn)?;
            if column.comment_text().is_some() {
                require(capabilities.column_comments, DdlOperation::SetColumnComment)?;
            }
            check_new_column(capabilities, column)?;
        }
        if let Some(change) = &self.primary_key {
            permit(
                primary_key_permission(capabilities, original),
                key_column(change),
                DdlOperation::AlterPrimaryKey,
            )?;
        }
        check_new_indexes(ddl, &self.added_indexes)?;
        if !self.added_foreign_keys.is_empty() {
            require(capabilities.add_foreign_key, DdlOperation::AddForeignKey)?;
        }
        check_actions(ddl, &self.added_foreign_keys)
    }

    /// A convert widens types that a column restated after it would
    /// narrow again, and converts a key before the key moves.
    fn check_convert(&self) -> Result<(), BuildDdlError> {
        let changed = self
            .renamed_columns
            .iter()
            .map(|rename| rename.from.as_str())
            .chain(self.altered_columns.iter().map(|alteration| alteration.original.name()))
            .chain(self.primary_key.iter().map(key_column))
            .next();
        match changed {
            Some(column) => Err(BuildDdlError::Refused {
                column: column.to_owned(),
                operation: DdlOperation::AlterTableOptions,
                reason: RefusalReason::ColumnsConverted,
            }),
            None => Ok(()),
        }
    }
}

fn key_column(change: &PrimaryKeyChange) -> &str {
    change
        .to
        .first()
        .or_else(|| change.from.as_ref().and_then(|key| key.columns.first()))
        .map_or("", String::as_str)
}

/// Each attribute the edit changed has to be one the column takes.
fn check_alteration(
    ddl: &dyn DdlDialect,
    original: &TableDefinition,
    alteration: &ColumnAlteration,
) -> Result<(), BuildDdlError> {
    let permissions = ddl.column_capabilities(original, &alteration.original);
    let name = alteration.original.name();
    let changed = alteration.changed;
    let checks = [
        (
            changed.column_type,
            permissions.alter_type,
            DdlOperation::AlterColumnType,
        ),
        (
            changed.nullability,
            permissions.alter_nullability,
            DdlOperation::AlterColumnNullability,
        ),
        (
            changed.default,
            permissions.alter_default,
            DdlOperation::AlterColumnDefault,
        ),
        (
            changed.auto_increment,
            permissions.alter_auto_increment,
            DdlOperation::AlterAutoIncrement,
        ),
        (
            changed.comment,
            permissions.alter_comment,
            DdlOperation::SetColumnComment,
        ),
        (
            changed.collation,
            permissions.alter_collation,
            DdlOperation::AlterColumnCollation,
        ),
    ];
    for (changed, permission, operation) in checks {
        if changed {
            permit(permission, name, operation)?;
        }
    }
    Ok(())
}

/// A new column asks only for what the engine has: a default, NOT NULL
/// outside the primary key, and a character set or collation of its own.
pub(super) fn check_new_column(capabilities: &DdlCapabilities, column: &DraftColumn) -> Result<(), BuildDdlError> {
    if column.default != ColumnDefault::None {
        require(capabilities.column_defaults, DdlOperation::ColumnDefault)?;
    }
    if column.collation_edited() {
        require(capabilities.column_collations, DdlOperation::AlterColumnCollation)?;
    }
    if !column.nullable && !column.primary_key {
        require(capabilities.required_columns, DdlOperation::RequiredColumn)?;
    }
    Ok(())
}

pub(super) fn require(allowed: bool, operation: DdlOperation) -> Result<(), BuildDdlError> {
    match allowed {
        true => Ok(()),
        false => Err(BuildDdlError::Unsupported(operation)),
    }
}

fn permit(permission: Permission, column: &str, operation: DdlOperation) -> Result<(), BuildDdlError> {
    match permission {
        Permission::Allowed => Ok(()),
        Permission::Refused(reason) => Err(BuildDdlError::Refused {
            column: column.to_owned(),
            operation,
            reason,
        }),
    }
}

/// An expression key and a predicate are spliced into the statement as
/// typed, so each must be one expression the engine's parser reads, with
/// no comment and nothing after it.
pub(super) fn check_new_indexes(ddl: &dyn DdlDialect, indexes: &[IndexInfo]) -> Result<(), BuildDdlError> {
    let capabilities = ddl.capabilities();
    for index in indexes.iter().filter(|index| !index.primary) {
        require(capabilities.create_index, DdlOperation::CreateIndex)?;
        if index.keys.iter().any(|key| matches!(key, IndexKey::Expression { .. })) {
            require(capabilities.expression_index_keys, DdlOperation::IndexExpressionKey)?;
        }
        if index.keys.iter().any(IndexKey::descending) {
            require(capabilities.descending_index_keys, DdlOperation::DescendingIndexKey)?;
        }
        if index.predicate.is_some() {
            require(capabilities.partial_indexes, DdlOperation::PartialIndex)?;
        }
        let expressions = index
            .keys
            .iter()
            .filter_map(|key| match key {
                IndexKey::Expression { sql, .. } => Some(sql.as_str()),
                IndexKey::Column { .. } => None,
            })
            .chain(index.predicate.as_deref());
        for expression in expressions {
            ddl.sql_dialect()
                .parse_expression(expression)
                .map_err(|error| BuildDdlError::InvalidIndexExpression {
                    index: index.name.clone(),
                    error,
                })?;
        }
    }
    Ok(())
}

pub(super) fn check_actions(ddl: &dyn DdlDialect, keys: &[ForeignKeyInfo]) -> Result<(), BuildDdlError> {
    let refused = |accepted: &[ReferentialAction], action: Option<ReferentialAction>| {
        action.filter(|action| !accepted.contains(action))
    };
    keys.iter()
        .find_map(|key| {
            refused(ddl.referential_actions(), key.on_delete).or_else(|| refused(ddl.update_actions(), key.on_update))
        })
        .map_or(Ok(()), |action| Err(BuildDdlError::ReferentialAction(action)))
}
