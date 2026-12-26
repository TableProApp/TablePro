//! Values as Hrana sends them: one of SQLite's five storage classes, by
//! name.

use std::borrow::Cow;

use base64::Engine as _;
use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use serde::Deserialize;
use serde_json::value::RawValue;
use tablepro_core::value::{UndecodableReason, UndecodedValue, Value};

/// The server writes no padding, and the protocol allows it.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

#[derive(Debug, Deserialize)]
pub(crate) struct WireValue<'a> {
    #[serde(rename = "type")]
    kind: &'a str,
    // A string for an integer and a text, a number for a float.
    #[serde(borrow)]
    value: Option<&'a RawValue>,
    #[serde(borrow)]
    base64: Option<Cow<'a, str>>,
}

impl WireValue<'_> {
    /// The value as it is stored. What the server could not write down
    /// stays unreadable rather than reading as another value.
    pub(crate) fn decode(self) -> Value {
        let raw = self.value.map(RawValue::get);
        match self.kind {
            "null" => Value::Null,
            "integer" => raw
                .and_then(|raw| raw.trim_matches('"').parse().ok())
                .map_or_else(|| undecodable("INTEGER", UndecodableReason::OutOfRange), Value::Int),
            // An infinity has no JSON number, so the server sends null.
            "float" => raw
                .and_then(|raw| raw.parse().ok())
                .map_or_else(|| undecodable("REAL", UndecodableReason::OutOfRange), Value::Float64),
            "text" => raw
                .and_then(|raw| serde_json::from_str(raw).ok())
                .map_or_else(|| undecodable("TEXT", UndecodableReason::InvalidEncoding), Value::Text),
            "blob" => self
                .base64
                .and_then(|text| BASE64.decode(text.as_bytes()).ok())
                .map_or_else(|| undecodable("BLOB", UndecodableReason::InvalidEncoding), Value::Bytes),
            other => undecodable(other, UndecodableReason::UnsupportedType),
        }
    }
}

pub(crate) fn encode_blob(bytes: &[u8]) -> String {
    BASE64.encode(bytes)
}

fn undecodable(type_name: &str, reason: UndecodableReason) -> Value {
    Value::Undecodable(Box::new(UndecodedValue {
        type_name: type_name.to_owned(),
        reason,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(json: &str) -> Value {
        serde_json::from_str::<WireValue>(json).unwrap().decode()
    }

    #[test]
    fn every_storage_class_reads_exactly() {
        assert_eq!(decode(r#"{"type":"null"}"#), Value::Null);
        assert_eq!(
            decode(r#"{"type":"integer","value":"-9223372036854775808"}"#),
            Value::Int(i64::MIN)
        );
        assert_eq!(decode(r#"{"type":"float","value":0.1}"#), Value::Float64(0.1));
        assert_eq!(
            decode(r#"{"type":"text","value":"a\u0000 \"é\""}"#),
            Value::Text("a\0 \"é\"".to_owned())
        );
        assert_eq!(decode(r#"{"type":"blob","base64":"AP8"}"#), Value::Bytes(vec![0, 255]));
        assert_eq!(decode(r#"{"type":"blob","base64":"AP8="}"#), Value::Bytes(vec![0, 255]));
    }

    #[test]
    fn what_the_server_could_not_write_is_not_null() {
        for json in [
            r#"{"type":"float","value":null}"#,
            r#"{"type":"integer","value":"9223372036854775808"}"#,
            r#"{"type":"blob","base64":"!"}"#,
            r#"{"type":"vector","value":"1"}"#,
        ] {
            assert!(matches!(decode(json), Value::Undecodable(_)), "{json}");
        }
    }
}
