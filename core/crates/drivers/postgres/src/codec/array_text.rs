use tablepro_core::Value;
use tablepro_core::export::value_to_text;
use tablepro_core::value::UndecodableReason;

use super::decode::quote_element;

/// The array's text form, as the server prints it and reads it back:
/// `{1,2}`, nested braces per dimension, NULL unquoted. An element the
/// driver could not read has no text, so neither does its array.
pub(crate) fn array_text(elements: &[Value]) -> Result<String, UndecodableReason> {
    let delimiter = if holds_boxes(elements) { ';' } else { ',' };
    written(elements, delimiter)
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

/// `box` is the one type whose elements a semicolon separates, since its
/// own text holds commas outside its brackets.
fn holds_boxes(elements: &[Value]) -> bool {
    elements.iter().any(|element| match element {
        Value::Array(inner) => holds_boxes(inner),
        Value::Other(other) => other.type_name == "box",
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use tablepro_core::value::{OtherValue, UndecodedValue};

    use super::*;

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    #[test]
    fn elements_are_quoted_where_the_text_form_needs_it() {
        assert_eq!(
            array_text(&[
                text("plain"),
                text("a,b"),
                text("{x}"),
                text("say \"hi\""),
                text("back\\slash"),
                text(" a "),
                text(""),
                text("null"),
                Value::Null,
            ]),
            Ok(r#"{plain,"a,b","{x}","say \"hi\"","back\\slash"," a ","","null",NULL}"#.to_owned())
        );
        assert_eq!(array_text(&[]), Ok("{}".to_owned()));
        assert_eq!(array_text(&[Value::Bytes(vec![0xab])]), Ok(r#"{"\\xab"}"#.to_owned()));
    }

    #[test]
    fn a_nested_array_is_a_dimension() {
        assert_eq!(
            array_text(&[
                Value::Array(vec![Value::Int(1), Value::Int(2)]),
                Value::Array(vec![Value::Null, Value::Int(4)]),
            ]),
            Ok("{{1,2},{NULL,4}}".to_owned())
        );
    }

    #[test]
    fn boxes_are_separated_by_a_semicolon() {
        let shape = |text: &str| {
            Value::Other(Box::new(OtherValue {
                type_name: "box".to_owned(),
                text: text.to_owned(),
            }))
        };

        assert_eq!(
            array_text(&[shape("(1,1),(0,0)"), shape("(3,3),(2,2)")]),
            Ok("{(1,1),(0,0);(3,3),(2,2)}".to_owned())
        );
    }

    #[test]
    fn an_array_with_an_unread_element_has_no_text() {
        let unread = Value::Undecodable(Box::new(UndecodedValue {
            type_name: "text".to_owned(),
            reason: UndecodableReason::InvalidEncoding,
        }));

        assert_eq!(
            array_text(&[Value::Array(vec![text("a"), unread])]),
            Err(UndecodableReason::InvalidEncoding)
        );
    }
}
