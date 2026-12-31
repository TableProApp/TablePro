//! The sidebar's reads, built on the statements R2 SQL answers without
//! scanning data: `SHOW NAMESPACES`, `SHOW TABLES IN` and `DESCRIBE`.
//!
//! Every result is read by column name. `DESCRIBE`'s columns are
//! documented (`column_name`, `type`, `required`, `doc`); `SHOW`'s are
//! not, and the engines R2 SQL resembles disagree on their order, so the
//! name is found among the names those engines use, or taken from a
//! result that has just one column.

use tablepro_core::column::ColumnDefault;
use tablepro_core::meta::{ObjectInfo, ObjectKind, SchemaInfo};
use tablepro_core::{ColumnInfo, DriverError};

use crate::value_map;
use crate::wire::{self, Field, QueryBody, Scalar};

const NAMESPACE_COLUMNS: &[&str] = &[
    "namespace",
    "namespace_name",
    "database_name",
    "schema_name",
    "databaseName",
];
const TABLE_COLUMNS: &[&str] = &["table_name", "tableName", "name"];

/// The namespaces a `SHOW NAMESPACES` listed, as schemas.
pub(crate) fn list_schemas(body: &QueryBody) -> Result<Vec<SchemaInfo>, DriverError> {
    Ok(names(body, NAMESPACE_COLUMNS, "SHOW NAMESPACES")?
        .into_iter()
        .map(|name| SchemaInfo {
            name,
            is_default: false,
            is_system: false,
        })
        .collect())
}

/// The tables a `SHOW TABLES IN <namespace>` listed.
pub(crate) fn list_tables(body: &QueryBody, namespace: &str) -> Result<Vec<ObjectInfo>, DriverError> {
    Ok(names(body, TABLE_COLUMNS, "SHOW TABLES")?
        .into_iter()
        .map(|name| ObjectInfo::new(Some(namespace.to_owned()), name, ObjectKind::Table))
        .collect())
}

/// The columns a `DESCRIBE <namespace>.<table>` listed.
pub(crate) fn columns(body: &QueryBody) -> Result<Vec<ColumnInfo>, DriverError> {
    let has = |name: &str| body.schema.iter().any(|field| field.name == name);
    if !has("column_name") || !has("type") {
        return Err(unexpected("DESCRIBE", body));
    }
    Ok(body
        .rows
        .iter()
        .filter_map(|row| {
            let name = cell_text(row, "column_name").filter(|name| !name.is_empty())?;
            let type_name = cell_text(row, "type").unwrap_or_default();
            let comment = cell_text(row, "doc").filter(|doc| !doc.is_empty());
            Some(ColumnInfo {
                name,
                column_type: value_map::column_type(&type_name),
                nullable: !is_true(cell_text(row, "required").as_deref()),
                primary_key: false,
                is_auto_increment: false,
                is_generated: false,
                partition_scoped: false,
                default: ColumnDefault::None,
                comment,
            })
        })
        .collect())
}

/// The sorted, non-empty names in the first column whose name is one the
/// engines use, or the sole column when there is only one.
fn names(body: &QueryBody, candidates: &[&str], statement: &str) -> Result<Vec<String>, DriverError> {
    let column = candidates
        .iter()
        .find(|name| body.schema.iter().any(|field| &field.name == *name))
        .map(|name| (*name).to_owned())
        .or_else(|| match body.schema.as_slice() {
            [only] => Some(only.name.clone()),
            _ => None,
        })
        .ok_or_else(|| unexpected(statement, body))?;
    let mut names: Vec<String> = body
        .rows
        .iter()
        .filter_map(|row| cell_text(row, &column))
        .filter(|name| !name.is_empty())
        .collect();
    names.sort_unstable();
    Ok(names)
}

/// A cell read as text, however the API typed it, as the Swift catalog
/// reads it.
fn cell_text(row: &wire::Row, column: &str) -> Option<String> {
    let raw = row.get(column)?;
    match wire::scalar(raw).ok()? {
        Scalar::Str(text) => Some(text),
        Scalar::Number(text) => Some(text),
        Scalar::Bool(flag) => Some(if flag { "true" } else { "false" }.to_owned()),
        Scalar::Composite(_) | Scalar::Null => None,
    }
}

fn is_true(text: Option<&str>) -> bool {
    text.is_some_and(|text| text.eq_ignore_ascii_case("true"))
}

fn unexpected(statement: &str, body: &QueryBody) -> DriverError {
    let names = body
        .schema
        .iter()
        .map(|field: &Field| field.name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    DriverError::Protocol(format!(
        "{statement} returned columns TablePro does not recognize: {names}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(schema_json: &str, rows_json: &str) -> QueryBody {
        QueryBody {
            schema: serde_json::from_str(schema_json).expect("schema"),
            rows: serde_json::from_str(rows_json).expect("rows"),
        }
    }

    #[test]
    fn namespaces_come_from_a_known_column_sorted() {
        let body = body(
            r#"[{"name":"namespace","descriptor":{"type":{"name":"utf8"}}}]"#,
            r#"[{"namespace":"sales"},{"namespace":"analytics"}]"#,
        );

        let schemas = list_schemas(&body).expect("schemas");
        assert_eq!(
            schemas.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["analytics", "sales"]
        );
    }

    #[test]
    fn a_single_unnamed_column_is_taken_as_the_name() {
        let body = body(
            r#"[{"name":"ns","descriptor":{"type":{"name":"utf8"}}}]"#,
            r#"[{"ns":"only"}]"#,
        );

        assert_eq!(list_schemas(&body).expect("schemas").len(), 1);
    }

    #[test]
    fn tables_carry_their_namespace() {
        let body = body(
            r#"[{"name":"table_name","descriptor":{"type":{"name":"utf8"}}}]"#,
            r#"[{"table_name":"orders"}]"#,
        );

        let tables = list_tables(&body, "sales").expect("tables");
        assert_eq!(tables[0].schema.as_deref(), Some("sales"));
        assert_eq!(tables[0].name, "orders");
        assert_eq!(tables[0].kind, ObjectKind::Table);
    }

    #[test]
    fn describe_reads_the_name_type_nullability_and_comment() {
        let body = body(
            r#"[{"name":"column_name","descriptor":{"type":{"name":"utf8"}}},
                {"name":"type","descriptor":{"type":{"name":"utf8"}}},
                {"name":"required","descriptor":{"type":{"name":"bool"}}},
                {"name":"doc","descriptor":{"type":{"name":"utf8"}}}]"#,
            r#"[{"column_name":"id","type":"int64","required":true,"doc":"the key"},
                {"column_name":"note","type":"utf8","required":false,"doc":""}]"#,
        );

        let columns = columns(&body).expect("columns");
        assert_eq!(columns[0].name, "id");
        assert_eq!(columns[0].column_type.name, "BIGINT");
        assert!(!columns[0].nullable);
        assert_eq!(columns[0].comment.as_deref(), Some("the key"));
        assert!(columns[1].nullable);
        assert_eq!(columns[1].comment, None);
    }

    #[test]
    fn describe_without_the_known_columns_is_reported() {
        let body = body(
            r#"[{"name":"col","descriptor":{"type":{"name":"utf8"}}}]"#,
            r#"[{"col":"id"}]"#,
        );

        assert!(matches!(columns(&body), Err(DriverError::Protocol(_))));
    }
}
