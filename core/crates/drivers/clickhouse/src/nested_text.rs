//! A Map, Tuple or geo value, turned from the JSON the server printed
//! into the text the server parses.
//!
//! `JSONExtract` reads that JSON back with less than it holds: a Decimal
//! goes through a Float64, a 128-bit integer reads as 0, and a Map takes
//! no key but a String.

use std::fmt;

use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::value::RawValue;

use crate::cell_seed::CellPlan;
use crate::clickhouse_type::ClickHouseType;
use crate::dialect::quoted;

/// Deeper than any column nests, and few enough calls for the stack of a
/// runtime worker.
const MAX_DEPTH: usize = 64;

/// The text form of `json`, a value of the type `type_text`, or None when
/// the JSON does not say what the value was: the member a Variant or a
/// Dynamic held, or a NaN the server wrote as null.
pub(crate) fn server_text(type_text: &str, json: &str) -> Option<String> {
    let mut text = String::new();
    write_value(type_text, serde_json::from_str(json).ok()?, false, 0, &mut text)?;
    Some(text)
}

// `text` of a type that holds nothing but floats, as JSON. Only then does JSONExtract read all that it holds.
pub(crate) fn float_json(type_text: &str, text: &str) -> Option<String> {
    let is_float = |name: &str| {
        matches!(
            name,
            "Float32" | "Float64" | "Point" | "Ring" | "LineString" | "MultiLineString" | "Polygon" | "MultiPolygon"
        )
    };
    // An element of a tuple is its type, or its name and its type.
    let mut names = type_text
        .split(['(', ')', ','])
        .filter_map(|part| part.split_whitespace().last());
    let holds_only_floats = !type_text.contains('`')
        && names.clone().any(is_float)
        && names.all(|name| is_float(name) || matches!(name, "Nullable" | "LowCardinality" | "Array" | "Tuple"));
    if !holds_only_floats {
        return None;
    }
    let mut json = String::new();
    for part in text.split_inclusive(['(', ')', '[', ']', ',']) {
        let (word, bracket) = match part.char_indices().last() {
            Some((at, last)) if "()[],".contains(last) => (&part[..at], Some(last)),
            _ => (part, None),
        };
        match word {
            "NULL" => json.push_str("null"),
            "nan" | "inf" | "-inf" => json.extend(["\"", word, "\""]),
            _ => json.push_str(word),
        }
        // A whole number past a UInt64 makes JSONExtract answer nothing.
        if !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit() || byte == b'-') {
            json.push_str(".0");
        }
        json.extend(bracket.map(|bracket| match bracket {
            '(' => '[',
            ')' => ']',
            other => other,
        }));
    }
    Some(json)
}

fn write_value(type_text: &str, json: &RawValue, nullable: bool, depth: usize, out: &mut String) -> Option<()> {
    if depth > MAX_DEPTH {
        return None;
    }
    let type_text = type_text.trim();
    let (name, arguments) = split_name(type_text);
    match name {
        "Nullable" => return write_value(arguments, json, true, depth + 1, out),
        "LowCardinality" => return write_value(arguments, json, nullable, depth + 1, out),
        "SimpleAggregateFunction" => {
            return write_value(split_arguments(arguments).last()?, json, nullable, depth + 1, out);
        }
        _ => {}
    }
    if json.get() == "null" {
        out.push_str("NULL");
        return nullable.then_some(());
    }
    match name {
        "Array" => write_array(arguments, json, depth, out),
        "Nested" => write_array(&format!("Tuple({arguments})"), json, depth, out),
        "Ring" | "LineString" => write_array("Point", json, depth, out),
        "Polygon" | "MultiLineString" => write_array("Ring", json, depth, out),
        "MultiPolygon" => write_array("Polygon", json, depth, out),
        "Point" => write_tuple(&["Float64", "Float64"], json, depth, out),
        "Tuple" => {
            let fields: Vec<&str> = split_arguments(arguments).into_iter().map(field_type).collect();
            write_tuple(&fields, json, depth, out)
        }
        "Map" => write_map(arguments, json, depth, out),
        _ if json.get().starts_with('"') => {
            write_scalar(type_text, &serde_json::from_str::<String>(json.get()).ok()?, out)
        }
        _ => write_scalar(type_text, json.get(), out),
    }
}

fn write_array(element: &str, json: &RawValue, depth: usize, out: &mut String) -> Option<()> {
    let values: Vec<&RawValue> = serde_json::from_str(json.get()).ok()?;
    out.push('[');
    for (index, value) in values.into_iter().enumerate() {
        separate(index, out);
        write_value(element, value, false, depth + 1, out)?;
    }
    out.push(']');
    Some(())
}

/// A named tuple is written as an object, in the order of its fields.
fn write_tuple(fields: &[&str], json: &RawValue, depth: usize, out: &mut String) -> Option<()> {
    let values: Vec<&RawValue> = if json.get().starts_with('{') {
        let Entries(entries) = serde_json::from_str(json.get()).ok()?;
        entries.into_iter().map(|(_, value)| value).collect()
    } else {
        serde_json::from_str(json.get()).ok()?
    };
    if values.len() != fields.len() {
        return None;
    }
    out.push('(');
    for (index, (field, value)) in fields.iter().zip(values).enumerate() {
        separate(index, out);
        write_value(field, value, false, depth + 1, out)?;
    }
    out.push(')');
    Some(())
}

fn write_map(arguments: &str, json: &RawValue, depth: usize, out: &mut String) -> Option<()> {
    let arguments = split_arguments(arguments);
    let [key_type, value_type] = arguments.as_slice() else {
        return None;
    };
    let Entries(entries) = serde_json::from_str(json.get()).ok()?;
    out.push('{');
    for (index, (key, value)) in entries.into_iter().enumerate() {
        separate(index, out);
        write_scalar(key_type, &key, out)?;
        out.push(':');
        write_value(value_type, value, false, depth + 1, out)?;
    }
    out.push('}');
    Some(())
}

fn separate(index: usize, out: &mut String) {
    if index > 0 {
        out.push(',');
    }
}

fn write_scalar(type_text: &str, text: &str, out: &mut String) -> Option<()> {
    match ClickHouseType::parse(type_text).plan {
        CellPlan::Integer | CellPlan::Float32 | CellPlan::Float64 | CellPlan::Decimal { .. } | CellPlan::Bool => {
            out.push_str(text);
        }
        CellPlan::Text
        | CellPlan::Date
        | CellPlan::DateTime
        | CellPlan::Time
        | CellPlan::Uuid
        | CellPlan::ServerText { .. } => out.push_str(&quoted(text)),
        CellPlan::Nullable(_) | CellPlan::Array(_) | CellPlan::Raw { .. } => return None,
    }
    Some(())
}

/// `Map(String, UInt8)` as `Map` and `String, UInt8`.
fn split_name(type_text: &str) -> (&str, &str) {
    type_text
        .strip_suffix(')')
        .and_then(|text| text.split_once('('))
        .unwrap_or((type_text, ""))
}

/// The arguments of a type, split at the commas outside any parentheses
/// and quotes.
fn split_arguments(text: &str) -> Vec<&str> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let mut parts = Vec::new();
    let (mut start, mut depth, mut quote, mut escaped) = (0, 0_usize, None, false);
    for (index, character) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (quote, character) {
            (Some(_), '\\') => escaped = true,
            (Some(open), _) if open == character => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '`') => quote = Some(character),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, ',') if depth == 0 => {
                parts.push(text[start..index].trim());
                start = index + 1;
            }
            (None, _) => {}
        }
    }
    parts.push(text[start..].trim());
    parts
}

/// The type of a tuple's field, without the name a named tuple gives it.
fn field_type(field: &str) -> &str {
    if let Some(name) = field.strip_prefix('`') {
        let mut escaped = false;
        let end = name.find(|character: char| {
            let closes = character == '`' && !escaped;
            escaped = character == '\\' && !escaped;
            closes
        });
        return end.map_or(field, |end| name[end + 1..].trim_start());
    }
    match field.find(|character: char| character == '(' || character.is_whitespace()) {
        Some(index) if !field[index..].starts_with('(') => field[index..].trim_start(),
        _ => field,
    }
}

/// An object's entries in the order the server wrote them, a key it wrote
/// twice included.
struct Entries<'a>(Vec<(String, &'a RawValue)>);

impl<'de> Deserialize<'de> for Entries<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct EntriesVisitor;

        impl<'de> Visitor<'de> for EntriesVisitor {
            type Value = Entries<'de>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    entries.push(entry);
                }
                Ok(Entries(entries))
            }
        }

        deserializer.deserialize_map(EntriesVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(type_text: &str, json: &str) -> Option<String> {
        server_text(type_text, json)
    }

    #[test]
    fn numbers_keep_every_digit_whether_the_server_quoted_them_or_not() {
        for (type_text, json, expected) in [
            (
                "Map(String, Decimal(18, 6))",
                r#"{"a":123456789012.123456}"#,
                "{'a':123456789012.123456}",
            ),
            (
                "Tuple(Decimal(38, 18), Int128)",
                r#"[12345678901234567.123456789012345678,"170141183460469231731687303715884105727"]"#,
                "(12345678901234567.123456789012345678,170141183460469231731687303715884105727)",
            ),
            (
                "Tuple(Float64, Bool, Nullable(Int8))",
                r#"["nan",true,null]"#,
                "(nan,true,NULL)",
            ),
        ] {
            assert_eq!(text(type_text, json).as_deref(), Some(expected), "{type_text}");
        }
    }

    #[test]
    fn a_value_of_nothing_but_floats_has_a_json_form() {
        for (type_text, text, expected) in [
            ("Point", "(1.66,2)", Some("[1.66,2.0]")),
            (
                "Polygon",
                "[[(1.5,-2),(3e40,4)],[]]",
                Some("[[[1.5,-2.0],[3e40,4.0]],[]]"),
            ),
            (
                "Tuple(lat Float64, low LowCardinality(Nullable(Float32)))",
                "(nan,NULL)",
                Some("[\"nan\",null]"),
            ),
            ("Tuple(Float64, Decimal(10, 2))", "(1.5,2)", None),
            ("Tuple(`Float64` String)", "('1.5')", None),
            ("Map(String, Float64)", "{'a':1.5}", None),
            ("Tuple()", "()", None),
        ] {
            assert_eq!(float_json(type_text, text).as_deref(), expected, "{type_text}");
        }
    }

    #[test]
    fn a_map_key_is_written_by_its_type() {
        for (type_text, json, expected) in [
            ("Map(UInt64, String)", r#"{"1":"x","1":"y"}"#, "{1:'x',1:'y'}"),
            ("Map(Date, UInt8)", r#"{"2020-01-01":1}"#, "{'2020-01-01':1}"),
            ("Map(LowCardinality(String), UInt8)", r#"{"it's":1}"#, r"{'it\'s':1}"),
            ("Map(Enum8('a, (b' = 1), UInt8)", r#"{"a, (b":1}"#, "{'a, (b':1}"),
            (
                "Map(String, Map(UInt8, Array(UInt8)))",
                r#"{"a":{"1":[2,3]},"b":{}}"#,
                "{'a':{1:[2,3]},'b':{}}",
            ),
        ] {
            assert_eq!(text(type_text, json).as_deref(), Some(expected), "{type_text}");
        }
    }

    #[test]
    fn a_tuple_is_written_by_position_named_or_not() {
        for (type_text, json, expected) in [
            (
                "Tuple(\n    a Decimal(18, 6),\n    `b \\` c` DateTime64(3, 'UTC'))",
                r#"{"a":1.500000,"b ` c":"2020-01-01 01:02:03.123"}"#,
                "(1.500000,'2020-01-01 01:02:03.123')",
            ),
            ("Nested(x UInt8, y String)", r#"[{"x":1,"y":"a\nb"}]"#, "[(1,'a\\\nb')]"),
            ("Tuple()", "[]", "()"),
            ("Polygon", "[[[1.5,2.5],[3,4]]]", "[[(1.5,2.5),(3,4)]]"),
        ] {
            assert_eq!(text(type_text, json).as_deref(), Some(expected), "{type_text}");
        }
    }

    #[test]
    fn a_value_whose_json_does_not_name_it_has_no_text() {
        for (type_text, json) in [
            ("Dynamic", r#""2020-01-01""#),
            ("Variant(Date, String)", r#""2020-01-01""#),
            ("Map(String, Dynamic)", r#"{"a":1}"#),
            ("AggregateFunction(uniq, UInt8)", r#""x""#),
            ("Tuple(Float64)", "[null]"),
            ("Tuple(UInt8, UInt8)", "[1]"),
            ("Map(String, UInt8)", "{'a':1}"),
        ] {
            assert_eq!(text(type_text, json), None, "{type_text}");
        }
        let deep = format!("{}UInt8{}", "Array(".repeat(10_000), ")".repeat(10_000));
        assert_eq!(
            text(&deep, &format!("{}{}", "[".repeat(10_000), "]".repeat(10_000))),
            None
        );
    }
}
