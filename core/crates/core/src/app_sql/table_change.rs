use crate::column::{ColumnDefault, ColumnInfo, ColumnType, SqlExpression};
use crate::ddl::{
    BuildDdlError, ChangedAttributes, ColumnAlteration, ColumnAttributes, ColumnDefinition, ColumnRename, DdlDialect,
    DdlOperation, DdlPlan, DraftColumn, DraftProblem, DraftType, DropTableOptions, GeneratedColumn, GeneratedStorage,
    IdentityStyle, PrimaryKeyConstraint, RefusalReason, SaveBlocker, TableChanges, TableDefinition, TableDraft,
    TruncateTableOptions, UnmodeledAttribute,
};
use crate::dialect::SqlDialect;
use crate::foreign_key_info::ForeignKeyInfo;
use crate::meta::{IndexInfo, TableRef};

// A column as an app's own structure editor holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppColumnDefinition {
    pub name: String,
    pub type_name: String,
    pub nullable: bool,
    pub identity: Option<AppIdentity>,
    // What follows DEFAULT: a literal with its quotes, or an expression.
    pub default_sql: Option<String>,
    pub default_on_null: Option<AppDefaultOnNull>,
    // What the server computes the column from.
    pub generated_sql: Option<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppIdentity {
    Always,
    ByDefault,
}

// Where the default takes the place of a NULL that was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppDefaultOnNull {
    Insert,
    InsertAndUpdate,
}

impl AppDefaultOnNull {
    const ALL: [Self; 2] = [Self::Insert, Self::InsertAndUpdate];

    // What a column that has it lists as its one attribute with no model.
    fn clause(self) -> &'static str {
        match self {
            Self::Insert => "DEFAULT ON NULL",
            Self::InsertAndUpdate => "DEFAULT ON NULL FOR INSERT AND UPDATE",
        }
    }

    pub fn of(attributes: &ColumnAttributes) -> Option<Self> {
        let clause = attributes.unmodeled.first()?.name.as_str();
        Self::ALL.into_iter().find(|on_null| on_null.clause() == clause)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum AppTableChange {
    Create {
        columns: Vec<AppColumnDefinition>,
        key: Vec<String>,
        indexes: Vec<IndexInfo>,
        foreign_keys: Vec<ForeignKeyInfo>,
    },
    AddColumn(AppColumnDefinition),
    ChangeColumn {
        from: AppColumnDefinition,
        to: AppColumnDefinition,
    },
    DropColumn(String),
    AddIndex(IndexInfo),
    // An index a constraint owns goes with the constraint, under the constraint's name.
    DropIndex {
        name: String,
        schema: Option<String>,
        is_constraint: bool,
    },
    AddForeignKey(ForeignKeyInfo),
    DropForeignKey(String),
    Rename(String),
    Drop {
        cascade: bool,
        if_exists: bool,
    },
    Truncate {
        cascade: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum AppChangeRefusal {
    Blocked(SaveBlocker),
    Build(BuildDdlError),
}

impl From<BuildDdlError> for AppChangeRefusal {
    fn from(error: BuildDdlError) -> Self {
        Self::Build(error)
    }
}

// The app names what it changes and not the table around it, so nothing here says whether the rest of the table allows
// it. The server does.
pub fn plan_table_change(
    dialect: &dyn SqlDialect,
    table: &TableRef,
    change: &AppTableChange,
) -> Result<DdlPlan, AppChangeRefusal> {
    let ddl = dialect
        .ddl()
        .ok_or(BuildDdlError::Unsupported(DdlOperation::AlterTable))?;
    let mut original = known_table(table);
    let mut changes = TableChanges::default();
    match change {
        AppTableChange::Create {
            columns,
            key,
            indexes,
            foreign_keys,
        } => return create(dialect, ddl, table, columns, key, indexes, foreign_keys),
        AppTableChange::Drop { cascade, if_exists } => {
            let options = DropTableOptions {
                cascade: *cascade,
                if_exists: *if_exists,
            };
            return Ok(ddl.plan_drop_table(table, options)?);
        }
        AppTableChange::Truncate { cascade } => {
            let options = TruncateTableOptions {
                cascade: *cascade,
                ..TruncateTableOptions::default()
            };
            return Ok(ddl.plan_truncate_table(table, &options)?);
        }
        AppTableChange::Rename(name) => changes.renamed_table = Some(name.clone()),
        AppTableChange::AddColumn(column) => changes.added_columns.push(new_column(dialect, column)?),
        AppTableChange::DropColumn(name) => {
            let column = ColumnDefinition::new(
                column_info(name, ColumnType::unknown(), true),
                ColumnAttributes::default(),
            );
            original.columns.push(column.clone());
            changes.dropped_columns.push(column);
        }
        AppTableChange::ChangeColumn { from, to } => {
            let before = definition(dialect, from);
            let draft = changed_column(dialect, from, to, &before)?;
            let mut changed = ChangedAttributes::between(&before, &draft);
            changed.default |= from.default_on_null != to.default_on_null;
            // The clause is what keeps NULL out, so the engine settles that too as it takes the clause away.
            changed.nullability &= from.default_on_null.is_none() || to.default_on_null.is_some();
            if changed.any() {
                changes.altered_columns.push(ColumnAlteration {
                    original: before.clone(),
                    draft,
                    changed,
                });
            }
            if from.name != to.name {
                changes.renamed_columns.push(ColumnRename {
                    from: from.name.clone(),
                    to: to.name.clone(),
                });
            }
            original.columns.push(before);
        }
        AppTableChange::AddIndex(index) => changes.added_indexes.push(index.clone()),
        AppTableChange::DropIndex {
            name,
            schema,
            is_constraint,
        } => {
            let index = named_index(name, schema.clone(), *is_constraint);
            original.indexes.push(index.clone());
            changes.dropped_indexes.push(index);
        }
        AppTableChange::AddForeignKey(key) => changes.added_foreign_keys.push(unnamed_or_named(key)),
        AppTableChange::DropForeignKey(name) => changes.dropped_foreign_keys.push(named_key(name)),
    }
    if changes.is_empty() {
        return Ok(DdlPlan::from_sql([]));
    }
    Ok(ddl.plan_alter_table(&original, &changes)?)
}

// For a table whose rows came with their own numbers.
pub fn plan_identity_restart(
    dialect: &dyn SqlDialect,
    table: &TableRef,
    columns: &[AppColumnDefinition],
) -> Result<DdlPlan, BuildDdlError> {
    let ddl = dialect
        .ddl()
        .ok_or(BuildDdlError::Unsupported(DdlOperation::RestartIdentity))?;
    let mut table = known_table(table);
    table.columns = columns.iter().map(|column| definition(dialect, column)).collect();
    ddl.plan_restart_identity(&table)
}

// One column as CREATE TABLE writes it, for the person to copy.
pub fn column_definition_sql(
    dialect: &dyn SqlDialect,
    column: &AppColumnDefinition,
) -> Result<String, AppChangeRefusal> {
    let ddl = dialect
        .ddl()
        .ok_or(BuildDdlError::Unsupported(DdlOperation::AddColumn))?;
    Ok(ddl.column_definition(&new_column(dialect, column)?)?)
}

pub fn foreign_key_definition_sql(dialect: &dyn SqlDialect, key: &ForeignKeyInfo) -> Result<String, AppChangeRefusal> {
    let ddl = dialect
        .ddl()
        .ok_or(BuildDdlError::Unsupported(DdlOperation::AddForeignKey))?;
    Ok(ddl.foreign_key_definition(&TableRef::new(None, ""), &unnamed_or_named(key)))
}

fn create(
    dialect: &dyn SqlDialect,
    ddl: &dyn DdlDialect,
    table: &TableRef,
    columns: &[AppColumnDefinition],
    key: &[String],
    indexes: &[IndexInfo],
    foreign_keys: &[ForeignKeyInfo],
) -> Result<DdlPlan, AppChangeRefusal> {
    let mut draft = TableDraft::new(table.clone());
    for column in columns {
        let mut column = new_column(dialect, column)?;
        column.primary_key = key.contains(&column.name);
        // A key's column is NOT NULL whatever the app says of it, which the draft would refuse.
        column.nullable &= !column.primary_key;
        draft.columns.push(column);
    }
    if let Some(missing) = key.iter().find(|name| draft.column(name).is_none()) {
        return Err(BuildDdlError::Draft(DraftProblem::ColumnInUse {
            column: missing.clone(),
            used_by: vec!["PRIMARY KEY".to_owned()],
        })
        .into());
    }
    draft.key_order = key.to_vec();
    draft.indexes = indexes.to_vec();
    draft.foreign_keys = foreign_keys.iter().map(unnamed_or_named).collect();
    Ok(ddl.plan_create_table(&draft)?)
}

fn new_column(dialect: &dyn SqlDialect, column: &AppColumnDefinition) -> Result<DraftColumn, AppChangeRefusal> {
    let mut stated = definition(dialect, column);
    if column.identity == Some(AppIdentity::ByDefault) {
        // The engine's own form for a new column, which also numbers a row that says NULL.
        stated.attributes.identity = IdentityStyle::None;
    }
    Ok(DraftColumn {
        // Carries the kind of identity and the expression, which a draft has no words of its own for.
        original: Some(stated),
        nullable: column.nullable,
        auto_increment: column.identity.is_some(),
        default: typed_default(dialect, column)?,
        comment: column.comment.clone(),
        ..DraftColumn::new(&column.name, DraftType::Typed(column.type_name.clone()))
    })
}

fn changed_column(
    dialect: &dyn SqlDialect,
    from: &AppColumnDefinition,
    to: &AppColumnDefinition,
    before: &ColumnDefinition,
) -> Result<DraftColumn, AppChangeRefusal> {
    let refused = |operation, reason| BuildDdlError::Refused {
        column: from.name.clone(),
        operation,
        reason,
    };
    if from.generated_sql != to.generated_sql {
        return Err(refused(DdlOperation::AlterColumnDefault, RefusalReason::GeneratedColumn).into());
    }
    if let (Some(from), Some(to)) = (from.identity, to.identity)
        && from != to
    {
        return Err(refused(DdlOperation::AlterAutoIncrement, RefusalReason::IdentityColumn).into());
    }
    let replaces_null = from.default_on_null != to.default_on_null;
    if replaces_null && to.identity.is_some() {
        return Err(refused(DdlOperation::AlterAutoIncrement, RefusalReason::IdentityColumn).into());
    }
    let mut original = before.clone();
    original.attributes.unmodeled = on_null_clause(to);
    let column_type = match from.type_name.trim().eq_ignore_ascii_case(to.type_name.trim()) {
        true => DraftType::Catalog(before.info.column_type.clone()),
        false => DraftType::Typed(to.type_name.clone()),
    };
    let default = match from.default_sql == to.default_sql {
        true => before.info.default.clone(),
        false => typed_default(dialect, to)?,
    };
    Ok(DraftColumn {
        original: Some(original),
        nullable: to.nullable,
        auto_increment: to.identity.is_some(),
        default,
        comment: to.comment.clone(),
        ..DraftColumn::new(&to.name, column_type)
    })
}

fn typed_default(dialect: &dyn SqlDialect, column: &AppColumnDefinition) -> Result<ColumnDefault, AppChangeRefusal> {
    let Some(sql) = column.default_sql.as_deref().filter(|sql| !sql.trim().is_empty()) else {
        return Ok(ColumnDefault::None);
    };
    dialect
        .parse_expression(sql)
        .map(ColumnDefault::Expression)
        .map_err(|_| AppChangeRefusal::Blocked(SaveBlocker::UnparsedDefault(column.name.clone())))
}

fn definition(dialect: &dyn SqlDialect, column: &AppColumnDefinition) -> ColumnDefinition {
    let column_type = dialect
        .parse_type(&column.type_name)
        .unwrap_or_else(|_| ColumnType::unknown());
    let default = column.default_sql.as_deref().map_or(ColumnDefault::None, |sql| {
        ColumnDefault::Expression(SqlExpression::from_catalog_text(sql))
    });
    let generated = column.generated_sql.as_deref().map(|sql| GeneratedColumn {
        expression: SqlExpression::from_catalog_text(sql),
        storage: GeneratedStorage::Virtual,
    });
    ColumnDefinition::new(
        ColumnInfo {
            is_auto_increment: column.identity.is_some(),
            is_generated: generated.is_some(),
            default,
            comment: column.comment.clone(),
            ..column_info(&column.name, column_type, column.nullable)
        },
        ColumnAttributes {
            identity: match column.identity {
                None => IdentityStyle::None,
                Some(AppIdentity::ByDefault) => IdentityStyle::GeneratedByDefault,
                Some(AppIdentity::Always) => IdentityStyle::GeneratedAlways,
            },
            generated,
            unmodeled: on_null_clause(column),
            ..ColumnAttributes::default()
        },
    )
}

fn on_null_clause(column: &AppColumnDefinition) -> Vec<UnmodeledAttribute> {
    let clause = column.default_on_null.map(AppDefaultOnNull::clause);
    clause.map(UnmodeledAttribute::new).into_iter().collect()
}

fn column_info(name: &str, column_type: ColumnType, nullable: bool) -> ColumnInfo {
    ColumnInfo {
        name: name.to_owned(),
        nullable,
        ..super::parameter::column(column_type)
    }
}

fn known_table(table: &TableRef) -> TableDefinition {
    TableDefinition {
        table: table.clone(),
        columns: Vec::new(),
        primary_key: None::<PrimaryKeyConstraint>,
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        inbound_foreign_keys: Vec::new(),
        source: None,
        options: None,
        partitioning: None,
        unseen: Vec::new(),
    }
}

fn named_index(name: &str, schema: Option<String>, is_constraint: bool) -> IndexInfo {
    IndexInfo {
        schema,
        name: name.to_owned(),
        keys: Vec::new(),
        unique: false,
        primary: false,
        predicate: None,
        definition: None,
        constraint: is_constraint.then(String::new),
    }
}

fn named_key(name: &str) -> ForeignKeyInfo {
    ForeignKeyInfo {
        name: name.to_owned(),
        columns: Vec::new(),
        ref_schema: None,
        ref_table: String::new(),
        ref_columns: Vec::new(),
        on_delete: None,
        on_update: None,
        details: crate::ddl::ForeignKeyDetails::NONE,
    }
}

// A key without a name takes the one the server makes up.
fn unnamed_or_named(key: &ForeignKeyInfo) -> ForeignKeyInfo {
    let mut key = key.clone();
    key.details.unnamed |= key.name.is_empty();
    key
}
