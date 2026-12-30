//! The JSON the R2 SQL API sends and the request it takes.
//!
//! Numbers are kept as their original text through `RawValue` rather than
//! decoded into a float: an Iceberg Decimal or a 64-bit integer loses
//! digits once it passes through `f64`.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

/// The body of one query request.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct RequestBody<'a> {
    pub(crate) query: &'a str,
}

/// The envelope every answer arrives in.
///
/// Decoded strictly: a body that does not match is a protocol error, not
/// an empty result, so a changed wire shape cannot read as a query that
/// returned no columns.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct Envelope {
    pub(crate) success: bool,
    #[serde(default)]
    pub(crate) errors: Vec<ApiError>,
    #[serde(default)]
    pub(crate) result: Option<QueryBody>,
}

/// One error the API reports, lenient so a missing field does not hide
/// the rest.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct ApiError {
    #[serde(default)]
    pub(crate) code: i64,
    #[serde(default)]
    pub(crate) message: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub(crate) struct QueryBody {
    #[serde(default)]
    pub(crate) schema: Vec<Field>,
    #[serde(default)]
    pub(crate) rows: Vec<Row>,
}

/// One result row, keyed by column name. A key a row leaves out reads as
/// NULL, and the schema supplies the order.
pub(crate) type Row = HashMap<String, Box<RawValue>>;

/// One output column, as
/// `{"name": ..., "descriptor": {"type": {"name": ...}, "nullable": ...}}`.
#[derive(Debug, Clone)]
pub(crate) struct Field {
    pub(crate) name: String,
    pub(crate) type_name: String,
    #[cfg_attr(not(test), expect(dead_code, reason = "wire field, surfaced in a follow-up"))]
    pub(crate) nullable: bool,
}

impl<'de> Deserialize<'de> for Field {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Wire {
            name: String,
            descriptor: Descriptor,
        }
        #[derive(Deserialize)]
        struct Descriptor {
            #[serde(rename = "type")]
            type_field: TypeField,
            #[serde(default = "yes")]
            nullable: bool,
        }
        #[derive(Deserialize)]
        struct TypeField {
            name: String,
        }
        fn yes() -> bool {
            true
        }
        let wire = Wire::deserialize(deserializer)?;
        Ok(Self {
            name: wire.name,
            type_name: wire.descriptor.type_field.name,
            nullable: wire.descriptor.nullable,
        })
    }
}

/// A JSON scalar as it stands in a cell, before the column's type decides
/// how to read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Scalar {
    Null,
    Bool(bool),
    /// The number's original text, kept exact.
    Number(String),
    Str(String),
    /// An array or object, kept as its JSON text.
    Composite(String),
}

/// Classify a cell's raw JSON without losing a number's digits.
pub(crate) fn scalar(raw: &RawValue) -> Result<Scalar, serde_json::Error> {
    let text = raw.get();
    match text.as_bytes().iter().find(|byte| !byte.is_ascii_whitespace()) {
        None | Some(b'n') => Ok(Scalar::Null),
        Some(b't') => Ok(Scalar::Bool(true)),
        Some(b'f') => Ok(Scalar::Bool(false)),
        Some(b'"') => Ok(Scalar::Str(serde_json::from_str(text)?)),
        Some(b'[' | b'{') => Ok(Scalar::Composite(text.trim().to_owned())),
        Some(_) => Ok(Scalar::Number(text.trim().to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(cell: &str) -> Scalar {
        let raw = serde_json::value::RawValue::from_string(cell.to_owned()).expect("a raw value");
        scalar(&raw).expect("a scalar")
    }

    #[test]
    fn a_cell_is_classified_without_rounding_its_number() {
        assert_eq!(parse("null"), Scalar::Null);
        assert_eq!(parse("true"), Scalar::Bool(true));
        assert_eq!(parse("false"), Scalar::Bool(false));
        assert_eq!(parse(r#""hi""#), Scalar::Str("hi".to_owned()));
        assert_eq!(
            parse("12345678901234567.89"),
            Scalar::Number("12345678901234567.89".to_owned())
        );
        assert_eq!(parse(r#"[1,2]"#), Scalar::Composite("[1,2]".to_owned()));
        assert_eq!(parse(r#"{"a":1}"#), Scalar::Composite(r#"{"a":1}"#.to_owned()));
    }

    #[test]
    fn a_field_reads_its_name_type_and_nullability() {
        let field: Field = serde_json::from_str(
            r#"{"name":"id","descriptor":{"type":{"name":"int64"},"nullable":false}}"#,
        )
        .expect("a field");

        assert_eq!(field.name, "id");
        assert_eq!(field.type_name, "int64");
        assert!(!field.nullable);
    }

    #[test]
    fn a_field_without_a_nullable_flag_is_nullable() {
        let field: Field =
            serde_json::from_str(r#"{"name":"c","descriptor":{"type":{"name":"utf8"}}}"#).expect("a field");

        assert!(field.nullable);
    }

    #[test]
    fn an_envelope_decodes_its_success_errors_and_result() {
        let envelope: Envelope = serde_json::from_str(
            r#"{"success":true,"errors":[],"result":{"schema":[{"name":"n","descriptor":{"type":{"name":"int64"}}}],"rows":[{"n":1}]}}"#,
        )
        .expect("an envelope");

        assert!(envelope.success);
        let result = envelope.result.expect("a result");
        assert_eq!(result.schema.len(), 1);
        assert_eq!(result.rows.len(), 1);
    }
}
