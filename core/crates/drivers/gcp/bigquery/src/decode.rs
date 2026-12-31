//! BigQuery's REST rows into the core value model.
//!
//! First pass: every scalar arrives as a JSON string and is kept as
//! `Value::Text`; a REPEATED or RECORD field is kept as its JSON text.
//! Typed decoding (INT64 to `Value::Int`, TIMESTAMP to a temporal, and so
//! on) is a later step, so the result columns read as server text.

use std::sync::Arc;

use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::value::Value;

use crate::rest::{Cell, FieldSchema, Row, TableSchema};

/// The columns of a result set, typed as server text.
pub(crate) fn result_columns(schema: &TableSchema) -> Arc<[ResultColumn]> {
    schema
        .fields
        .iter()
        .map(|field| ResultColumn::new(field.name.clone(), column_type(field)))
        .collect()
}

/// The type a catalog or result column reports. Kept as the engine's own
/// spelling so the grid shows it, read as server text.
pub(crate) fn column_type(field: &FieldSchema) -> ColumnType {
    let repeated = field.mode.as_deref() == Some("REPEATED");
    let name = if repeated {
        format!("ARRAY<{}>", field.field_type)
    } else {
        field.field_type.clone()
    };
    ColumnType::untyped_text(name)
}

/// Whether a field may be null: BigQuery marks the mandatory ones
/// REQUIRED, and everything else (NULLABLE, REPEATED, the default) may be
/// absent.
pub(crate) fn is_nullable(field: &FieldSchema) -> bool {
    field.mode.as_deref() != Some("REQUIRED")
}

/// One row's cells, in schema order, padded with nulls past its end.
pub(crate) fn decode_row(row: Row, width: usize) -> Vec<Value> {
    let mut values: Vec<Value> = row.f.iter().map(decode_cell).collect();
    values.resize(width, Value::Null);
    values
}

fn decode_cell(cell: &Cell) -> Value {
    match &cell.v {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::String(text) => Value::Text(text.clone()),
        other => Value::Text(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_types,
        reason = "fixtures build fields and rows with json!; key order is irrelevant to the assertions"
    )]

    use super::*;

    fn field(name: &str, field_type: &str, mode: Option<&str>) -> FieldSchema {
        serde_json::from_value(serde_json::json!({
            "name": name,
            "type": field_type,
            "mode": mode,
        }))
        .unwrap()
    }

    #[test]
    fn a_required_field_is_not_nullable() {
        assert!(!is_nullable(&field("id", "INT64", Some("REQUIRED"))));
        assert!(is_nullable(&field("name", "STRING", Some("NULLABLE"))));
        assert!(is_nullable(&field("tags", "STRING", Some("REPEATED"))));
        assert!(is_nullable(&field("x", "STRING", None)));
    }

    #[test]
    fn a_repeated_field_names_an_array_type() {
        assert_eq!(
            column_type(&field("tags", "STRING", Some("REPEATED"))).name,
            "ARRAY<STRING>"
        );
    }

    #[test]
    fn a_row_pads_short_output_with_nulls() {
        let row: Row = serde_json::from_value(serde_json::json!({"f": [{"v": "7"}, {"v": null}]})).unwrap();
        assert_eq!(
            decode_row(row, 3),
            vec![Value::Text("7".to_owned()), Value::Null, Value::Null]
        );
    }

    #[test]
    fn a_nested_cell_keeps_its_json_text() {
        let row: Row = serde_json::from_value(serde_json::json!({"f": [{"v": [{"v": "a"}]}]})).unwrap();
        assert!(matches!(&decode_row(row, 1)[0], Value::Text(text) if text.contains('a')));
    }
}
