use tablepro_core::ForeignKeyInfo;
use tablepro_core::ddl::ddl_sql::{column_list, foreign_key_sql, index_keys_sql};
use tablepro_core::ddl::{ForeignKeyEnforcement, TableDefinition};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::meta::{IndexInfo, IndexKey, TableRef};

use crate::dialect::{OracleDialect, quote};

pub(super) fn foreign_key(dialect: &OracleDialect, table: &TableRef, key: &ForeignKeyInfo) -> String {
    let sql = foreign_key_sql(dialect, table, key);
    let name = format!("CONSTRAINT {} ", quote(&key.name));
    let clause = match key.details.unnamed {
        true => sql.strip_prefix(&name).unwrap_or(&sql),
        false => &sql,
    };
    let state = match key.details.enforcement {
        ForeignKeyEnforcement::Every => "",
        ForeignKeyEnforcement::Written => " ENABLE NOVALIDATE",
        ForeignKeyEnforcement::Off => " DISABLE",
    };
    format!("{clause}{state}")
}

// An index named alone would go to the session's schema, not the table's.
pub(super) fn create_index(dialect: &OracleDialect, table: &TableRef, index: &IndexInfo) -> String {
    let plain = |key: &IndexKey| matches!(key, IndexKey::Column { descending: false, .. });
    if index.constraint.is_some() && index.keys.iter().all(plain) {
        let kind = if index.primary { "PRIMARY KEY" } else { "UNIQUE" };
        return format!(
            "ALTER TABLE {} ADD CONSTRAINT {} {kind} ({})",
            dialect.qualify(table),
            quote(&index.name),
            column_list(dialect, &index.key_columns())
        );
    }
    let unique = if index.unique { "UNIQUE " } else { "" };
    format!(
        "CREATE {unique}INDEX {} ON {} ({})",
        beside(dialect, table, index),
        dialect.qualify(table),
        index_keys_sql(dialect, index)
    )
}

pub(super) fn drop_index(dialect: &OracleDialect, table: &TableRef, index: &IndexInfo) -> String {
    match index.constraint {
        Some(_) => format!(
            "ALTER TABLE {} DROP CONSTRAINT {}",
            dialect.qualify(table),
            quote(&index.name)
        ),
        None => format!("DROP INDEX {}", beside(dialect, table, index)),
    }
}

// In its table's schema, unless it was read from another.
fn beside(dialect: &OracleDialect, table: &TableRef, index: &IndexInfo) -> String {
    let schema = index.schema.as_ref().or(table.schema.as_ref());
    dialect.qualify(&TableRef::new(schema.cloned(), index.name.clone()))
}

// The foreign keys that point at the constraint the index serves, which Oracle then refuses to drop (ORA-02273).
pub(super) fn held_by(table: &TableDefinition, index: &IndexInfo) -> Vec<String> {
    let columns = index.key_columns();
    table
        .inbound_foreign_keys
        .iter()
        .filter(|key| {
            index.constraint.is_some()
                && key.referenced_columns.len() == columns.len()
                && key.referenced_columns.iter().all(|column| columns.contains(column))
        })
        .map(|key| key.name.clone())
        .collect()
}

// Given again, a name Oracle made up would look like one a person chose.
pub(super) fn is_generated_name(name: &str) -> bool {
    name.strip_prefix("SYS_C")
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
}
