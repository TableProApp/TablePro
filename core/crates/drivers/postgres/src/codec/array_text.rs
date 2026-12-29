use std::iter::Peekable;
use std::str::Chars;

use tablepro_core::Value;
use tablepro_core::export::value_to_text;
use tablepro_core::value::UndecodableReason;

use super::decode::quote_element;

/// The array's text form, as the server prints it and reads it back:
/// `{1,2}`, nested braces per dimension, NULL unquoted. An element the
/// driver could not read has no text, so neither does its array.
/// `type_name` is the array's, as `box[]` or `_box`: `box` is the one type
/// whose elements a semicolon separates.
pub(crate) fn array_text(elements: &[Value], type_name: &str) -> Result<String, UndecodableReason> {
    written(elements, delimiter_of(type_name))
}

fn delimiter_of(type_name: &str) -> char {
    match type_name.trim_end_matches("[]").trim_start_matches('_') {
        "box" => ';',
        _ => ',',
    }
}

/// The text of each element of an array as the server reads it, `None` for
/// NULL, and no list where the braces, quotes and delimiters do not make
/// one whole array. Whether the dimensions match and what an element may
/// hold is left to the server.
pub(crate) fn array_elements(text: &str, type_name: &str) -> Option<Vec<Option<String>>> {
    let delimiter = delimiter_of(type_name);
    let mut chars = without_bounds(text)?.chars().peekable();
    if chars.next() != Some('{') {
        return None;
    }
    let mut elements = Vec::new();
    let mut depth = 1usize;
    let mut place = Place::Opened;
    while depth > 0 {
        skip_space(&mut chars);
        place = match (*chars.peek()?, place) {
            ('{', Place::Opened | Place::Delimited) => {
                chars.next();
                depth += 1;
                Place::Opened
            }
            ('}', Place::Opened | Place::Filled) => {
                chars.next();
                depth -= 1;
                Place::Filled
            }
            (next, Place::Filled) => {
                if next != delimiter {
                    return None;
                }
                chars.next();
                Place::Delimited
            }
            ('"', Place::Opened | Place::Delimited) => {
                chars.next();
                elements.push(Some(quoted(&mut chars)?));
                Place::Filled
            }
            (_, Place::Opened | Place::Delimited) => {
                elements.push(unquoted(&mut chars, delimiter)?);
                Place::Filled
            }
        };
    }
    skip_space(&mut chars);
    chars.next().is_none().then_some(elements)
}

/// What the scan has just read.
#[derive(Clone, Copy)]
enum Place {
    Opened,
    Delimited,
    Filled,
}

/// The braces of an array, past the bounds `[2:4]=` one may start with.
fn without_bounds(text: &str) -> Option<&str> {
    let text = text.trim_start_matches(is_space);
    if !text.starts_with('[') {
        return Some(text);
    }
    let (bounds, braces) = text.split_once('=')?;
    let numbers = |ch: char| ch.is_ascii_digit() || is_space(ch) || matches!(ch, '[' | ']' | ':' | '+' | '-');
    (bounds.trim_end_matches(is_space).ends_with(']') && bounds.chars().all(numbers))
        .then(|| braces.trim_start_matches(is_space))
}

fn quoted(chars: &mut Peekable<Chars<'_>>) -> Option<String> {
    let mut text = String::new();
    loop {
        match chars.next()? {
            '"' => return Some(text),
            '\\' => text.push(chars.next()?),
            ch => text.push(ch),
        }
    }
}

/// Space around the element is not part of it unless a backslash says so,
/// and a backslash anywhere makes NULL a word.
fn unquoted(chars: &mut Peekable<Chars<'_>>, delimiter: char) -> Option<Option<String>> {
    let mut text = String::new();
    let mut kept = 0;
    let mut escaped = false;
    while let Some(ch) = chars.next_if(|ch| *ch != delimiter && *ch != '}') {
        match ch {
            '"' | '{' => return None,
            '\\' => {
                text.push(chars.next()?);
                escaped = true;
                kept = text.len();
            }
            _ => {
                text.push(ch);
                if !is_space(ch) {
                    kept = text.len();
                }
            }
        }
    }
    text.truncate(kept);
    if text.is_empty() {
        return None;
    }
    Some((escaped || !text.eq_ignore_ascii_case("null")).then_some(text))
}

fn skip_space(chars: &mut Peekable<Chars<'_>>) {
    while chars.next_if(|ch| is_space(*ch)).is_some() {}
}

/// The server's own idea of space, narrower than Unicode's.
fn is_space(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}')
}

fn written(elements: &[Value], delimiter: char) -> Result<String, UndecodableReason> {
    let mut text = String::from("{");
    for (position, element) in elements.iter().enumerate() {
        if position > 0 {
            text.push(delimiter);
        }
        match element {
            Value::Null => text.push_str("NULL"),
            Value::Array(inner) => text.push_str(&written(inner, delimiter)?),
            scalar => text.push_str(&quoted_element(&element_text(scalar)?, delimiter)),
        }
    }
    text.push('}');
    Ok(text)
}

pub(crate) fn element_text(element: &Value) -> Result<String, UndecodableReason> {
    match element {
        Value::Undecodable(undecoded) => Err(undecoded.reason),
        // bytea's own input, where the export text would be 0x...
        Value::Bytes(bytes) => Ok(format!("\\x{}", tablepro_core::hex::encode_lower(bytes))),
        other => value_to_text(other).ok_or(UndecodableReason::UnsupportedType),
    }
}

/// An unquoted NULL is a missing element, so the word itself is quoted.
fn quoted_element(text: &str, delimiter: char) -> String {
    if text.eq_ignore_ascii_case("null") {
        return format!("\"{text}\"");
    }
    let mut specials = String::from("{}");
    specials.push(delimiter);
    quote_element(text, &specials)
}

#[cfg(test)]
mod tests {
    use tablepro_core::value::UndecodedValue;

    use super::*;

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    #[test]
    fn elements_are_quoted_where_the_text_form_needs_it() {
        assert_eq!(
            array_text(
                &[
                    text("plain"),
                    text("a,b"),
                    text("{x}"),
                    text("say \"hi\""),
                    text("back\\slash"),
                    text(" a "),
                    text(""),
                    text("null"),
                    Value::Null,
                ],
                "text[]"
            ),
            Ok(r#"{plain,"a,b","{x}","say \"hi\"","back\\slash"," a ","","null",NULL}"#.to_owned())
        );
        assert_eq!(array_text(&[], "int4[]"), Ok("{}".to_owned()));
        assert_eq!(
            array_text(&[Value::Bytes(vec![0xab])], "bytea[]"),
            Ok(r#"{"\\xab"}"#.to_owned())
        );
    }

    fn elements(text: &str) -> Option<Vec<Option<String>>> {
        array_elements(text, "text[]")
    }

    fn found(texts: &[Option<&str>]) -> Option<Vec<Option<String>>> {
        Some(texts.iter().map(|text| text.map(str::to_owned)).collect())
    }

    #[test]
    fn elements_read_as_the_server_reads_them() {
        for (text, expected) in [
            ("{}", vec![]),
            (" { } ", vec![]),
            ("{{},{}}", vec![]),
            ("{ a  b , c }", vec![Some("a  b"), Some("c")]),
            (
                r#"{"a" ,"b,c","{x}",""}"#,
                vec![Some("a"), Some("b,c"), Some("{x}"), Some("")],
            ),
            (
                r#"{"say \"hi\"","back\\slash",a\,b,a\ }"#,
                vec![Some("say \"hi\""), Some("back\\slash"), Some("a,b"), Some("a ")],
            ),
            (
                r#"{NULL,null,"NULL",\NULL,NULL x}"#,
                vec![None, None, Some("NULL"), Some("NULL"), Some("NULL x")],
            ),
            ("{{1,2},{NULL,4}}", vec![Some("1"), Some("2"), None, Some("4")]),
            ("[2:3]={a,b}", vec![Some("a"), Some("b")]),
            (" [-1:0] [1:1] = {{a},{b}}", vec![Some("a"), Some("b")]),
            ("{\u{a0}a}", vec![Some("\u{a0}a")]),
        ] {
            assert_eq!(elements(text), found(&expected), "{text}");
        }
        assert_eq!(
            array_elements(r#"{(1,1),(0,0);"(3,3),(2,2)"}"#, "box[]"),
            found(&[Some("(1,1),(0,0)"), Some("(3,3),(2,2)")])
        );
    }

    #[test]
    fn text_that_is_not_one_whole_array_has_no_elements() {
        for text in [
            "",
            "a",
            "a}",
            "{a",
            "{a}}",
            "{}x",
            "{,}",
            "{a,}",
            "{,a}",
            "{a,,b}",
            r#"{a"b"}"#,
            r#"{"a"b}"#,
            r#"{"a}"#,
            r"{a\",
            r#"{"a" "b"}"#,
            "{a,{b}c}",
            "[1:2]{a,b}",
            "[x]={a}",
            "[2:3={a,b}",
            r#"["a","b"]"#,
            "1 2",
        ] {
            assert_eq!(elements(text), None, "{text}");
        }
    }

    #[test]
    fn written_text_reads_back_as_its_elements() {
        let awkward = [
            "plain",
            "a,b",
            "{x}",
            "say \"hi\"",
            "back\\slash",
            " a ",
            "",
            "null",
            "\u{3000}",
            "a\nb",
        ];
        let values: Vec<Value> = awkward.into_iter().map(text).collect();

        let written = array_text(&values, "text[]").expect("a text");

        assert_eq!(elements(&written), found(&awkward.map(Some)));
    }

    #[test]
    fn a_nested_array_is_a_dimension() {
        assert_eq!(
            array_text(
                &[
                    Value::Array(vec![Value::Int(1), Value::Int(2)]),
                    Value::Array(vec![Value::Null, Value::Int(4)]),
                ],
                "int4[]"
            ),
            Ok("{{1,2},{NULL,4}}".to_owned())
        );
    }

    #[test]
    fn boxes_are_separated_by_a_semicolon() {
        let boxes = [text("(1,1),(0,0)"), text("(3,3),(2,2)")];

        for type_name in ["box[]", "_box"] {
            assert_eq!(
                array_text(&boxes, type_name),
                Ok("{(1,1),(0,0);(3,3),(2,2)}".to_owned())
            );
        }
    }

    #[test]
    fn an_array_with_an_unread_element_has_no_text() {
        let unread = Value::Undecodable(Box::new(UndecodedValue {
            type_name: "text".to_owned(),
            reason: UndecodableReason::InvalidEncoding,
        }));

        assert_eq!(
            array_text(&[Value::Array(vec![text("a"), unread])], "text[]"),
            Err(UndecodableReason::InvalidEncoding)
        );
    }
}
