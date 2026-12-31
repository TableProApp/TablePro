//! A cell of a Trino batch into a `Value`, read by the column's type.
//!
//! Trino writes each cell as JSON: a number for the integer and floating
//! types, a string for decimal, binary (base64), temporal and the
//! address types, and a JSON array or object for the structured ones.
//! The structured and the less common scalar types are kept as their JSON
//! text for now, so the grid shows them without a decoder for each.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use tablepro_core::column::{ColumnType, ResultColumn};
use tablepro_core::dialect::SqlDialect;
use tablepro_core::value::Value;

/// The name before any `(...)` or ` with time zone`, lowered.
fn leading(type_name: &str) -> &str {
    let end = type_name.find(['(', ' ']).unwrap_or(type_name.len());
    &type_name[..end]
}

pub(crate) fn decode_cell(type_name: &str, json: &serde_json::Value) -> Value {
    if json.is_null() {
        return Value::Null;
    }
    match leading(type_name) {
        "boolean" => json.as_bool().map(Value::Bool).unwrap_or_else(|| text(json)),
        "tinyint" | "smallint" | "integer" | "bigint" => json.as_i64().map(Value::Int).unwrap_or_else(|| text(json)),
        "real" => json
            .as_f64()
            .map(|n| Value::Float32(n as f32))
            .unwrap_or_else(|| text(json)),
        "double" => json.as_f64().map(Value::Float64).unwrap_or_else(|| text(json)),
        "varbinary" => match json.as_str().map(|encoded| STANDARD.decode(encoded)) {
            Some(Ok(bytes)) => Value::Bytes(bytes),
            _ => text(json),
        },
        _ => text(json),
    }
}

/// A scalar string straight, anything structured as its JSON text.
fn text(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::String(text) => Value::Text(text.clone()),
        other => Value::Text(other.to_string()),
    }
}

/// A result column from the server's name and type, classified by the
/// dialect where it can and kept as text where it cannot.
pub(crate) fn result_column(dialect: &dyn SqlDialect, name: &str, type_name: &str) -> ResultColumn {
    let column_type = dialect
        .parse_type(type_name)
        .unwrap_or_else(|_| ColumnType::untyped_text(type_name));
    ResultColumn::new(name, column_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(text: &str) -> serde_json::Value {
        serde_json::from_str(text).expect("json")
    }

    #[test]
    fn scalars_decode_by_their_type() {
        assert_eq!(decode_cell("boolean", &json("true")), Value::Bool(true));
        assert_eq!(decode_cell("integer", &json("42")), Value::Int(42));
        assert_eq!(decode_cell("bigint", &json("42")), Value::Int(42));
        assert_eq!(decode_cell("double", &json("1.5")), Value::Float64(1.5));
        assert_eq!(
            decode_cell("varchar(10)", &json("\"hi\"")),
            Value::Text("hi".to_owned())
        );
        assert_eq!(decode_cell("integer", &serde_json::Value::Null), Value::Null);
    }

    #[test]
    fn varbinary_decodes_from_base64() {
        assert_eq!(
            decode_cell("varbinary", &json("\"aGk=\"")),
            Value::Bytes(b"hi".to_vec())
        );
    }

    #[test]
    fn a_structured_value_is_kept_as_its_json_text() {
        assert_eq!(
            decode_cell("array(integer)", &json("[1,2,3]")),
            Value::Text("[1,2,3]".to_owned())
        );
    }

    #[test]
    fn the_leading_name_drops_its_arguments() {
        assert_eq!(leading("decimal(10,2)"), "decimal");
        assert_eq!(leading("timestamp(3) with time zone"), "timestamp");
        assert_eq!(leading("varchar"), "varchar");
    }
}
