use tablepro_core::app_sql::{self, AppChangeRefusal, AppColumnDefinition, AppIdentity, AppTableChange};
use tablepro_core::ddl::{BuildDdlError, DdlOperation, DdlPlan, DropTableOptions};

use super::session::EngineSession;
use crate::catalog::TableName;
use crate::catalog_change::DroppableObjectTag;
use crate::designer::{
    ForeignKeyInput, IndexInput, SaveBlockerTag, blocker_tag, foreign_key_info, index_info, refused_build,
};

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

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineTableChange {
    Create {
        columns: Vec<EngineColumnDefinition>,
        key: Vec<String>,
        indexes: Vec<IndexInput>,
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
        index: IndexInput,
    },
    DropIndex {
        name: String,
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

impl EnginePlan {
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
                statements: plan.sql().into_iter().map(str::to_owned).collect(),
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

// Renaming a view, comments, dropping routines and triggers, moving columns and restarting an identity wait for the
// plans of the same names in `core::ddl`.
#[uniffi::export]
impl EngineSession {
    pub fn plan_table_change(&self, table: TableName, change: EngineTableChange) -> EnginePlan {
        let dialect = self.shared.connection.dialect();
        EnginePlan::of(app_sql::plan_table_change(&*dialect, &table.into(), &change.into()))
    }

    // A table is dropped by `plan_table_change`.
    pub fn plan_object_drop(&self, object: DroppableObjectTag, name: TableName) -> EnginePlan {
        let dialect = self.shared.connection.dialect();
        let plan = match dialect.ddl() {
            Some(ddl) => ddl.plan_drop_object(object.into(), &name.into(), DropTableOptions::default()),
            None => Err(BuildDdlError::Unsupported(DdlOperation::DropTable)),
        };
        EnginePlan::of(plan)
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
            generated_sql: column.generated_sql,
            comment: column.comment,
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
                indexes: indexes.into_iter().map(index_info).collect(),
                foreign_keys: foreign_keys.into_iter().map(foreign_key_info).collect(),
            },
            EngineTableChange::AddColumn { column } => Self::AddColumn(column.into()),
            EngineTableChange::ChangeColumn { from, to } => Self::ChangeColumn {
                from: from.into(),
                to: to.into(),
            },
            EngineTableChange::DropColumn { name } => Self::DropColumn(name),
            EngineTableChange::AddIndex { index } => Self::AddIndex(index_info(index)),
            EngineTableChange::DropIndex { name } => Self::DropIndex(name),
            EngineTableChange::AddForeignKey { key } => Self::AddForeignKey(foreign_key_info(key)),
            EngineTableChange::DropForeignKey { name } => Self::DropForeignKey(name),
            EngineTableChange::Rename { name } => Self::Rename(name),
            EngineTableChange::Drop { cascade } => Self::Drop { cascade },
            EngineTableChange::Truncate { cascade } => Self::Truncate { cascade },
        }
    }
}
