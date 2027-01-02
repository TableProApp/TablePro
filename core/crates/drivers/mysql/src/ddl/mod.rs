mod maintenance;
mod mysql_column_definition;

use tablepro_core::column::ColumnDefault;
use tablepro_core::ddl::ddl_sql::{column_list, create_index_sql, foreign_key_sql, index_keys_sql};
use tablepro_core::ddl::{
    BuildDdlError, CatalogCapabilities, CatalogOption, ChangedAttributes, ColumnAlteration, ColumnCapabilities,
    ColumnDefinition, DatabaseDraft, DatabaseFields, DdlCapabilities, DdlDialect, DdlOperation, DdlPlan,
    DraftTableOptions, IndexStatement, MaintenanceInfo, MaintenanceOptions, MaintenanceTarget, NameLimit, Permission,
    ReferentialAction, RefusalReason, TableChanges, TableDefinition, TableDraft, TableOptionsChange, bare_word,
    check_database_draft, named,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{IndexInfo, TableRef};

use crate::catalog::printed_names;
use crate::dialect::MySqlDialect;
use crate::flavour::MySqlFlavour;
use crate::metadata::SYSTEM_DATABASES;
use mysql_column_definition::{nullability_permission, render, restatement};

const fn capabilities(expression_index_keys: bool) -> DdlCapabilities {
    DdlCapabilities {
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
        // An AUTO_INCREMENT column has to be a key.
        auto_increment_outside_primary_key: false,
        create_index: true,
        drop_index: true,
        expression_index_keys,
        descending_index_keys: true,
        partial_indexes: false,
        add_foreign_key: true,
        drop_foreign_key: true,
        column_comments: true,
        // MySQL parses CASCADE on DROP TABLE and does nothing with it.
        drop_table_cascade: false,
        column_defaults: true,
        required_columns: true,
        declared_column_order: true,
        column_collations: true,
        table_options: true,
    }
}

static FUNCTIONAL_KEYS: DdlCapabilities = capabilities(true);
static COLUMN_KEYS: DdlCapabilities = capabilities(false);

/// InnoDB parses SET DEFAULT and then refuses the table that uses it.
const REFERENTIAL_ACTIONS: &[ReferentialAction] = &[
    ReferentialAction::NoAction,
    ReferentialAction::Restrict,
    ReferentialAction::Cascade,
    ReferentialAction::SetNull,
];

const TYPE_SUGGESTIONS: &[&str] = &[
    "INT",
    "BIGINT",
    "SMALLINT",
    "TINYINT",
    "VARCHAR(255)",
    "TEXT",
    "BOOLEAN",
    "DATETIME",
    "TIMESTAMP",
    "DATE",
    "TIME",
    "DECIMAL(10, 2)",
    "FLOAT",
    "DOUBLE",
    "JSON",
    "BLOB",
    "CHAR(36)",
];

/// MySQL restates a column whole, so every changed column is one
/// MODIFY or CHANGE carrying its full definition, and the column changes
/// share one ALTER TABLE. Each clause of it names columns as the table
/// had them, so renames that swap names, or take the name of a column
/// the same statement drops, need no order. A foreign key is dropped in
/// a statement before it and added in one after it: MySQL refuses to
/// drop and add a key of the same name in one statement. MySQL commits
/// each DDL statement on its own, so a failure leaves the statements
/// before it applied.
///
/// A CONVERT TO runs as a statement of its own after every drop and
/// before every ADD, since a foreign key or index still on a column can
/// refuse it. No column is restated beside it (`TableChanges::check`).
impl DdlDialect for MySqlDialect {
    fn capabilities(&self) -> &DdlCapabilities {
        match self.has_functional_key_parts() {
            true => &FUNCTIONAL_KEYS,
            false => &COLUMN_KEYS,
        }
    }

    fn sql_dialect(&self) -> &dyn SqlDialect {
        self
    }

    /// The definition reads no options for a view or an NDB table, so
    /// neither offers them.
    fn table_capabilities(&self, table: &TableDefinition) -> DdlCapabilities {
        DdlCapabilities {
            table_options: table.options.is_some(),
            ..*DdlDialect::capabilities(self)
        }
    }

    /// Every change but a rename writes the column again whole, its
    /// comment included, so each takes what the restatement takes. A
    /// generated column is restated with its expression, but takes no
    /// default and no AUTO_INCREMENT. A MODIFY restates the type too, so a
    /// column whose type the catalogue did not spell cannot take one.
    fn column_capabilities(&self, table: &TableDefinition, column: &ColumnDefinition) -> ColumnCapabilities {
        let capabilities = DdlDialect::capabilities(self);
        let engine = |allowed: bool| Permission::unless(allowed, RefusalReason::EngineUnsupported);
        let restated = || restatement(column);
        let mut permissions = ColumnCapabilities::standard(capabilities, table, column);
        permissions.alter_type = engine(capabilities.alter_column_type).and(restated);
        permissions.alter_nullability = engine(capabilities.alter_column_nullability)
            .and(restated)
            .and(|| nullability_permission(self, column));
        permissions.alter_default = permissions.alter_default.and(restated);
        permissions.alter_auto_increment = permissions.alter_auto_increment.and(restated);
        permissions.alter_comment = engine(capabilities.column_comments).and(restated);
        permissions.alter_collation = engine(capabilities.column_collations).and(restated);
        if column.info.column_type.catalog.is_none() {
            let unreadable = || Permission::Refused(RefusalReason::UnreadableDefinition);
            permissions.alter_nullability = permissions.alter_nullability.and(unreadable);
            permissions.alter_default = permissions.alter_default.and(unreadable);
            permissions.alter_auto_increment = permissions.alter_auto_increment.and(unreadable);
            permissions.alter_comment = permissions.alter_comment.and(unreadable);
            permissions.alter_collation = permissions.alter_collation.and(unreadable);
        }
        permissions
    }

    fn type_suggestions(&self) -> &'static [&'static str] {
        TYPE_SUGGESTIONS
    }

    fn default_column_type(&self) -> &'static str {
        "VARCHAR(255)"
    }

    fn referential_actions(&self) -> &'static [ReferentialAction] {
        REFERENTIAL_ACTIONS
    }

    fn plan_create_table(&self, draft: &TableDraft) -> Result<DdlPlan, BuildDdlError> {
        draft.check_create(self)?;
        let table = TableRef::new(draft.table.schema.clone(), draft.table.name.trim());
        let mut definitions = draft
            .columns
            .iter()
            .map(|column| render(self, column))
            .collect::<Result<Vec<_>, _>>()?;
        let key: Vec<String> = draft.primary_key().into_iter().map(str::to_owned).collect();
        if !key.is_empty() {
            definitions.push(format!("PRIMARY KEY ({})", column_list(self, &key)));
        }
        definitions.extend(draft.foreign_keys.iter().map(|key| foreign_key_sql(self, &table, key)));
        let options = draft
            .options
            .as_ref()
            .map(|options| create_options(self, options))
            .unwrap_or_default();
        let mut statements = vec![format!(
            "CREATE TABLE {} (\n  {}\n){options}",
            self.qualify(&table),
            definitions.join(",\n  ")
        )];
        statements.extend(
            draft
                .indexes
                .iter()
                .filter(|index| !index.primary)
                .map(|index| create_index_sql(self, &table, index)),
        );
        Ok(DdlPlan::from_sql(statements))
    }

    fn plan_alter_table(&self, original: &TableDefinition, changes: &TableChanges) -> Result<DdlPlan, BuildDdlError> {
        DdlPlan::for_changes(changes, alter_statements(self, original, changes, Vec::new())?)
    }

    /// A foreign key needs an index on its columns at every moment (error
    /// 1553), so a copied index goes in with the ALTER that drops the one
    /// before it.
    fn plan_copy_changes(&self, original: &TableDefinition, changes: &TableChanges) -> Result<DdlPlan, BuildDdlError> {
        let clause = |index: &IndexInfo| {
            let statement = IndexStatement::read(index.definition.as_deref()?, self.grammar())?;
            statement.add_clause()
        };
        let (mut inside, mut after, mut written) = (Vec::new(), Vec::new(), Vec::new());
        for index in &changes.added_indexes {
            match (clause(index), &index.definition) {
                (Some(clause), _) => inside.push(format!("ADD {clause}")),
                (None, Some(statement)) => after.push(statement.clone()),
                (None, None) => written.push(index.clone()),
            }
        }
        let rest = TableChanges {
            added_indexes: written,
            ..changes.clone()
        };
        let mut statements = alter_statements(self, original, &rest, inside)?;
        statements.extend(after);
        DdlPlan::for_changes(changes, statements)
    }

    /// The server's own SHOW CREATE TABLE, which carries the engine,
    /// charset and every option the definition does not model, and
    /// spells a comment for whatever sql_mode runs it.
    fn create_table_script(&self, definition: &TableDefinition) -> Result<DdlPlan, BuildDdlError> {
        definition
            .source
            .as_ref()
            .map(|source| DdlPlan::from_sql([source.create_statement.clone()]))
            .ok_or(BuildDdlError::NoTableSource)
    }

    /// A schema is a database here. TRUNCATE always starts the
    /// AUTO_INCREMENT counter again, so that is no choice to offer.
    fn catalog_capabilities(&self) -> CatalogCapabilities {
        CatalogCapabilities {
            truncate_table: true,
            // InnoDB refuses any table another table's foreign key names,
            // even with no row pointing at it.
            truncate_refused_when_referenced: true,
            drop_view: true,
            // Only MariaDB has sequences.
            drop_sequence: self.flavour() == MySqlFlavour::MariaDb,
            create_database: true,
            drop_database: true,
            database_fields: DatabaseFields {
                character_set: true,
                collation: true,
                ..DatabaseFields::default()
            },
            name_limit: Some(NameLimit::Chars(64)),
            ..CatalogCapabilities::default()
        }
    }

    fn protects_database(&self, name: &str) -> bool {
        SYSTEM_DATABASES.contains(&name)
    }

    /// Either option alone is enough: a collation names its character
    /// set, and a character set brings its default collation.
    fn plan_create_database(&self, draft: &DatabaseDraft) -> Result<DdlPlan, BuildDdlError> {
        let capabilities = self.catalog_capabilities();
        check_database_draft(&capabilities, draft)?;
        let mut sql = format!(
            "CREATE DATABASE {}",
            self.quote_identifier(named(&capabilities, CatalogOption::Name, &draft.name)?)
        );
        if let Some(character_set) = &draft.character_set {
            sql.push_str(" CHARACTER SET ");
            sql.push_str(bare_word(CatalogOption::CharacterSet, character_set)?);
        }
        if let Some(collation) = &draft.collation {
            sql.push_str(" COLLATE ");
            sql.push_str(bare_word(CatalogOption::Collation, collation)?);
        }
        Ok(DdlPlan::for_databases([sql]))
    }

    fn maintenance_operations(&self) -> Vec<MaintenanceInfo> {
        maintenance::operations()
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

/// `copied` are the clauses of indexes another table's server stated.
fn alter_statements(
    dialect: &MySqlDialect,
    original: &TableDefinition,
    changes: &TableChanges,
    copied: Vec<String>,
) -> Result<Vec<String>, BuildDdlError> {
    changes.check(dialect, original)?;
    for alteration in changes
        .altered_columns
        .iter()
        .filter(|alteration| restates(alteration.changed))
    {
        refuse_renamed_names(alteration, changes)?;
    }
    let mut statements = Vec::new();
    let table = changes.target(&original.table);
    // The new name is qualified too: a bare one resolves against the
    // session's default database and would move the table there.
    if changes.renamed_table.is_some() {
        statements.push(format!(
            "RENAME TABLE {} TO {}",
            dialect.qualify(&original.table),
            dialect.qualify(&table)
        ));
    }
    let qualified = dialect.qualify(&table);
    if !changes.dropped_foreign_keys.is_empty() {
        let drops: Vec<String> = changes
            .dropped_foreign_keys
            .iter()
            .map(|key| format!("DROP FOREIGN KEY {}", dialect.quote_identifier(&key.name)))
            .collect();
        statements.push(format!("ALTER TABLE {qualified} {}", drops.join(", ")));
    }

    let convert = changes
        .options
        .as_ref()
        .filter(|options| options.converts_columns)
        .and_then(|options| options.character_set.as_ref());
    let mut actions = drop_clauses(dialect, changes);
    if let Some(choice) = convert {
        let drops = std::mem::take(&mut actions);
        if !drops.is_empty() {
            statements.push(format!("ALTER TABLE {qualified} {}", drops.join(", ")));
        }
        statements.push(format!(
            "ALTER TABLE {qualified} CONVERT TO CHARACTER SET {} COLLATE {}",
            dialect.quote_identifier(&choice.character_set),
            dialect.quote_identifier(&choice.collation)
        ));
    }
    actions.extend(column_clauses(dialect, changes)?);
    if let Some(change) = changes.primary_key.as_ref().filter(|change| !change.to.is_empty()) {
        actions.push(format!("ADD PRIMARY KEY ({})", column_list(dialect, &change.to)));
    }
    for index in &changes.added_indexes {
        let unique = if index.unique { "UNIQUE " } else { "" };
        actions.push(format!(
            "ADD {unique}INDEX {} ({})",
            dialect.quote_identifier(&index.name),
            index_keys_sql(dialect, index)
        ));
    }
    actions.extend(copied);
    if let Some(options) = &changes.options {
        actions.extend(option_clauses(dialect, options));
    }
    if !actions.is_empty() {
        statements.push(format!("ALTER TABLE {qualified} {}", actions.join(", ")));
    }
    if !changes.added_foreign_keys.is_empty() {
        let adds: Vec<String> = changes
            .added_foreign_keys
            .iter()
            .map(|key| format!("ADD {}", foreign_key_sql(dialect, &table, key)))
            .collect();
        statements.push(format!("ALTER TABLE {qualified} {}", adds.join(", ")));
    }
    Ok(statements)
}

/// Whether an alteration needs the column's definition restated. A
/// primary-key flag alone is the table's key clause.
fn restates(changed: ChangedAttributes) -> bool {
    changed.column_type
        || changed.nullability
        || changed.default
        || changed.auto_increment
        || changed.comment
        || changed.collation
}

fn drop_clauses(dialect: &MySqlDialect, changes: &TableChanges) -> Vec<String> {
    let mut drops: Vec<String> = changes
        .dropped_indexes
        .iter()
        .map(|index| format!("DROP INDEX {}", dialect.quote_identifier(&index.name)))
        .collect();
    if changes.primary_key.as_ref().is_some_and(|change| change.from.is_some()) {
        drops.push("DROP PRIMARY KEY".to_owned());
    }
    drops.extend(
        changes
            .dropped_columns
            .iter()
            .map(|column| format!("DROP COLUMN {}", dialect.quote_identifier(column.name()))),
    );
    drops
}

/// A renamed column that also changed goes through CHANGE, which renames
/// and restates at once; one that only changed its name keeps every
/// attribute through RENAME COLUMN.
fn column_clauses(dialect: &MySqlDialect, changes: &TableChanges) -> Result<Vec<String>, BuildDdlError> {
    let restated = |from: &str| {
        changes
            .altered_columns
            .iter()
            .find(|alteration| alteration.original.name() == from && restates(alteration.changed))
    };
    let mut clauses = Vec::new();
    for rename in &changes.renamed_columns {
        match restated(&rename.from) {
            Some(alteration) => clauses.push(format!(
                "CHANGE COLUMN {} {}",
                dialect.quote_identifier(&rename.from),
                render(dialect, &alteration.draft)?
            )),
            None => clauses.push(format!(
                "RENAME COLUMN {} TO {}",
                dialect.quote_identifier(&rename.from),
                dialect.quote_identifier(&rename.to)
            )),
        }
    }
    for alteration in &changes.altered_columns {
        let renamed = alteration.original.name() != alteration.draft.name;
        if !renamed && restates(alteration.changed) {
            clauses.push(format!("MODIFY COLUMN {}", render(dialect, &alteration.draft)?));
        }
    }
    for column in &changes.added_columns {
        clauses.push(format!("ADD COLUMN {}", render(dialect, column)?));
    }
    Ok(clauses)
}

/// The table's default pair and counter, which MySQL takes anywhere in
/// the ALTER: a column added beside a new default takes it, and a counter
/// beside a MODIFY that turns numbering on is kept. Both names go
/// together, since a character set alone resets the collation. A convert
/// already set the default.
fn option_clauses(dialect: &MySqlDialect, options: &TableOptionsChange) -> Vec<String> {
    let mut clauses = Vec::new();
    if let Some(choice) = options.character_set.as_ref().filter(|_| !options.converts_columns) {
        clauses.push(format!(
            "DEFAULT CHARACTER SET = {} COLLATE = {}",
            dialect.quote_identifier(&choice.character_set),
            dialect.quote_identifier(&choice.collation)
        ));
    }
    if let Some(next) = options.next_auto_increment {
        clauses.push(format!("AUTO_INCREMENT = {next}"));
    }
    clauses
}

/// The options a new table is created with, after its closing
/// parenthesis.
fn create_options(dialect: &MySqlDialect, options: &DraftTableOptions) -> String {
    let mut clauses = Vec::new();
    if let Some(engine) = &options.engine {
        clauses.push(format!("ENGINE = {}", dialect.quote_identifier(engine)));
    }
    if let Some(character_set) = &options.character_set {
        clauses.push(format!(
            "DEFAULT CHARACTER SET = {}",
            dialect.quote_identifier(character_set)
        ));
    }
    if let Some(collation) = &options.collation {
        clauses.push(format!("COLLATE = {}", dialect.quote_identifier(collation)));
    }
    if let Some(next) = options.next_auto_increment {
        clauses.push(format!("AUTO_INCREMENT = {next}"));
    }
    clauses.iter().map(|clause| format!(" {clause}")).collect()
}

/// The server reads a restated column against the names the same ALTER
/// gives, while the expressions it splices were printed with the names
/// before it. MariaDB's own CHECK on a column names the column, and any
/// other expression is searched for a renamed column's old name.
fn refuse_renamed_names(alteration: &ColumnAlteration, changes: &TableChanges) -> Result<(), BuildDdlError> {
    let original = &alteration.original;
    let attributes = &original.attributes;
    let refuse = |renamed: &str| BuildDdlError::Refused {
        column: original.name().to_owned(),
        operation: DdlOperation::RenameColumn,
        reason: RefusalReason::NamesRenamedColumn(renamed.to_owned()),
    };
    if attributes.check.is_some() && original.name() != alteration.draft.name {
        return Err(refuse(original.name()));
    }
    let default = match &alteration.draft.default {
        ColumnDefault::Expression(expression) => Some(expression),
        _ => None,
    };
    let expressions = [
        attributes.check.as_ref(),
        attributes.generated.as_ref().map(|generated| &generated.expression),
        default,
    ];
    let named = |name: &str| {
        let printed = printed_names(name);
        expressions.iter().flatten().any(|expression| {
            printed
                .iter()
                .any(|printed| expression.as_sql().contains(printed.as_str()))
        })
    };
    match changes.renamed_columns.iter().find(|rename| named(&rename.from)) {
        Some(rename) => Err(refuse(&rename.from)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::column::{ColumnDefault, ColumnInfo, SqlExpression};
    use tablepro_core::ddl::{
        CollationName, ColumnAttributes, ColumnVisibility, DdlOperation, DraftColumn, DraftType, DropDatabaseOptions,
        DropSchemaOptions, DropTableOptions, GeneratedColumn, GeneratedStorage, InboundForeignKey,
        PrimaryKeyConstraint, SchemaDraft, TableOptions, TruncateTableOptions, UnmodeledAttribute,
        catalog_capabilities, diff_table, plan_create_database, plan_create_schema, plan_drop_database,
        plan_drop_schema, plan_truncate_table, protects_database,
    };
    use tablepro_core::meta::{IndexInfo, IndexKey};
    use tablepro_core::value::Value;
    use tablepro_core::{ForeignKeyInfo, ServerInfo, WriteKind};

    use super::*;

    fn dialect() -> MySqlDialect {
        MySqlDialect::new(MySqlFlavour::MySql, &ServerInfo::new("MySQL", "8.4.3", 8, 4, 3))
    }

    fn mariadb() -> MySqlDialect {
        MySqlDialect::new(MySqlFlavour::MariaDb, &ServerInfo::new("MariaDB", "11.4.5", 11, 4, 5))
    }

    fn column(name: &str, declaration: &str, primary_key: bool) -> ColumnDefinition {
        ColumnDefinition::new(
            ColumnInfo {
                name: name.to_owned(),
                column_type: dialect().parse_type(declaration).expect("a MySQL type"),
                nullable: !primary_key,
                primary_key,
                is_auto_increment: false,
                is_generated: false,
                partition_scoped: false,
                default: ColumnDefault::None,
                comment: None,
            },
            ColumnAttributes::default(),
        )
    }

    fn users() -> TableDefinition {
        TableDefinition {
            table: TableRef::new(Some("app".to_owned()), "users"),
            columns: vec![
                column("id", "int", true),
                column("email", "varchar(255)", false),
                column("account_id", "int", false),
            ],
            primary_key: Some(PrimaryKeyConstraint {
                name: Some("PRIMARY".to_owned()),
                columns: vec!["id".to_owned()],
            }),
            indexes: Vec::new(),
            foreign_keys: vec![foreign_key("users_account_fk")],
            inbound_foreign_keys: Vec::new(),
            source: None,
            options: None,
            partitioning: None,
            unseen: Vec::new(),
        }
    }

    fn foreign_key(name: &str) -> ForeignKeyInfo {
        ForeignKeyInfo {
            name: name.to_owned(),
            columns: vec!["account_id".to_owned()],
            ref_schema: Some("app".to_owned()),
            ref_table: "accounts".to_owned(),
            ref_columns: vec!["id".to_owned()],
            on_delete: Some(ReferentialAction::Cascade),
            on_update: None,
            details: tablepro_core::ddl::ForeignKeyDetails::default(),
        }
    }

    fn alter(original: &TableDefinition, edit: impl FnOnce(&mut TableDraft)) -> Result<DdlPlan, BuildDdlError> {
        alter_on(&dialect(), original, edit)
    }

    fn alter_on(
        dialect: &MySqlDialect,
        original: &TableDefinition,
        edit: impl FnOnce(&mut TableDraft),
    ) -> Result<DdlPlan, BuildDdlError> {
        let mut draft = TableDraft::from_definition(original);
        edit(&mut draft);
        dialect.plan_alter_table(original, &diff_table(original, &draft))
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
    fn plan_create_table_simple() {
        let mut draft = TableDraft::new(TableRef::new(Some("app".to_owned()), "notes"));
        let mut id = typed("id", "BIGINT");
        id.primary_key = true;
        id.nullable = false;
        id.auto_increment = true;
        let mut body = typed("body", "TEXT");
        body.default = ColumnDefault::Literal(Value::Text("it's".to_owned()));
        body.comment = Some("a \\ note".to_owned());
        let mut created = typed("created_at", "TIMESTAMP");
        created.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("CURRENT_TIMESTAMP"));
        let mut token = typed("token", "CHAR(36)");
        token.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("uuid()"));
        draft.columns = vec![id, body, created, token];

        assert_eq!(
            sql(dialect().plan_create_table(&draft)),
            [
                "CREATE TABLE `app`.`notes` (\n  `id` BIGINT NOT NULL AUTO_INCREMENT,\n  `body` TEXT NULL DEFAULT \
              ('it''s') COMMENT 'a \\\\ note',\n  `created_at` TIMESTAMP NULL DEFAULT CURRENT_TIMESTAMP,\n  `token` \
              CHAR(36) NULL DEFAULT (uuid()),\n  PRIMARY KEY (`id`)\n)"
            ]
        );
    }

    #[test]
    fn plan_create_table_composite_key_index_and_foreign_key() {
        let mut draft = TableDraft::new(TableRef::unqualified("lines"));
        let mut order = typed("order_id", "INT");
        order.primary_key = true;
        order.nullable = false;
        let mut line = typed("line", "INT");
        line.primary_key = true;
        line.nullable = false;
        draft.columns = vec![order, line, typed("sku", "VARCHAR(40)")];
        draft.indexes = vec![IndexInfo {
            schema: None,
            name: "by_sku".to_owned(),
            keys: vec![IndexKey::Column {
                name: "sku".to_owned(),
                descending: false,
            }],
            unique: false,
            primary: false,
            predicate: None,
            definition: None,
            constraint: None,
        }];
        draft.foreign_keys = vec![ForeignKeyInfo {
            ref_schema: None,
            columns: vec!["order_id".to_owned()],
            ..foreign_key("lines_order_fk")
        }];

        assert_eq!(
            sql(dialect().plan_create_table(&draft)),
            [
                "CREATE TABLE `lines` (\n  `order_id` INT NOT NULL,\n  `line` INT NOT NULL,\n  `sku` VARCHAR(40) \
                 NULL,\n  PRIMARY KEY (`order_id`, `line`),\n  CONSTRAINT `lines_order_fk` FOREIGN KEY (`order_id`) \
                 REFERENCES `accounts` (`id`) ON DELETE CASCADE\n)",
                "CREATE INDEX `by_sku` ON `lines` (`sku`)",
            ]
        );
    }

    #[test]
    fn plan_alter_table_nullability_type_and_default() {
        let plan = alter(&users(), |draft| {
            let email = &mut draft.columns[1];
            email.column_type = DraftType::Typed("varchar(320)".to_owned());
            email.nullable = false;
            email.default = ColumnDefault::Literal(Value::Text(String::new()));
        });

        assert_eq!(
            sql(plan),
            ["ALTER TABLE `app`.`users` MODIFY COLUMN `email` varchar(320) NOT NULL DEFAULT ''"]
        );
    }

    #[test]
    fn mysql_drop_fk_precedes_combined_alter() {
        let plan = alter(&users(), |draft| {
            draft.foreign_keys = vec![ForeignKeyInfo {
                on_delete: Some(ReferentialAction::SetNull),
                ..foreign_key("users_account_fk")
            }];
            draft.columns[2].nullable = false;
            draft.columns.push(typed("nickname", "varchar(40)"));
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE `app`.`users` DROP FOREIGN KEY `users_account_fk`",
                "ALTER TABLE `app`.`users` MODIFY COLUMN `account_id` int NOT NULL, ADD COLUMN `nickname` \
                 varchar(40) NULL",
                "ALTER TABLE `app`.`users` ADD CONSTRAINT `users_account_fk` FOREIGN KEY (`account_id`) REFERENCES \
                 `app`.`accounts` (`id`) ON DELETE SET NULL",
            ]
        );
    }

    #[test]
    fn mysql_rename_keeps_the_table_in_its_database() {
        let plan = alter(&users(), |draft| draft.table.name = "members".to_owned());

        assert_eq!(sql(plan), ["RENAME TABLE `app`.`users` TO `app`.`members`"]);
    }

    #[test]
    fn a_rename_alone_keeps_the_definition_and_one_with_changes_restates_it() {
        let only_renamed = alter(&users(), |draft| draft.columns[1].name = "mail".to_owned());
        let renamed_and_changed = alter(&users(), |draft| {
            draft.columns[1].name = "mail".to_owned();
            draft.columns[1].nullable = false;
        });

        assert_eq!(
            sql(only_renamed),
            ["ALTER TABLE `app`.`users` RENAME COLUMN `email` TO `mail`"]
        );
        assert_eq!(
            sql(renamed_and_changed),
            ["ALTER TABLE `app`.`users` CHANGE COLUMN `email` `mail` varchar(255) NOT NULL"]
        );
    }

    #[test]
    fn pk_change_single_statement() {
        let plan = alter(&users(), |draft| {
            draft.columns[1].primary_key = true;
            draft.columns[1].nullable = false;
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE `app`.`users` DROP PRIMARY KEY, MODIFY COLUMN `email` varchar(255) NOT NULL, ADD PRIMARY \
              KEY (`id`, `email`)"
            ]
        );
    }

    #[test]
    fn a_swap_is_one_statement_against_the_original_names() {
        let plan = alter(&users(), |draft| {
            draft.columns[1].name = "account_id".to_owned();
            draft.columns[2].name = "email".to_owned();
            draft.columns[2].nullable = false;
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE `app`.`users` RENAME COLUMN `email` TO `account_id`, CHANGE COLUMN `account_id` `email` \
                 int NOT NULL"
            ]
        );
    }

    #[test]
    fn auto_increment_goes_through_the_definition() {
        let mut table = users();
        table.columns[0].info.is_auto_increment = true;

        let off = alter(&table, |draft| draft.columns[0].auto_increment = false);
        let on = alter(&users(), |draft| draft.columns[0].auto_increment = true);

        assert_eq!(sql(off), ["ALTER TABLE `app`.`users` MODIFY COLUMN `id` int NOT NULL"]);
        assert_eq!(
            sql(on),
            ["ALTER TABLE `app`.`users` MODIFY COLUMN `id` int NOT NULL AUTO_INCREMENT"]
        );
    }

    fn referenced(table: &mut TableDefinition, column: &str) {
        table.inbound_foreign_keys = vec![InboundForeignKey {
            child_compares_alike: true,
            name: "orders_user_fk".to_owned(),
            table: TableRef::new(Some("app".to_owned()), "orders"),
            columns: vec!["user_id".to_owned()],
            referenced_columns: vec![column.to_owned()],
        }];
    }

    #[test]
    fn primary_key_referenced_by_foreign_key_is_refused() {
        let mut table = users();
        referenced(&mut table, "id");

        let permissions = dialect().column_capabilities(&table, &table.columns[1]);

        assert_eq!(
            permissions.alter_primary_key,
            Permission::Refused(RefusalReason::ReferencedByForeignKeys(vec![
                "orders_user_fk".to_owned()
            ]))
        );
    }

    #[test]
    fn drop_of_referenced_column_is_refused() {
        let mut table = users();
        referenced(&mut table, "email");

        let plan = alter(&table, |draft| draft.columns.retain(|column| column.name != "email"));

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
    fn set_default_is_not_offered_and_is_refused() {
        let plan = alter(&users(), |draft| {
            draft.foreign_keys[0].on_delete = Some(ReferentialAction::SetDefault);
        });

        assert!(!dialect().referential_actions().contains(&ReferentialAction::SetDefault));
        assert_eq!(
            plan,
            Err(BuildDdlError::ReferentialAction(ReferentialAction::SetDefault))
        );
    }

    #[test]
    fn the_script_is_the_servers_own_text() {
        let mut table = users();
        table.source = Some(tablepro_core::ddl::TableSource {
            create_statement: "CREATE TABLE `users` (\n  `id` int NOT NULL\n) ENGINE=InnoDB".to_owned(),
            dependents: Vec::new(),
        });

        assert_eq!(
            sql(dialect().create_table_script(&table)),
            ["CREATE TABLE `users` (\n  `id` int NOT NULL\n) ENGINE=InnoDB"]
        );
        assert_eq!(
            sql(dialect().plan_drop_table(&table.table, DropTableOptions::default())),
            ["DROP TABLE `app`.`users`"]
        );
        assert_eq!(
            dialect().create_table_script(&users()),
            Err(BuildDdlError::NoTableSource)
        );
    }

    fn with_attributes(name: &str, declaration: &str, edit: impl FnOnce(&mut ColumnAttributes)) -> ColumnDefinition {
        let mut column = column(name, declaration, false);
        edit(&mut column.attributes);
        column
    }

    fn attributed() -> TableDefinition {
        let mut table = users();
        table.columns.extend([
            with_attributes("code", "varchar(20)", |attributes| {
                attributes.character_set = Some("utf8mb4".to_owned());
                attributes.collation = Some(CollationName::new(None, "utf8mb4_bin"));
            }),
            with_attributes("stamp", "timestamp", |attributes| {
                attributes.on_update = Some(SqlExpression::from_catalog_text("CURRENT_TIMESTAMP"));
                attributes.visibility = ColumnVisibility::Invisible;
            }),
            with_attributes("shape", "point", |attributes| attributes.spatial_reference = Some(4326)),
        ]);
        table
    }

    fn edit_column(draft: &mut TableDraft, name: &str, edit: impl FnOnce(&mut DraftColumn)) {
        edit(
            draft
                .columns
                .iter_mut()
                .find(|column| column.name == name)
                .expect("the column"),
        );
    }

    fn refused(plan: &Result<DdlPlan, BuildDdlError>, operation: DdlOperation, reason: &RefusalReason) -> bool {
        matches!(plan, Err(BuildDdlError::Refused { operation: refused, reason: why, .. }) if *refused == operation && why == reason)
    }

    #[test]
    fn mysql_render_restates_comment_charset_collation_on_update_invisible_srid() {
        let mut table = attributed();
        table.columns[3].info.comment = Some("kept \\ note".to_owned());

        let plan = alter(&table, |draft| {
            edit_column(draft, "code", |column| column.nullable = false);
            edit_column(draft, "stamp", |column| column.comment = Some("it's \\ x".to_owned()));
            edit_column(draft, "shape", |column| column.nullable = false);
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE `app`.`users` MODIFY COLUMN `code` varchar(20) CHARACTER SET `utf8mb4` COLLATE \
                 `utf8mb4_bin` NOT NULL COMMENT 'kept \\\\ note', MODIFY COLUMN `stamp` timestamp NULL ON UPDATE \
                 CURRENT_TIMESTAMP INVISIBLE COMMENT 'it''s \\\\ x', MODIFY COLUMN `shape` point NOT NULL SRID 4326"
            ]
        );
    }

    #[test]
    fn mysql_type_change_to_int_drops_charset_and_collation() {
        let plan = alter(&attributed(), |draft| {
            edit_column(draft, "code", |column| {
                column.column_type = DraftType::Typed("int".to_owned())
            });
            edit_column(draft, "stamp", |column| {
                column.column_type = DraftType::Typed("date".to_owned())
            });
            edit_column(draft, "shape", |column| {
                column.column_type = DraftType::Typed("polygon".to_owned())
            });
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE `app`.`users` MODIFY COLUMN `code` int NULL, MODIFY COLUMN `stamp` date NULL INVISIBLE, \
                 MODIFY COLUMN `shape` polygon NULL SRID 4326"
            ]
        );
        // A character set typed with the type would clash with the one
        // kept from the catalogue, so the type parser has to refuse it.
        assert!(dialect().parse_type("varchar(20) character set latin1").is_err());
        assert!(dialect().parse_type("varchar(20) collate latin1_bin").is_err());
    }

    #[test]
    fn mysql_unmodeled_attribute_refuses_alteration() {
        let mut table = users();
        table.columns.extend([
            with_attributes("note", "varchar(20)", |attributes| {
                attributes.unmodeled = vec![UnmodeledAttribute::new("WITHOUT SYSTEM VERSIONING")];
            }),
            with_attributes("label", "varchar(20)", |attributes| {
                attributes.collation = Some(CollationName::new(None, "odd-name"));
            }),
        ]);
        let unmodeled = RefusalReason::UnmodeledAttribute("WITHOUT SYSTEM VERSIONING".to_owned());
        let odd = RefusalReason::UnmodeledAttribute("COLLATE odd-name".to_owned());

        for (column, reason) in [(&table.columns[3], &unmodeled), (&table.columns[4], &odd)] {
            let permissions = dialect().column_capabilities(&table, column);
            for permission in [
                &permissions.alter_type,
                &permissions.alter_nullability,
                &permissions.alter_default,
                &permissions.alter_auto_increment,
                &permissions.alter_comment,
                &permissions.alter_collation,
            ] {
                assert_eq!(permission, &Permission::Refused(reason.clone()), "{}", column.name());
            }
            assert_eq!(permissions.rename, Permission::Allowed);
        }
        let renamed_and_commented = alter(&table, |draft| {
            edit_column(draft, "note", |column| {
                column.name = "remark".to_owned();
                column.comment = Some("x".to_owned());
            });
        });
        let renamed = alter(&table, |draft| {
            edit_column(draft, "label", |column| column.name = "tag".to_owned())
        });

        assert!(
            refused(&renamed_and_commented, DdlOperation::SetColumnComment, &unmodeled),
            "{renamed_and_commented:?}"
        );
        assert_eq!(
            sql(renamed),
            ["ALTER TABLE `app`.`users` RENAME COLUMN `label` TO `tag`"]
        );
    }

    fn generated(table: &mut TableDefinition, name: &str, expression: Option<&str>) {
        let mut column = with_attributes(name, "int", |attributes| {
            attributes.generated = expression.map(|expression| GeneratedColumn {
                expression: SqlExpression::from_catalog_text(expression),
                storage: GeneratedStorage::Stored,
            });
        });
        column.info.is_generated = true;
        table.columns.push(column);
    }

    #[test]
    fn a_generated_column_is_restated_with_its_expression() {
        let mut table = users();
        generated(&mut table, "total", Some("(`id` * 2)"));
        generated(&mut table, "unread", None);

        let total = dialect().column_capabilities(&table, &table.columns[3]);
        let unread = dialect().column_capabilities(&table, &table.columns[4]);
        let plan = alter(&table, |draft| {
            edit_column(draft, "total", |column| {
                column.column_type = DraftType::Typed("bigint".to_owned());
                column.nullable = false;
                column.comment = Some("doubled".to_owned());
            });
        });

        assert_eq!(total.alter_type, Permission::Allowed);
        assert_eq!(total.alter_nullability, Permission::Allowed);
        assert_eq!(total.alter_comment, Permission::Allowed);
        assert_eq!(total.alter_default, Permission::Refused(RefusalReason::GeneratedColumn));
        assert_eq!(
            total.alter_auto_increment,
            Permission::Refused(RefusalReason::GeneratedColumn)
        );
        assert_eq!(
            unread.alter_comment,
            Permission::Refused(RefusalReason::GeneratedColumn)
        );
        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE `app`.`users` MODIFY COLUMN `total` bigint GENERATED ALWAYS AS (`id` * 2) STORED NOT NULL \
                 COMMENT 'doubled'"
            ]
        );
    }

    #[test]
    fn an_expression_default_is_restated_in_parentheses() {
        let mut table = users();
        table.columns.push(with_attributes("token", "char(36)", |_| {}));
        table.columns[3].info.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("uuid()"));

        let plan = alter(&table, |draft| {
            edit_column(draft, "token", |column| column.nullable = false)
        });

        assert_eq!(
            sql(plan),
            ["ALTER TABLE `app`.`users` MODIFY COLUMN `token` char(36) NOT NULL DEFAULT (uuid())"]
        );
    }

    #[test]
    fn mariadb_restates_its_srid_column_check_and_generated_columns() {
        let mut table = users();
        table.columns.extend([
            with_attributes("shape", "point", |attributes| attributes.spatial_reference = Some(4326)),
            with_attributes("doc", "longtext", |attributes| {
                attributes.character_set = Some("utf8mb4".to_owned());
                attributes.collation = Some(CollationName::new(None, "utf8mb4_bin"));
                attributes.check = Some(SqlExpression::from_catalog_text("json_valid(`doc`)"));
                attributes.visibility = ColumnVisibility::Invisible;
            }),
        ]);
        generated(&mut table, "total", Some("`id` * 2"));
        table.columns[5].attributes.visibility = ColumnVisibility::Invisible;

        let total = mariadb().column_capabilities(&table, &table.columns[5]);
        let plan = alter_on(&mariadb(), &table, |draft| {
            edit_column(draft, "shape", |column| column.nullable = false);
            edit_column(draft, "doc", |column| column.comment = Some("x".to_owned()));
            edit_column(draft, "total", |column| column.comment = Some("y".to_owned()));
        });

        assert_eq!(
            total.alter_nullability,
            Permission::Refused(RefusalReason::GeneratedColumn)
        );
        assert_eq!(total.alter_comment, Permission::Allowed);
        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE `app`.`users` MODIFY COLUMN `shape` point REF_SYSTEM_ID=4326 NOT NULL, MODIFY COLUMN \
                 `doc` longtext CHARACTER SET `utf8mb4` COLLATE `utf8mb4_bin` NULL INVISIBLE COMMENT 'x' CHECK \
                 (json_valid(`doc`)), MODIFY COLUMN `total` int GENERATED ALWAYS AS (`id` * 2) STORED INVISIBLE \
                 COMMENT 'y'"
            ]
        );
    }

    #[test]
    fn a_restatement_that_names_a_column_the_same_save_renames_is_refused() {
        let mut table = users();
        table.columns.extend([
            with_attributes("doc", "longtext", |attributes| {
                attributes.check = Some(SqlExpression::from_catalog_text("json_valid(`doc`)"));
            }),
            with_attributes("base", "int", |_| {}),
            with_attributes("bounded", "int", |attributes| {
                attributes.check = Some(SqlExpression::from_catalog_text("`bounded` > `base`"));
            }),
        ]);
        generated(&mut table, "total", Some("`base` * 2"));
        let names = |name: &str| RefusalReason::NamesRenamedColumn(name.to_owned());

        let own = alter_on(&mariadb(), &table, |draft| {
            edit_column(draft, "doc", |column| {
                column.name = "body".to_owned();
                column.comment = Some("x".to_owned());
            });
        });
        let checked = alter_on(&mariadb(), &table, |draft| {
            edit_column(draft, "base", |column| column.name = "floor".to_owned());
            edit_column(draft, "bounded", |column| column.nullable = false);
        });
        let computed = alter_on(&mariadb(), &table, |draft| {
            edit_column(draft, "base", |column| column.name = "floor".to_owned());
            edit_column(draft, "total", |column| column.comment = Some("y".to_owned()));
        });
        let apart = alter_on(&mariadb(), &table, |draft| {
            edit_column(draft, "doc", |column| column.name = "body".to_owned());
            edit_column(draft, "bounded", |column| column.nullable = false);
        });

        assert!(refused(&own, DdlOperation::RenameColumn, &names("doc")), "{own:?}");
        assert!(
            refused(&checked, DdlOperation::RenameColumn, &names("base")),
            "{checked:?}"
        );
        assert!(
            refused(&computed, DdlOperation::RenameColumn, &names("base")),
            "{computed:?}"
        );
        assert_eq!(
            sql(apart),
            [
                "ALTER TABLE `app`.`users` RENAME COLUMN `doc` TO `body`, MODIFY COLUMN `bounded` int NOT NULL CHECK \
                 (`bounded` > `base`)"
            ]
        );
    }

    fn optioned(next_auto_increment: Option<u64>) -> TableDefinition {
        let mut table = attributed();
        table.options = Some(TableOptions {
            character_set: Some("utf8mb4".to_owned()),
            collation: Some("utf8mb4_0900_ai_ci".to_owned()),
            next_auto_increment,
            engine: None,
        });
        table
    }

    fn draft_options(draft: &mut TableDraft) -> &mut DraftTableOptions {
        draft.options.as_mut().expect("the table's options")
    }

    fn convert_to(draft: &mut TableDraft, character_set: &str, collation: &str) {
        let options = draft_options(draft);
        options.character_set = Some(character_set.to_owned());
        options.collation = Some(collation.to_owned());
        options.converts_columns = true;
    }

    #[test]
    fn a_default_change_names_both_and_joins_the_combined_alter() {
        let edit = |draft: &mut TableDraft| {
            draft_options(draft).character_set = Some("latin1".to_owned());
            draft_options(draft).collation = Some("latin1_bin".to_owned());
            draft.columns.push(typed("note", "varchar(40)"));
        };

        let expected = [
            "ALTER TABLE `app`.`users` ADD COLUMN `note` varchar(40) NULL, DEFAULT CHARACTER SET = `latin1` COLLATE = \
             `latin1_bin`",
        ];
        assert_eq!(sql(alter(&optioned(None), edit)), expected);
        assert_eq!(sql(alter_on(&mariadb(), &optioned(None), edit)), expected);
    }

    fn converting(edit: impl FnOnce(&mut TableDraft)) -> Result<DdlPlan, BuildDdlError> {
        alter(&optioned(Some(10)), |draft| {
            convert_to(draft, "latin1", "latin1_bin");
            edit(draft);
        })
    }

    #[test]
    fn a_convert_runs_after_the_foreign_key_drop_and_before_the_counter() {
        let plan = converting(|draft| {
            draft.foreign_keys.clear();
            draft_options(draft).next_auto_increment = Some(500);
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE `app`.`users` DROP FOREIGN KEY `users_account_fk`",
                "ALTER TABLE `app`.`users` CONVERT TO CHARACTER SET `latin1` COLLATE `latin1_bin`",
                "ALTER TABLE `app`.`users` AUTO_INCREMENT = 500",
            ]
        );
    }

    #[test]
    fn a_convert_runs_after_index_and_column_drops_and_before_the_added_columns() {
        let mut table = optioned(None);
        table.indexes = vec![IndexInfo {
            schema: None,
            name: "by_code".to_owned(),
            keys: vec![IndexKey::Column {
                name: "code".to_owned(),
                descending: false,
            }],
            unique: false,
            primary: false,
            predicate: None,
            definition: None,
            constraint: None,
        }];

        let plan = alter(&table, |draft| {
            convert_to(draft, "utf8mb4", "utf8mb4_0900_ai_ci");
            draft.indexes.clear();
            draft.columns.retain(|column| column.name != "shape");
            draft.columns.push(typed("note", "text"));
            let mut tag = typed("tag", "varchar(10)");
            tag.character_set = Some("ascii".to_owned());
            tag.collation = Some("ascii_bin".to_owned());
            draft.columns.push(tag);
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE `app`.`users` DROP INDEX `by_code`, DROP COLUMN `shape`",
                "ALTER TABLE `app`.`users` CONVERT TO CHARACTER SET `utf8mb4` COLLATE `utf8mb4_0900_ai_ci`",
                "ALTER TABLE `app`.`users` ADD COLUMN `note` text NULL, ADD COLUMN `tag` varchar(10) CHARACTER SET \
                 `ascii` COLLATE `ascii_bin` NULL",
            ]
        );
    }

    /// A MODIFY after the convert would narrow a TEXT it widened, and a key
    /// dropped after it is converted first and can outgrow the index limit.
    #[test]
    fn a_convert_refuses_a_restated_column_and_a_primary_key_change() {
        let commented = converting(|draft| edit_column(draft, "code", |column| column.comment = Some("x".to_owned())));
        let picked = converting(|draft| {
            edit_column(draft, "code", |column| {
                column.character_set = Some("ascii".to_owned());
                column.collation = Some("ascii_bin".to_owned());
            });
        });
        let renamed = converting(|draft| edit_column(draft, "email", |column| column.name = "mail".to_owned()));
        let rekeyed = converting(|draft| {
            draft.columns.retain(|column| column.name != "id");
            edit_column(draft, "account_id", |column| {
                column.primary_key = true;
                column.nullable = false;
            });
        });
        let unkeyed = converting(|draft| draft.columns.retain(|column| column.name != "id"));

        for plan in [&commented, &picked, &renamed, &rekeyed, &unkeyed] {
            assert!(
                refused(plan, DdlOperation::AlterTableOptions, &RefusalReason::ColumnsConverted),
                "{plan:?}"
            );
        }
    }

    #[test]
    fn a_column_takes_its_drafted_character_set() {
        let plan = alter(&attributed(), |draft| {
            edit_column(draft, "code", |column| {
                column.character_set = Some("latin1".to_owned());
                column.collation = Some("latin1_bin".to_owned());
            });
        });

        assert_eq!(
            sql(plan),
            [
                "ALTER TABLE `app`.`users` MODIFY COLUMN `code` varchar(20) CHARACTER SET `latin1` COLLATE \
              `latin1_bin` NULL"
            ]
        );
    }

    #[test]
    fn the_counter_joins_the_alter_that_turns_numbering_on() {
        let alone = alter(&optioned(Some(10)), |draft| {
            draft_options(draft).next_auto_increment = Some(500);
        });
        let numbered = alter(&optioned(None), |draft| {
            edit_column(draft, "id", |column| column.auto_increment = true);
            draft_options(draft).next_auto_increment = Some(500);
        });

        assert_eq!(sql(alone), ["ALTER TABLE `app`.`users` AUTO_INCREMENT = 500"]);
        assert_eq!(
            sql(numbered),
            ["ALTER TABLE `app`.`users` MODIFY COLUMN `id` int NOT NULL AUTO_INCREMENT, AUTO_INCREMENT = 500"]
        );
    }

    #[test]
    fn a_table_read_without_options_offers_and_takes_none() {
        let table = attributed();

        let plan = alter(&table, |draft| {
            draft.options = Some(DraftTableOptions {
                next_auto_increment: Some(5),
                ..DraftTableOptions::default()
            });
        });

        assert!(!dialect().table_capabilities(&table).table_options);
        assert!(dialect().table_capabilities(&optioned(None)).table_options);
        assert_eq!(plan, Err(BuildDdlError::Unsupported(DdlOperation::AlterTableOptions)));
    }

    #[test]
    fn a_new_table_is_created_with_its_options() {
        let mut draft = TableDraft::new(TableRef::unqualified("notes"));
        let mut id = typed("id", "BIGINT");
        id.primary_key = true;
        id.nullable = false;
        id.auto_increment = true;
        draft.columns = vec![id];
        draft.options = Some(DraftTableOptions {
            character_set: Some("utf8mb4".to_owned()),
            collation: Some("utf8mb4_bin".to_owned()),
            converts_columns: false,
            next_auto_increment: Some(100),
            engine: None,
        });

        assert_eq!(
            sql(dialect().plan_create_table(&draft)),
            [
                "CREATE TABLE `notes` (\n  `id` BIGINT NOT NULL AUTO_INCREMENT,\n  PRIMARY KEY (`id`)\n) DEFAULT \
                 CHARACTER SET = `utf8mb4` COLLATE = `utf8mb4_bin` AUTO_INCREMENT = 100"
            ]
        );
    }

    #[test]
    fn every_text_spelling_keeps_its_character_set_and_a_national_one_takes_none() {
        for (spelling, holds_text) in [
            ("VARCHAR (64)", true),
            ("character varying(64)", true),
            ("char varying(64)", true),
            ("character(10)", true),
            ("ENUM ('a','b')", true),
            ("nvarchar(10)", false),
        ] {
            let plan = alter(&attributed(), |draft| {
                edit_column(draft, "code", |column| {
                    column.column_type = DraftType::Typed(spelling.to_owned())
                });
            });

            let character_set = match holds_text {
                true => " CHARACTER SET `utf8mb4` COLLATE `utf8mb4_bin`",
                false => "",
            };
            assert_eq!(
                sql(plan),
                [format!(
                    "ALTER TABLE `app`.`users` MODIFY COLUMN `code` {spelling}{character_set} NULL"
                )],
                "{spelling}"
            );
        }
    }

    #[test]
    fn on_update_follows_the_precision_of_the_new_type() {
        for (spelling, on_update) in [
            ("timestamp(6)", "CURRENT_TIMESTAMP(6)"),
            ("TIMESTAMP (3)", "CURRENT_TIMESTAMP(3)"),
            ("datetime", "CURRENT_TIMESTAMP"),
        ] {
            let plan = alter(&attributed(), |draft| {
                edit_column(draft, "stamp", |column| {
                    column.column_type = DraftType::Typed(spelling.to_owned())
                });
            });

            assert_eq!(
                sql(plan),
                [format!(
                    "ALTER TABLE `app`.`users` MODIFY COLUMN `stamp` {spelling} NULL ON UPDATE {on_update} INVISIBLE"
                )],
                "{spelling}"
            );
        }
    }

    fn stamped(read_as: &str) -> TableDefinition {
        let mut table = users();
        let mut made = column("made", "datetime(3)", false);
        made.info.default = ColumnDefault::Expression(SqlExpression::from_catalog_text(read_as));
        table.columns.push(made);
        table
    }

    #[test]
    fn a_current_timestamp_default_as_read_follows_the_precision_of_the_new_type() {
        for (engine, read_as) in [(dialect(), "CURRENT_TIMESTAMP(3)"), (mariadb(), "current_timestamp(3)")] {
            for (spelling, default) in [
                ("datetime(6)", "CURRENT_TIMESTAMP(6)"),
                ("datetime", "CURRENT_TIMESTAMP"),
                ("TIMESTAMP (3)", "CURRENT_TIMESTAMP(3)"),
            ] {
                let plan = alter_on(&engine, &stamped(read_as), |draft| {
                    edit_column(draft, "made", |column| {
                        column.column_type = DraftType::Typed(spelling.to_owned())
                    });
                });

                assert_eq!(
                    sql(plan),
                    [format!(
                        "ALTER TABLE `app`.`users` MODIFY COLUMN `made` {spelling} NULL DEFAULT {default}"
                    )],
                    "{read_as} as {spelling}"
                );
            }
        }
    }

    #[test]
    fn a_default_the_user_typed_keeps_its_text() {
        let plan = alter(&stamped("CURRENT_TIMESTAMP(3)"), |draft| {
            edit_column(draft, "made", |column| {
                column.column_type = DraftType::Typed("datetime(6)".to_owned());
                column.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("now(6)"));
            });
        });

        assert_eq!(
            sql(plan),
            ["ALTER TABLE `app`.`users` MODIFY COLUMN `made` datetime(6) NULL DEFAULT now(6)"]
        );
    }

    #[test]
    fn every_type_suggestion_parses() {
        let dialect = dialect();

        for suggestion in dialect.type_suggestions() {
            assert!(dialect.parse_type(suggestion).is_ok(), "{suggestion}");
        }
        assert!(dialect.parse_type(dialect.default_column_type()).is_ok());
    }

    fn database(name: &str, character_set: Option<&str>, collation: Option<&str>) -> DatabaseDraft {
        DatabaseDraft {
            character_set: character_set.map(str::to_owned),
            collation: collation.map(str::to_owned),
            ..DatabaseDraft::named(name)
        }
    }

    #[test]
    fn a_table_is_truncated_by_its_qualified_name_with_no_option() {
        let table = TableRef::new(Some("app".to_owned()), "or`ders");

        let plan = dialect()
            .plan_truncate_table(&table, &TruncateTableOptions::default())
            .expect("a plan");

        assert_eq!(plan.sql(), ["TRUNCATE TABLE `app`.`or``ders`"]);
        assert_eq!(plan.kind, WriteKind::SchemaChanges);
        let refused = [
            (
                TruncateTableOptions {
                    cascade: true,
                    ..TruncateTableOptions::default()
                },
                DdlOperation::TruncateTableCascade,
            ),
            (
                TruncateTableOptions {
                    restart_identity: true,
                    ..TruncateTableOptions::default()
                },
                DdlOperation::TruncateRestartIdentity,
            ),
            (
                TruncateTableOptions {
                    cluster: Some("main".to_owned()),
                    ..TruncateTableOptions::default()
                },
                DdlOperation::OnCluster,
            ),
        ];
        for (options, operation) in refused {
            assert_eq!(
                dialect().plan_truncate_table(&table, &options),
                Err(BuildDdlError::Unsupported(operation))
            );
        }
    }

    #[test]
    fn a_database_is_created_with_the_character_set_and_collation_it_names() {
        let cases = [
            (
                database("sh`op", Some("utf8mb4"), Some("utf8mb4_0900_ai_ci")),
                "CREATE DATABASE `sh``op` CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci",
            ),
            (
                database("shop", Some("latin1"), None),
                "CREATE DATABASE `shop` CHARACTER SET latin1",
            ),
            (
                database("shop", None, Some("utf8mb4_bin")),
                "CREATE DATABASE `shop` COLLATE utf8mb4_bin",
            ),
            (database("shop", None, None), "CREATE DATABASE `shop`"),
        ];

        for (draft, expected) in cases {
            let plan = dialect().plan_create_database(&draft).expect("a plan");
            assert_eq!(plan.sql(), [expected]);
            assert_eq!(plan.kind, WriteKind::DatabaseChanges);
        }
    }

    #[test]
    fn a_database_is_dropped_by_its_quoted_name() {
        let plan = dialect()
            .plan_drop_database("sh`op", &DropDatabaseOptions::default())
            .expect("a plan");

        assert_eq!(plan.sql(), ["DROP DATABASE `sh``op`"]);
        assert_eq!(plan.kind, WriteKind::DatabaseChanges);
        let forced = DropDatabaseOptions {
            force: true,
            cluster: None,
        };
        assert_eq!(
            dialect().plan_drop_database("shop", &forced),
            Err(BuildDdlError::Unsupported(DdlOperation::DropDatabaseForce))
        );
    }

    #[test]
    fn a_character_set_or_collation_beyond_a_bare_word_is_refused() {
        let cases = [
            (
                database("shop", Some("utf8mb4 COLLATE x; DROP DATABASE y"), None),
                CatalogOption::CharacterSet,
            ),
            (database("shop", None, Some("utf8mb4_bin`")), CatalogOption::Collation),
            (database("shop", Some(""), None), CatalogOption::CharacterSet),
        ];

        for (draft, refused) in cases {
            assert!(
                matches!(
                    dialect().plan_create_database(&draft),
                    Err(BuildDdlError::InvalidOption { option, .. }) if option == refused
                ),
                "{draft:?}"
            );
        }
    }

    #[test]
    fn a_database_option_mysql_has_no_place_for_is_refused() {
        let owned = DatabaseDraft {
            owner: Some("ann".to_owned()),
            ..DatabaseDraft::named("shop")
        };
        let templated = DatabaseDraft {
            template: Some("template0".to_owned()),
            ..DatabaseDraft::named("shop")
        };
        let clustered = DatabaseDraft {
            cluster: Some("main".to_owned()),
            ..DatabaseDraft::named("shop")
        };

        assert_eq!(
            dialect().plan_create_database(&owned),
            Err(BuildDdlError::Unsupported(DdlOperation::CatalogOwner))
        );
        assert!(matches!(
            dialect().plan_create_database(&templated),
            Err(BuildDdlError::InvalidOption {
                option: CatalogOption::Template,
                ..
            })
        ));
        assert_eq!(
            dialect().plan_create_database(&clustered),
            Err(BuildDdlError::Unsupported(DdlOperation::OnCluster))
        );
    }

    #[test]
    fn a_database_name_is_kept_to_64_characters() {
        let longest = "é".repeat(64);
        let longer = "é".repeat(65);

        assert!(dialect().plan_create_database(&DatabaseDraft::named(longest)).is_ok());
        assert!(matches!(
            dialect().plan_create_database(&DatabaseDraft::named(longer)),
            Err(BuildDdlError::InvalidOption {
                option: CatalogOption::Name,
                ..
            })
        ));
    }

    #[test]
    fn the_servers_own_databases_are_protected() {
        for name in ["information_schema", "mysql", "performance_schema", "sys"] {
            assert!(protects_database(&dialect(), name), "{name}");
        }
        assert!(!protects_database(&dialect(), "shop"));
        assert!(!protects_database(&mariadb(), "Mysql"));
    }

    /// The sidebar offers what the capabilities say, so each one must
    /// plan, and each one left out must not.
    #[test]
    fn every_catalog_operation_offered_plans_and_no_other_does() {
        for dialect in [dialect(), mariadb()] {
            let offered = catalog_capabilities(&dialect);
            let fields = offered.database_fields;
            let table = TableRef::new(Some("app".to_owned()), "users");
            let schema = SchemaDraft {
                name: "app".to_owned(),
                owner: None,
            };
            let draft = database(
                "shop",
                fields.character_set.then_some("utf8mb4"),
                fields.collation.then_some("utf8mb4_bin"),
            );
            let plans = [
                (
                    "truncate",
                    offered.truncate_table,
                    plan_truncate_table(&dialect, &table, &TruncateTableOptions::default()),
                ),
                (
                    "create schema",
                    offered.create_schema,
                    plan_create_schema(&dialect, &schema),
                ),
                (
                    "drop schema",
                    offered.drop_schema,
                    plan_drop_schema(&dialect, "app", DropSchemaOptions::default()),
                ),
                (
                    "create database",
                    offered.create_database,
                    plan_create_database(&dialect, &draft),
                ),
                (
                    "drop database",
                    offered.drop_database,
                    plan_drop_database(&dialect, "shop", &DropDatabaseOptions::default()),
                ),
            ];

            for (operation, offered, plan) in plans {
                assert_eq!(offered, plan.is_ok(), "{operation}: {plan:?}");
            }
            assert!(offered.truncate_table && offered.create_database && offered.drop_database);
            assert!(offered.truncate_refused_when_referenced);
        }
    }

    #[test]
    fn a_view_drops_everywhere_and_a_sequence_only_on_mariadb() {
        use tablepro_core::ddl::{DroppableObject, plan_drop_object};
        let name = TableRef::new(Some("shop".to_owned()), "recent");
        let plain = DropTableOptions::default();

        assert_eq!(
            plan_drop_object(&dialect(), DroppableObject::View, &name, plain).map(|plan| plan.sql().concat()),
            Ok("DROP VIEW `shop`.`recent`".to_owned())
        );
        assert_eq!(
            plan_drop_object(&mariadb(), DroppableObject::Sequence, &name, plain).map(|plan| plan.sql().concat()),
            Ok("DROP SEQUENCE `shop`.`recent`".to_owned())
        );
        assert_eq!(
            plan_drop_object(&dialect(), DroppableObject::Sequence, &name, plain),
            Err(BuildDdlError::Unsupported(DdlOperation::DropSequence))
        );
        assert_eq!(
            plan_drop_object(&dialect(), DroppableObject::MaterializedView, &name, plain),
            Err(BuildDdlError::Unsupported(DdlOperation::DropMaterializedView))
        );
        let cascade = DropTableOptions {
            if_exists: false,
            cascade: true,
        };
        assert_eq!(
            plan_drop_object(&dialect(), DroppableObject::View, &name, cascade),
            Err(BuildDdlError::Unsupported(DdlOperation::DropObjectCascade))
        );
    }

    /// The server refuses to drop the index a foreign key uses until
    /// there is another one (error 1553).
    #[test]
    fn a_copied_index_goes_in_with_the_drop_of_the_one_before_it() {
        let index = |name: &str, definition: &str| IndexInfo {
            schema: None,
            name: name.to_owned(),
            keys: vec![tablepro_core::meta::IndexKey::Column {
                name: "id".to_owned(),
                descending: false,
            }],
            unique: false,
            primary: false,
            predicate: None,
            definition: Some(definition.to_owned()),
            constraint: None,
        };
        let changes = TableChanges {
            dropped_indexes: vec![index("by_id", "CREATE INDEX `by_id` ON `t` (`id`)")],
            added_indexes: vec![
                index("by_id", "CREATE INDEX `by_id` ON `t` (`id` DESC) COMMENT 'newest'"),
                index("words", "CREATE FULLTEXT INDEX `words` ON `t` (`note`)"),
            ],
            ..TableChanges::default()
        };
        let table = TableDefinition {
            table: TableRef::unqualified("t"),
            ..optioned(None)
        };

        assert_eq!(
            sql(dialect().plan_copy_changes(&table, &changes)),
            [
                "ALTER TABLE `t` DROP INDEX `by_id`, ADD INDEX `by_id` (`id` DESC) COMMENT 'newest'",
                "CREATE FULLTEXT INDEX `words` ON `t` (`note`)",
            ]
        );
    }
}
