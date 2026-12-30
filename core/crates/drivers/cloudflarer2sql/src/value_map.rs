//! How an R2 SQL type name reads: the kind the grid classifies it as, the
//! name it shows, and how a cell's JSON becomes a `Value`.
//!
//! The grid is read-only here (`RowIdentity::Unordered`), so a cell keeps
//! the server's exact text rather than a decoded number whose precision
//! could differ from what Iceberg stored. Only a binary column, whose
//! value arrives Base64-encoded, is decoded.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use tablepro_core::column::{
    BoolStorage, ColumnKind, ColumnType, FloatWidth, IntegerKind, IntegerWidth, ReadForm, TemporalZone, TextLength,
    TimeRange,
};
use tablepro_core::value::Value;

use crate::wire::Scalar;

/// How a column's cells are read, decided once from the result schema's
/// type name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadKind {
    /// Base64 in the JSON string, decoded to bytes.
    Binary,
    Boolean,
    /// Everything else keeps the server's own text.
    Text,
}

struct Mapping {
    display: &'static str,
    kind: ColumnKind,
    read: ReadKind,
}

/// Iceberg and Arrow type names, as R2 SQL writes them in a result
/// schema, mapped to the SQL name the grid shows and the kind it
/// classifies.
fn mapping(type_name: &str) -> Option<Mapping> {
    let integer = |width| ColumnKind::Integer(IntegerKind { width, signed: true });
    let unsigned = |width| ColumnKind::Integer(IntegerKind { width, signed: false });
    let text = || ColumnKind::Text {
        length: TextLength::Unbounded,
    };
    let timestamp = |zone| ColumnKind::Timestamp {
        fractional_digits: None,
        zone,
    };
    let entry = |display, kind, read| Some(Mapping { display, kind, read });
    match type_name.trim().to_ascii_lowercase().as_str() {
        "int8" | "tinyint" => entry("TINYINT", integer(IntegerWidth::W8), ReadKind::Text),
        "int16" | "smallint" => entry("SMALLINT", integer(IntegerWidth::W16), ReadKind::Text),
        "int32" | "int" => entry("INT", integer(IntegerWidth::W32), ReadKind::Text),
        "int64" | "bigint" => entry("BIGINT", integer(IntegerWidth::W64), ReadKind::Text),
        "uint8" => entry("TINYINT UNSIGNED", unsigned(IntegerWidth::W8), ReadKind::Text),
        "uint16" => entry("SMALLINT UNSIGNED", unsigned(IntegerWidth::W16), ReadKind::Text),
        "uint32" => entry("INT UNSIGNED", unsigned(IntegerWidth::W32), ReadKind::Text),
        "uint64" => entry("BIGINT UNSIGNED", unsigned(IntegerWidth::W64), ReadKind::Text),
        "float16" | "float32" | "real" => entry("REAL", ColumnKind::Float(FloatWidth::F32), ReadKind::Text),
        "float64" | "double" => entry("DOUBLE", ColumnKind::Float(FloatWidth::F64), ReadKind::Text),
        "decimal" | "decimal128" | "decimal256" => entry(
            "DECIMAL",
            ColumnKind::Decimal {
                precision: None,
                scale: None,
            },
            ReadKind::Text,
        ),
        "bool" | "boolean" => entry(
            "BOOLEAN",
            ColumnKind::Bool(BoolStorage::Native),
            ReadKind::Boolean,
        ),
        "utf8" | "largeutf8" | "utf8view" | "string" | "text" => entry("TEXT", text(), ReadKind::Text),
        "bytes" | "binary" | "largebinary" | "binaryview" | "fixedsizebinary" => entry(
            "BINARY",
            ColumnKind::Bytes {
                length: TextLength::Unbounded,
            },
            ReadKind::Binary,
        ),
        "date" | "date32" | "date64" => entry("DATE", ColumnKind::Date, ReadKind::Text),
        "time" | "time32" | "time64" => entry(
            "TIME",
            ColumnKind::Time {
                fractional_digits: None,
                with_offset: false,
                range: TimeRange::TimeOfDay,
            },
            ReadKind::Text,
        ),
        "timestamp" => entry("TIMESTAMP", timestamp(TemporalZone::Naive), ReadKind::Text),
        "timestamptz" => entry("TIMESTAMPTZ", timestamp(TemporalZone::Offset), ReadKind::Text),
        "list" | "largelist" | "fixedsizelist" | "array" => entry(
            "ARRAY",
            ColumnKind::Array {
                element: Box::new(ColumnKind::Other),
            },
            ReadKind::Text,
        ),
        "struct" | "map" => entry("STRUCT", ColumnKind::Composite, ReadKind::Text),
        _ => None,
    }
}

/// The SQL name a column shows, from its R2 SQL type name.
#[cfg_attr(not(test), expect(dead_code, reason = "column type display wired in a follow-up"))]
pub(crate) fn display_name(type_name: &str) -> String {
    match mapping(type_name) {
        Some(mapping) => mapping.display.to_owned(),
        None => type_name.trim().to_ascii_uppercase(),
    }
}

/// How a column's cells are read.
pub(crate) fn read_kind(type_name: &str) -> ReadKind {
    mapping(type_name).map_or(ReadKind::Text, |mapping| mapping.read)
}

/// The result column type for a schema field. The value keeps the
/// server's text (`ReadForm::ServerText`), so nothing is rounded, while
/// the kind still lets the grid align and style the column.
pub(crate) fn column_type(type_name: &str) -> ColumnType {
    let Some(mapping) = mapping(type_name) else {
        return ColumnType::untyped_text(type_name.trim().to_ascii_uppercase());
    };
    let read_form = match mapping.read {
        ReadKind::Boolean => ReadForm::Native,
        ReadKind::Binary | ReadKind::Text => ReadForm::ServerText,
    };
    ColumnType {
        name: mapping.display.to_owned(),
        kind: mapping.kind,
        catalog: None,
        dynamic_storage: true,
        read_form,
    }
}

/// One cell's `Value`, read by the column's kind.
pub(crate) fn decode(scalar: Scalar, kind: ReadKind) -> Value {
    match scalar {
        Scalar::Null => Value::Null,
        Scalar::Bool(flag) => match kind {
            ReadKind::Boolean => Value::Bool(flag),
            _ => Value::Text(if flag { "true" } else { "false" }.to_owned()),
        },
        Scalar::Number(text) => Value::Text(text),
        Scalar::Composite(json) => Value::Text(json),
        Scalar::Str(text) => match kind {
            ReadKind::Binary => match STANDARD.decode(text.as_bytes()) {
                Ok(bytes) => Value::Bytes(bytes),
                Err(_) => Value::Text(text),
            },
            _ => Value::Text(text),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_names_map_to_the_grids_names_and_kinds() {
        assert_eq!(display_name("int64"), "BIGINT");
        assert_eq!(display_name("utf8"), "TEXT");
        assert_eq!(display_name("bytes"), "BINARY");
        assert_eq!(display_name("GEOMETRY"), "GEOMETRY");
        assert!(matches!(column_type("int32").kind, ColumnKind::Integer(_)));
        assert_eq!(read_kind("binary"), ReadKind::Binary);
        assert_eq!(read_kind("bool"), ReadKind::Boolean);
        assert_eq!(read_kind("timestamp"), ReadKind::Text);
    }

    #[test]
    fn a_number_keeps_its_exact_text() {
        assert_eq!(
            decode(Scalar::Number("12345678901234567.89".to_owned()), ReadKind::Text),
            Value::Text("12345678901234567.89".to_owned())
        );
    }

    #[test]
    fn a_binary_cell_decodes_its_base64() {
        assert_eq!(
            decode(Scalar::Str("AQID".to_owned()), ReadKind::Binary),
            Value::Bytes(vec![1, 2, 3])
        );
        assert_eq!(
            decode(Scalar::Str("not base64!".to_owned()), ReadKind::Binary),
            Value::Text("not base64!".to_owned()),
            "text that is not Base64 stays text"
        );
    }

    #[test]
    fn a_bool_is_native_in_a_boolean_column_and_text_elsewhere() {
        assert_eq!(decode(Scalar::Bool(true), ReadKind::Boolean), Value::Bool(true));
        assert_eq!(
            decode(Scalar::Bool(false), ReadKind::Text),
            Value::Text("false".to_owned())
        );
    }
}
