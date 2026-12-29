use std::iter::Peekable;
use std::str::Chars;

use tablepro_core::Value;
use tablepro_core::column::{ColumnKind, ColumnType, ReadForm};
use tablepro_core::edit::{EditParseError, parse_literal_text};
use tablepro_core::export::value_to_text;
use tablepro_core::value::UndecodableReason;

use super::decode::quote_element;

/// Deeper than PostgreSQL allows (MAXDIM is 6).
const MAX_DIMENSIONS: usize = 6;

/// The array's text form, as the server prints it and reads it back:
/// `{1,2}`, nested braces per dimension, NULL unquoted. An element the
/// driver could not read has no text, so neither does its array.
/// `type_name` is the array's, as `box[]`, `box[][]`, or `_box`: `box`
/// is the one type whose elements a semicolon separates.
pub(crate) fn array_text(elements: &[Value], type_name: &str) -> Result<String, UndecodableReason> {
    written(elements, array_delimiter(type_name))
}

/// Parse PostgreSQL's array text form (`{a,"b,c",NULL}`) into a typed
/// `Value::Array`.
pub(crate) fn parse_array_text(text: &str, column: &ColumnType) -> Result<Value, EditParseError> {
    let delimiter = array_delimiter(&column.name);
    let element = leaf_element_column(column);
    let mut chars = text.chars().peekable();
    skip_whitespace(&mut chars);
    let value = parse_dimension(&mut chars, delimiter, &element, 1)?.0;
    skip_whitespace(&mut chars);
    if chars.peek().is_some() {
        return Err(invalid_array("unexpected trailing characters after '}'"));
    }
    Ok(value)
}

fn array_delimiter(type_name: &str) -> char {
    let mut element = type_name.trim();
    while let Some(rest) = element.strip_suffix("[]").map(str::trim_end) {
        element = rest;
    }
    let element = element.trim_start_matches('_');
    if element.eq_ignore_ascii_case("box") { ';' } else { ',' }
}

fn leaf_element_column(column: &ColumnType) -> ColumnType {
    let mut kind = &column.kind;
    while let ColumnKind::Array { element } = kind {
        kind = element;
    }
    let mut name = column.name.trim();
    while let Some(rest) = name.strip_suffix("[]").map(str::trim_end) {
        name = rest;
    }
    ColumnType {
        name: name.trim_start_matches('_').to_owned(),
        kind: kind.clone(),
        catalog: None,
        dynamic_storage: false,
        read_form: ReadForm::Native,
    }
}

fn invalid_array(reason: impl Into<String>) -> EditParseError {
    EditParseError::InvalidArray { reason: reason.into() }
}

fn skip_whitespace(chars: &mut Peekable<Chars<'_>>) {
    while chars.peek().is_some_and(|ch| ch.is_whitespace()) {
        chars.next();
    }
}

fn parse_dimension(
    chars: &mut Peekable<Chars<'_>>,
    delimiter: char,
    element: &ColumnType,
    depth: usize,
) -> Result<(Value, Vec<usize>), EditParseError> {
    if depth > MAX_DIMENSIONS {
        return Err(invalid_array(format!(
            "array exceeds maximum of {MAX_DIMENSIONS} dimensions"
        )));
    }
    match chars.next() {
        Some('{') => {}
        _ => return Err(invalid_array("expected '{'")),
    }
    skip_whitespace(chars);
    if chars.peek() == Some(&'}') {
        chars.next();
        if depth > 1 {
            return Err(invalid_array("nested arrays cannot be empty"));
        }
        return Ok((Value::Array(Vec::new()), vec![0]));
    }

    let mut items = Vec::new();
    let mut first_is_array: Option<bool> = None;
    let mut expected_shape: Option<Vec<usize>> = None;
    loop {
        skip_whitespace(chars);
        let next = chars.peek().copied();
        let value = match next {
            Some('{') => {
                if first_is_array == Some(false) {
                    return Err(invalid_array("cannot mix nested arrays and scalar elements"));
                }
                first_is_array = Some(true);
                let (nested, child_shape) = parse_dimension(chars, delimiter, element, depth + 1)?;
                if let Some(ref expected) = expected_shape
                    && &child_shape != expected
                {
                    return Err(invalid_array(format!(
                        "sub-arrays must have the same shape ({expected:?} vs {child_shape:?})"
                    )));
                }
                expected_shape = Some(child_shape);
                nested
            }
            Some('"') => {
                if first_is_array == Some(true) {
                    return Err(invalid_array("cannot mix nested arrays and scalar elements"));
                }
                first_is_array = Some(false);
                let token = parse_quoted(chars)?;
                parse_element(&token, element)?
            }
            Some('}') => return Err(invalid_array("expected element after delimiter")),
            Some(_) => {
                if first_is_array == Some(true) {
                    return Err(invalid_array("cannot mix nested arrays and scalar elements"));
                }
                first_is_array = Some(false);
                let (token, had_escape) = parse_unquoted(chars, delimiter)?;
                if !had_escape && token.eq_ignore_ascii_case("null") {
                    Value::Null
                } else {
                    parse_element(&token, element)?
                }
            }
            None => return Err(invalid_array("unclosed '{'")),
        };
        items.push(value);
        skip_whitespace(chars);
        match chars.next() {
            Some(ch) if ch == delimiter => {}
            Some('}') => {
                let mut shape = Vec::with_capacity(1 + expected_shape.as_ref().map_or(0, Vec::len));
                shape.push(items.len());
                if let Some(inner) = expected_shape {
                    shape.extend(inner);
                }
                return Ok((Value::Array(items), shape));
            }
            Some(ch) => return Err(invalid_array(format!("expected '{delimiter}' or '}}', found '{ch}'"))),
            None => return Err(invalid_array("unclosed '{'")),
        }
    }
}

fn parse_quoted(chars: &mut Peekable<Chars<'_>>) -> Result<String, EditParseError> {
    let _ = chars.next();
    let mut token = String::new();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Ok(token),
            '\\' => {
                let escaped = chars
                    .next()
                    .ok_or_else(|| invalid_array("unterminated escape sequence"))?;
                token.push(escaped);
            }
            other => token.push(other),
        }
    }
    Err(invalid_array("unclosed quote"))
}

fn parse_unquoted(chars: &mut Peekable<Chars<'_>>, delimiter: char) -> Result<(String, bool), EditParseError> {
    let mut token = String::new();
    let mut last_non_ws_len = 0;
    let mut had_escape = false;
    while let Some(&ch) = chars.peek() {
        if ch == delimiter || ch == '}' {
            break;
        }
        if ch == '{' || ch == '"' {
            return Err(invalid_array(format!("unexpected '{ch}' in array element")));
        }
        chars.next();
        if ch == '\\' {
            let escaped = chars
                .next()
                .ok_or_else(|| invalid_array("unterminated escape sequence"))?;
            token.push(escaped);
            had_escape = true;
            last_non_ws_len = token.len();
        } else {
            token.push(ch);
            if !ch.is_whitespace() {
                last_non_ws_len = token.len();
            }
        }
    }
    token.truncate(last_non_ws_len);
    if token.is_empty() && !had_escape {
        return Err(invalid_array("empty unquoted element"));
    }
    Ok((token, had_escape))
}

fn parse_element(token: &str, element: &ColumnType) -> Result<Value, EditParseError> {
    if matches!(element.kind, ColumnKind::Bytes { .. }) {
        let hex = token
            .strip_prefix("\\x")
            .or_else(|| token.strip_prefix("\\X"))
            .ok_or_else(|| invalid_array("expected bytea hex starting with \\x"))?;
        return tablepro_core::hex::decode(hex)
            .map(Value::Bytes)
            .ok_or_else(|| invalid_array("invalid hex bytes"));
    }
    parse_literal_text(token, element).map_err(|error| invalid_array(error.to_string()))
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
    use tablepro_core::column::{IntegerKind, IntegerWidth, TextLength};
    use tablepro_core::value::{OtherValue, UndecodedValue};

    use super::*;

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    fn array_column(name: &str, element: ColumnKind) -> ColumnType {
        ColumnType {
            name: name.to_owned(),
            kind: ColumnKind::Array {
                element: Box::new(element),
            },
            catalog: None,
            dynamic_storage: false,
            read_form: ReadForm::Native,
        }
    }

    fn int4() -> ColumnKind {
        ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W32,
            signed: true,
        })
    }

    fn text_kind() -> ColumnKind {
        ColumnKind::Text {
            length: TextLength::Unbounded,
        }
    }

    fn bytea_kind() -> ColumnKind {
        ColumnKind::Bytes {
            length: TextLength::Unbounded,
        }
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

        for type_name in ["box[]", "box[][]", "_box"] {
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

    #[test]
    fn parses_round_tripped_text_and_int_and_bytea_arrays() {
        let int_col = array_column("int4[]", int4());
        assert_eq!(parse_array_text("{}", &int_col), Ok(Value::Array(Vec::new())));
        assert_eq!(parse_array_text("{ }", &int_col), Ok(Value::Array(Vec::new())));
        assert_eq!(
            parse_array_text("{1, 2, null, -3}", &int_col),
            Ok(Value::Array(vec![
                Value::Int(1),
                Value::Int(2),
                Value::Null,
                Value::Int(-3),
            ]))
        );

        let text_col = array_column("text[]", text_kind());
        let values = vec![
            text("plain"),
            text("a,b"),
            text("{x}"),
            text("say \"hi\""),
            text("back\\slash"),
            text(" a "),
            text(""),
            text("null"),
            text("NULL"),
            Value::Null,
        ];
        let encoded = array_text(&values, "text[]").expect("format");
        assert_eq!(parse_array_text(&encoded, &text_col), Ok(Value::Array(values)));

        let bytea_col = array_column("bytea[]", bytea_kind());
        let bytes = vec![Value::Bytes(vec![0xab, 0x01]), Value::Null, Value::Bytes(Vec::new())];
        let encoded = array_text(&bytes, "bytea[]").expect("format");
        assert_eq!(parse_array_text(&encoded, &bytea_col), Ok(Value::Array(bytes)));
    }

    #[test]
    fn parses_box_and_multi_dimensional_box_arrays_with_semicolon() {
        let box_col = array_column("box[]", ColumnKind::Other);
        assert_eq!(
            parse_array_text("{(1,1),(0,0);(3,3),(2,2)}", &box_col),
            Ok(Value::Array(vec![
                Value::Other(Box::new(OtherValue {
                    type_name: "box".to_owned(),
                    text: "(1,1),(0,0)".to_owned(),
                })),
                Value::Other(Box::new(OtherValue {
                    type_name: "box".to_owned(),
                    text: "(3,3),(2,2)".to_owned(),
                })),
            ]))
        );

        let box_2d = array_column("box[][]", ColumnKind::Other);
        assert_eq!(
            parse_array_text("{{(1,1),(0,0);(2,2),(1,1)}}", &box_2d),
            Ok(Value::Array(vec![Value::Array(vec![
                Value::Other(Box::new(OtherValue {
                    type_name: "box".to_owned(),
                    text: "(1,1),(0,0)".to_owned(),
                })),
                Value::Other(Box::new(OtherValue {
                    type_name: "box".to_owned(),
                    text: "(2,2),(1,1)".to_owned(),
                })),
            ])]))
        );
    }

    #[test]
    fn parses_nested_dimensions_up_to_max_dimensions() {
        let int_col = array_column("int4[][]", int4());
        assert_eq!(
            parse_array_text("{{1,2},{NULL,4}}", &int_col),
            Ok(Value::Array(vec![
                Value::Array(vec![Value::Int(1), Value::Int(2)]),
                Value::Array(vec![Value::Null, Value::Int(4)]),
            ]))
        );

        let six = format!("{}1{}", "{".repeat(MAX_DIMENSIONS), "}".repeat(MAX_DIMENSIONS));
        assert!(parse_array_text(&six, &int_col).is_ok());

        let seven = format!("{}1{}", "{".repeat(MAX_DIMENSIONS + 1), "}".repeat(MAX_DIMENSIONS + 1));
        assert!(matches!(
            parse_array_text(&seven, &int_col),
            Err(EditParseError::InvalidArray { .. })
        ));
    }

    #[test]
    fn refuses_malformed_non_rectangular_and_invalid_elements() {
        let int_col = array_column("int4[]", int4());
        let text_col = array_column("text[]", text_kind());
        let bytea_col = array_column("bytea[]", bytea_kind());

        for bad in [
            "",
            "1,2",
            "{1,2",
            "{\"unclosed}",
            "{1,2} extra",
            "{,}",
            "{1,}",
            "{1,,2}",
            "{bad}",
            "{\"NULL\"}",
            "{{1,2},{3}}",
            "{{{1,2}},{{3}}}",
            "{{1},{{2}}}",
            "{{1},2}",
            "{1,{2}}",
            "{{}}",
            "{\"1\" \"2\"}",
            "{1\"2}",
            "{1\\}",
        ] {
            assert!(
                matches!(
                    parse_array_text(bad, &int_col),
                    Err(EditParseError::InvalidArray { .. })
                ),
                "expected refusal for {bad:?}"
            );
        }

        assert!(matches!(
            parse_array_text("{\"a\"x}", &text_col),
            Err(EditParseError::InvalidArray { .. })
        ));
        assert!(matches!(
            parse_array_text("{0xab}", &bytea_col),
            Err(EditParseError::InvalidArray { .. })
        ));
        assert!(matches!(
            parse_array_text("{\"\\\\xzz\"}", &bytea_col),
            Err(EditParseError::InvalidArray { .. })
        ));
        assert!(matches!(
            parse_array_text("{\"\\\\xab\"}", &bytea_col),
            Ok(Value::Array(ref values)) if values == &[Value::Bytes(vec![0xab])]
        ));
    }
}
