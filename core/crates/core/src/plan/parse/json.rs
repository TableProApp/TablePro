use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde_json::Value;

// Foundation's JSONSerialization, which the macOS app read plans with, nests 512 deep. serde_json stops at 128, which the
// plan of a join of 64 tables passes.
const MAX_DEPTH: usize = 512;

/// A JSON object. `BTreeMap`, not `serde_json::Map`, which the core disallows for
/// its key order; a plan's property order does not matter.
pub(super) type Object = BTreeMap<String, Value>;

/// Read a JSON object from a value, or None when it is not an object.
pub(super) fn object(value: &Value) -> Option<Object> {
    serde_json::from_value(value.clone()).ok()
}

// A plan's JSON, at most MAX_DEPTH deep. The depth is counted before parsing, so a deeper text fails rather than
// overflows the stack; `parse` gives the parse a stack that holds MAX_DEPTH.
pub(super) fn read<T: DeserializeOwned>(text: &str) -> Option<T> {
    if nesting_depth(text) > MAX_DEPTH {
        return None;
    }
    let mut deserializer = serde_json::Deserializer::from_str(text);
    deserializer.disable_recursion_limit();
    let value = T::deserialize(&mut deserializer).ok()?;
    deserializer.end().ok()?;
    Some(value)
}

fn nesting_depth(text: &str) -> usize {
    let (mut depth, mut deepest) = (0usize, 0usize);
    let (mut in_string, mut escaped) = (false, false);
    for byte in text.bytes() {
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}

pub(super) fn str_field(dict: &Object, key: &str) -> Option<String> {
    dict.get(key).and_then(Value::as_str).map(str::to_string)
}

// A count: an integer, or a number with no fraction, as PostgreSQL 18 writes `"Actual Rows": 1.00`. A fraction, such
// as a per-loop average, reads as none, as it did in the macOS app's parser.
pub(super) fn whole_number(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| {
        let number = value.as_f64()?;
        (number.fract() == 0.0 && number.abs() < i64::MAX as f64).then_some(number as i64)
    })
}

/// A number, or a number written as a string (MySQL quotes some costs).
pub(super) fn loose_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

pub(super) fn value_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => "null".to_string(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bracket_inside_a_string_does_not_nest() {
        assert_eq!(nesting_depth(r#"[{"a": "[[{\"[", "b": [1]}]"#), 3);
        assert_eq!(read::<Vec<Object>>(r#"[{"a": "[[["}]"#).map(|rows| rows.len()), Some(1));
    }

    #[test]
    fn json_reads_512_deep_and_no_deeper() {
        let nested = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));

        assert!(read::<Value>(&nested(MAX_DEPTH)).is_some());
        assert!(read::<Value>(&nested(MAX_DEPTH + 1)).is_none());
    }
}
