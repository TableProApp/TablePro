//! Cells as the REST API sends them: every value is JSON text, read by
//! the logical type the result-set metadata named for its column.

use tablepro_core::value::Value;

use crate::rest::RowType;

/// Decode one cell. What a value cannot be read as stays text, so a
/// wide decimal or an unusual type reads exactly rather than as another
/// value.
pub(crate) fn decode(cell: Option<String>, column: &RowType) -> Value {
    let Some(text) = cell else {
        return Value::Null;
    };
    match column.kind.as_str() {
        // FIXED is Snowflake's exact numeric. Scale 0 that fits an i64 is
        // an integer; anything wider or scaled keeps its exact text.
        "fixed" if column.scale == Some(0) => text.parse().map_or(Value::Text(text), Value::Int),
        "real" | "float" | "double" | "double precision" => text.parse().map_or(Value::Text(text), Value::Float64),
        "boolean" => match text.as_str() {
            "true" | "1" => Value::Bool(true),
            "false" | "0" => Value::Bool(false),
            _ => Value::Text(text),
        },
        "binary" => tablepro_core::hex::decode(&text).map_or(Value::Text(text), Value::Bytes),
        _ => Value::Text(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(kind: &str, scale: Option<i64>) -> RowType {
        RowType {
            name: "c".to_owned(),
            kind: kind.to_owned(),
            scale,
        }
    }

    #[test]
    fn a_cell_reads_as_the_logical_type() {
        assert_eq!(decode(None, &column("text", None)), Value::Null);
        assert_eq!(decode(Some("7".to_owned()), &column("fixed", Some(0))), Value::Int(7));
        assert_eq!(
            decode(Some("1.5".to_owned()), &column("real", None)),
            Value::Float64(1.5)
        );
        assert_eq!(
            decode(Some("true".to_owned()), &column("boolean", None)),
            Value::Bool(true)
        );
        assert_eq!(
            decode(Some("00ff".to_owned()), &column("binary", None)),
            Value::Bytes(vec![0, 255])
        );
        assert_eq!(
            decode(Some("hi".to_owned()), &column("text", None)),
            Value::Text("hi".to_owned())
        );
    }

    #[test]
    fn a_scaled_or_wide_number_keeps_its_exact_text() {
        assert_eq!(
            decode(Some("1.25".to_owned()), &column("fixed", Some(2))),
            Value::Text("1.25".to_owned())
        );
        assert_eq!(
            decode(Some("99999999999999999999".to_owned()), &column("fixed", Some(0))),
            Value::Text("99999999999999999999".to_owned())
        );
    }
}
