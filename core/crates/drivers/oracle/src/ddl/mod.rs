mod alter;
mod column_definition;
mod constraints;
mod drop;
mod objects;
#[cfg(test)]
mod tests;

use tablepro_core::ForeignKeyInfo;
use tablepro_core::ddl::ddl_sql::column_list;
use tablepro_core::ddl::{
    BuildDdlError, CatalogCapabilities, ColumnCapabilities, ColumnDefinition, ColumnReorder, DdlCapabilities,
    DdlDialect, DdlOperation, DdlPlan, DraftColumn, DraftProblem, DropTableOptions, DroppableObject, IdentityStyle,
    Permission, ReferentialAction, RefusalReason, TableChanges, TableDefinition, TableDraft,
};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{IndexInfo, ObjectKind, TableRef};

use crate::dialect::OracleDialect;
pub(crate) use column_definition::{collate_sql, default_sql, expression_sql, type_sql};
use column_definition::{column_comment, column_definition};
use constraints::{create_index, foreign_key, held_by};
use drop::{NO_SUCH_MATERIALIZED_VIEW, NO_SUCH_SEQUENCE, NO_SUCH_TABLE, drop_statement};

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
    // An existing column cannot start to number itself (ORA-30673). `column_capabilities` lets one stop.
    alter_auto_increment: false,
    auto_increment_outside_primary_key: true,
    create_index: true,
    drop_index: true,
    expression_index_keys: true,
    descending_index_keys: true,
    partial_indexes: false,
    add_foreign_key: true,
    drop_foreign_key: true,
    column_comments: true,
    drop_table_cascade: true,
    column_defaults: true,
    required_columns: true,
    declared_column_order: true,
    column_collations: false,
    table_options: false,
};

// Oracle commits each statement, so a name it refuses would leave the ones before it done.
fn check_names<'a>(dialect: &OracleDialect, names: impl IntoIterator<Item = &'a str>) -> Result<(), BuildDdlError> {
    let too_long = names.into_iter().find(|name| !dialect.takes_name(name));
    too_long.map_or(Ok(()), |name| Err(DraftProblem::NameTooLong(name.to_owned()).into()))
}

fn draft_names(draft: &TableDraft) -> impl Iterator<Item = &str> {
    let indexes = draft.indexes.iter().filter(|index| !index.primary);
    std::iter::once(draft.table.name.trim())
        .chain(draft.columns.iter().map(|column| column.name.as_str()))
        .chain(new_keys(indexes, &draft.foreign_keys))
}

fn new_names(changes: &TableChanges) -> impl Iterator<Item = &str> {
    let renamed = changes.renamed_table.iter().map(String::as_str);
    renamed
        .chain(changes.renamed_columns.iter().map(|rename| rename.to.as_str()))
        .chain(changes.added_columns.iter().map(|column| column.name.as_str()))
        .chain(new_keys(&changes.added_indexes, &changes.added_foreign_keys))
}

fn new_keys<'a>(
    indexes: impl IntoIterator<Item = &'a IndexInfo>,
    foreign_keys: &'a [ForeignKeyInfo],
) -> impl Iterator<Item = &'a str> {
    let foreign_keys = foreign_keys.iter().filter(|key| !key.details.unnamed);
    let indexes = indexes.into_iter().map(|index| index.name.as_str());
    indexes.chain(foreign_keys.map(|key| key.name.as_str()))
}

const FIRST_WITH_TRUNCATE_CASCADE: u32 = 12;
const REFERENTIAL_ACTIONS: &[ReferentialAction] = &[
    ReferentialAction::NoAction,
    ReferentialAction::Cascade,
    ReferentialAction::SetNull,
];

// A length without its unit takes the session's, which another login may have set differently. JSON came with 21, the two
// after it with 23.
const TYPE_SUGGESTIONS: &[&str] = &[
    "NUMBER",
    "NUMBER(10)",
    "NUMBER(19)",
    "NUMBER(10, 2)",
    "VARCHAR2(255 CHAR)",
    "CHAR(1 CHAR)",
    "NVARCHAR2(255)",
    "CLOB",
    "DATE",
    "TIMESTAMP",
    "TIMESTAMP WITH TIME ZONE",
    "TIMESTAMP WITH LOCAL TIME ZONE",
    "INTERVAL DAY TO SECOND",
    "BINARY_DOUBLE",
    "BINARY_FLOAT",
    "RAW(16)",
    "BLOB",
    "XMLTYPE",
    "JSON",
    "BOOLEAN",
    "VECTOR",
];

impl DdlDialect for OracleDialect {
    fn capabilities(&self) -> &DdlCapabilities {
        &CAPABILITIES
    }

    fn sql_dialect(&self) -> &dyn SqlDialect {
        self
    }

    fn column_capabilities(&self, table: &TableDefinition, column: &ColumnDefinition) -> ColumnCapabilities {
        let mut permissions = ColumnCapabilities::standard(&CAPABILITIES, table, column);
        // MODIFY leaves what it does not name as it was, so a new type keeps a DEFAULT ON NULL.
        if column.attributes.generated.is_none() {
            permissions.alter_type = Permission::Allowed;
            if column.attributes.identity == IdentityStyle::None {
                permissions.alter_default = Permission::Allowed;
            }
        }
        if column.attributes.identity != IdentityStyle::None {
            permissions.alter_auto_increment = Permission::Allowed;
            // An identity is always NOT NULL (ORA-01451).
            permissions.alter_nullability = Permission::Refused(RefusalReason::IdentityColumn);
        }
        permissions
    }

    fn index_removal(&self, table: &TableDefinition, index: &IndexInfo) -> Permission {
        let keys = held_by(table, index);
        Permission::unless(keys.is_empty(), RefusalReason::ReferencedByForeignKeys(keys))
    }

    fn type_suggestions(&self) -> &'static [&'static str] {
        let newer_than_the_server = match self.major_version() {
            23.. => 0,
            21.. => 2,
            _ => 3,
        };
        TYPE_SUGGESTIONS
            .split_at(TYPE_SUGGESTIONS.len() - newer_than_the_server)
            .0
    }

    fn default_column_type(&self) -> &'static str {
        "VARCHAR2(255 CHAR)"
    }

    fn referential_actions(&self) -> &'static [ReferentialAction] {
        REFERENTIAL_ACTIONS
    }

    fn update_actions(&self) -> &'static [ReferentialAction] {
        &[ReferentialAction::NoAction]
    }

    fn column_definition(&self, column: &DraftColumn) -> Result<String, BuildDdlError> {
        column_definition(self, column)
    }

    fn foreign_key_definition(&self, table: &TableRef, key: &ForeignKeyInfo) -> String {
        foreign_key(self, table, key)
    }

    fn plan_create_table(&self, draft: &TableDraft) -> Result<DdlPlan, BuildDdlError> {
        draft.check_create(self)?;
        check_names(self, draft_names(draft))?;
        let table = TableRef::new(draft.table.schema.clone(), draft.table.name.trim());
        let mut definitions = draft
            .columns
            .iter()
            .map(|column| column_definition(self, column))
            .collect::<Result<Vec<_>, _>>()?;
        let key: Vec<String> = draft.primary_key().into_iter().map(str::to_owned).collect();
        if !key.is_empty() {
            definitions.push(format!("PRIMARY KEY ({})", column_list(self, &key)));
        }
        definitions.extend(draft.foreign_keys.iter().map(|key| foreign_key(self, &table, key)));
        let mut statements = vec![format!(
            "CREATE TABLE {} (\n  {}\n)",
            self.qualify(&table),
            definitions.join(",\n  ")
        )];
        let indexes = draft.indexes.iter().filter(|index| !index.primary);
        statements.extend(indexes.map(|index| create_index(self, &table, index)));
        statements.extend(
            draft
                .columns
                .iter()
                .filter(|column| column.comment_text().is_some())
                .map(|column| column_comment(self, &table, column)),
        );
        Ok(DdlPlan::from_sql(statements))
    }

    fn plan_alter_table(&self, original: &TableDefinition, changes: &TableChanges) -> Result<DdlPlan, BuildDdlError> {
        let statements = alter::statements(self, original, changes)?;
        check_names(self, new_names(changes))?;
        DdlPlan::for_changes(changes, statements)
    }

    fn plan_drop_table(&self, table: &TableRef, options: DropTableOptions) -> Result<DdlPlan, BuildDdlError> {
        let cascade = if options.cascade { " CASCADE CONSTRAINTS" } else { "" };
        let target = format!("{}{cascade}", self.qualify(table));
        Ok(DdlPlan::from_sql([drop_statement(
            self,
            "TABLE",
            &target,
            options.if_exists.then_some(NO_SUCH_TABLE),
        )]))
    }

    fn plan_drop_object(
        &self,
        object: DroppableObject,
        name: &TableRef,
        options: DropTableOptions,
    ) -> Result<DdlPlan, BuildDdlError> {
        let missing = match object {
            DroppableObject::View => NO_SUCH_TABLE,
            DroppableObject::MaterializedView => NO_SUCH_MATERIALIZED_VIEW,
            DroppableObject::Sequence => NO_SUCH_SEQUENCE,
            DroppableObject::ForeignTable => return Err(BuildDdlError::Unsupported(object.operation())),
        };
        if options.cascade {
            return Err(BuildDdlError::Unsupported(DdlOperation::DropObjectCascade));
        }
        Ok(DdlPlan::from_sql([drop_statement(
            self,
            object.keyword(),
            &self.qualify(name),
            options.if_exists.then_some(missing),
        )]))
    }

    fn plan_drop_program(&self, kind: ObjectKind, name: &TableRef, if_exists: bool) -> Result<DdlPlan, BuildDdlError> {
        objects::drop_program(self, kind, name, if_exists)
    }

    fn plan_rename_object(&self, kind: ObjectKind, name: &TableRef, to: &str) -> Result<DdlPlan, BuildDdlError> {
        objects::rename_object(kind, name, to)
    }

    fn plan_comment_on(&self, kind: ObjectKind, name: &TableRef, comment: &str) -> Result<DdlPlan, BuildDdlError> {
        objects::comment_on(self, kind, name, comment)
    }

    fn plan_reorder_columns(&self, table: &TableDefinition, wanted: &[String]) -> Result<ColumnReorder, BuildDdlError> {
        objects::reorder_columns(self, table, wanted)
    }

    fn plan_restart_identity(&self, table: &TableDefinition) -> Result<DdlPlan, BuildDdlError> {
        Ok(objects::restart_identity(self, table))
    }

    // A schema is a user, with a password and quotas of its own, and a connection reaches one database.
    fn catalog_capabilities(&self) -> CatalogCapabilities {
        CatalogCapabilities {
            truncate_table: true,
            // The server empties the other tables only through keys declared ON DELETE CASCADE (ORA-14705).
            truncate_cascade: self.major_version() >= FIRST_WITH_TRUNCATE_CASCADE,
            drop_view: true,
            drop_materialized_view: true,
            drop_sequence: true,
            ..CatalogCapabilities::default()
        }
    }
}
