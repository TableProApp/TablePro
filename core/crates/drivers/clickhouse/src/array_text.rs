//! ClickHouse array text (`[a, 'b,c', NULL]`) for inline editing and
//! bound `CAST({pN:String}, 'Array(...)')` parameters.

use tablepro_core::column::{ColumnKind, ColumnType};
use tablepro_core::export::value_text;
use tablepro_core::value::{Temporal, UndecodableReason, Value};

use crate::dialect::{float_literal, is_raw, quoted};
use crate::nested_text::server_text;

/// Deeper than any column nests, and few enough calls for the stack of a
/// runtime worker.
const MAX_DEPTH: usize = 64;

/// Format `elements` as a ClickHouse array literal `[...]` whose text
/// the server reads back via `CAST(..., 'Array(...)')`.
pub(crate) fn format_array(elements: &[Value], column: &ColumnType) -> Result<String, UndecodableReason> {
    format_array_at(elements, column, 0)
}

fn format_array_at(elements: &[Value], column: &ColumnType, depth: usize) -> Result<String, UndecodableReason> {
    if depth > MAX_DEPTH {
        return Err(UndecodableReason::UnsupportedType);
    }
    let elem_col = element_column_type(column);
    let mut out = String::from("[");
    for (index, element) in elements.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        format_element(element, &elem_col, depth, &mut out)?;
    }
    out.push(']');
    Ok(out)
}

fn format_element(
    element: &Value,
    elem_col: &ColumnType,
    depth: usize,
    out: &mut String,
) -> Result<(), UndecodableReason> {
    match element {
        Value::Null => out.push_str("NULL"),
        Value::Array(inner) => out.push_str(&format_array_at(inner, elem_col, depth + 1)?),
        // CAST does not evaluate function calls like unhex(...), so keep
        // escapes inline so single-line editors never drop newlines or NULs.
        Value::Text(text) => quote_array_text(text, out),
        Value::Bytes(_) => return Err(UndecodableReason::InvalidEncoding),
        Value::Undecodable(undecodable) => return Err(undecodable.reason),
        Value::Bool(flag) => out.push_str(&flag.to_string()),
        Value::Int32(int) => out.push_str(&int.to_string()),
        Value::Int(int) => out.push_str(&int.to_string()),
        Value::UInt(int) => out.push_str(&int.to_string()),
        Value::WideInt(int) => out.push_str(&int.to_string()),
        Value::Float32(float) => {
            out.push_str(&float_literal(f64::from(*float)).unwrap_or_else(|| float.to_string()));
        }
        Value::Float64(float) => {
            out.push_str(&float_literal(*float).unwrap_or_else(|| float.to_string()));
        }
        Value::Decimal(decimal) if decimal.is_finite() => {
            let text = value_text(element, elem_col).unwrap_or_else(|| decimal.to_string());
            out.push_str(&text);
        }
        Value::Decimal(_)
        | Value::Date(Temporal::Infinity | Temporal::NegInfinity)
        | Value::Timestamp(Temporal::Infinity | Temporal::NegInfinity)
        | Value::TimestampTz(Temporal::Infinity | Temporal::NegInfinity) => {
            return Err(UndecodableReason::OutOfRange);
        }
        Value::Uuid(uuid) => out.push_str(&quoted(&uuid.hyphenated().to_string())),
        Value::Other(other) if is_raw(&other.type_name) => {
            let text = server_text(&other.type_name, &other.text).ok_or(UndecodableReason::UnsupportedType)?;
            out.push_str(&text);
        }
        Value::Other(other) => out.push_str(&quoted(&other.text)),
        other => {
            let text = value_text(other, elem_col).ok_or(UndecodableReason::UnsupportedType)?;
            out.push_str(&quoted(&text));
        }
    }
    Ok(())
}

fn element_column_type(column: &ColumnType) -> ColumnType {
    match &column.kind {
        ColumnKind::Array { element } => ColumnType {
            name: String::new(),
            kind: (**element).clone(),
            catalog: None,
            dynamic_storage: column.dynamic_storage,
            read_form: column.read_form,
        },
        _ => column.clone(),
    }
}

fn quote_array_text(text: &str, out: &mut String) {
    out.push('\'');
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str(r"\\"),
            '\'' => out.push_str(r"\'"),
            '`' => out.push_str(r"\`"),
            '\n' => out.push_str(r"\n"),
            '\r' => out.push_str(r"\r"),
            '\t' => out.push_str(r"\t"),
            '\0' => out.push_str(r"\0"),
            c if c.is_ascii_control() => {
                out.push_str(&format!(r"\x{:02x}", c as u8));
            }
            c => out.push(c),
        }
    }
    out.push('\'');
}

/// Parse one whole ClickHouse array literal `[...]` and return each leaf
/// element's decoded text (`None` for unquoted `NULL`). Returns `None`
/// when `text` is malformed, uses double-quoted JSON strings, or nests
/// deeper than `MAX_DEPTH`.
pub(crate) fn array_elements(text: &str, _column: &ColumnType) -> Option<Vec<Option<String>>> {
    let mut scanner = Scanner::new(text);
    let mut out = Vec::new();
    scanner.skip_ws();
    scanner.parse_array(0, &mut out)?;
    scanner.skip_ws();
    scanner.is_end().then_some(out)
}

struct Scanner<'a> {
    text: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Scanner<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn is_end(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn parse_array(&mut self, depth: usize, out: &mut Vec<Option<String>>) -> Option<()> {
        if depth > MAX_DEPTH || self.peek() != Some(b'[') {
            return None;
        }
        self.pos += 1;
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Some(());
        }
        loop {
            self.skip_ws();
            self.parse_element(depth, out)?;
            self.skip_ws();
            match self.peek()? {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    return Some(());
                }
                _ => return None,
            }
        }
    }

    fn parse_element(&mut self, depth: usize, out: &mut Vec<Option<String>>) -> Option<()> {
        match self.peek()? {
            b'[' => self.parse_array(depth + 1, out),
            b'\'' => {
                out.push(Some(self.parse_quoted()?));
                Some(())
            }
            b'(' | b'{' => {
                out.push(Some(self.parse_composite(depth)?));
                Some(())
            }
            _ => {
                let token = self.parse_unquoted()?;
                if token.eq_ignore_ascii_case("null") {
                    out.push(None);
                    Some(())
                } else if is_unquoted_scalar(token) {
                    out.push(Some(token.to_owned()));
                    Some(())
                } else {
                    None
                }
            }
        }
    }

    fn parse_quoted(&mut self) -> Option<String> {
        if self.peek() != Some(b'\'') {
            return None;
        }
        self.pos += 1;
        let mut out = Vec::new();
        while self.pos < self.bytes.len() {
            let byte = self.bytes[self.pos];
            self.pos += 1;
            match byte {
                b'\\' => self.parse_escape(&mut out)?,
                b'\'' if self.peek() == Some(b'\'') => {
                    self.pos += 1;
                    out.push(b'\'');
                }
                b'\'' => return String::from_utf8(out).ok(),
                other => out.push(other),
            }
        }
        None
    }

    fn parse_escape(&mut self, out: &mut Vec<u8>) -> Option<()> {
        let next = self.peek()?;
        self.pos += 1;
        match next {
            b'\\' => out.push(b'\\'),
            b'\'' => out.push(b'\''),
            b'`' => out.push(b'`'),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0c),
            b'a' => out.push(0x07),
            b'v' => out.push(0x0b),
            b'0' => out.push(0),
            b'x' => {
                let hi = hex_digit(self.peek()?)?;
                self.pos += 1;
                let lo = hex_digit(self.peek()?)?;
                self.pos += 1;
                out.push((hi << 4) | lo);
            }
            other => out.push(other),
        }
        Some(())
    }

    /// Scans a balanced Tuple/Point `(...)` or Map `{...}` literal so
    /// commas and quotes inside it stay part of one element.
    fn parse_composite(&mut self, depth: usize) -> Option<String> {
        let start = self.pos;
        let mut stack = Vec::new();
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'\'' => {
                    self.skip_quoted()?;
                }
                open @ (b'(' | b'{' | b'[') => {
                    if depth + stack.len() >= MAX_DEPTH {
                        return None;
                    }
                    stack.push(match open {
                        b'(' => b')',
                        b'{' => b'}',
                        _ => b']',
                    });
                    self.pos += 1;
                }
                close @ (b')' | b'}' | b']') => {
                    if stack.pop() != Some(close) {
                        return None;
                    }
                    self.pos += 1;
                    if stack.is_empty() {
                        return Some(self.text[start..self.pos].to_owned());
                    }
                }
                _ => self.pos += 1,
            }
        }
        None
    }

    fn skip_quoted(&mut self) -> Option<()> {
        self.pos += 1;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'\\' => {
                    if self.pos + 1 >= self.bytes.len() {
                        return None;
                    }
                    self.pos += 2;
                }
                b'\'' if self.bytes.get(self.pos + 1) == Some(&b'\'') => self.pos += 2,
                b'\'' => {
                    self.pos += 1;
                    return Some(());
                }
                _ => self.pos += 1,
            }
        }
        None
    }

    fn parse_unquoted(&mut self) -> Option<&'a str> {
        let start = self.pos;
        while let Some(byte) = self.peek() {
            if matches!(byte, b',' | b']' | b' ' | b'\t' | b'\n' | b'\r') {
                break;
            }
            self.pos += 1;
        }
        (self.pos > start).then(|| &self.text[start..self.pos])
    }
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn is_unquoted_scalar(token: &str) -> bool {
    if token.eq_ignore_ascii_case("true")
        || token.eq_ignore_ascii_case("false")
        || token.eq_ignore_ascii_case("nan")
        || token.eq_ignore_ascii_case("+nan")
        || token.eq_ignore_ascii_case("-nan")
        || token.eq_ignore_ascii_case("inf")
        || token.eq_ignore_ascii_case("+inf")
        || token.eq_ignore_ascii_case("-inf")
    {
        return true;
    }
    is_number(token)
}

fn is_number(token: &str) -> bool {
    let bytes = token.as_bytes();
    let mut i = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let mut digits = 0_usize;
    while matches!(bytes.get(i), Some(b'0'..=b'9')) {
        i += 1;
        digits += 1;
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        while matches!(bytes.get(i), Some(b'0'..=b'9')) {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return false;
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let mut exp_digits = 0_usize;
        while matches!(bytes.get(i), Some(b'0'..=b'9')) {
            i += 1;
            exp_digits += 1;
        }
        if exp_digits == 0 {
            return false;
        }
    }
    i == bytes.len()
}

#[cfg(test)]
mod tests {
    use tablepro_core::value::{OtherValue, UndecodedValue};

    use super::*;
    use crate::clickhouse_type::ClickHouseType;

    fn col(type_text: &str) -> ColumnType {
        ClickHouseType::parse(type_text).column_type
    }

    #[test]
    fn formats_scalars_strings_nested_and_composites() {
        assert_eq!(format_array(&[], &col("Array(String)")), Ok("[]".to_owned()));
        assert_eq!(
            format_array(
                &[
                    Value::Text("it's".to_owned()),
                    Value::Text("a,b".to_owned()),
                    Value::Text(String::new()),
                    Value::Text("NULL".to_owned()),
                    Value::Null,
                ],
                &col("Array(Nullable(String))"),
            ),
            Ok(r"['it\'s', 'a,b', '', 'NULL', NULL]".to_owned())
        );
        assert_eq!(
            format_array(
                &[Value::Decimal("1.5".parse().expect("decimal")), Value::Null,],
                &col("Array(Nullable(Decimal(10, 2)))"),
            ),
            Ok("[1.50, NULL]".to_owned())
        );
        assert_eq!(
            format_array(
                &[
                    Value::Float64(f64::NAN),
                    Value::Float64(f64::INFINITY),
                    Value::Float64(f64::NEG_INFINITY),
                    Value::Float64(0.5),
                ],
                &col("Array(Float64)"),
            ),
            Ok("[nan, inf, -inf, 0.5]".to_owned())
        );
        assert_eq!(
            format_array(
                &[
                    Value::Bool(true),
                    Value::Int(-7),
                    Value::UInt(42),
                    Value::WideInt("170141183460469231731687303715884105727".parse().expect("wide int")),
                ],
                &col("Array(Int128)"),
            ),
            Ok("[true, -7, 42, 170141183460469231731687303715884105727]".to_owned())
        );
        assert_eq!(
            format_array(
                &[Value::Array(vec![
                    Value::Text("a\\b".to_owned()),
                    Value::Text("c\nd".to_owned()),
                ])],
                &col("Array(Array(String))"),
            ),
            Ok(r"[['a\\b', 'c\nd']]".to_owned())
        );
        assert_eq!(
            format_array(
                &[Value::Other(Box::new(OtherValue {
                    type_name: "Map(String, UInt8)".to_owned(),
                    text: r#"{"a":1}"#.to_owned(),
                }))],
                &col("Array(Map(String, UInt8))"),
            ),
            Ok("[{'a':1}]".to_owned())
        );
        assert_eq!(
            format_array(
                &[Value::Other(Box::new(OtherValue {
                    type_name: "IPv4".to_owned(),
                    text: "127.0.0.1".to_owned(),
                }))],
                &col("Array(IPv4)"),
            ),
            Ok("['127.0.0.1']".to_owned())
        );
    }

    #[test]
    fn refuses_bytes_undecodable_and_untyped_nested_values() {
        assert_eq!(
            format_array(&[Value::Bytes(vec![0xff])], &col("Array(String)")),
            Err(UndecodableReason::InvalidEncoding)
        );
        assert_eq!(
            format_array(
                &[Value::Undecodable(Box::new(UndecodedValue {
                    type_name: "Float64".to_owned(),
                    reason: UndecodableReason::OutOfRange,
                }))],
                &col("Array(Float64)"),
            ),
            Err(UndecodableReason::OutOfRange)
        );
        for type_name in ["Dynamic", "Variant(Date, String)", "JSON"] {
            assert_eq!(
                format_array(
                    &[Value::Other(Box::new(OtherValue {
                        type_name: type_name.to_owned(),
                        text: r#""x""#.to_owned(),
                    }))],
                    &col(&format!("Array({type_name})")),
                ),
                Err(UndecodableReason::UnsupportedType),
                "{type_name}"
            );
        }
    }

    #[test]
    fn parses_empty_nested_escaped_null_and_composite_arrays() {
        let string_col = col("Array(String)");
        assert_eq!(array_elements("[]", &string_col), Some(vec![]));
        assert_eq!(array_elements(" [ ] ", &string_col), Some(vec![]));
        assert_eq!(array_elements("[[], []]", &col("Array(Array(Int32))")), Some(vec![]));
        assert_eq!(
            array_elements("[[1, 2], [NULL, 4]]", &col("Array(Array(Nullable(Int32)))")),
            Some(vec![
                Some("1".to_owned()),
                Some("2".to_owned()),
                None,
                Some("4".to_owned()),
            ])
        );
        assert_eq!(
            array_elements(
                r"['it\'s', 'a''b', 'a\\b', 'x\ny', '', 'NULL', null]",
                &col("Array(Nullable(String))"),
            ),
            Some(vec![
                Some("it's".to_owned()),
                Some("a'b".to_owned()),
                Some("a\\b".to_owned()),
                Some("x\ny".to_owned()),
                Some(String::new()),
                Some("NULL".to_owned()),
                None,
            ])
        );
        assert_eq!(
            array_elements("[true, false, nan, inf, -inf, -1.5e+2]", &col("Array(Float64)")),
            Some(vec![
                Some("true".to_owned()),
                Some("false".to_owned()),
                Some("nan".to_owned()),
                Some("inf".to_owned()),
                Some("-inf".to_owned()),
                Some("-1.5e+2".to_owned()),
            ])
        );
        assert_eq!(
            array_elements(
                "[('it\\'s, too', 1), {'a': [2, 3]}]",
                &col("Array(Tuple(String, Int8))")
            ),
            Some(vec![
                Some("('it\\'s, too', 1)".to_owned()),
                Some("{'a': [2, 3]}".to_owned()),
            ])
        );
    }

    #[test]
    fn rejects_malformed_and_double_quoted_arrays() {
        let string_col = col("Array(String)");
        for bad in [
            "",
            "1,2",
            "[1",
            "[1]]",
            "[]x",
            "[,]",
            "[1,]",
            "[,1]",
            "[1,,2]",
            "['a' 'b']",
            "['a]",
            "{a,b}",
            r#"["a","b"]"#,
            "[bare]",
            "[('unclosed']",
            "[{'a':1)]",
        ] {
            assert_eq!(array_elements(bad, &string_col), None, "{bad:?}");
        }
        let deep = format!("{}{}", "[".repeat(MAX_DEPTH + 2), "]".repeat(MAX_DEPTH + 2));
        assert_eq!(array_elements(&deep, &string_col), None);
    }

    #[test]
    fn formatted_arrays_round_trip_through_parser() {
        let column = col("Array(Nullable(String))");
        let elements = vec![
            Value::Text("alpha".to_owned()),
            Value::Text("it's, [quoted]".to_owned()),
            Value::Text("back\\slash\nline\ttab\r\0".to_owned()),
            Value::Text(String::new()),
            Value::Text("NULL".to_owned()),
            Value::Null,
        ];
        let text = format_array(&elements, &column).expect("formatted array");
        assert_eq!(
            array_elements(&text, &column),
            Some(vec![
                Some("alpha".to_owned()),
                Some("it's, [quoted]".to_owned()),
                Some("back\\slash\nline\ttab\r\0".to_owned()),
                Some(String::new()),
                Some("NULL".to_owned()),
                None,
            ])
        );
    }
}
