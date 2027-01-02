use tablepro_core::ForeignKeyInfo;
use tablepro_core::column::{ColumnDefault, ColumnKind};
use tablepro_core::ddl::ddl_sql::{column_list, create_index_sql, default_sql, foreign_key_sql, parenthesized};
use tablepro_core::ddl::{
    BuildDdlError, CatalogCapabilities, CatalogOption, ColumnAlteration, ColumnAttributes, ColumnCapabilities,
    ColumnDefinition, DatabaseDraft, DatabaseFields, DdlCapabilities, DdlDialect, DdlOperation, DdlPlan, DraftColumn,
    DraftType, ForeignKeyEnforcement, GeneratedStorage, IdentitySeed, IdentityStyle, NameLimit, Permission,
    ReferentialAction, RefusalReason, ResolvedType, ScriptGuard, TableChanges, TableDefinition, TableDraft, bare_word,
    check_database_draft, named,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{IndexInfo, TableRef};

use crate::catalog::SqlServerType;
use crate::dialect::{MssqlDialect, national_literal, quote};
use crate::index_statements::disabling;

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
    // IDENTITY cannot be added to or taken from an existing column.
    alter_auto_increment: false,
    auto_increment_outside_primary_key: true,
    create_index: true,
    drop_index: true,
    // An index key is a column; an expression needs a computed one.
    expression_index_keys: false,
    descending_index_keys: true,
    partial_indexes: true,
    add_foreign_key: true,
    drop_foreign_key: true,
    column_comments: true,
    drop_table_cascade: false,
    column_defaults: true,
    required_columns: true,
    declared_column_order: true,
    column_collations: false,
    table_options: false,
};

/// The databases the server keeps for itself and refuses to drop.
const SYSTEM_DATABASES: [&str; 4] = ["master", "model", "msdb", "tempdb"];

/// The schemas every database has: four the server refuses to drop, and
/// those of the fixed database roles.
const FIXED_SCHEMAS: [&str; 13] = [
    "dbo",
    "guest",
    "sys",
    "INFORMATION_SCHEMA",
    "db_owner",
    "db_accessadmin",
    "db_securityadmin",
    "db_ddladmin",
    "db_backupoperator",
    "db_datareader",
    "db_datawriter",
    "db_denydatareader",
    "db_denydatawriter",
];

/// XACT_ABORT alone does not stop after an error that a procedure such
/// as sp_rename raises, and TRY alone misses a name that does not resolve.
const SCRIPT_TRANSACTION: ScriptGuard = ScriptGuard::Transaction {
    open: "SET XACT_ABORT ON;\n\nBEGIN TRY\n\nBEGIN TRANSACTION;",
    close: "COMMIT TRANSACTION;\n\nEND TRY\nBEGIN CATCH\n  IF XACT_STATE() <> 0 ROLLBACK TRANSACTION;\n  THROW;\nEND \
            CATCH;",
};

fn alter_table(dialect: &MssqlDialect, table: &TableRef, action: &str) -> String {
    format!("ALTER TABLE {} {action}", dialect.qualify(table))
}

/// T-SQL has no RESTRICT; the engine spells that behaviour NO ACTION.
const REFERENTIAL_ACTIONS: &[ReferentialAction] = &[
    ReferentialAction::NoAction,
    ReferentialAction::Cascade,
    ReferentialAction::SetNull,
    ReferentialAction::SetDefault,
];

const TYPE_SUGGESTIONS: &[&str] = &[
    "int",
    "bigint",
    "smallint",
    "tinyint",
    "bit",
    "nvarchar(255)",
    "nvarchar(max)",
    "varchar(255)",
    "decimal(18, 2)",
    "float",
    "real",
    "money",
    "date",
    "time",
    "datetime2",
    "datetimeoffset",
    "uniqueidentifier",
    "varbinary(max)",
];

/// SQL Server changes a table one statement at a time, inside the
/// write's transaction. A default is a constraint with a name of its
/// own, so a column whose type or default changes has that constraint
/// dropped by name first and added back after.
impl DdlDialect for MssqlDialect {
    fn capabilities(&self) -> &DdlCapabilities {
        &CAPABILITIES
    }

    fn script_guard(&self) -> ScriptGuard {
        SCRIPT_TRANSACTION
    }

    fn sql_dialect(&self) -> &dyn SqlDialect {
        self
    }

    /// ALTER COLUMN restates the type with the collation and the
    /// nullability, so a column whose type the catalogue did not spell, or
    /// whose collation is not a name T-SQL takes bare, cannot take one. A
    /// SPARSE column is always nullable and takes no default (errors 1731
    /// and 1791), so either change can only be one the server refuses.
    fn column_capabilities(&self, table: &TableDefinition, column: &ColumnDefinition) -> ColumnCapabilities {
        let mut permissions = ColumnCapabilities::standard(&CAPABILITIES, table, column);
        let collation = || collation_permission(&column.attributes);
        permissions.alter_type = permissions.alter_type.and(collation);
        permissions.alter_nullability = permissions.alter_nullability.and(collation);
        if column.info.column_type.catalog.is_none() {
            permissions.alter_nullability = permissions
                .alter_nullability
                .and(|| Permission::Refused(RefusalReason::UnreadableDefinition));
        }
        if column.attributes.sparse {
            let sparse = || Permission::Refused(RefusalReason::ConflictingAttribute("SPARSE".to_owned()));
            permissions.alter_nullability = permissions.alter_nullability.and(sparse);
            permissions.alter_default = permissions.alter_default.and(sparse);
        }
        permissions
    }

    fn type_suggestions(&self) -> &'static [&'static str] {
        TYPE_SUGGESTIONS
    }

    fn default_column_type(&self) -> &'static str {
        "nvarchar(255)"
    }

    fn referential_actions(&self) -> &'static [ReferentialAction] {
        REFERENTIAL_ACTIONS
    }

    fn plan_create_table(&self, draft: &TableDraft) -> Result<DdlPlan, BuildDdlError> {
        Ok(DdlPlan::from_sql(
            self.create_table(draft, &CreateTableFacts::default(), false)?
                .into_statements(),
        ))
    }

    fn plan_copy_table(&self, definition: &TableDefinition) -> Result<DdlPlan, BuildDdlError> {
        let script = self.table_script(definition, &CreateTableFacts::default())?;
        Ok(DdlPlan::from_sql(script.into_statements()))
    }

    fn plan_alter_table(&self, original: &TableDefinition, changes: &TableChanges) -> Result<DdlPlan, BuildDdlError> {
        changes.check(self, original)?;
        let mut statements = Vec::new();
        if let Some(name) = &changes.renamed_table {
            statements.push(format!(
                "EXEC sp_rename {}, {}",
                national_literal(&self.qualify(&original.table)),
                national_literal(name)
            ));
        }
        let table = changes.target(&original.table);
        let qualified = self.qualify(&table);
        let alter = |action: String| alter_table(self, &table, &action);

        for key in &changes.dropped_foreign_keys {
            statements.push(alter(format!("DROP CONSTRAINT {}", self.quote_identifier(&key.name))));
        }
        for index in &changes.dropped_indexes {
            let name = self.quote_identifier(&index.name);
            // The index of a UNIQUE constraint has no statement of its own,
            // and goes only with the constraint (error 3723).
            statements.push(match index.unique && index.definition.is_none() {
                true => alter(format!("DROP CONSTRAINT {name}")),
                false => format!("DROP INDEX {name} ON {qualified}"),
            });
        }
        let old_key = changes.dropped_primary_key_name()?;
        if let Some(name) = old_key {
            statements.push(alter(format!("DROP CONSTRAINT {}", self.quote_identifier(name))));
        }
        for column in &changes.dropped_columns {
            statements.extend(self.drop_default(&table, column));
            statements.push(alter(format!("DROP COLUMN {}", self.quote_identifier(column.name()))));
        }
        let defaults = self.rebind_defaults(&table, &changes.altered_columns, &mut statements)?;
        for rename in changes.ordered_renames(original) {
            let object = format!("{}.{}", qualified, self.quote_identifier(&rename.from));
            statements.push(format!(
                "EXEC sp_rename {}, {}, N'COLUMN'",
                national_literal(&object),
                national_literal(&rename.to)
            ));
        }
        for alteration in &changes.altered_columns {
            self.alter_column(&table, alteration, &mut statements)?;
        }
        for column in &changes.added_columns {
            statements.push(alter(format!("ADD {}", self.column_definition(column, None)?)));
            if let Some(comment) = column.comment_text() {
                statements.push(column_comment(&table, &column.name, false, Some(comment)));
            }
        }
        statements.extend(defaults);
        if let Some(change) = changes.primary_key.as_ref().filter(|change| !change.to.is_empty()) {
            let constraint = old_key
                .map(|name| format!("CONSTRAINT {} ", self.quote_identifier(name)))
                .unwrap_or_default();
            statements.push(alter(format!(
                "ADD {constraint}PRIMARY KEY ({})",
                column_list(self, &change.to)
            )));
        }
        statements.extend(
            changes
                .added_indexes
                .iter()
                .map(|index| create_index_sql(self, &table, index)),
        );
        for key in &changes.added_foreign_keys {
            // The rows the source's key never checked may break this one.
            let unchecked = match key.details.enforcement {
                ForeignKeyEnforcement::Every => "",
                _ => "WITH NOCHECK ",
            };
            statements.push(alter(format!("{unchecked}ADD {}", foreign_key_sql(self, &table, key))));
            statements.extend(disabled_key(self, &table, key));
        }
        DdlPlan::for_changes(changes, statements)
    }

    /// TRUNCATE always starts the identity again at its seed, and runs
    /// inside the write's transaction. A database is made or dropped
    /// outside one, as SQL Server requires. No drop closes the other
    /// sessions first: SINGLE_USER set before a drop that is stopped or
    /// loses its link stays set, as no CATCH runs then, so the server's
    /// refusal of a database in use stands.
    fn catalog_capabilities(&self) -> CatalogCapabilities {
        CatalogCapabilities {
            truncate_table: true,
            // Even a key set to NOCHECK, and whatever rows the tables hold.
            truncate_refused_when_referenced: true,
            drop_view: true,
            drop_sequence: true,
            create_schema: true,
            drop_schema: true,
            schema_owner: true,
            create_database: true,
            drop_database: true,
            database_fields: DatabaseFields {
                collation: true,
                ..DatabaseFields::default()
            },
            name_limit: Some(NameLimit::Chars(128)),
            ..CatalogCapabilities::default()
        }
    }

    fn protects_database(&self, name: &str) -> bool {
        SYSTEM_DATABASES.iter().any(|system| system.eq_ignore_ascii_case(name))
    }

    fn protects_schema(&self, name: &str) -> bool {
        FIXED_SCHEMAS.iter().any(|fixed| fixed.eq_ignore_ascii_case(name))
    }

    fn plan_create_database(&self, draft: &DatabaseDraft) -> Result<DdlPlan, BuildDdlError> {
        let capabilities = self.catalog_capabilities();
        check_database_draft(&capabilities, draft)?;
        let mut sql = format!(
            "CREATE DATABASE {}",
            self.quote_identifier(named(&capabilities, CatalogOption::Name, &draft.name)?)
        );
        // T-SQL takes a collation only as a bare name.
        if let Some(collation) = &draft.collation {
            sql.push_str(" COLLATE ");
            sql.push_str(bare_word(CatalogOption::Collation, collation)?);
        }
        Ok(DdlPlan::for_databases([sql]))
    }
}

/// What a dump's CREATE TABLE states that the structure model does not
/// carry. Left at its default, the script is the model's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CreateTableFacts {
    pub(crate) key: Option<KeyClause>,
    pub(crate) identity: Option<IdentitySeed>,
}

/// The primary key as its constraint and index have it. The model keeps
/// no direction and no name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyClause {
    pub(crate) name: String,
    pub(crate) clustered: bool,
    /// The keys in key order, each with its direction.
    pub(crate) keys: String,
}

impl KeyClause {
    fn sql(&self) -> String {
        let kind = match self.clustered {
            true => "CLUSTERED",
            false => "NONCLUSTERED",
        };
        format!("CONSTRAINT {} PRIMARY KEY {kind} ({})", quote(&self.name), self.keys)
    }
}

fn identity_clause(seed: &IdentitySeed) -> String {
    format!("IDENTITY({},{})", seed.seed(), seed.increment())
}

/// A key is always added enabled, and turned off by a statement after it.
fn disabled_key(dialect: &MssqlDialect, table: &TableRef, key: &ForeignKeyInfo) -> Option<String> {
    let off = key.details.enforcement == ForeignKeyEnforcement::Off;
    off.then(|| alter_table(dialect, table, &format!("NOCHECK CONSTRAINT {}", quote(&key.name))))
}

/// An integer as the catalogue prints one, the only text a counter's
/// value is spliced into a statement as.
pub(crate) fn whole_number(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
}

/// A table's script in the parts a dump places apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TableScript {
    pub(crate) create: String,
    pub(crate) indexes: Vec<String>,
    pub(crate) comments: Vec<String>,
    /// The indexes the server's catalogue states, then the ones disabled.
    pub(crate) stated: Vec<String>,
}

impl TableScript {
    fn into_statements(self) -> Vec<String> {
        let mut statements = vec![self.create];
        statements.extend(self.indexes);
        statements.extend(self.comments);
        statements.extend(self.stated);
        statements
    }
}

impl MssqlDialect {
    pub(crate) fn table_script(
        &self,
        definition: &TableDefinition,
        facts: &CreateTableFacts,
    ) -> Result<TableScript, BuildDdlError> {
        let mut draft = TableDraft::from_definition(definition);
        // Without its filter the index would be another one, and a unique one could refuse the rows.
        draft.indexes.retain(|index| !definition.hides_filter(&index.name));
        let (stated, written): (Vec<IndexInfo>, Vec<IndexInfo>) =
            draft.indexes.into_iter().partition(|index| index.definition.is_some());
        draft.indexes = written;
        let stated: Vec<(&str, &str)> = stated
            .iter()
            .filter_map(|index| Some((index.name.as_str(), index.definition.as_deref()?)))
            .collect();
        // A table has one clustered index, so a stated one leaves the key nonclustered.
        let clustered = stated
            .iter()
            .any(|(_, sql)| sql.starts_with("CREATE CLUSTERED ") || sql.starts_with("CREATE UNIQUE CLUSTERED "));
        let mut script = self.create_table(&draft, facts, clustered)?;
        let relation = self.qualify(&definition.table);
        let mut disabled = Vec::new();
        // A disabled clustered index refuses every index made after it.
        for (name, sql) in stated {
            let disable = disabling(name, &relation);
            match sql.strip_suffix(&format!(";\n\n{disable}")) {
                Some(create) => {
                    script.stated.push(create.to_owned());
                    disabled.push(disable);
                }
                None => script.stated.push(sql.to_owned()),
            }
        }
        script.stated.extend(disabled);
        let keys = definition.foreign_keys.iter();
        script
            .stated
            .extend(keys.filter_map(|key| disabled_key(self, &definition.table, key)));
        Ok(script)
    }

    fn create_table(
        &self,
        draft: &TableDraft,
        facts: &CreateTableFacts,
        nonclustered_key: bool,
    ) -> Result<TableScript, BuildDdlError> {
        draft.check_create(self)?;
        let table = TableRef::new(draft.table.schema.clone(), draft.table.name.trim());
        let mut definitions = draft
            .columns
            .iter()
            .map(|column| self.column_definition(column, facts.identity.as_ref()))
            .collect::<Result<Vec<_>, _>>()?;
        let key: Vec<String> = draft.primary_key().into_iter().map(str::to_owned).collect();
        match &facts.key {
            Some(clause) => definitions.push(clause.sql()),
            None if !key.is_empty() => {
                let kind = if nonclustered_key { " NONCLUSTERED" } else { "" };
                definitions.push(format!("PRIMARY KEY{kind} ({})", column_list(self, &key)));
            }
            None => {}
        }
        definitions.extend(draft.foreign_keys.iter().map(|key| foreign_key_sql(self, &table, key)));
        let create = format!(
            "CREATE TABLE {} (\n  {}\n)",
            self.qualify(&table),
            definitions.join(",\n  ")
        );
        let indexes = draft
            .indexes
            .iter()
            .filter(|index| !index.primary)
            .map(|index| create_index_sql(self, &table, index))
            .collect();
        let comments = draft
            .columns
            .iter()
            .filter_map(|column| {
                Some(column_comment(
                    &table,
                    &column.name,
                    false,
                    Some(column.comment_text()?),
                ))
            })
            .collect();
        Ok(TableScript {
            create,
            indexes,
            comments,
            stated: Vec::new(),
        })
    }

    /// A column bound to a default cannot change type, so its default
    /// goes into `statements` first, and the statements returned add it
    /// back under the same name once the column and the columns added
    /// beside it are in place.
    fn rebind_defaults(
        &self,
        table: &TableRef,
        altered: &[ColumnAlteration],
        statements: &mut Vec<String>,
    ) -> Result<Vec<String>, BuildDdlError> {
        let mut defaults = Vec::new();
        for alteration in altered {
            let changed = alteration.changed;
            let bound = alteration.original.attributes.default_constraint_name.as_deref();
            let dropped = bound.filter(|_| changed.column_type || changed.default);
            statements.extend(dropped.and_then(|_| self.drop_default(table, &alteration.original)));
            if !(changed.default || dropped.is_some()) {
                continue;
            }
            let draft = &alteration.draft;
            let column_type = draft.column_type.column_type(self, &draft.name)?;
            if let Some(default) = default_sql(self, &draft.name, &draft.default, &column_type)? {
                let constraint = bound
                    .map(|name| format!("CONSTRAINT {} ", self.quote_identifier(name)))
                    .unwrap_or_default();
                defaults.push(alter_table(
                    self,
                    table,
                    &format!(
                        "ADD {constraint}DEFAULT {} FOR {}",
                        default_clause(&draft.default, &default),
                        self.quote_identifier(&draft.name)
                    ),
                ));
            }
        }
        Ok(defaults)
    }

    fn alter_column(
        &self,
        table: &TableRef,
        alteration: &ColumnAlteration,
        statements: &mut Vec<String>,
    ) -> Result<(), BuildDdlError> {
        let draft = &alteration.draft;
        let name = self.quote_identifier(&draft.name);
        let changed = alteration.changed;
        // ALTER COLUMN carries nothing forward: an omitted collation is
        // the database's, an omitted SPARSE is gone, and an omitted
        // NULL or NOT NULL is NULL. So every one is restated.
        if changed.column_type || changed.nullability {
            let resolved = draft.column_type.resolve(self, &draft.name)?;
            let attributes = &alteration.original.attributes;
            let operation = match changed.column_type {
                true => DdlOperation::AlterColumnType,
                false => DdlOperation::AlterColumnNullability,
            };
            if changed.column_type {
                kept_on_new_type(&resolved, attributes).map_err(|attribute| BuildDdlError::Refused {
                    column: alteration.original.name().to_owned(),
                    operation,
                    reason: RefusalReason::ConflictingAttribute(attribute),
                })?;
            }
            let mut parts = vec![format!("ALTER COLUMN {name}"), resolved.sql.clone()];
            parts.extend(collate_clause(draft, &resolved, attributes, operation)?);
            if attributes.sparse {
                parts.push("SPARSE".to_owned());
            }
            parts.push(if draft.nullable { "NULL" } else { "NOT NULL" }.to_owned());
            statements.push(alter_table(self, table, &parts.join(" ")));
            // ALTER COLUMN takes a mask only in a statement of its own.
            if let Some(function) = &attributes.masking_function {
                statements.push(alter_table(
                    self,
                    table,
                    &format!("ALTER COLUMN {name} ADD {}", masked_with(function)),
                ));
            }
        }
        if changed.comment {
            let had_comment = alteration
                .original
                .info
                .comment
                .as_deref()
                .is_some_and(|text| !text.is_empty());
            statements.push(column_comment(table, &draft.name, had_comment, draft.comment_text()));
        }
        Ok(())
    }

    /// `name type [COLLATE c] [SPARSE] [MASKED WITH (..)] [IDENTITY(s,i)]
    /// NULL|NOT NULL [DEFAULT (..)]`, or a computed column read from the
    /// catalogue as `name AS (..)`. A new column with no seed of its own
    /// is `IDENTITY(1,1)`.
    fn column_definition(&self, column: &DraftColumn, seed: Option<&IdentitySeed>) -> Result<String, BuildDdlError> {
        let name = self.quote_identifier(&column.name);
        let attributes = column.original.as_ref().map(|original| &original.attributes);
        if let Some(generated) = attributes.and_then(|attributes| attributes.generated.as_ref()) {
            let persisted = match generated.storage {
                GeneratedStorage::Stored => " PERSISTED",
                GeneratedStorage::Virtual => "",
            };
            return Ok(format!(
                "{name} AS {}{persisted}",
                parenthesized(generated.expression.as_sql())
            ));
        }
        let resolved = column.column_type.resolve(self, &column.name)?;
        let mut parts = vec![name, resolved.sql.clone()];
        if let Some(attributes) = attributes {
            parts.extend(collate_clause(
                column,
                &resolved,
                attributes,
                DdlOperation::CreateTable,
            )?);
            if attributes.sparse {
                parts.push("SPARSE".to_owned());
            }
            parts.extend(attributes.masking_function.as_deref().map(masked_with));
        }
        let identity = column.auto_increment
            || attributes.is_some_and(|attributes| attributes.identity == IdentityStyle::MssqlIdentity);
        if identity {
            let seed = seed.or_else(|| attributes.and_then(|attributes| attributes.identity_seed.as_ref()));
            parts.push(seed.map_or_else(|| "IDENTITY(1,1)".to_owned(), identity_clause));
        }
        // SQL Server refuses an identity on a nullable column (error 8147).
        parts.push(
            if column.nullable && !identity {
                "NULL"
            } else {
                "NOT NULL"
            }
            .to_owned(),
        );
        // An identity column cannot carry a default.
        if !identity && let Some(default) = default_sql(self, &column.name, &column.default, &resolved.column_type)? {
            parts.push(format!("DEFAULT {}", default_clause(&column.default, &default)));
        }
        Ok(parts.join(" "))
    }

    /// The name comes from the catalogue and is spliced as a bracketed
    /// identifier, never through dynamic SQL, so a name holding `]` or a
    /// quote is just a name. `None` where the column has no default
    /// constraint.
    fn drop_default(&self, table: &TableRef, original: &ColumnDefinition) -> Option<String> {
        let name = original.attributes.default_constraint_name.as_deref()?;
        Some(format!(
            "ALTER TABLE {} DROP CONSTRAINT {}",
            self.qualify(table),
            self.quote_identifier(name)
        ))
    }
}

/// The column's own collation, kept where its type still holds text. The
/// catalogue reports one only where it differs from the database's.
fn collate_clause(
    column: &DraftColumn,
    resolved: &ResolvedType,
    attributes: &ColumnAttributes,
    operation: DdlOperation,
) -> Result<Option<String>, BuildDdlError> {
    let textual = matches!(column.column_type, DraftType::Catalog(_))
        || matches!(resolved.column_type.kind, ColumnKind::Text { .. });
    let Some(collation) = attributes.collation.as_ref().filter(|_| textual) else {
        return Ok(None);
    };
    match collation_permission(attributes) {
        Permission::Allowed => Ok(Some(format!("COLLATE {}", collation.name))),
        Permission::Refused(reason) => Err(BuildDdlError::Refused {
            column: column.name.clone(),
            operation,
            reason,
        }),
    }
}

/// T-SQL takes a collation name bare, never bracketed, so only a name of
/// letters, digits and underscores, which every collation has, can be
/// restated.
fn collation_permission(attributes: &ColumnAttributes) -> Permission {
    match &attributes.collation {
        Some(collation) if !plain_name(&collation.name) => {
            Permission::Refused(RefusalReason::UnmodeledAttribute(format!("COLLATE {}", collation.name)))
        }
        _ => Permission::Allowed,
    }
}

fn masked_with(function: &str) -> String {
    format!("MASKED WITH (FUNCTION = {})", national_literal(function))
}

/// SPARSE and a data mask go back on after a type change, so the new type
/// has to take them. `Err` names the one it does not take.
fn kept_on_new_type(resolved: &ResolvedType, attributes: &ColumnAttributes) -> Result<(), String> {
    if attributes.sparse && !SqlServerType::parse(&resolved.sql).takes_sparse() {
        return Err("SPARSE".to_owned());
    }
    match &attributes.masking_function {
        Some(function) if !mask_takes(function, &resolved.column_type.kind) => Err(masked_with(function)),
        _ => Ok(()),
    }
}

/// The types each mask function takes; SQL Server refuses the others
/// with error 16003. default() takes any.
fn mask_takes(function: &str, kind: &ColumnKind) -> bool {
    let name = function
        .split('(')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match name.as_str() {
        "default" => true,
        "email" | "partial" => matches!(kind, ColumnKind::Text { .. }),
        "random" => matches!(
            kind,
            ColumnKind::Integer(_)
                | ColumnKind::Decimal { .. }
                | ColumnKind::Float(_)
                | ColumnKind::Money { .. }
                | ColumnKind::Bool(_)
        ),
        "datetime" => matches!(
            kind,
            ColumnKind::Date | ColumnKind::Time { .. } | ColumnKind::Timestamp { .. }
        ),
        _ => false,
    }
}

fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

fn default_clause(default: &ColumnDefault, sql: &str) -> String {
    match default {
        ColumnDefault::Expression(_) => parenthesized(sql),
        _ => format!("({sql})"),
    }
}

/// SQL Server keeps a column description in an extended property named
/// `MS_Description`, which is added, updated and dropped by three
/// procedures, and which one applies depends on whether the column had
/// a description. A schema that is not named goes through a variable,
/// since a procedure argument cannot be a function call.
fn column_comment(table: &TableRef, column: &str, had_comment: bool, comment: Option<&str>) -> String {
    // Two of these in one script could not both declare the variable.
    let (head, schema) = match table.schema.as_deref().filter(|name| !name.is_empty()) {
        Some(name) => ("", national_literal(name)),
        None => (
            "DECLARE @comment_schema sysname = SCHEMA_NAME(); ",
            "@comment_schema".to_owned(),
        ),
    };
    let levels = format!(
        "@level0type = N'SCHEMA', @level0name = {schema}, @level1type = N'TABLE', @level1name = {}, \
         @level2type = N'COLUMN', @level2name = {}",
        national_literal(&table.name),
        national_literal(column)
    );
    match (comment, had_comment) {
        (Some(text), had_comment) => {
            let procedure = if had_comment {
                "sp_updateextendedproperty"
            } else {
                "sp_addextendedproperty"
            };
            format!(
                "{head}EXEC {procedure} @name = N'MS_Description', @value = {}, {levels}",
                national_literal(text)
            )
        }
        (None, _) => format!("{head}EXEC sp_dropextendedproperty @name = N'MS_Description', {levels}"),
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::WriteKind;
    use tablepro_core::column::{ColumnInfo, SqlExpression};
    use tablepro_core::ddl::{
        self as catalog, CollationName, DropDatabaseOptions, DropSchemaOptions, DropTableOptions, InboundForeignKey,
        PrimaryKeyConstraint, SchemaDraft, TruncateTableOptions, UnseenPart, diff_table, table_script_text,
    };
    use tablepro_core::value::Value;

    use super::*;
    use crate::catalog::SqlServerType;

    fn dialect() -> MssqlDialect {
        MssqlDialect::new(16)
    }

    fn column(name: &str, declared: &str, default_constraint_name: Option<&str>) -> ColumnDefinition {
        let default = match default_constraint_name {
            Some(_) => ColumnDefault::Expression(SqlExpression::from_catalog_text("((0))")),
            None => ColumnDefault::None,
        };
        ColumnDefinition::new(
            ColumnInfo {
                name: name.to_owned(),
                column_type: SqlServerType::parse(declared).column_type().0,
                nullable: true,
                primary_key: false,
                is_auto_increment: false,
                is_generated: false,
                partition_scoped: false,
                default,
                comment: None,
            },
            ColumnAttributes {
                default_constraint_name: default_constraint_name.map(str::to_owned),
                ..ColumnAttributes::default()
            },
        )
    }

    fn orders() -> TableDefinition {
        let mut id = column("id", "int", None);
        id.info.primary_key = true;
        id.info.nullable = false;
        TableDefinition {
            table: TableRef::new(Some("dbo".to_owned()), "orders"),
            columns: vec![
                id,
                column("status", "int", Some("DF]x")),
                column("note", "nvarchar(20)", None),
            ],
            primary_key: Some(PrimaryKeyConstraint {
                name: Some("PK_orders".to_owned()),
                columns: vec!["id".to_owned()],
            }),
            indexes: Vec::new(),
            foreign_keys: Vec::new(),
            inbound_foreign_keys: Vec::new(),
            source: None,
            options: None,
            partitioning: None,
            unseen: Vec::new(),
        }
    }

    fn alter(original: &TableDefinition, edit: impl FnOnce(&mut TableDraft)) -> Result<DdlPlan, BuildDdlError> {
        let mut draft = TableDraft::from_definition(original);
        edit(&mut draft);
        dialect().plan_alter_table(original, &diff_table(original, &draft))
    }

    fn sql(plan: Result<DdlPlan, BuildDdlError>) -> Vec<String> {
        plan.expect("the change plans")
            .sql()
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    fn typed(name: &str, declaration: &str) -> DraftColumn {
        DraftColumn::new(name, DraftType::Typed(declaration.to_owned()))
    }

    #[test]
    fn the_script_keeps_a_stated_clustered_index_and_disables_last() {
        let mut table = orders();
        let index = |name: &str, column: &str, definition: &str| tablepro_core::IndexInfo {
            schema: None,
            name: name.to_owned(),
            keys: vec![tablepro_core::meta::IndexKey::Column {
                name: column.to_owned(),
                descending: false,
            }],
            unique: false,
            primary: false,
            predicate: None,
            definition: Some(definition.to_owned()),
            constraint: None,
        };
        table.indexes = vec![
            index(
                "cx",
                "status",
                "CREATE CLUSTERED INDEX [cx] ON [dbo].[orders] ([status]) ON [PRIMARY];\n\n\
                 ALTER INDEX [cx] ON [dbo].[orders] DISABLE",
            ),
            index(
                "ix",
                "note",
                "CREATE NONCLUSTERED INDEX [ix] ON [dbo].[orders] ([note]) ON [PRIMARY]",
            ),
        ];

        let script = sql(dialect().create_table_script(&table));

        assert!(script[0].contains("PRIMARY KEY NONCLUSTERED ([id])"), "{}", script[0]);
        assert_eq!(
            script[script.len() - 3..],
            [
                "CREATE CLUSTERED INDEX [cx] ON [dbo].[orders] ([status]) ON [PRIMARY]",
                "CREATE NONCLUSTERED INDEX [ix] ON [dbo].[orders] ([note]) ON [PRIMARY]",
                "ALTER INDEX [cx] ON [dbo].[orders] DISABLE",
            ]
        );
    }

    #[test]
    fn the_script_names_what_the_login_may_not_read() {
        let mut table = orders();
        table.indexes = vec![tablepro_core::IndexInfo {
            schema: None,
            name: "few".to_owned(),
            keys: vec![tablepro_core::meta::IndexKey::Column {
                name: "status".to_owned(),
                descending: false,
            }],
            unique: true,
            primary: false,
            predicate: None,
            definition: None,
            constraint: None,
        }];
        table.unseen = vec![
            UnseenPart::ColumnDefault("status".to_owned()),
            UnseenPart::IndexFilter("few".to_owned()),
            UnseenPart::ForeignKey("x\nDROP TABLE t".to_owned()),
        ];

        let script = table_script_text(&dialect(), &table).unwrap().unwrap();

        let (notes, create) = script.split_at(script.find("CREATE").unwrap());
        assert!(!create.contains("few"), "{create}");
        assert_eq!(notes.lines().count(), 3, "{notes}");
        assert!(notes.lines().all(|line| line.starts_with("-- ")), "{notes}");
        assert!(notes.contains("the default of column status"), "{notes}");
    }

    #[test]
    fn plan_create_table_simple() {
        let mut draft = TableDraft::new(TableRef::new(Some("dbo".to_owned()), "notes"));
        let mut id = typed("id", "bigint");
        id.primary_key = true;
        id.nullable = false;
        id.auto_increment = true;
        let mut body = typed("body", "nvarchar(255)");
        body.nullable = false;
        body.default = ColumnDefault::Literal(Value::Text("it's".to_owned()));
        let mut created = typed("created_at", "datetime2");
        created.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("getdate()"));
        draft.columns = vec![id, body, created];

        assert_eq!(
            sql(dialect().plan_create_table(&draft)),
            [
                "CREATE TABLE [dbo].[notes] (\n  [id] bigint IDENTITY(1,1) NOT NULL,\n  [body] nvarchar(255) NOT NULL \
              DEFAULT (N'it''s'),\n  [created_at] datetime2 NULL DEFAULT (getdate()),\n  PRIMARY KEY ([id])\n)"
            ]
        );
    }

    #[test]
    fn an_identity_outside_the_key_is_not_null() {
        let mut draft = TableDraft::new(TableRef::new(Some("dbo".to_owned()), "events"));
        let mut id = typed("id", "uniqueidentifier");
        id.primary_key = true;
        id.nullable = false;
        let mut seq = typed("seq", "int");
        seq.auto_increment = true;
        draft.columns = vec![id, seq];

        assert_eq!(
            sql(dialect().plan_create_table(&draft)),
            [
                "CREATE TABLE [dbo].[events] (\n  [id] uniqueidentifier NOT NULL,\n  [seq] int IDENTITY(1,1) NOT NULL,\n  \
                 PRIMARY KEY ([id])\n)"
            ]
        );
    }

    #[test]
    fn a_dumped_table_states_its_seed_and_its_key_as_the_catalogue_has_them() {
        let mut table = orders();
        table.columns[0].attributes.identity = IdentityStyle::MssqlIdentity;
        table.columns[0].info.is_auto_increment = true;
        table.columns[2].info.comment = Some("why".to_owned());
        let facts = CreateTableFacts {
            key: Some(KeyClause {
                name: "PK_orders".to_owned(),
                clustered: false,
                keys: "[id] DESC".to_owned(),
            }),
            identity: IdentitySeed::new("1000", "-5"),
        };

        let script = dialect().table_script(&table, &facts).expect("the script");

        assert_eq!(
            script.create,
            "CREATE TABLE [dbo].[orders] (\n  [id] int IDENTITY(1000,-5) NOT NULL,\n  [status] int NULL DEFAULT ((0)),\n  \
             [note] nvarchar(20) NULL,\n  CONSTRAINT [PK_orders] PRIMARY KEY NONCLUSTERED ([id] DESC)\n)"
        );
        assert_eq!(script.comments.len(), 1);
        assert!(script.indexes.is_empty() && script.stated.is_empty());
        let shown = sql(dialect().create_table_script(&table));
        assert!(shown[0].contains("[id] int IDENTITY(1,1) NOT NULL"), "{}", shown[0]);
        assert!(shown[0].ends_with("PRIMARY KEY ([id])\n)"), "{}", shown[0]);
    }

    #[test]
    fn show_create_table_keeps_the_seed_the_catalogue_read() {
        let mut table = orders();
        table.columns[0].attributes.identity = IdentityStyle::MssqlIdentity;
        table.columns[0].attributes.identity_seed = IdentitySeed::new("100", "5");
        table.columns[0].info.is_auto_increment = true;

        let shown = sql(dialect().create_table_script(&table));

        assert!(shown[0].contains("[id] int IDENTITY(100,5) NOT NULL"), "{}", shown[0]);
    }

    #[test]
    fn plan_create_table_composite_key_index_and_foreign_key() {
        let mut draft = TableDraft::new(TableRef::new(Some("dbo".to_owned()), "lines"));
        let mut order = typed("order_id", "int");
        order.primary_key = true;
        order.nullable = false;
        let mut line = typed("line", "int");
        line.primary_key = true;
        line.nullable = false;
        let mut sku = typed("sku", "nvarchar(40)");
        sku.comment = Some("stock unit".to_owned());
        draft.columns = vec![order, line, sku];
        draft.indexes = vec![tablepro_core::meta::IndexInfo {
            schema: None,
            name: "by_sku".to_owned(),
            keys: vec![tablepro_core::meta::IndexKey::Column {
                name: "sku".to_owned(),
                descending: false,
            }],
            unique: false,
            primary: false,
            predicate: Some("([sku] IS NOT NULL)".to_owned()),
            definition: None,
            constraint: None,
        }];
        draft.foreign_keys = vec![tablepro_core::ForeignKeyInfo {
            name: "lines_order_fk".to_owned(),
            columns: vec!["order_id".to_owned()],
            ref_schema: None,
            ref_table: "orders".to_owned(),
            ref_columns: vec!["id".to_owned()],
            on_delete: Some(ReferentialAction::Cascade),
            on_update: None,
            details: tablepro_core::ddl::ForeignKeyDetails::default(),
        }];

        assert_eq!(
            sql(dialect().plan_create_table(&draft)),
            [
                "CREATE TABLE [dbo].[lines] (\n  [order_id] int NOT NULL,\n  [line] int NOT NULL,\n  [sku] \
                 nvarchar(40) NULL,\n  PRIMARY KEY ([order_id], [line]),\n  CONSTRAINT [lines_order_fk] FOREIGN KEY \
                 ([order_id]) REFERENCES [dbo].[orders] ([id]) ON DELETE CASCADE\n)",
                "CREATE INDEX [by_sku] ON [dbo].[lines] ([sku]) WHERE ([sku] IS NOT NULL)",
                "EXEC sp_addextendedproperty @name = N'MS_Description', \
                 @value = N'stock unit', @level0type = N'SCHEMA', @level0name = N'dbo', @level1type = \
                 N'TABLE', @level1name = N'lines', @level2type = N'COLUMN', @level2name = N'sku'",
            ]
        );
    }

    #[test]
    fn plan_alter_table_nullability_type_and_default() {
        let plan = alter(&orders(), |draft| {
            let status = &mut draft.columns[1];
            status.column_type = DraftType::Typed("bigint".to_owned());
            status.nullable = false;
            status.default = ColumnDefault::Literal(Value::Int(1));
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE [dbo].[orders] DROP CONSTRAINT [DF]]x]",
                "ALTER TABLE [dbo].[orders] ALTER COLUMN [status] bigint NOT NULL",
                "ALTER TABLE [dbo].[orders] ADD CONSTRAINT [DF]]x] DEFAULT (1) FOR [status]",
            ]
        );
    }

    #[test]
    fn mssql_nullability_change_restates_collation_and_sparse() {
        let mut original = orders();
        original.columns[2].attributes.collation = Some(CollationName::new(None, "Latin1_General_100_CS_AS"));
        let mut weight = column("weight", "int", None);
        weight.attributes.sparse = true;
        original.columns.push(weight);
        let mut code = column("code", "varchar(10)", None);
        code.attributes.collation = Some(CollationName::new(None, "Latin1_General_BIN"));
        code.attributes.masking_function = Some("partial(1,\"X's\",0)".to_owned());
        original.columns.push(code);

        let plan = alter(&original, |draft| {
            draft.columns[2].nullable = false;
            draft.columns[3].column_type = DraftType::Typed("bigint".to_owned());
            draft.columns[4].column_type = DraftType::Typed("varchar(40)".to_owned());
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE [dbo].[orders] ALTER COLUMN [note] nvarchar(20) COLLATE Latin1_General_100_CS_AS NOT NULL",
                "ALTER TABLE [dbo].[orders] ALTER COLUMN [weight] bigint SPARSE NULL",
                "ALTER TABLE [dbo].[orders] ALTER COLUMN [code] varchar(40) COLLATE Latin1_General_BIN NULL",
                "ALTER TABLE [dbo].[orders] ALTER COLUMN [code] ADD MASKED WITH (FUNCTION = N'partial(1,\"X''s\",0)')",
            ]
        );
        assert_eq!(
            sql(dialect().create_table_script(&original))[0],
            "CREATE TABLE [dbo].[orders] (\n  [id] int NOT NULL,\n  [status] int NULL DEFAULT ((0)),\n  [note] \
             nvarchar(20) COLLATE Latin1_General_100_CS_AS NULL,\n  [weight] int SPARSE NULL,\n  [code] varchar(10) \
             COLLATE Latin1_General_BIN MASKED WITH (FUNCTION = N'partial(1,\"X''s\",0)') NULL,\n  PRIMARY KEY \
             ([id])\n)"
        );
    }

    #[test]
    fn a_type_that_cannot_keep_the_mask_or_sparse_is_refused() {
        let mut original = orders();
        let mut weight = column("weight", "int", None);
        weight.attributes.sparse = true;
        original.columns.push(weight);
        let mut code = column("code", "varchar(10)", None);
        code.attributes.masking_function = Some("partial(1,\"X\",0)".to_owned());
        original.columns.push(code);
        let mut amount = column("amount", "int", None);
        amount.attributes.masking_function = Some("random(1, 9)".to_owned());
        original.columns.push(amount);
        let retyped = |column: usize, declared: &str| {
            alter(&original, |draft| {
                draft.columns[column].column_type = DraftType::Typed(declared.to_owned())
            })
        };
        let conflict = |attribute: &str| {
            Err(BuildDdlError::Refused {
                column: original.columns[3].name().to_owned(),
                operation: DdlOperation::AlterColumnType,
                reason: RefusalReason::ConflictingAttribute(attribute.to_owned()),
            })
        };

        assert_eq!(retyped(3, "text"), conflict("SPARSE"));
        assert_eq!(retyped(3, "geometry"), conflict("SPARSE"));
        assert!(retyped(3, "nvarchar(40)").is_ok());
        assert!(matches!(
            retyped(4, "int"),
            Err(BuildDdlError::Refused { reason: RefusalReason::ConflictingAttribute(mask), .. })
                if mask == "MASKED WITH (FUNCTION = N'partial(1,\"X\",0)')"
        ));
        assert!(retyped(4, "nchar(10)").is_ok());
        assert!(matches!(
            retyped(5, "varchar(10)"),
            Err(BuildDdlError::Refused {
                reason: RefusalReason::ConflictingAttribute(_),
                ..
            })
        ));
        assert!(retyped(5, "money").is_ok());
        assert!(mask_takes("default()", &ColumnKind::Uuid));
        assert!(mask_takes("datetime(\"Y\")", &ColumnKind::Date));
        assert!(!mask_takes("email()", &ColumnKind::Date));
    }

    #[test]
    fn a_sparse_column_takes_neither_not_null_nor_a_default() {
        let mut original = orders();
        let mut weight = column("weight", "int", None);
        weight.attributes.sparse = true;
        original.columns.push(weight);
        let sparse = Permission::Refused(RefusalReason::ConflictingAttribute("SPARSE".to_owned()));

        let permissions = dialect().column_capabilities(&original, &original.columns[3]);
        let not_null = alter(&original, |draft| draft.columns[3].nullable = false);

        assert_eq!(permissions.alter_nullability, sparse);
        assert_eq!(permissions.alter_default, sparse);
        assert_eq!(permissions.alter_type, Permission::Allowed);
        assert!(matches!(
            not_null,
            Err(BuildDdlError::Refused {
                operation: DdlOperation::AlterColumnNullability,
                ..
            })
        ));
    }

    #[test]
    fn a_collation_tsql_cannot_name_bare_refuses_a_restatement() {
        let mut original = orders();
        original.columns[2].attributes.collation = Some(CollationName::new(None, "odd]name"));

        let permissions = dialect().column_capabilities(&original, &original.columns[2]);

        let odd = Permission::Refused(RefusalReason::UnmodeledAttribute("COLLATE odd]name".to_owned()));
        assert_eq!(permissions.alter_type, odd);
        assert_eq!(permissions.alter_nullability, odd);
        assert_eq!(permissions.alter_comment, Permission::Allowed);
        assert!(matches!(
            dialect().create_table_script(&original),
            Err(BuildDdlError::Refused {
                operation: DdlOperation::CreateTable,
                ..
            })
        ));
    }

    #[test]
    fn mssql_default_drop_uses_catalog_name_with_bracket_escaping() {
        let cleared = alter(&orders(), |draft| draft.columns[1].default = ColumnDefault::None);
        let added = alter(&orders(), |draft| {
            draft.columns[2].default = ColumnDefault::Literal(Value::Text("x".to_owned()));
        });

        let cleared = sql(cleared);
        assert_eq!(cleared, ["ALTER TABLE [dbo].[orders] DROP CONSTRAINT [DF]]x]"]);
        assert!(
            cleared
                .iter()
                .all(|sql| !sql.contains("DECLARE") && !sql.contains("EXEC("))
        );
        assert_eq!(sql(added), ["ALTER TABLE [dbo].[orders] ADD DEFAULT (N'x') FOR [note]"]);
    }

    #[test]
    fn an_index_drops_by_its_name_and_a_unique_constraint_as_one() {
        let index = |name: &str, unique: bool, definition: Option<&str>| IndexInfo {
            schema: None,
            name: name.to_owned(),
            keys: vec![tablepro_core::meta::IndexKey::Column {
                name: "note".to_owned(),
                descending: false,
            }],
            unique,
            primary: false,
            predicate: None,
            definition: definition.map(str::to_owned),
            constraint: None,
        };
        let mut original = orders();
        original.indexes = vec![
            index(
                "IX_note",
                true,
                Some("CREATE UNIQUE NONCLUSTERED INDEX [IX_note] ON [dbo].[orders] ([note])"),
            ),
            index("UQ_note", true, None),
            index("HX_note", false, None),
        ];

        let plan = alter(&original, |draft| draft.indexes.clear());

        assert_eq!(
            sql(plan),
            [
                "DROP INDEX [IX_note] ON [dbo].[orders]",
                "ALTER TABLE [dbo].[orders] DROP CONSTRAINT [UQ_note]",
                "DROP INDEX [HX_note] ON [dbo].[orders]",
            ]
        );
    }

    #[test]
    fn type_change_with_default_orders_drop_alter_readd() {
        let plan = alter(&orders(), |draft| {
            draft.columns[1].column_type = DraftType::Typed("bigint".to_owned());
            draft.columns[1].primary_key = true;
            draft.columns[1].nullable = false;
            draft.columns.push(typed("added", "int"));
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE [dbo].[orders] DROP CONSTRAINT [PK_orders]",
                "ALTER TABLE [dbo].[orders] DROP CONSTRAINT [DF]]x]",
                "ALTER TABLE [dbo].[orders] ALTER COLUMN [status] bigint NOT NULL",
                "ALTER TABLE [dbo].[orders] ADD [added] int NULL",
                "ALTER TABLE [dbo].[orders] ADD CONSTRAINT [DF]]x] DEFAULT ((0)) FOR [status]",
                "ALTER TABLE [dbo].[orders] ADD CONSTRAINT [PK_orders] PRIMARY KEY ([id], [status])",
            ]
        );
    }

    #[test]
    fn default_only_change_drops_then_adds() {
        let plan = alter(&orders(), |draft| {
            draft.columns[1].default = ColumnDefault::Literal(Value::Int(5));
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE [dbo].[orders] DROP CONSTRAINT [DF]]x]",
                "ALTER TABLE [dbo].[orders] ADD CONSTRAINT [DF]]x] DEFAULT (5) FOR [status]",
            ]
        );
    }

    #[test]
    fn clearing_default_only_drops() {
        let plan = alter(&orders(), |draft| draft.columns[1].default = ColumnDefault::None);

        assert_eq!(sql(plan), ["ALTER TABLE [dbo].[orders] DROP CONSTRAINT [DF]]x]"]);
    }

    #[test]
    fn new_default_without_existing_constraint_adds_unnamed() {
        let typed_only = alter(&orders(), |draft| {
            draft.columns[2].column_type = DraftType::Typed("nvarchar(40)".to_owned());
        });
        let defaulted = alter(&orders(), |draft| {
            draft.columns[2].default = ColumnDefault::Expression(SqlExpression::from_catalog_text("N'x'"));
        });

        assert_eq!(
            sql(typed_only),
            ["ALTER TABLE [dbo].[orders] ALTER COLUMN [note] nvarchar(40) NULL"]
        );
        assert_eq!(
            sql(defaulted),
            ["ALTER TABLE [dbo].[orders] ADD DEFAULT (N'x') FOR [note]"]
        );
    }

    #[test]
    fn constraint_name_with_bracket_is_escaped() {
        let mut table = orders();
        table.columns[1].attributes.default_constraint_name = Some("DF [a]] b".to_owned());

        let plan = alter(&table, |draft| {
            draft.columns[1].column_type = DraftType::Typed("smallint".to_owned());
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE [dbo].[orders] DROP CONSTRAINT [DF [a]]]] b]",
                "ALTER TABLE [dbo].[orders] ALTER COLUMN [status] smallint NULL",
                "ALTER TABLE [dbo].[orders] ADD CONSTRAINT [DF [a]]]] b] DEFAULT ((0)) FOR [status]",
            ]
        );
    }

    #[test]
    fn a_renamed_column_takes_its_default_back_under_the_new_name() {
        let plan = alter(&orders(), |draft| {
            draft.columns[1].name = "state".to_owned();
            draft.columns[1].column_type = DraftType::Typed("bigint".to_owned());
            draft.columns[2].name = "status".to_owned();
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE [dbo].[orders] DROP CONSTRAINT [DF]]x]",
                "EXEC sp_rename N'[dbo].[orders].[status]', N'state', N'COLUMN'",
                "EXEC sp_rename N'[dbo].[orders].[note]', N'status', N'COLUMN'",
                "ALTER TABLE [dbo].[orders] ALTER COLUMN [state] bigint NULL",
                "ALTER TABLE [dbo].[orders] ADD CONSTRAINT [DF]]x] DEFAULT ((0)) FOR [state]",
            ]
        );
    }

    #[test]
    fn a_swap_steps_aside_through_a_temporary_name() {
        let plan = alter(&orders(), |draft| {
            draft.columns[1].name = "note".to_owned();
            draft.columns[2].name = "status".to_owned();
        });

        assert_eq!(
            sql(plan),
            [
                "EXEC sp_rename N'[dbo].[orders].[status]', N'__tablepro_rename_1', N'COLUMN'",
                "EXEC sp_rename N'[dbo].[orders].[note]', N'status', N'COLUMN'",
                "EXEC sp_rename N'[dbo].[orders].[__tablepro_rename_1]', N'note', N'COLUMN'",
            ]
        );
    }

    #[test]
    fn a_dropped_column_loses_its_default_constraint_first() {
        let plan = alter(&orders(), |draft| {
            draft.columns.retain(|column| column.name != "status")
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE [dbo].[orders] DROP CONSTRAINT [DF]]x]",
                "ALTER TABLE [dbo].[orders] DROP COLUMN [status]",
            ]
        );
    }

    #[test]
    fn sp_rename_quotes_parts() {
        let plan = alter(&orders(), |draft| {
            draft.table.name = "đơn hàng".to_owned();
            draft.columns[2].name = "o'brien".to_owned();
        });

        assert_eq!(
            sql(plan),
            [
                "EXEC sp_rename N'[dbo].[orders]', N'đơn hàng'",
                "EXEC sp_rename N'[dbo].[đơn hàng].[note]', N'o''brien', N'COLUMN'",
            ]
        );
        let dotted = alter(&orders(), |draft| draft.columns[2].name = "d".to_owned());
        let mut table = orders();
        table.columns[2].info.name = "a.b]c".to_owned();
        let bracketed = alter(&table, |draft| draft.columns[2].name = "d".to_owned());
        assert_eq!(
            sql(dotted),
            ["EXEC sp_rename N'[dbo].[orders].[note]', N'd', N'COLUMN'"]
        );
        assert_eq!(
            sql(bracketed),
            ["EXEC sp_rename N'[dbo].[orders].[a.b]]c]', N'd', N'COLUMN'"]
        );
    }

    #[test]
    fn a_comment_change_picks_the_procedure_for_what_was_there() {
        let mut table = orders();
        table.columns[2].info.comment = Some("old".to_owned());

        let updated = alter(&table, |draft| draft.columns[2].comment = Some("new".to_owned()));
        let dropped = alter(&table, |draft| draft.columns[2].comment = None);

        assert!(sql(updated)[0].contains("EXEC sp_updateextendedproperty @name = N'MS_Description', @value = N'new'"));
        assert!(sql(dropped)[0].contains("EXEC sp_dropextendedproperty @name = N'MS_Description'"));
    }

    #[test]
    fn pk_change_order_and_name_reuse() {
        let plan = alter(&orders(), |draft| {
            draft.columns[2].primary_key = true;
            draft.columns[2].nullable = false;
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE [dbo].[orders] DROP CONSTRAINT [PK_orders]",
                "ALTER TABLE [dbo].[orders] ALTER COLUMN [note] nvarchar(20) NOT NULL",
                "ALTER TABLE [dbo].[orders] ADD CONSTRAINT [PK_orders] PRIMARY KEY ([id], [note])",
            ]
        );
    }

    fn referenced(table: &mut TableDefinition, column: &str) {
        table.inbound_foreign_keys = vec![InboundForeignKey {
            child_compares_alike: true,
            name: "lines_order_fk".to_owned(),
            table: TableRef::new(Some("dbo".to_owned()), "lines"),
            columns: vec!["order_id".to_owned()],
            referenced_columns: vec![column.to_owned()],
        }];
    }

    #[test]
    fn primary_key_referenced_by_foreign_key_is_refused() {
        let mut table = orders();
        referenced(&mut table, "id");

        let permissions = dialect().column_capabilities(&table, &table.columns[2]);

        assert_eq!(
            permissions.alter_primary_key,
            Permission::Refused(RefusalReason::ReferencedByForeignKeys(vec![
                "lines_order_fk".to_owned()
            ]))
        );
    }

    #[test]
    fn drop_of_referenced_column_is_refused() {
        let mut table = orders();
        referenced(&mut table, "note");

        let plan = alter(&table, |draft| draft.columns.retain(|column| column.name != "note"));

        assert!(
            matches!(
                plan,
                Err(BuildDdlError::Refused {
                    operation: DdlOperation::DropColumn,
                    reason: RefusalReason::ReferencedByForeignKeys(_),
                    ..
                })
            ),
            "{plan:?}"
        );
    }

    #[test]
    fn restrict_is_not_an_action_sql_server_takes() {
        assert!(!dialect().referential_actions().contains(&ReferentialAction::Restrict));
        assert!(DdlDialect::capabilities(&dialect()).partial_indexes);
        assert!(!DdlDialect::capabilities(&dialect()).expression_index_keys);
        assert_eq!(
            sql(dialect().plan_drop_table(
                &TableRef::new(Some("dbo".to_owned()), "orders"),
                DropTableOptions {
                    if_exists: true,
                    cascade: false
                }
            )),
            ["DROP TABLE IF EXISTS [dbo].[orders]"]
        );
    }

    #[test]
    fn a_truncate_names_the_table_and_takes_no_option() {
        let table = TableRef::new(Some("dbo".to_owned()), "or]ders");

        let plan = dialect()
            .plan_truncate_table(&table, &TruncateTableOptions::default())
            .expect("a plan");

        assert_eq!(plan.sql(), ["TRUNCATE TABLE [dbo].[or]]ders]"]);
        assert_eq!(plan.kind, WriteKind::SchemaChanges);
        let cascade = TruncateTableOptions {
            cascade: true,
            ..TruncateTableOptions::default()
        };
        assert_eq!(
            dialect().plan_truncate_table(&table, &cascade),
            Err(BuildDdlError::Unsupported(DdlOperation::TruncateTableCascade))
        );
        let restart = TruncateTableOptions {
            restart_identity: true,
            ..TruncateTableOptions::default()
        };
        assert_eq!(
            dialect().plan_truncate_table(&table, &restart),
            Err(BuildDdlError::Unsupported(DdlOperation::TruncateRestartIdentity))
        );
    }

    #[test]
    fn a_schema_is_created_with_its_owner_and_dropped_without_cascade() {
        let draft = SchemaDraft {
            name: "sa]les".to_owned(),
            owner: Some("ann".to_owned()),
        };

        let created = dialect().plan_create_schema(&draft);
        let dropped = dialect().plan_drop_schema("sales", DropSchemaOptions::default());

        assert_eq!(sql(created), ["CREATE SCHEMA [sa]]les] AUTHORIZATION [ann]"]);
        assert_eq!(sql(dropped), ["DROP SCHEMA [sales]"]);
        assert_eq!(
            dialect().plan_drop_schema("sales", DropSchemaOptions { cascade: true }),
            Err(BuildDdlError::Unsupported(DdlOperation::DropSchemaCascade))
        );
    }

    #[test]
    fn a_database_is_created_outside_a_transaction_with_a_bare_collation() {
        let mut draft = DatabaseDraft::named("sh]op");
        draft.collation = Some("Latin1_General_100_CI_AS_SC_UTF8".to_owned());

        let plan = dialect().plan_create_database(&draft).expect("a plan");

        assert_eq!(
            plan.sql(),
            ["CREATE DATABASE [sh]]op] COLLATE Latin1_General_100_CI_AS_SC_UTF8"]
        );
        assert_eq!(plan.kind, WriteKind::DatabaseChanges);
        assert_eq!(
            sql(dialect().plan_create_database(&DatabaseDraft::named("shop"))),
            ["CREATE DATABASE [shop]"]
        );
        draft.collation = Some("Latin1_General_CI_AS; DROP DATABASE x".to_owned());
        assert!(matches!(
            dialect().plan_create_database(&draft),
            Err(BuildDdlError::InvalidOption {
                option: CatalogOption::Collation,
                ..
            })
        ));
        let mut owned = DatabaseDraft::named("shop");
        owned.owner = Some("ann".to_owned());
        assert_eq!(
            dialect().plan_create_database(&owned),
            Err(BuildDdlError::Unsupported(DdlOperation::CatalogOwner))
        );
        let mut encoded = DatabaseDraft::named("shop");
        encoded.encoding = Some("UTF8".to_owned());
        assert!(matches!(
            dialect().plan_create_database(&encoded),
            Err(BuildDdlError::InvalidOption {
                option: CatalogOption::Encoding,
                ..
            })
        ));
    }

    #[test]
    fn a_database_is_dropped_outside_a_transaction_and_never_forced() {
        let dropped = dialect()
            .plan_drop_database("sh]op", &DropDatabaseOptions::default())
            .expect("a plan");

        assert_eq!(dropped.sql(), ["DROP DATABASE [sh]]op]"]);
        assert_eq!(dropped.kind, WriteKind::DatabaseChanges);
        let force = DropDatabaseOptions {
            force: true,
            cluster: None,
        };
        assert_eq!(
            dialect().plan_drop_database("shop", &force),
            Err(BuildDdlError::Unsupported(DdlOperation::DropDatabaseForce))
        );
        let clustered = DropDatabaseOptions {
            force: false,
            cluster: Some("main".to_owned()),
        };
        assert_eq!(
            dialect().plan_drop_database("shop", &clustered),
            Err(BuildDdlError::Unsupported(DdlOperation::OnCluster))
        );
    }

    #[test]
    fn a_name_longer_than_a_sysname_is_refused() {
        let longest = SchemaDraft {
            name: "é".repeat(128),
            owner: None,
        };
        let longer = "d".repeat(129);

        assert!(dialect().plan_create_schema(&longest).is_ok());
        assert!(
            dialect()
                .plan_create_database(&DatabaseDraft::named("d".repeat(128)))
                .is_ok()
        );
        assert!(matches!(
            dialect().plan_create_database(&DatabaseDraft::named(longer.clone())),
            Err(BuildDdlError::InvalidOption {
                option: CatalogOption::Name,
                ..
            })
        ));
        assert!(matches!(
            dialect().plan_create_schema(&SchemaDraft {
                name: longer,
                owner: None
            }),
            Err(BuildDdlError::InvalidOption {
                option: CatalogOption::Name,
                ..
            })
        ));
    }

    #[test]
    fn the_servers_own_databases_and_schemas_are_protected() {
        let dialect = dialect();

        for name in ["master", "MODEL", "msdb", "tempdb"] {
            assert!(dialect.protects_database(name), "{name}");
        }
        assert!(!dialect.protects_database("shop"));
        for name in [
            "dbo",
            "guest",
            "sys",
            "INFORMATION_SCHEMA",
            "db_owner",
            "db_denydatawriter",
        ] {
            assert!(dialect.protects_schema(name), "{name}");
        }
        assert!(!dialect.protects_schema("sales"));
        assert!(!dialect.protects_schema("db_sales"));
    }

    /// The sidebar offers what the capabilities say, so each one has to
    /// plan, with every option it offers.
    #[test]
    fn every_offered_catalog_operation_plans() {
        let dialect = dialect();
        let offered = catalog::catalog_capabilities(&dialect);
        let table = TableRef::new(Some("dbo".to_owned()), "orders");
        let truncate = TruncateTableOptions {
            cascade: offered.truncate_cascade,
            restart_identity: offered.truncate_restart_identity,
            cluster: None,
        };
        let schema = SchemaDraft {
            name: "sales".to_owned(),
            owner: offered.schema_owner.then(|| "ann".to_owned()),
        };
        let mut database = DatabaseDraft::named("shop");
        database.collation = offered
            .database_fields
            .collation
            .then(|| "Latin1_General_CI_AS".to_owned());
        let drop_schema = DropSchemaOptions {
            cascade: offered.drop_schema_cascade,
        };
        let drop_database = DropDatabaseOptions {
            force: offered.drop_database_force,
            cluster: None,
        };

        assert!(offered.truncate_table && offered.truncate_refused_when_referenced);
        assert!(offered.create_schema && offered.drop_schema && offered.schema_owner);
        assert!(offered.create_database && offered.drop_database && !offered.drop_database_force);
        assert!(!offered.on_cluster && !offered.drop_schema_cascade);
        assert!(catalog::plan_truncate_table(&dialect, &table, &truncate).is_ok());
        assert!(catalog::plan_create_schema(&dialect, &schema).is_ok());
        assert!(catalog::plan_drop_schema(&dialect, "sales", drop_schema).is_ok());
        assert!(catalog::plan_create_database(&dialect, &database).is_ok());
        assert!(catalog::plan_drop_database(&dialect, "shop", &drop_database).is_ok());
    }

    #[test]
    fn every_type_suggestion_parses() {
        let dialect = dialect();

        for suggestion in dialect.type_suggestions() {
            assert!(dialect.parse_type(suggestion).is_ok(), "{suggestion}");
        }
        assert!(dialect.parse_type(dialect.default_column_type()).is_ok());
    }

    #[test]
    fn a_view_and_a_sequence_drop_by_their_own_keyword() {
        use tablepro_core::ddl::{DroppableObject, plan_drop_object};
        let name = TableRef::new(Some("sales".to_owned()), "recent");
        let plain = DropTableOptions::default();
        let sql = |object| plan_drop_object(&dialect(), object, &name, plain).map(|plan| plan.sql().concat());

        assert_eq!(sql(DroppableObject::View), Ok("DROP VIEW [sales].[recent]".to_owned()));
        assert_eq!(
            sql(DroppableObject::Sequence),
            Ok("DROP SEQUENCE [sales].[recent]".to_owned())
        );
        assert_eq!(
            sql(DroppableObject::MaterializedView),
            Err(BuildDdlError::Unsupported(DdlOperation::DropMaterializedView))
        );
    }

    #[test]
    fn a_key_the_source_left_unchecked_is_added_so() {
        use tablepro_core::ddl::ForeignKeyDetails;
        let key = |name: &str, enforcement| ForeignKeyInfo {
            name: name.to_owned(),
            columns: vec!["status".to_owned()],
            ref_schema: None,
            ref_table: "states".to_owned(),
            ref_columns: vec!["id".to_owned()],
            on_delete: None,
            on_update: None,
            details: ForeignKeyDetails {
                enforcement,
                ..ForeignKeyDetails::NONE
            },
        };
        let changes = TableChanges {
            added_foreign_keys: vec![
                key("written", ForeignKeyEnforcement::Written),
                key("off", ForeignKeyEnforcement::Off),
            ],
            ..TableChanges::default()
        };

        assert_eq!(
            sql(dialect().plan_alter_table(&orders(), &changes)),
            [
                "ALTER TABLE [dbo].[orders] WITH NOCHECK ADD CONSTRAINT [written] FOREIGN KEY ([status]) \
                 REFERENCES [dbo].[states] ([id])",
                "ALTER TABLE [dbo].[orders] WITH NOCHECK ADD CONSTRAINT [off] FOREIGN KEY ([status]) \
                 REFERENCES [dbo].[states] ([id])",
                "ALTER TABLE [dbo].[orders] NOCHECK CONSTRAINT [off]",
            ]
        );
    }
}
