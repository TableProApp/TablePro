use std::sync::Arc;

use tablepro_core::app_sql::{
    self, AppChangeRefusal, AppColumnDefinition, AppDefaultOnNull, AppIdentity, AppTableChange,
};
use tablepro_core::ddl::{
    BuildDdlError, ColumnReorder, DdlDialect, DdlOperation, DdlPlan, DropTableOptions, DroppableObject,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{IndexInfo, ObjectKind};

use super::session::EngineSession;
use crate::cancel_token::CancelToken;
use crate::catalog::TableName;
use crate::catalog_change::DroppableObjectTag;
use crate::designer::{ForeignKeyInput, IndexKeyInput, SaveBlockerTag, blocker_tag, foreign_key_info, refused_build};
use crate::error::CoreError;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineColumnDefinition {
    pub name: String,
    pub type_name: String,
    pub nullable: bool,
    #[uniffi(default = None)]
    pub identity: Option<EngineIdentity>,
    // What follows DEFAULT: a literal with its quotes, or an expression.
    #[uniffi(default = None)]
    pub default_sql: Option<String>,
    #[uniffi(default = None)]
    pub default_on_null: Option<EngineDefaultOnNull>,
    // What the server computes the column from.
    #[uniffi(default = None)]
    pub generated_sql: Option<String>,
    #[uniffi(default = None)]
    pub comment: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineIdentity {
    Always,
    ByDefault,
}

// Where the default takes the place of a NULL that was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineDefaultOnNull {
    Insert,
    InsertAndUpdate,
}

impl From<AppDefaultOnNull> for EngineDefaultOnNull {
    fn from(on_null: AppDefaultOnNull) -> Self {
        match on_null {
            AppDefaultOnNull::Insert => Self::Insert,
            AppDefaultOnNull::InsertAndUpdate => Self::InsertAndUpdate,
        }
    }
}

impl From<EngineDefaultOnNull> for AppDefaultOnNull {
    fn from(on_null: EngineDefaultOnNull) -> Self {
        match on_null {
            EngineDefaultOnNull::Insert => Self::Insert,
            EngineDefaultOnNull::InsertAndUpdate => Self::InsertAndUpdate,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineIndex {
    pub name: String,
    // Set where it isn't the table's.
    #[uniffi(default = None)]
    pub schema: Option<String>,
    pub keys: Vec<IndexKeyInput>,
    pub unique: bool,
    pub primary: bool,
    #[uniffi(default = None)]
    pub predicate: Option<String>,
    // A constraint owns the index, and `name` is the constraint's.
    pub is_constraint: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineTableChange {
    Create {
        columns: Vec<EngineColumnDefinition>,
        key: Vec<String>,
        indexes: Vec<EngineIndex>,
        foreign_keys: Vec<ForeignKeyInput>,
    },
    AddColumn {
        column: EngineColumnDefinition,
    },
    ChangeColumn {
        from: EngineColumnDefinition,
        to: EngineColumnDefinition,
    },
    DropColumn {
        name: String,
    },
    AddIndex {
        index: EngineIndex,
    },
    // `schema` and `is_constraint` as the index was read.
    DropIndex {
        name: String,
        schema: Option<String>,
        is_constraint: bool,
    },
    AddForeignKey {
        key: ForeignKeyInput,
    },
    DropForeignKey {
        name: String,
    },
    Rename {
        name: String,
    },
    // `cascade` drops the foreign keys that point at the table too.
    Drop {
        cascade: bool,
        if_exists: bool,
    },
    // `cascade` empties the tables that point at it too.
    Truncate {
        cascade: bool,
    },
}

// The statements to run in order, none where nothing changed, or why the engine can't.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EnginePlan {
    pub statements: Vec<String>,
    pub refusal: Option<SaveBlockerTag>,
}

// `undo` puts back the columns that a reorder stopped halfway left out.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EngineColumnReorder {
    pub plan: EnginePlan,
    pub undo: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineProgramKind {
    Function,
    Procedure,
    Trigger,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EngineRelationKind {
    Table,
    View,
    MaterializedView,
}

impl EnginePlan {
    fn unsupported(operation: DdlOperation) -> Self {
        Self::refused(BuildDdlError::Unsupported(operation).into())
    }

    pub(super) fn refused(refusal: AppChangeRefusal) -> Self {
        Self {
            statements: Vec::new(),
            refusal: Some(match refusal {
                AppChangeRefusal::Blocked(blocker) => blocker_tag(blocker, None),
                AppChangeRefusal::Build(error) => refused_build(error, DdlOperation::AlterTable),
            }),
        }
    }

    pub(super) fn of<Refusal: Into<AppChangeRefusal>>(plan: Result<DdlPlan, Refusal>) -> Self {
        match plan {
            Ok(plan) => Self {
                statements: statements(&plan),
                refusal: None,
            },
            Err(refusal) => Self::refused(refusal.into()),
        }
    }

    fn one(sql: Result<String, AppChangeRefusal>) -> Self {
        match sql {
            Ok(sql) => Self {
                statements: vec![sql],
                refusal: None,
            },
            Err(refusal) => Self::refused(refusal),
        }
    }
}

#[uniffi::export]
impl EngineSession {
    pub fn plan_table_change(&self, table: TableName, change: EngineTableChange) -> EnginePlan {
        let dialect = self.shared.connection.dialect();
        EnginePlan::of(app_sql::plan_table_change(&*dialect, &table.into(), &change.into()))
    }

    // A table is dropped by `plan_table_change`.
    pub fn plan_object_drop(&self, object: DroppableObjectTag, name: TableName, if_exists: bool) -> EnginePlan {
        self.planned(DroppableObject::from(object).operation(), |ddl| {
            let options = DropTableOptions {
                if_exists,
                ..DropTableOptions::default()
            };
            ddl.plan_drop_object(object.into(), &name.into(), options)
        })
    }

    pub fn plan_program_drop(&self, kind: EngineProgramKind, name: TableName, if_exists: bool) -> EnginePlan {
        self.planned(DdlOperation::DropProgram, |ddl| {
            ddl.plan_drop_program(kind.into(), &name.into(), if_exists)
        })
    }

    // An empty comment takes the one there away. A column's comment goes with `plan_table_change`.
    pub fn plan_comment(&self, kind: EngineRelationKind, name: TableName, comment: String) -> EnginePlan {
        self.planned(DdlOperation::SetObjectComment, |ddl| {
            ddl.plan_comment_on(kind.into(), &name.into(), &comment)
        })
    }

    // For a table whose rows came with their own numbers: each identity goes on after the highest. No statements
    // where no column has one.
    pub fn plan_identity_restart(&self, table: TableName, columns: Vec<EngineColumnDefinition>) -> EnginePlan {
        let dialect = self.shared.connection.dialect();
        let columns: Vec<AppColumnDefinition> = columns.into_iter().map(Into::into).collect();
        EnginePlan::of(app_sql::plan_identity_restart(&*dialect, &table.into(), &columns))
    }

    // Reads the table first. `wanted` names every column that is not hidden, in the order to have.
    pub async fn plan_column_reorder(
        &self,
        table: TableName,
        wanted: Vec<String>,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<EngineColumnReorder, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let table = connection.fetch_table_definition(&table.into(), options).await?;
            let dialect = connection.dialect();
            let reorder = ddl_of(&*dialect, DdlOperation::ReorderColumns)
                .and_then(|ddl| ddl.plan_reorder_columns(&table, &wanted));
            Ok(match reorder {
                Ok(ColumnReorder { plan, compensation }) => EngineColumnReorder {
                    undo: statements(&compensation),
                    plan: EnginePlan::of::<BuildDdlError>(Ok(plan)),
                },
                Err(refusal) => EngineColumnReorder {
                    plan: EnginePlan::refused(refusal.into()),
                    undo: Vec::new(),
                },
            })
        })
        .await
    }

    // Asks the server first where a rename could reach something else of that name, and refuses then. A table is
    // renamed by `plan_table_change`.
    pub async fn plan_view_rename(
        &self,
        view: TableName,
        name: String,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<EnginePlan, CoreError> {
        self.on_catalog(cancel, |connection, options| async move {
            let dialect = connection.dialect();
            let plan = ddl_of(&*dialect, DdlOperation::RenameObject)
                .and_then(|ddl| ddl.plan_rename_object(ObjectKind::View, &view.into(), &name));
            if let Ok(DdlPlan {
                precondition: Some(check),
                ..
            }) = &plan
                && connection.count_rows(&check.probe, options).await? != check.rows
            {
                return Ok(EnginePlan::unsupported(DdlOperation::RenameObject));
            }
            Ok(EnginePlan::of(plan))
        })
        .await
    }

    // One column as CREATE TABLE writes it, for the person to copy.
    pub fn column_definition(&self, column: EngineColumnDefinition) -> EnginePlan {
        let dialect = self.shared.connection.dialect();
        EnginePlan::one(app_sql::column_definition_sql(&*dialect, &column.into()))
    }

    pub fn foreign_key_definition(&self, key: ForeignKeyInput) -> EnginePlan {
        let dialect = self.shared.connection.dialect();
        EnginePlan::one(app_sql::foreign_key_definition_sql(&*dialect, &foreign_key_info(key)))
    }
}

impl EngineSession {
    fn planned<Build>(&self, operation: DdlOperation, build: Build) -> EnginePlan
    where
        Build: FnOnce(&dyn DdlDialect) -> Result<DdlPlan, BuildDdlError>,
    {
        let dialect = self.shared.connection.dialect();
        EnginePlan::of(ddl_of(&*dialect, operation).and_then(build))
    }
}

fn ddl_of(dialect: &dyn SqlDialect, operation: DdlOperation) -> Result<&dyn DdlDialect, BuildDdlError> {
    dialect.ddl().ok_or(BuildDdlError::Unsupported(operation))
}

fn statements(plan: &DdlPlan) -> Vec<String> {
    plan.sql().into_iter().map(str::to_owned).collect()
}

impl From<EngineProgramKind> for ObjectKind {
    fn from(kind: EngineProgramKind) -> Self {
        match kind {
            EngineProgramKind::Function => Self::Function,
            EngineProgramKind::Procedure => Self::Procedure,
            EngineProgramKind::Trigger => Self::Trigger,
        }
    }
}

impl From<EngineRelationKind> for ObjectKind {
    fn from(kind: EngineRelationKind) -> Self {
        match kind {
            EngineRelationKind::Table => Self::Table,
            EngineRelationKind::View => Self::View,
            EngineRelationKind::MaterializedView => Self::MaterializedView,
        }
    }
}

impl From<EngineColumnDefinition> for AppColumnDefinition {
    fn from(column: EngineColumnDefinition) -> Self {
        Self {
            name: column.name,
            type_name: column.type_name,
            nullable: column.nullable,
            identity: column.identity.map(|identity| match identity {
                EngineIdentity::Always => AppIdentity::Always,
                EngineIdentity::ByDefault => AppIdentity::ByDefault,
            }),
            default_sql: column.default_sql,
            default_on_null: column.default_on_null.map(Into::into),
            generated_sql: column.generated_sql,
            comment: column.comment,
        }
    }
}

impl From<&IndexInfo> for EngineIndex {
    fn from(index: &IndexInfo) -> Self {
        Self {
            name: index.name.clone(),
            schema: index.schema.clone(),
            keys: index.keys.iter().cloned().map(Into::into).collect(),
            unique: index.unique,
            primary: index.primary,
            predicate: index.predicate.clone(),
            is_constraint: index.constraint.is_some(),
        }
    }
}

impl From<EngineIndex> for IndexInfo {
    fn from(index: EngineIndex) -> Self {
        Self {
            name: index.name,
            keys: index.keys.into_iter().map(Into::into).collect(),
            unique: index.unique,
            primary: index.primary,
            schema: index.schema,
            predicate: index.predicate,
            definition: None,
            constraint: index.is_constraint.then(String::new),
        }
    }
}

impl From<EngineTableChange> for AppTableChange {
    fn from(change: EngineTableChange) -> Self {
        match change {
            EngineTableChange::Create {
                columns,
                key,
                indexes,
                foreign_keys,
            } => Self::Create {
                columns: columns.into_iter().map(Into::into).collect(),
                key,
                indexes: indexes.into_iter().map(Into::into).collect(),
                foreign_keys: foreign_keys.into_iter().map(foreign_key_info).collect(),
            },
            EngineTableChange::AddColumn { column } => Self::AddColumn(column.into()),
            EngineTableChange::ChangeColumn { from, to } => Self::ChangeColumn {
                from: from.into(),
                to: to.into(),
            },
            EngineTableChange::DropColumn { name } => Self::DropColumn(name),
            EngineTableChange::AddIndex { index } => Self::AddIndex(index.into()),
            EngineTableChange::DropIndex {
                name,
                schema,
                is_constraint,
            } => Self::DropIndex {
                name,
                schema,
                is_constraint,
            },
            EngineTableChange::AddForeignKey { key } => Self::AddForeignKey(foreign_key_info(key)),
            EngineTableChange::DropForeignKey { name } => Self::DropForeignKey(name),
            EngineTableChange::Rename { name } => Self::Rename(name),
            EngineTableChange::Drop { cascade, if_exists } => Self::Drop { cascade, if_exists },
            EngineTableChange::Truncate { cascade } => Self::Truncate { cascade },
        }
    }
}
