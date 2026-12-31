//! SurrealDB JSON values, both ways. Over the JSON RPC a record id is a
//! string (`table:id`), a datetime an ISO string and an object or array a
//! nested document. A nested value becomes a `Json` cell, so its shape
//! survives an edit and an export.

use serde_json::{Number, Value as Json};
use tablepro_core::export::value_to_text;
use tablepro_core::value::{JsonText, Value};

/// A field of a decoded row.
pub(crate) fn decode(json: Json) -> Value {
    match json {
        Json::Null => Value::Null,
        Json::Bool(flag) => Value::Bool(flag),
        Json::Number(number) => number_value(&number),
        Json::String(text) => Value::Text(text),
        nested @ (Json::Array(_) | Json::Object(_)) => nested_value(&nested),
    }
}

fn nested_value(json: &Json) -> Value {
    let text = serde_json::to_string(json).unwrap_or_default();
    match JsonText::parse(text) {
        Ok(json) => Value::Json(json),
        Err(_) => Value::Null,
    }
}

/// A bound variable for a parameterized query. The server reads a number,
/// a string or a nested value as its own SurrealQL type; a value the JSON
/// wire cannot carry goes as its display text.
pub(crate) fn bind(value: &Value) -> Json {
    match value {
        Value::Null => Json::Null,
        Value::Bool(flag) => Json::Bool(*flag),
        Value::Int32(number) => Json::Number((*number).into()),
        Value::Int(number) => Json::Number((*number).into()),
        Value::UInt(number) => Json::Number((*number).into()),
        Value::Float32(number) => float_json(f64::from(*number)),
        Value::Float64(number) => float_json(*number),
        Value::Text(text) => Json::String(text.clone()),
        Value::Json(json) => serde_json::from_str(json.as_str()).unwrap_or(Json::Null),
        other => Json::String(value_to_text(other).unwrap_or_default()),
    }
}

fn number_value(number: &Number) -> Value {
    if let Some(int) = number.as_i64() {
        return Value::Int(int);
    }
    if let Some(uint) = number.as_u64() {
        return Value::UInt(uint);
    }
    Value::Float64(number.as_f64().unwrap_or_default())
}

fn float_json(number: f64) -> Json {
    Number::from_f64(number).map(Json::Number).unwrap_or(Json::Null)
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_types,
        reason = "fixtures build documents with json!, each with one key, so key order is irrelevant to the assertions"
    )]

    use serde_json::json;

    use super::*;

    #[test]
    fn a_whole_number_decodes_as_an_integer_and_a_fraction_as_a_float() {
        assert_eq!(decode(json!(7)), Value::Int(7));
        assert_eq!(decode(json!(2.5)), Value::Float64(2.5));
        assert_eq!(decode(json!("person:ann")), Value::Text("person:ann".to_owned()));
    }

    #[test]
    fn a_nested_value_decodes_as_json() {
        let Value::Json(json) = decode(json!({"tags": ["a", "b"]})) else {
            panic!("not a JSON cell");
        };
        assert_eq!(json.as_str(), r#"{"tags":["a","b"]}"#);
    }

    #[test]
    fn a_json_cell_binds_back_as_its_document() {
        let value = Value::Json(JsonText::parse(r#"{"a":1}"#.to_owned()).expect("JSON"));
        assert_eq!(bind(&value), json!({"a": 1}));
        assert_eq!(bind(&Value::Int(3)), json!(3));
    }
}
