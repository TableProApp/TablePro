//! How SQLite plans structure changes: its own ALTER TABLE where that
//! can make the change, and a rebuild of the table where it cannot.

mod column_constraint_segment;
mod create_table_source;
mod declared_shape;
mod expression_columns;
mod listed_columns;
mod maintenance;
mod native_change_rules;
mod rebuild_plan;
mod source_element;
mod source_read_error;

use tablepro_core::column::{ColumnDefault, ColumnType};
use tablepro_core::ddl::ddl_sql::{column_list, default_sql, index_keys_sql, parenthesized};
use tablepro_core::ddl::{
    BuildDdlError, CatalogCapabilities, ColumnCapabilities, ColumnDefinition, DdlCapabilities, DdlDialect,
    DdlOperation, DdlPlan, DdlPrecondition, DraftColumn, DropTableOptions, GeneratedStorage, MaintenanceInfo,
    MaintenanceOptions, MaintenanceTarget, Permission, RefusalReason, SchemaObjectKind, ScriptGuard, TableChanges,
    TableDefinition, TableDraft, TruncateTableOptions, refuse_options,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{IndexInfo, TableRef};
use tablepro_core::statement::{Statement, StatementBuilder};
use tablepro_core::{ForeignKeyInfo, Value};

use self::create_table_source::CreateTableSource;
pub(crate) use self::create_table_source::{
    DeclaredComparisons, declared_descending_key, declared_foreign_key_names, declared_foreign_keys,
    foreign_key_list_bytes, generated_expression_texts,
};
use self::declared_shape::readable;
use crate::catalog::{MAIN_SCHEMA, except_d1_tables};
use crate::dialect::{SqliteDialect, SqliteHost};

/// A change ALTER TABLE cannot make rebuilds the table, so every change
/// is offered. The rebuild needs the table's stored CREATE TABLE, and
/// `table_capabilities` and `column_capabilities` refuse the changes
/// only a rebuild makes when that text cannot be read.
static CAPABILITIES: DdlCapabilities = DdlCapabilities {
    create_table: true,
    rename_table: true,
    add_column: true,
    drop_column: true,
    rename_column: true,
    alter_column_type: true,
    alter_column_nullability: true,
    alter_column_default: true,
    alter_primary_key: true,
    alter_auto_increment: true,
    // AUTOINCREMENT belongs to the INTEGER PRIMARY KEY.
    auto_increment_outside_primary_key: false,
    create_index: true,
    drop_index: true,
    expression_index_keys: true,
    descending_index_keys: true,
    partial_indexes: true,
    add_foreign_key: true,
    drop_foreign_key: true,
    column_comments: false,
    drop_table_cascade: false,
    column_defaults: true,
    required_columns: true,
    declared_column_order: true,
    column_collations: false,
    table_options: false,
};

const TYPE_SUGGESTIONS: &[&str] = &[
    "INTEGER", "TEXT", "REAL", "BLOB", "NUMERIC", "BOOLEAN", "DATETIME", "DATE",
];

impl DdlDialect for SqliteDialect {
    fn capabilities(&self) -> &DdlCapabilities {
        &CAPABILITIES
    }

    fn sql_dialect(&self) -> &dyn SqlDialect {
        self
    }

    fn script_guard(&self) -> ScriptGuard {
        match self.host() {
            SqliteHost::Library => ScriptGuard::ForeignKeysOff,
            SqliteHost::LibSqlServer | SqliteHost::D1 => ScriptGuard::StatementsAlone,
        }
    }

    /// On D1 and without a readable CREATE TABLE no rebuild runs, so no foreign key
    /// is added or dropped and the key stays where it is.
    fn table_capabilities(&self, table: &TableDefinition) -> DdlCapabilities {
        match self.rebuilds() && readable(table) {
            true => CAPABILITIES,
            false => DdlCapabilities {
                alter_primary_key: false,
                add_foreign_key: false,
                drop_foreign_key: false,
                ..CAPABILITIES
            },
        }
    }

    /// The rebuild writes a new type or nullability beside a generated
    /// column's expression rather than restating the column, so neither
    /// loses the expression.
    fn column_capabilities(&self, table: &TableDefinition, column: &ColumnDefinition) -> ColumnCapabilities {
        let mut permissions = ColumnCapabilities::standard(&CAPABILITIES, table, column);
        let rebuildable = Permission::unless(self.rebuilds(), RefusalReason::EngineUnsupported)
            .and(|| Permission::unless(readable(table), RefusalReason::UnreadableDefinition));
        let rebuild = || rebuildable.clone();
        permissions.alter_type = rebuild();
        permissions.alter_nullability = rebuild();
        permissions.alter_default = permissions.alter_default.and(rebuild);
        permissions.alter_primary_key = permissions.alter_primary_key.and(rebuild);
        permissions.alter_auto_increment = permissions.alter_auto_increment.and(rebuild);
        permissions
    }

    /// The parent of a key is written bare and looked for in the child's
    /// own schema, so a table of an attached database cannot be one.
    fn references_other_schemas(&self) -> bool {
        false
    }

    fn type_suggestions(&self) -> &'static [&'static str] {
        TYPE_SUGGESTIONS
    }

    fn default_column_type(&self) -> &'static str {
        "TEXT"
    }

    /// An index SQLite made for a UNIQUE has no statement and goes only
    /// with its table.
    fn index_removal(&self, _table: &TableDefinition, index: &IndexInfo) -> Permission {
        Permission::unless(!constraint_index(index), RefusalReason::EngineUnsupported)
    }

    /// Foreign keys are declared inside CREATE TABLE, and the
    /// connection's `foreign_keys` setting enforces them.
    fn plan_create_table(&self, draft: &TableDraft) -> Result<DdlPlan, BuildDdlError> {
        draft.check_create(self)?;
        let table = TableRef::new(draft.table.schema.clone(), draft.table.name.trim());
        let key = draft.primary_key();
        // AUTOINCREMENT is only legal on the column's own PRIMARY KEY
        // clause, which also makes it the rowid alias.
        let inline_key = match key.as_slice() {
            [only] => draft
                .column(only)
                .filter(|column| column.auto_increment)
                .map(|column| column.name.as_str()),
            _ => None,
        };
        let mut definitions = draft
            .columns
            .iter()
            .map(|column| self.column_definition(column, inline_key == Some(column.name.as_str())))
            .collect::<Result<Vec<_>, _>>()?;
        if inline_key.is_none() && !key.is_empty() {
            let key: Vec<String> = key.into_iter().map(str::to_owned).collect();
            definitions.push(format!("PRIMARY KEY ({})", column_list(self, &key)));
        }
        definitions.extend(
            draft
                .foreign_keys
                .iter()
                .map(|key| foreign_key_constraint(self, key, &key.columns)),
        );
        let mut statements = vec![format!(
            "CREATE TABLE {} (\n  {}\n)",
            self.qualify(&table),
            definitions.join(",\n  ")
        )];
        statements.extend(
            draft
                .indexes
                .iter()
                .filter(|index| !index.primary)
                .map(|index| self.create_index(&table, index)),
        );
        Ok(DdlPlan::from_sql(statements))
    }

    /// Native statements when ALTER TABLE makes every change, otherwise
    /// a rebuild that also runs the native ones.
    fn plan_alter_table(&self, original: &TableDefinition, changes: &TableChanges) -> Result<DdlPlan, BuildDdlError> {
        changes.check(self, original)?;
        listed_columns::check_positional_inserts(original, changes)?;
        let source = CreateTableSource::of(original);
        let Some(change) = native_change_rules::first_rebuild_change(original, source.as_ref().ok(), changes) else {
            native_change_rules::check_native_drops(original, source.as_ref().ok(), changes)?;
            return self.native_plan(original, changes);
        };
        if !self.rebuilds() {
            return Err(BuildDdlError::Refused {
                column: change.column,
                operation: change.operation,
                reason: RefusalReason::EngineUnsupported,
            });
        }
        let source = source.map_err(|error| {
            tracing::debug!(%error, table = %original.table.name, "the stored CREATE TABLE could not be read");
            BuildDdlError::Refused {
                column: change.column,
                operation: change.operation,
                reason: RefusalReason::UnreadableDefinition,
            }
        })?;
        rebuild_plan::plan(self, original, &source, changes)
    }

    /// With foreign keys on, SQLite empties a table with an implicit
    /// DELETE before it drops it, which runs the ON DELETE actions of
    /// every key pointing at it: a CASCADE deletes the child rows and a
    /// SET NULL clears them. PostgreSQL, MySQL and SQL Server refuse to
    /// drop a table another table's key points at, and the precondition
    /// makes SQLite refuse too, counted in the drop's own transaction.
    fn plan_drop_table(&self, table: &TableRef, options: DropTableOptions) -> Result<DdlPlan, BuildDdlError> {
        if options.cascade {
            return Err(BuildDdlError::Unsupported(DdlOperation::DropTableCascade));
        }
        let if_exists = if options.if_exists { "IF EXISTS " } else { "" };
        let mut plan = DdlPlan::from_sql([format!("DROP TABLE {if_exists}{}", self.qualify(table))]);
        plan.precondition = Some(DdlPrecondition {
            probe: self.inbound_keys_probe(table)?,
            rows: 0,
        });
        Ok(plan)
    }

    /// ATTACH adds a file to this connection only, and nothing of it
    /// stays in the database, so there is no database or schema to
    /// create or drop.
    fn catalog_capabilities(&self) -> CatalogCapabilities {
        CatalogCapabilities {
            truncate_table: true,
            truncate_refused_when_referenced: true,
            drop_view: true,
            ..CatalogCapabilities::default()
        }
    }

    /// SQLite has no TRUNCATE. A DELETE with no WHERE empties the table
    /// and keeps it, and an AUTOINCREMENT counter goes on from where it
    /// was. It would also run the ON DELETE action of every key pointing
    /// at the table, emptying or clearing rows of other tables, so the
    /// same precondition as Drop Table refuses a referenced table.
    fn plan_truncate_table(&self, table: &TableRef, options: &TruncateTableOptions) -> Result<DdlPlan, BuildDdlError> {
        refuse_options(&self.catalog_capabilities(), options)?;
        let mut plan = DdlPlan::from_sql([format!("DELETE FROM {}", self.qualify(table))]);
        plan.precondition = Some(DdlPrecondition {
            probe: self.inbound_keys_probe(table)?,
            rows: 0,
        });
        Ok(plan)
    }

    /// The CREATE statement SQLite stored, then the stored statements of
    /// the table's own indexes and triggers. Indexes SQLite made for a
    /// constraint have no statement and come back with the table.
    fn create_table_script(&self, definition: &TableDefinition) -> Result<DdlPlan, BuildDdlError> {
        let Some(source) = &definition.source else {
            return self.plan_create_table(&TableDraft::from_definition(definition));
        };
        let own = |table: &str| table.eq_ignore_ascii_case(&definition.table.name);
        let dependents = source
            .dependents
            .iter()
            .filter(|object| matches!(object.kind, SchemaObjectKind::Index | SchemaObjectKind::Trigger))
            .filter(|object| own(&object.table))
            .map(|object| object.sql.clone());
        Ok(DdlPlan::from_sql(
            std::iter::once(source.create_statement.clone()).chain(dependents),
        ))
    }

    /// The other table's own text under the new name, which keeps its
    /// constraints and options, then its indexes. Its triggers stay where
    /// they are, since they can name anything in that schema.
    fn plan_copy_table(&self, definition: &TableDefinition) -> Result<DdlPlan, BuildDdlError> {
        let source = CreateTableSource::of(definition).map_err(|error| {
            tracing::debug!(%error, table = %definition.table.name, "the stored CREATE TABLE could not be read");
            BuildDdlError::NoTableSource
        })?;
        let create = format!(
            "CREATE TABLE {} {}",
            self.qualify(&definition.table),
            source.text(source.open..source.options.end).trim_end()
        );
        let indexes = definition.indexes.iter().filter_map(|index| index.definition.clone());
        Ok(DdlPlan::from_sql(std::iter::once(create).chain(indexes)))
    }

    /// SQLite keeps `sqlite_` names to itself, so the index of a UNIQUE
    /// takes one of its own.
    fn restated_index(&self, table: &TableRef, index: &IndexInfo) -> Option<IndexInfo> {
        if constraint_index(index) {
            let columns = index.key_columns().join("_");
            return Some(IndexInfo {
                name: format!("{}_{columns}_unique", table.name),
                ..index.clone()
            });
        }
        let definition = match &index.definition {
            Some(sql) => Some(rebuild_plan::replayable(self, sql, table.schema.as_deref())?),
            None => None,
        };
        Some(IndexInfo {
            definition,
            ..index.clone()
        })
    }

    fn declares_missing_parents(&self) -> bool {
        true
    }

    fn maintenance_operations(&self) -> Vec<MaintenanceInfo> {
        maintenance::operations(self.host())
    }

    fn plan_maintenance(
        &self,
        operation: DdlOperation,
        options: &MaintenanceOptions,
        target: &MaintenanceTarget,
    ) -> Result<DdlPlan, BuildDdlError> {
        maintenance::plan(self, operation, options, target)
    }
}

impl SqliteDialect {
    /// D1 enforces foreign keys whatever a PRAGMA says, so the DROP TABLE
    /// of a rebuild would delete the rows that point at the table, and it
    /// has no transaction to take that back.
    fn rebuilds(&self) -> bool {
        self.host() != SqliteHost::D1
    }

    /// A count of the foreign keys on other tables of the schema that
    /// point at `table`. A key of the table on itself goes with it.
    /// SQLite matches table names without regard to ASCII case.
    fn inbound_keys_probe(&self, table: &TableRef) -> Result<Statement, BuildDdlError> {
        let schema = table.schema.clone().filter(|schema| !schema.is_empty());
        let catalogue = self.qualify(&TableRef::new(schema.clone(), "sqlite_schema"));
        let literal = |text: &str| {
            self.literal(&Value::Text(text.to_owned()), &ColumnType::unknown())
                .map_err(|error| BuildDdlError::Literal {
                    column: table.name.clone(),
                    error,
                })
        };
        let name = literal(&table.name)?;
        let schema = literal(schema.as_deref().unwrap_or(MAIN_SCHEMA))?;
        let others = except_d1_tables(self.host() == SqliteHost::D1, "m.name");
        let mut builder = StatementBuilder::new();
        builder.push_sql(&format!(
            "SELECT count(*) FROM {catalogue} m, pragma_foreign_key_list(m.name, {schema}) f WHERE m.type = \
             'table'{others} AND f.\"table\" = {name} COLLATE NOCASE AND m.name <> {name} COLLATE NOCASE"
        ));
        Ok(builder.finish())
    }

    /// One native ALTER TABLE per change, inside the write's
    /// transaction.
    fn native_plan(&self, original: &TableDefinition, changes: &TableChanges) -> Result<DdlPlan, BuildDdlError> {
        let mut statements = Vec::new();
        // SQLite keeps a renamed table in its schema, so the new name is
        // bare.
        if let Some(name) = &changes.renamed_table {
            statements.push(format!(
                "ALTER TABLE {} RENAME TO {}",
                self.qualify(&original.table),
                self.quote_identifier(name)
            ));
        }
        let table = changes.target(&original.table);
        let qualified = self.qualify(&table);
        // SQLite refuses to drop an indexed column, so the index goes
        // first.
        for index in &changes.dropped_indexes {
            let index = TableRef::new(table.schema.clone(), index.name.clone());
            statements.push(format!("DROP INDEX {}", self.qualify(&index)));
        }
        for column in &changes.dropped_columns {
            statements.push(format!(
                "ALTER TABLE {qualified} DROP COLUMN {}",
                self.quote_identifier(column.name())
            ));
        }
        // SQLite rewrites the table's indexes, triggers and views to the
        // new name as each rename runs.
        for rename in changes.ordered_renames(original) {
            statements.push(format!(
                "ALTER TABLE {qualified} RENAME COLUMN {} TO {}",
                self.quote_identifier(&rename.from),
                self.quote_identifier(&rename.to)
            ));
        }
        for column in &changes.added_columns {
            statements.push(format!(
                "ALTER TABLE {qualified} ADD COLUMN {}",
                self.column_definition(column, false)?
            ));
        }
        statements.extend(
            changes
                .added_indexes
                .iter()
                .map(|index| self.create_index(&table, index)),
        );
        DdlPlan::for_changes(changes, statements)
    }

    fn column_definition(&self, column: &DraftColumn, inline_key: bool) -> Result<String, BuildDdlError> {
        let resolved = column.column_type.resolve(self, &column.name)?;
        let mut parts = vec![self.quote_identifier(&column.name), resolved.sql.clone()];
        if inline_key {
            parts.push("PRIMARY KEY AUTOINCREMENT".to_owned());
        }
        if !column.nullable {
            parts.push("NOT NULL".to_owned());
        }
        let generated = column
            .original
            .as_ref()
            .and_then(|original| original.attributes.generated.as_ref());
        if let Some(generated) = generated {
            let storage = match generated.storage {
                GeneratedStorage::Stored => "STORED",
                GeneratedStorage::Virtual => "VIRTUAL",
            };
            parts.push(format!(
                "GENERATED ALWAYS AS {} {storage}",
                parenthesized(generated.expression.as_sql())
            ));
        } else if let Some(default) = default_sql(self, &column.name, &column.default, &resolved.column_type)? {
            parts.push(format!("DEFAULT {}", default_clause(&column.default, &default)));
        }
        Ok(parts.join(" "))
    }

    /// The index takes the schema and the table stays bare: SQLite
    /// creates an index in its table's schema and reads `ON` unqualified.
    fn create_index(&self, table: &TableRef, index: &IndexInfo) -> String {
        let unique = if index.unique { "UNIQUE " } else { "" };
        let name = TableRef::new(table.schema.clone(), index.name.clone());
        let mut sql = format!(
            "CREATE {unique}INDEX {} ON {} ({})",
            self.qualify(&name),
            self.quote_identifier(&table.name),
            index_keys_sql(self, index)
        );
        if let Some(predicate) = &index.predicate {
            sql.push_str(&format!(" WHERE {predicate}"));
        }
        sql
    }
}

/// SQLite names the index it makes for a UNIQUE or a key itself, and
/// takes no such name from anyone else.
fn constraint_index(index: &IndexInfo) -> bool {
    !index.primary && index.name.starts_with("sqlite_autoindex_")
}

/// A foreign key as a table constraint over `columns`. The parent is
/// named bare, since SQLite looks for it in the child's own schema and
/// refuses a qualified name, and a key with no parent columns points at
/// the parent's primary key.
fn foreign_key_constraint(dialect: &SqliteDialect, key: &ForeignKeyInfo, columns: &[String]) -> String {
    let name = match key.details.unnamed {
        true => String::new(),
        false => format!("CONSTRAINT {} ", dialect.quote_identifier(&key.name)),
    };
    let mut sql = format!(
        "{name}FOREIGN KEY ({}) REFERENCES {}",
        column_list(dialect, columns),
        dialect.quote_identifier(&key.ref_table)
    );
    if !key.ref_columns.is_empty() {
        sql.push_str(&format!(" ({})", column_list(dialect, &key.ref_columns)));
    }
    for (clause, action) in [("ON DELETE", key.on_delete), ("ON UPDATE", key.on_update)] {
        if let Some(action) = action.filter(|action| !action.is_default()) {
            sql.push_str(&format!(" {clause} {}", action.as_sql()));
        }
    }
    if let Some(deferral) = key.details.deferral.as_sql() {
        sql.push_str(&format!(" {deferral}"));
    }
    sql
}

/// An expression default goes in parentheses, apart from the three
/// CURRENT_ keywords SQLite takes bare.
fn default_clause(default: &ColumnDefault, sql: &str) -> String {
    let keyword = ["CURRENT_TIME", "CURRENT_DATE", "CURRENT_TIMESTAMP"]
        .iter()
        .any(|keyword| sql.trim().eq_ignore_ascii_case(keyword));
    match default {
        ColumnDefault::Expression(_) if !keyword => parenthesized(sql),
        _ => sql.to_owned(),
    }
}

#[cfg(test)]
mod tests;
