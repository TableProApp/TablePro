//! Values as D1 carries them in JSON. D1 is JSON over HTTP, so a value
//! travels as one of JSON's own kinds: a number for an integer or a real,
//! a string for text, an array of byte numbers for a blob. JSON has no
//! way to tell an integer-valued real from an integer, nor to keep an
//! integer past 2^53 (see docs/drivers/cloudflared1.md).

use serde_json::{Number, Value as Json};
use tablepro_core::DriverError;
use tablepro_core::export::value_to_text;
use tablepro_core::statement::Statement;
use tablepro_core::value::{UndecodableReason, UndecodedValue, Value};
use tablepro_sqlite_dialect::{CatalogParam, D1_LARGE_INTEGER_PREFIX};

/// A statement's bound parameters, in the order of its `?` placeholders.
pub(crate) fn encode_params(statement: &Statement) -> Result<Vec<Json>, DriverError> {
    statement
        .params()
        .iter()
        .map(|param| encode_param(param.value()))
        .collect()
}

/// A bound parameter, as D1 reads it for a `?` placeholder.
pub(crate) fn encode_param(value: &Value) -> Result<Json, DriverError> {
    Ok(match value {
        Value::Null => Json::Null,
        Value::Bool(flag) => Json::from(i64::from(*flag)),
        Value::Int32(value) => Json::from(i64::from(*value)),
        Value::Int(value) => integer(*value),
        // SQLite has no unsigned integer. Past i64 the digits go as text,
        // which keeps them exact where a JSON number would round.
        Value::UInt(value) => i64::try_from(*value).map_or_else(|_| Json::from(value.to_string()), integer),
        Value::WideInt(value) => match value.to_i128().and_then(|wide| i64::try_from(wide).ok()) {
            Some(value) => integer(value),
            None => Json::from(value.to_string()),
        },
        Value::Float32(value) => float(f64::from(*value))?,
        Value::Float64(value) => float(*value)?,
        Value::Bytes(bytes) => Json::Array(bytes.iter().map(|byte| Json::from(*byte)).collect()),
        Value::Undecodable(_) | Value::Array(_) => {
            return Err(DriverError::Protocol(format!(
                "a {} value cannot be sent as a D1 parameter",
                value.variant_name()
            )));
        }
        other => value_to_text(other).map_or(Json::Null, Json::from),
    })
}

pub(crate) fn catalog_param(param: CatalogParam) -> Json {
    match param {
        CatalogParam::Text(value) => Json::from(value),
        CatalogParam::Integer(value) => integer(value),
        CatalogParam::Null => Json::Null,
    }
}

/// D1 rounds a JSON number past 2^53, so a larger integer goes as its
/// digits. The dialect's placeholder casts either back to an integer.
fn integer(value: i64) -> Json {
    match value.unsigned_abs() <= MAX_EXACT {
        true => Json::from(value),
        false => Json::from(value.to_string()),
    }
}

/// The integers a double holds without rounding.
const MAX_EXACT: u64 = (1 << 53) - 1;

/// What a whole number past 2^53 in an answer can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LargeNumber {
    /// A real: the app's own read asked for a large integer in this column
    /// as marked text (`SqliteDialect::projection`).
    Marked,
    /// A real, in a column of such a read that can hold no large integer.
    Real,
    /// A real, or an integer D1 rounded. Nothing tells them apart.
    Unmarked,
}

/// A cell as D1 returned it. What D1 could not represent stays unreadable
/// rather than reading as another value.
pub(crate) fn decode(cell: Json, large: LargeNumber) -> Value {
    match cell {
        Json::Null => Value::Null,
        // SQLite returns 0 or 1 for a boolean, so a JSON bool is rare, but
        // keep it rather than guess an integer.
        Json::Bool(flag) => Value::Bool(flag),
        Json::Number(number) => decode_number(&number, large),
        Json::String(text) => match marked_integer(&text, large) {
            Some(value) => Value::Int(value),
            None => Value::Text(text),
        },
        Json::Array(items) => decode_blob(items),
        Json::Object(_) => undecodable("JSON", UndecodableReason::UnsupportedType),
    }
}

fn marked_integer(text: &str, large: LargeNumber) -> Option<i64> {
    match large {
        LargeNumber::Marked => {
            let digits = text.strip_prefix(D1_LARGE_INTEGER_PREFIX)?;
            let value: i64 = digits.parse().ok()?;
            // D1 marks nothing else, so any other text was stored like this.
            (value.unsigned_abs() > MAX_EXACT && value.to_string() == digits).then_some(value)
        }
        LargeNumber::Real | LargeNumber::Unmarked => None,
    }
}

fn decode_number(number: &Number, large: LargeNumber) -> Value {
    if let Some(value) = number.as_i64()
        && value.unsigned_abs() <= MAX_EXACT
    {
        return Value::Int(value);
    }
    // `is_f64` is false for a number written without a point or an exponent.
    match number.as_f64() {
        Some(value) if number.is_f64() || large != LargeNumber::Unmarked => Value::Float64(value),
        _ => undecodable("INTEGER", UndecodableReason::OutOfRange),
    }
}

/// A blob arrives as an array of byte numbers.
fn decode_blob(items: Vec<Json>) -> Value {
    let mut bytes = Vec::with_capacity(items.len());
    for item in items {
        match item.as_u64().and_then(|value| u8::try_from(value).ok()) {
            Some(byte) => bytes.push(byte),
            None => return undecodable("BLOB", UndecodableReason::InvalidEncoding),
        }
    }
    Value::Bytes(bytes)
}

/// JSON has no infinity, and the server would store the null it reads in
/// its place. A NaN is NULL to SQLite too.
fn float(value: f64) -> Result<Json, DriverError> {
    if value.is_infinite() {
        return Err(DriverError::Protocol(
            "the D1 API cannot carry an infinite number".to_owned(),
        ));
    }
    Ok(Number::from_f64(value).map_or(Json::Null, Json::Number))
}

fn undecodable(type_name: &str, reason: UndecodableReason) -> Value {
    Value::Undecodable(Box::new(UndecodedValue {
        type_name: type_name.to_owned(),
        reason,
    }))
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::disallowed_types,
        reason = "the test decodes an object built with json!; key order is irrelevant to the assertion"
    )]

    use super::*;

    #[test]
    fn a_value_goes_as_the_json_that_keeps_it() {
        assert_eq!(encode_param(&Value::Bool(true)).unwrap(), Json::from(1));
        assert_eq!(encode_param(&Value::Int(-7)).unwrap(), Json::from(-7));
        assert_eq!(
            encode_param(&Value::UInt(u64::MAX)).unwrap(),
            Json::from("18446744073709551615")
        );
        assert_eq!(encode_param(&Value::Float64(1.5)).unwrap(), Json::from(1.5));
        assert_eq!(
            encode_param(&Value::Bytes(vec![0, 255])).unwrap(),
            Json::Array(vec![Json::from(0), Json::from(255)])
        );
    }

    #[test]
    fn an_infinity_is_refused_and_a_nan_is_null() {
        assert!(encode_param(&Value::Float64(f64::INFINITY)).is_err());
        assert_eq!(encode_param(&Value::Float64(f64::NAN)).unwrap(), Json::Null);
    }

    #[test]
    fn a_cell_reads_back_as_its_json_kind() {
        let decode = |cell| decode(cell, LargeNumber::Unmarked);

        assert_eq!(decode(Json::Null), Value::Null);
        assert_eq!(decode(Json::from(42)), Value::Int(42));
        assert_eq!(decode(Json::from(0.5)), Value::Float64(0.5));
        assert_eq!(decode(Json::from("text")), Value::Text("text".to_owned()));
        assert_eq!(
            decode(Json::Array(vec![Json::from(0), Json::from(255)])),
            Value::Bytes(vec![0, 255])
        );
        assert_eq!(decode(Json::Array(Vec::new())), Value::Bytes(Vec::new()));
    }

    #[test]
    fn a_large_integer_goes_as_its_digits() {
        assert_eq!(
            encode_param(&Value::Int(9_007_199_254_740_991)).unwrap(),
            Json::from(9_007_199_254_740_991_i64)
        );
        assert_eq!(
            encode_param(&Value::Int(9_007_199_254_740_993)).unwrap(),
            Json::from("9007199254740993")
        );
        assert_eq!(
            encode_param(&Value::Int(i64::MIN)).unwrap(),
            Json::from("-9223372036854775808")
        );
    }

    /// D1 sends 9007199254740993 as 9007199254740992 and i64::MAX as
    /// 9223372036854776000.
    #[test]
    fn a_number_d1_may_have_rounded_is_never_read_as_an_integer() {
        for text in ["9007199254740992", "-9007199254740992", "9223372036854776000"] {
            let cell: Json = serde_json::from_str(text).unwrap();
            assert!(
                matches!(decode(cell.clone(), LargeNumber::Unmarked), Value::Undecodable(_)),
                "{text}"
            );
            assert!(matches!(decode(cell, LargeNumber::Marked), Value::Float64(_)), "{text}");
        }
        let marked = Json::from("tablepro:int64:-9223372036854775808");
        assert_eq!(decode(marked.clone(), LargeNumber::Marked), Value::Int(i64::MIN));
        assert!(matches!(decode(marked, LargeNumber::Unmarked), Value::Text(_)));
        let exact = decode(Json::from(9_007_199_254_740_991_i64), LargeNumber::Unmarked);
        assert_eq!(exact, Value::Int(9_007_199_254_740_991));
        let real: Json = serde_json::from_str("1e+300").unwrap();
        assert_eq!(decode(real, LargeNumber::Unmarked), Value::Float64(1e300));
    }

    #[test]
    fn stored_text_that_looks_marked_stays_text() {
        for text in [
            "tablepro:int64:5",
            "tablepro:int64:-9007199254740991",
            "tablepro:int64:+9007199254740993",
            "tablepro:int64:x",
        ] {
            assert_eq!(
                decode(Json::from(text), LargeNumber::Marked),
                Value::Text(text.to_owned())
            );
        }
        let text = "tablepro:int64:9007199254740993";
        assert_eq!(
            decode(Json::from(text), LargeNumber::Marked),
            Value::Int(9_007_199_254_740_993)
        );
        assert_eq!(
            decode(Json::from(text), LargeNumber::Real),
            Value::Text(text.to_owned())
        );
    }

    #[test]
    fn a_json_shape_d1_should_not_send_is_undecodable() {
        assert!(matches!(
            decode(Json::Array(vec![Json::from(300)]), LargeNumber::Unmarked),
            Value::Undecodable(_)
        ));
        assert!(matches!(
            decode(serde_json::json!({"a": 1}), LargeNumber::Unmarked),
            Value::Undecodable(_)
        ));
    }
}
