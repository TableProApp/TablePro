//! SurrealDB JSON values, both ways. Over the JSON RPC a record id is a
//! string (`table:id`), a datetime an ISO string and an object or array a
//! nested document. A nested value becomes a `Json` cell from the server's
//! own text, so its digits and key order survive an edit and an export
//! rather than passing through a reserialized `serde_json::Value`.

use serde_json::Value as Json;
use serde_json::value::RawValue;
use tablepro_core::export::value_to_text;
use tablepro_core::value::{JsonText, Value};

use crate::rpc::{lead, null_raw, to_raw};

/// A field of a decoded row, read from the value's own JSON text.
pub(crate) fn decode(json: &RawValue) -> Value {
    match lead(json) {
        None | Some(b'n') => Value::Null,
        Some(b't') => Value::Bool(true),
        Some(b'f') => Value::Bool(false),
        Some(b'"') => match serde_json::from_str::<String>(json.get()) {
            Ok(text) => Value::Text(text),
            Err(_) => nested_value(json),
        },
        Some(b'[' | b'{') => nested_value(json),
        Some(_) => number_value(json),
    }
}

/// A raw JSON number, kept an integer where it fits and read as a float
/// otherwise. A number nested in a `Json` cell keeps its full precision; a
/// bare float cell past f64 reads as the nearest f64, as before.
fn number_value(value: &RawValue) -> Value {
    let digits = value.get().trim();
    if let Ok(number) = digits.parse::<i64>() {
        Value::Int(number)
    } else if let Ok(number) = digits.parse::<u64>() {
        Value::UInt(number)
    } else if let Ok(number) = digits.parse::<f64>() {
        Value::Float64(number)
    } else {
        Value::Null
    }
}

/// A nested object or array as a `Json` cell, straight from the server's
/// text.
fn nested_value(value: &RawValue) -> Value {
    let text = value.get().trim();
    match JsonText::parse(text.to_owned()) {
        Ok(json) => Value::Json(json),
        Err(_) => Value::Null,
    }
}

/// A bound variable for a parameterized query. The server reads a number, a
/// string or a nested value as its own SurrealQL type; a `Json` cell binds
/// from its stored text, so an edited document goes back with its key order
/// and number precision intact. A value the JSON wire cannot carry goes as
/// its display text.
pub(crate) fn bind(value: &Value) -> Box<RawValue> {
    if let Value::Json(json) = value {
        return RawValue::from_string(json.as_str().to_owned()).unwrap_or_else(|_| null_raw());
    }
    let json = match value {
        Value::Null => Json::Null,
        Value::Bool(flag) => Json::Bool(*flag),
        Value::Int32(number) => Json::Number((*number).into()),
        Value::Int(number) => Json::Number((*number).into()),
        Value::UInt(number) => Json::Number((*number).into()),
        Value::Float32(number) => float_json(f64::from(*number)),
        Value::Float64(number) => float_json(*number),
        Value::Text(text) => Json::String(text.clone()),
        other => Json::String(value_to_text(other).unwrap_or_default()),
    };
    to_raw(&json)
}

fn float_json(number: f64) -> Json {
    serde_json::Number::from_f64(number)
        .map(Json::Number)
        .unwrap_or(Json::Null)
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_types,
        reason = "fixtures build documents with json!, each with one key, so key order is irrelevant to the assertions"
    )]

    use serde_json::json;

    use super::*;

    fn raw(value: Json) -> Box<RawValue> {
        to_raw(&value)
    }

    #[test]
    fn a_whole_number_decodes_as_an_integer_and_a_fraction_as_a_float() {
        assert_eq!(decode(&raw(json!(7))), Value::Int(7));
        assert_eq!(decode(&raw(json!(2.5))), Value::Float64(2.5));
        assert_eq!(decode(&raw(json!("person:ann"))), Value::Text("person:ann".to_owned()));
    }

    #[test]
    fn a_nested_value_decodes_as_json() {
        let Value::Json(json) = decode(&raw(json!({"tags": ["a", "b"]}))) else {
            panic!("not a JSON cell");
        };
        assert_eq!(json.as_str(), r#"{"tags":["a","b"]}"#);
    }

    #[test]
    fn a_nested_value_keeps_the_servers_digits_and_key_order() {
        // A wide integer past f64, a high-precision float, and keys that are
        // not alphabetical: all survive because the cell carries the server's
        // own text rather than a reserialized `serde_json::Value`.
        let text = r#"{"zebra":123456789012345678901234567890,"alpha":3.141592653589793238462643383279,"beef":2}"#;
        let cell = RawValue::from_string(text.to_owned()).expect("valid JSON");
        let Value::Json(json) = decode(&cell) else {
            panic!("not a JSON cell");
        };
        assert_eq!(json.as_str(), text);
    }

    #[test]
    fn a_json_cell_binds_back_as_its_document() {
        let text = r#"{"zebra":123456789012345678901234567890,"alpha":1}"#;
        let value = Value::Json(JsonText::parse(text.to_owned()).expect("JSON"));
        assert_eq!(bind(&value).get(), text);
        assert_eq!(bind(&Value::Int(3)).get(), "3");
    }
}
