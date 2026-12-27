use std::fmt;

/// One kind of structure change, named in an error that refuses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DdlOperation {
    CreateTable,
    AlterTable,
    DropTable,
    DropTableCascade,
    DropView,
    DropMaterializedView,
    DropForeignTable,
    DropSequence,
    /// Dropping a view, foreign table or sequence with what depends on it.
    DropObjectCascade,
    RenameTable,
    AddColumn,
    /// SQLite refuses `ADD COLUMN ... NOT NULL` without a default,
    /// because the rows already there would have no value.
    AddRequiredColumnWithoutDefault,
    DropColumn,
    RenameColumn,
    AlterColumnType,
    AlterColumnNullability,
    AlterColumnDefault,
    AlterPrimaryKey,
    AlterAutoIncrement,
    SetColumnComment,
    /// A column's own character set or collation.
    AlterColumnCollation,
    /// The table's default character set and collation, a convert of its
    /// columns, or its next AUTO_INCREMENT value.
    AlterTableOptions,
    CreateIndex,
    IndexExpressionKey,
    DescendingIndexKey,
    PartialIndex,
    DropIndex,
    AddForeignKey,
    DropForeignKey,
    /// A default on a column, on an engine with no column defaults.
    ColumnDefault,
    /// The expression a column is computed from.
    GeneratedColumn,
    /// NOT NULL on a column outside the primary key, on an engine with
    /// no such constraint.
    RequiredColumn,
    TruncateTable,
    /// Emptying the tables whose foreign keys point at the table too.
    TruncateTableCascade,
    /// Starting a table's numbering again as it is emptied.
    TruncateRestartIdentity,
    CreateSchema,
    DropSchema,
    /// Dropping a schema with everything in it.
    DropSchemaCascade,
    /// An owner other than the user who creates a schema or database.
    CatalogOwner,
    CreateDatabase,
    DropDatabase,
    /// Closing the other sessions on a database so it can be dropped.
    DropDatabaseForce,
    /// Running the statement on every server of a cluster.
    OnCluster,
    /// Vacuuming a table, or the whole database, into a compact shape.
    Vacuum,
    /// Refreshing the planner's statistics for a table or a database.
    Analyze,
    /// Rebuilding a table's indexes, or the database's.
    Reindex,
    /// Rewriting a table in the order of its clustering index.
    Cluster,
    /// Optimizing a table, MySQL's vacuum and analyze in one.
    Optimize,
    /// Checking a table's integrity, MySQL's CHECK TABLE.
    Check,
    /// Repairing a table, MySQL's REPAIR TABLE.
    Repair,
    /// Checking the whole database file's integrity, SQLite's
    /// `PRAGMA integrity_check`.
    IntegrityCheck,
    DropProgram,
    RenameObject,
    SetObjectComment,
    ReorderColumns,
    RestartIdentity,
}

impl DdlOperation {
    /// A stable name an app words the operation by.
    pub fn code(self) -> &'static str {
        match self {
            Self::CreateTable => "create_table",
            Self::AlterTable => "alter_table",
            Self::DropTable => "drop_table",
            Self::DropTableCascade => "drop_table_cascade",
            Self::DropView => "drop_view",
            Self::DropMaterializedView => "drop_materialized_view",
            Self::DropForeignTable => "drop_foreign_table",
            Self::DropSequence => "drop_sequence",
            Self::DropObjectCascade => "drop_object_cascade",
            Self::RenameTable => "rename_table",
            Self::AddColumn => "add_column",
            Self::AddRequiredColumnWithoutDefault => "add_required_column_without_default",
            Self::DropColumn => "drop_column",
            Self::RenameColumn => "rename_column",
            Self::AlterColumnType => "alter_column_type",
            Self::AlterColumnNullability => "alter_column_nullability",
            Self::AlterColumnDefault => "alter_column_default",
            Self::AlterPrimaryKey => "alter_primary_key",
            Self::AlterAutoIncrement => "alter_auto_increment",
            Self::SetColumnComment => "set_column_comment",
            Self::AlterColumnCollation => "alter_column_collation",
            Self::AlterTableOptions => "alter_table_options",
            Self::CreateIndex => "create_index",
            Self::IndexExpressionKey => "index_expression_key",
            Self::DescendingIndexKey => "descending_index_key",
            Self::PartialIndex => "partial_index",
            Self::DropIndex => "drop_index",
            Self::AddForeignKey => "add_foreign_key",
            Self::DropForeignKey => "drop_foreign_key",
            Self::ColumnDefault => "column_default",
            Self::GeneratedColumn => "generated_column",
            Self::RequiredColumn => "required_column",
            Self::TruncateTable => "truncate_table",
            Self::TruncateTableCascade => "truncate_table_cascade",
            Self::TruncateRestartIdentity => "truncate_restart_identity",
            Self::CreateSchema => "create_schema",
            Self::DropSchema => "drop_schema",
            Self::DropSchemaCascade => "drop_schema_cascade",
            Self::CatalogOwner => "catalog_owner",
            Self::CreateDatabase => "create_database",
            Self::DropDatabase => "drop_database",
            Self::DropDatabaseForce => "drop_database_force",
            Self::OnCluster => "on_cluster",
            Self::Vacuum => "vacuum",
            Self::Analyze => "analyze",
            Self::Reindex => "reindex",
            Self::Cluster => "cluster",
            Self::Optimize => "optimize",
            Self::Check => "check",
            Self::Repair => "repair",
            Self::IntegrityCheck => "integrity_check",
            Self::DropProgram => "drop_program",
            Self::RenameObject => "rename_object",
            Self::SetObjectComment => "set_object_comment",
            Self::ReorderColumns => "reorder_columns",
            Self::RestartIdentity => "restart_identity",
        }
    }
}

impl fmt::Display for DdlOperation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::CreateTable => "creating a table",
            Self::AlterTable => "changing a table",
            Self::DropTable => "dropping a table",
            Self::DropTableCascade => "dropping a table with its dependents",
            Self::DropView => "dropping a view",
            Self::DropMaterializedView => "dropping a materialized view",
            Self::DropForeignTable => "dropping a foreign table",
            Self::DropSequence => "dropping a sequence",
            Self::DropObjectCascade => "dropping an object with its dependents",
            Self::RenameTable => "renaming a table",
            Self::AddColumn => "adding a column",
            Self::AddRequiredColumnWithoutDefault => "adding a NOT NULL column without a default",
            Self::DropColumn => "dropping a column",
            Self::RenameColumn => "renaming a column",
            Self::AlterColumnType => "changing a column's type",
            Self::AlterColumnNullability => "changing whether a column takes NULL",
            Self::AlterColumnDefault => "changing a column's default",
            Self::AlterPrimaryKey => "changing the primary key",
            Self::AlterAutoIncrement => "changing whether a column numbers itself",
            Self::SetColumnComment => "setting a column comment",
            Self::AlterColumnCollation => "changing a column's character set or collation",
            Self::AlterTableOptions => "changing the table's character set or AUTO_INCREMENT value",
            Self::CreateIndex => "creating an index",
            Self::IndexExpressionKey => "an index on an expression",
            Self::DescendingIndexKey => "a descending index key",
            Self::PartialIndex => "a partial index",
            Self::DropIndex => "dropping an index",
            Self::AddForeignKey => "adding a foreign key",
            Self::DropForeignKey => "dropping a foreign key",
            Self::ColumnDefault => "a column default",
            Self::GeneratedColumn => "a generated column",
            Self::RequiredColumn => "a column that refuses NULL outside the primary key",
            Self::TruncateTable => "emptying a table",
            Self::TruncateTableCascade => "emptying a table with the tables that reference it",
            Self::TruncateRestartIdentity => "restarting a table's numbering",
            Self::CreateSchema => "creating a schema",
            Self::DropSchema => "dropping a schema",
            Self::DropSchemaCascade => "dropping a schema with everything in it",
            Self::CatalogOwner => "naming an owner",
            Self::CreateDatabase => "creating a database",
            Self::DropDatabase => "dropping a database",
            Self::DropDatabaseForce => "closing other sessions on a database",
            Self::OnCluster => "running on a cluster",
            Self::Vacuum => "vacuuming a table",
            Self::Analyze => "analyzing a table",
            Self::Reindex => "rebuilding a table's indexes",
            Self::Cluster => "clustering a table",
            Self::Optimize => "optimizing a table",
            Self::Check => "checking a table",
            Self::Repair => "repairing a table",
            Self::IntegrityCheck => "checking the database's integrity",
            Self::DropProgram => "dropping a routine or trigger",
            Self::RenameObject => "renaming an object",
            Self::SetObjectComment => "setting an object's comment",
            Self::ReorderColumns => "changing the order of columns",
            Self::RestartIdentity => "restarting a table's numbering after its highest value",
        })
    }
}
