use super::catalog_plans::{catalog_name, check_database_draft, named, refuse_drop_options, refuse_options};
use super::ddl_sql::{foreign_key_sql, stated_index_sql};
use super::maintenance::{MaintenanceInfo, MaintenanceOptions, MaintenanceTarget};
use super::{
    BuildDdlError, CatalogCapabilities, CatalogOption, ColumnCapabilities, ColumnDefinition, ColumnReorder,
    DatabaseDraft, DdlCapabilities, DdlOperation, DdlPlan, DraftColumn, DropDatabaseOptions, DropSchemaOptions,
    DropTableOptions, DroppableObject, IndexStatement, Permission, ReferentialAction, SchemaDraft, TableChanges,
    TableDefinition, TableDraft, TruncateTableOptions,
};
use crate::dialect::SqlDialect;
use crate::foreign_key_info::ForeignKeyInfo;
use crate::meta::{IndexInfo, ObjectKind, TableRef};
use crate::write_ledger::WriteAtomicity;

/// What the script of a schema sync says around its statements.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptGuard {
    None,
    /// Where a table is copied or dropped, the foreign keys are off and
    /// one transaction holds all of it.
    ForeignKeysOff,
    /// The server promises neither foreign keys off nor a transaction
    /// from one statement to the next.
    StatementsAlone,
    /// A failure undoes every statement before it.
    Transaction {
        open: &'static str,
        close: &'static str,
    },
}

/// How one engine plans structure changes.
///
/// Reached through `SqlDialect::ddl`, which is `None` for an engine
/// whose structure the app does not edit. A plan is built against the
/// table's definition as one read returned it, so a statement that
/// restates a column, renames a key or drops a default by name has
/// everything it needs from the same moment.
///
/// Every plan refuses what `capabilities` and `column_capabilities`
/// refuse, with the same reasons the structure tab shows.
pub trait DdlDialect: Send + Sync + std::fmt::Debug {
    fn capabilities(&self) -> &DdlCapabilities;

    /// Whether a failed structure change on this server is undone. It is
    /// what the driver declares, unless a product behind the same driver
    /// differs: CockroachDB does behind PostgreSQL's.
    fn ddl_writes(&self, driver: WriteAtomicity) -> WriteAtomicity {
        driver
    }

    /// How a script of several changes is kept whole, since a person can
    /// run it where the app's own write does not guard it.
    fn script_guard(&self) -> ScriptGuard {
        ScriptGuard::None
    }

    /// The dialect that quotes, binds and parses for this engine.
    fn sql_dialect(&self) -> &dyn SqlDialect;

    /// What the engine takes for this table, where that depends on more
    /// than the engine: the structure tab offers a table-wide control,
    /// such as adding a foreign key, only where this allows it.
    fn table_capabilities(&self, _table: &TableDefinition) -> DdlCapabilities {
        *self.capabilities()
    }

    fn column_capabilities(&self, table: &TableDefinition, column: &ColumnDefinition) -> ColumnCapabilities {
        ColumnCapabilities::standard(self.capabilities(), table, column)
    }

    /// Whether one of the table's indexes can be dropped, where the
    /// table's `drop_index` allows it: an index a constraint owns may
    /// not be.
    fn index_removal(&self, _table: &TableDefinition, _index: &IndexInfo) -> Permission {
        Permission::Allowed
    }

    /// Types offered in the structure tab, most common first. Each one
    /// parses through `SqlDialect::parse_type`, and any other type can
    /// still be typed.
    fn type_suggestions(&self) -> &'static [&'static str];

    /// The type a column added in the structure tab starts with.
    fn default_column_type(&self) -> &'static str;

    /// The actions a foreign key may take, in the order the UI offers
    /// them. The first is the SQL default.
    fn referential_actions(&self) -> &'static [ReferentialAction] {
        &ReferentialAction::ALL
    }

    // Oracle takes ON DELETE and has no ON UPDATE.
    fn update_actions(&self) -> &'static [ReferentialAction] {
        self.referential_actions()
    }

    /// Whether a foreign key can reference a table in another schema.
    /// Where it cannot, a key is offered only the tables of its own.
    fn references_other_schemas(&self) -> bool {
        true
    }

    // One column as CREATE TABLE writes it.
    fn column_definition(&self, _column: &DraftColumn) -> Result<String, BuildDdlError> {
        Err(BuildDdlError::Unsupported(DdlOperation::AddColumn))
    }

    fn foreign_key_definition(&self, table: &TableRef, key: &ForeignKeyInfo) -> String {
        foreign_key_sql(self.sql_dialect(), table, key)
    }

    fn plan_create_table(&self, draft: &TableDraft) -> Result<DdlPlan, BuildDdlError>;

    fn plan_alter_table(&self, original: &TableDefinition, changes: &TableChanges) -> Result<DdlPlan, BuildDdlError>;

    fn plan_drop_table(&self, table: &TableRef, options: DropTableOptions) -> Result<DdlPlan, BuildDdlError> {
        if options.cascade && !self.capabilities().drop_table_cascade {
            return Err(BuildDdlError::Unsupported(DdlOperation::DropTableCascade));
        }
        let if_exists = if options.if_exists { "IF EXISTS " } else { "" };
        let cascade = if options.cascade { " CASCADE" } else { "" };
        Ok(DdlPlan::from_sql([format!(
            "DROP TABLE {if_exists}{}{cascade}",
            self.sql_dialect().qualify(table)
        )]))
    }

    /// Drop a view, materialized view, foreign table or sequence, named by
    /// its own keyword, which every engine with the object refuses for
    /// another kind of the same name.
    fn plan_drop_object(
        &self,
        object: DroppableObject,
        name: &TableRef,
        options: DropTableOptions,
    ) -> Result<DdlPlan, BuildDdlError> {
        let capabilities = self.catalog_capabilities();
        if !capabilities.drops(object) {
            return Err(BuildDdlError::Unsupported(object.operation()));
        }
        if options.cascade && !capabilities.drop_object_cascade {
            return Err(BuildDdlError::Unsupported(DdlOperation::DropObjectCascade));
        }
        let if_exists = if options.if_exists { "IF EXISTS " } else { "" };
        let cascade = if options.cascade { " CASCADE" } else { "" };
        Ok(DdlPlan::from_sql([format!(
            "DROP {} {if_exists}{}{cascade}",
            object.keyword(),
            self.sql_dialect().qualify(name)
        )]))
    }

    // A function, a procedure or a trigger whose name alone says which.
    fn plan_drop_program(
        &self,
        _kind: ObjectKind,
        _name: &TableRef,
        _if_exists: bool,
    ) -> Result<DdlPlan, BuildDdlError> {
        Err(BuildDdlError::Unsupported(DdlOperation::DropProgram))
    }

    // A view, and a materialized view where the engine renames one. A table is renamed by `plan_alter_table`.
    fn plan_rename_object(&self, _kind: ObjectKind, _name: &TableRef, _to: &str) -> Result<DdlPlan, BuildDdlError> {
        Err(BuildDdlError::Unsupported(DdlOperation::RenameObject))
    }

    // An empty comment takes the one there away.
    fn plan_comment_on(&self, _kind: ObjectKind, _name: &TableRef, _comment: &str) -> Result<DdlPlan, BuildDdlError> {
        Err(BuildDdlError::Unsupported(DdlOperation::SetObjectComment))
    }

    fn plan_reorder_columns(
        &self,
        _table: &TableDefinition,
        _wanted: &[String],
    ) -> Result<ColumnReorder, BuildDdlError> {
        Err(BuildDdlError::Unsupported(DdlOperation::ReorderColumns))
    }

    // For a table whose rows came with their own numbers: the next one is after the highest.
    fn plan_restart_identity(&self, _table: &TableDefinition) -> Result<DdlPlan, BuildDdlError> {
        Err(BuildDdlError::Unsupported(DdlOperation::RestartIdentity))
    }

    /// What the engine does to whole tables, schemas and databases. The
    /// plans below refuse what this leaves out.
    fn catalog_capabilities(&self) -> CatalogCapabilities {
        CatalogCapabilities::default()
    }

    /// Whether the engine keeps this database for itself, so it is never
    /// offered for a drop: the server's own, and any it refuses to drop.
    fn protects_database(&self, _name: &str) -> bool {
        false
    }

    /// Whether the engine keeps this schema for itself, as SQL Server
    /// keeps `dbo` and DuckDB `main`.
    fn protects_schema(&self, _name: &str) -> bool {
        false
    }

    /// Empty the table and keep its definition.
    fn plan_truncate_table(&self, table: &TableRef, options: &TruncateTableOptions) -> Result<DdlPlan, BuildDdlError> {
        refuse_options(&self.catalog_capabilities(), options)?;
        let restart = if options.restart_identity {
            " RESTART IDENTITY"
        } else {
            ""
        };
        let cascade = if options.cascade { " CASCADE" } else { "" };
        Ok(DdlPlan::from_sql([format!(
            "TRUNCATE TABLE {}{restart}{cascade}",
            self.sql_dialect().qualify(table)
        )]))
    }

    fn plan_create_schema(&self, draft: &SchemaDraft) -> Result<DdlPlan, BuildDdlError> {
        let capabilities = self.catalog_capabilities();
        if !capabilities.create_schema {
            return Err(BuildDdlError::Unsupported(DdlOperation::CreateSchema));
        }
        if draft.owner.is_some() && !capabilities.schema_owner {
            return Err(BuildDdlError::Unsupported(DdlOperation::CatalogOwner));
        }
        let dialect = self.sql_dialect();
        let mut sql = format!(
            "CREATE SCHEMA {}",
            dialect.quote_identifier(named(&capabilities, CatalogOption::Name, &draft.name)?)
        );
        if let Some(owner) = &draft.owner {
            sql.push_str(" AUTHORIZATION ");
            sql.push_str(&dialect.quote_identifier(catalog_name(CatalogOption::Owner, owner)?));
        }
        Ok(DdlPlan::from_sql([sql]))
    }

    fn plan_drop_schema(&self, schema: &str, options: DropSchemaOptions) -> Result<DdlPlan, BuildDdlError> {
        let capabilities = self.catalog_capabilities();
        if !capabilities.drop_schema {
            return Err(BuildDdlError::Unsupported(DdlOperation::DropSchema));
        }
        if options.cascade && !capabilities.drop_schema_cascade {
            return Err(BuildDdlError::Unsupported(DdlOperation::DropSchemaCascade));
        }
        let cascade = if options.cascade { " CASCADE" } else { "" };
        Ok(DdlPlan::from_sql([format!(
            "DROP SCHEMA {}{cascade}",
            self.sql_dialect()
                .quote_identifier(catalog_name(CatalogOption::Name, schema)?)
        )]))
    }

    /// A new database with only its name. An engine that offers options
    /// writes them in its own override.
    fn plan_create_database(&self, draft: &DatabaseDraft) -> Result<DdlPlan, BuildDdlError> {
        let capabilities = self.catalog_capabilities();
        check_database_draft(&capabilities, draft)?;
        Ok(DdlPlan::for_databases([format!(
            "CREATE DATABASE {}",
            self.sql_dialect()
                .quote_identifier(named(&capabilities, CatalogOption::Name, &draft.name)?)
        )]))
    }

    fn plan_drop_database(&self, database: &str, options: &DropDatabaseOptions) -> Result<DdlPlan, BuildDdlError> {
        refuse_drop_options(&self.catalog_capabilities(), options)?;
        Ok(DdlPlan::for_databases([format!(
            "DROP DATABASE {}",
            self.sql_dialect()
                .quote_identifier(catalog_name(CatalogOption::Name, database)?)
        )]))
    }

    /// Statements that create the table as it is defined now: the
    /// server's own text where the engine keeps one, otherwise written
    /// from the definition.
    fn create_table_script(&self, definition: &TableDefinition) -> Result<DdlPlan, BuildDdlError> {
        self.plan_copy_table(definition)
    }

    /// Create `definition.table` with the columns, keys and indexes the
    /// definition has, which may have been read from another table. Each
    /// index's own statement already names the new table
    /// (`restated_index`).
    fn plan_copy_table(&self, definition: &TableDefinition) -> Result<DdlPlan, BuildDdlError> {
        let mut draft = TableDraft::from_definition(definition);
        let (stated, written) = stated_indexes(self.sql_dialect(), &definition.table, draft.indexes);
        draft.indexes = written;
        let mut plan = self.plan_create_table(&draft)?;
        plan.statements.extend(DdlPlan::from_sql(stated).statements);
        Ok(plan)
    }

    /// `plan_alter_table` for changes that copy another table's indexes.
    /// Each one goes in as its server stated it (`restated_index`), after
    /// the rest.
    fn plan_copy_changes(&self, original: &TableDefinition, changes: &TableChanges) -> Result<DdlPlan, BuildDdlError> {
        let table = changes.target(&original.table);
        let (stated, written) = stated_indexes(self.sql_dialect(), &table, changes.added_indexes.clone());
        let stated = DdlPlan::from_sql(stated);
        let rest = TableChanges {
            added_indexes: written,
            ..changes.clone()
        };
        if rest.is_empty() {
            return Ok(stated);
        }
        let mut plan = self.plan_alter_table(original, &rest)?;
        plan.statements.extend(stated.statements);
        Ok(plan)
    }

    /// An index of another table as `table` would have it, its statement
    /// included. `None` where the statement cannot be read: written from
    /// its keys, the index would be a different one.
    fn restated_index(&self, table: &TableRef, index: &IndexInfo) -> Option<IndexInfo> {
        let dialect = self.sql_dialect();
        let definition = match &index.definition {
            Some(sql) => Some(IndexStatement::read(sql, dialect.grammar())?.on_table(&dialect.qualify(table))),
            None => None,
        };
        Some(IndexInfo {
            definition,
            ..index.clone()
        })
    }

    /// Whether CREATE TABLE takes a foreign key to a table that is not
    /// there yet. Elsewhere the referenced table comes first.
    fn declares_missing_parents(&self) -> bool {
        false
    }

    /// The maintenance operations the engine offers, in the order the
    /// app lists them. An engine that offers none lists none, and the
    /// planner below refuses every operation.
    fn maintenance_operations(&self) -> Vec<MaintenanceInfo> {
        Vec::new()
    }

    /// The statements one maintenance operation runs. Refuses an
    /// operation the engine does not offer, a target the engine has no
    /// statement form for, and an option the operation does not take.
    fn plan_maintenance(
        &self,
        operation: DdlOperation,
        _options: &MaintenanceOptions,
        _target: &MaintenanceTarget,
    ) -> Result<DdlPlan, BuildDdlError> {
        Err(BuildDdlError::Unsupported(operation))
    }
}

/// The statements of the indexes a server stated, and the indexes only
/// their keys are known of. Written from its keys, one of the former
/// would lose its method, operator classes and storage.
fn stated_indexes(
    dialect: &dyn SqlDialect,
    table: &TableRef,
    indexes: Vec<IndexInfo>,
) -> (Vec<String>, Vec<IndexInfo>) {
    let mut stated = Vec::new();
    let mut written = Vec::new();
    for index in indexes {
        match stated_index_sql(dialect, table, &index) {
            Some(sql) => stated.push(sql),
            None => written.push(index),
        }
    }
    (stated, written)
}
