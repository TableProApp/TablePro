use std::fmt::Write as _;

use oracledb::{JsonValue, Metadata};
use tablepro_core::Value;
use tablepro_core::value::{JsonText, UndecodableReason};

use super::{undecodable, vector};

pub(super) fn value(document: &JsonValue, metadata: &Metadata) -> Value {
    let mut text = String::new();
    write(document, &mut text);
    match JsonText::parse(text) {
        Ok(json) => Value::Json(json),
        Err(_) => undecodable(metadata, UndecodableReason::InvalidEncoding),
    }
}

fn write(value: &JsonValue, out: &mut String) {
    match value {
        JsonValue::JsonObject(members) => {
            // The binary form keeps no order of its own, so the same document always reads the same.
            let mut members: Vec<_> = members.iter().collect();
            members.sort_unstable_by_key(|(name, _)| name.as_str());
            out.push('{');
            for (index, (name, member)) in members.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                string(name, out);
                out.push(':');
                write(member, out);
            }
            out.push('}');
        }
        JsonValue::JsonArray(elements) => {
            out.push('[');
            for (index, element) in elements.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write(element, out);
            }
            out.push(']');
        }
        JsonValue::Boolean(flag) => out.push_str(if *flag { "true" } else { "false" }),
        JsonValue::Number(number) => {
            let _ = write!(out, "{number}");
        }
        JsonValue::BinaryDouble(real) => float(*real, real.to_string(), out),
        JsonValue::BinaryFloat(real) => float(f64::from(*real), real.to_string(), out),
        JsonValue::String(text) => string(text, out),
        JsonValue::Raw(bytes) | JsonValue::JsonId(bytes) => string(&tablepro_core::hex::encode_lower(bytes), out),
        JsonValue::Timestamp(stamp) => string(&stamp.to_string(), out),
        JsonValue::IntervalDS(interval) => string(&interval.to_string(), out),
        JsonValue::IntervalYM(interval) => string(&interval.to_string(), out),
        JsonValue::Vector(value) => out.push_str(&vector::text(value)),
        _ => out.push_str("null"),
    }
}

// JSON has no NaN and no infinity.
fn float(real: f64, text: String, out: &mut String) {
    match real.is_finite() {
        true => out.push_str(&text),
        false => string(&text, out),
    }
}

fn string(text: &str, out: &mut String) {
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if control < ' ' => {
                let _ = write!(out, "\\u{:04x}", u32::from(control));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    #[test]
    fn a_document_reads_the_same_every_time_and_stays_json() {
        let document = JsonValue::JsonObject(HashMap::from([
            ("b".to_owned(), JsonValue::BinaryDouble(f64::NAN)),
            ("a\"".to_owned(), JsonValue::String("x\n\u{1}".to_owned())),
            (
                "c".to_owned(),
                JsonValue::JsonArray(vec![
                    JsonValue::Boolean(true),
                    JsonValue::Number("1.10".parse().unwrap()),
                ]),
            ),
        ]));
        let mut text = String::new();

        write(&document, &mut text);

        assert_eq!(text, r#"{"a\"":"x\n\u0001","b":"NaN","c":[true,1.1]}"#);
        assert!(JsonText::parse(text).is_ok());
    }
}
