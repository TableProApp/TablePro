//! The sidebar and the grid header, read from a catalog's
//! `information_schema`.
//!
//! Trino scopes `information_schema` to one catalog, so every read names
//! the connection's catalog. Names go into the SQL as inline literals,
//! the same way values do, because the client sends no parameters.

use tablepro_core::DriverError;
use tablepro_core::column::{ColumnDefault, ColumnInfo, ColumnType};
use tablepro_core::ddl::{ColumnAttributes, ColumnDefinition, TableDefinition};
use tablepro_core::meta::{
    ObjectInfo, ObjectKind, ObjectScope, RowCountEstimate, RowIdentity, SchemaInfo, TableEstimate, TableRef,
};

use crate::cancel::TrinoStop;
use crate::client::TrinoClient;
use crate::dialect::TrinoDialect;
use crate::result_stream::collect_rows;
use tablepro_core::value::Value;
use tablepro_net::http::RequestStage;

const SYSTEM_SCHEMA: &str = "information_schema";

pub(crate) async fn list_schemas(
    client: &TrinoClient,
    stop: &TrinoStop,
    dialect: &TrinoDialect,
    catalog: &str,
) -> Result<Vec<SchemaInfo>, DriverError> {
    let sql = format!(
        "SELECT schema_name FROM {} ORDER BY schema_name",
        relation(dialect, catalog, "schemata")
    );
    let rows = collect_rows(client, stop, dialect, &sql, RequestStage::Statement).await?;
    rows.iter()
        .map(|row| {
            let name = text(row, 0)?;
            Ok(SchemaInfo {
                is_system: name == SYSTEM_SCHEMA,
                is_default: false,
                name,
            })
        })
        .collect()
}

pub(crate) async fn list_objects(
    client: &TrinoClient,
    stop: &TrinoStop,
    dialect: &TrinoDialect,
    catalog: &str,
    scope: &ObjectScope,
) -> Result<Vec<ObjectInfo>, DriverError> {
    let base = format!(
        "SELECT table_schema, table_name, table_type FROM {}",
        relation(dialect, catalog, "tables")
    );
    let sql = match scope {
        ObjectScope::Schema(schema) => {
            format!("{base} WHERE table_schema = {} ORDER BY table_name", literal(schema))
        }
        ObjectScope::DefaultSchema | ObjectScope::AllSchemas => {
            format!(
                "{base} WHERE table_schema <> {} ORDER BY table_schema, table_name",
                literal(SYSTEM_SCHEMA)
            )
        }
    };
    let rows = collect_rows(client, stop, dialect, &sql, RequestStage::Statement).await?;
    rows.iter()
        .map(|row| {
            Ok(ObjectInfo::new(
                Some(text(row, 0)?),
                text(row, 1)?,
                kind_of(&text(row, 2)?),
            ))
        })
        .collect()
}

pub(crate) async fn fetch_columns(
    client: &TrinoClient,
    stop: &TrinoStop,
    dialect: &TrinoDialect,
    catalog: &str,
    table: &TableRef,
) -> Result<Vec<ColumnInfo>, DriverError> {
    let schema = table.schema.as_deref().unwrap_or_default();
    let sql = format!(
        "SELECT column_name, data_type, is_nullable, comment FROM {} \
         WHERE table_schema = {} AND table_name = {} ORDER BY ordinal_position",
        relation(dialect, catalog, "columns"),
        literal(schema),
        literal(&table.name)
    );
    let rows = collect_rows(client, stop, dialect, &sql, RequestStage::Statement).await?;
    rows.iter().map(|row| column_info(dialect, row)).collect()
}

pub(crate) async fn fetch_table_definition(
    client: &TrinoClient,
    stop: &TrinoStop,
    dialect: &TrinoDialect,
    catalog: &str,
    table: &TableRef,
) -> Result<TableDefinition, DriverError> {
    let columns = fetch_columns(client, stop, dialect, catalog, table)
        .await?
        .into_iter()
        .map(|info| ColumnDefinition::new(info, ColumnAttributes::default()))
        .collect();
    Ok(TableDefinition {
        table: table.clone(),
        columns,
        primary_key: None,
        indexes: Vec::new(),
        foreign_keys: Vec::new(),
        inbound_foreign_keys: Vec::new(),
        source: None,
        options: None,
        partitioning: None,
        unseen: Vec::new(),
    })
}

/// Trino names no key that identifies a row, so the grid shows the data
/// and refuses edits.
pub(crate) fn row_identity() -> RowIdentity {
    RowIdentity::Unordered
}

/// Trino keeps no row count in `information_schema`, and a count would
/// scan the connector.
pub(crate) fn table_estimate() -> TableEstimate {
    TableEstimate {
        rows: RowCountEstimate::Unknown,
        heap_blocks: None,
    }
}

fn column_info(dialect: &TrinoDialect, row: &[Value]) -> Result<ColumnInfo, DriverError> {
    use tablepro_core::dialect::SqlDialect;
    let data_type = text(row, 1)?;
    let column_type = dialect
        .parse_type(&data_type)
        .unwrap_or_else(|_| ColumnType::untyped_text(data_type));
    Ok(ColumnInfo {
        name: text(row, 0)?,
        column_type,
        nullable: text(row, 2)?.eq_ignore_ascii_case("YES"),
        primary_key: false,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: optional_text(row, 3),
    })
}

fn kind_of(table_type: &str) -> ObjectKind {
    match table_type.to_ascii_uppercase().as_str() {
        "VIEW" => ObjectKind::View,
        _ => ObjectKind::Table,
    }
}

fn relation(dialect: &TrinoDialect, catalog: &str, name: &str) -> String {
    use tablepro_core::dialect::SqlDialect;
    format!("{}.{SYSTEM_SCHEMA}.{name}", dialect.quote_identifier(catalog))
}

/// A single-quoted string literal, an inner quote doubled.
fn literal(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('\'');
    for character in text.chars() {
        if character == '\'' {
            quoted.push('\'');
        }
        quoted.push(character);
    }
    quoted.push('\'');
    quoted
}

fn text(row: &[Value], index: usize) -> Result<String, DriverError> {
    match row.get(index) {
        Some(Value::Text(text)) => Ok(text.clone()),
        Some(Value::Null) | None => Ok(String::new()),
        Some(other) => Err(DriverError::Protocol(format!(
            "a catalogue column {index} held {other:?}"
        ))),
    }
}

fn optional_text(row: &[Value], index: usize) -> Option<String> {
    match row.get(index) {
        Some(Value::Text(text)) if !text.is_empty() => Some(text.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_type_names_the_object_kind() {
        assert_eq!(kind_of("BASE TABLE"), ObjectKind::Table);
        assert_eq!(kind_of("VIEW"), ObjectKind::View);
    }

    #[test]
    fn a_literal_doubles_an_inner_quote() {
        assert_eq!(literal("it's"), "'it''s'");
    }

    #[test]
    fn a_relation_names_the_catalogs_information_schema() {
        let dialect = TrinoDialect::new(&tablepro_core::ServerInfo::new("Trino", "435", 435, 0, 0));
        assert_eq!(
            relation(&dialect, "hive", "tables"),
            "\"hive\".information_schema.tables"
        );
    }
}
