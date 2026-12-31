use std::iter::{self, Peekable};
use std::str::Chars;

use tablepro_core::Value;
use tablepro_core::column::{ColumnKind, ColumnType, ReadForm};
use tablepro_core::edit::{ArrayForm, EditParseError, parse_literal_text};

use crate::cell_seed::CellPlan;
use crate::clickhouse_type::ClickHouseType;
use crate::dialect::{float_literal, is_raw, literal};
use crate::nested_text::server_text;

const MALFORMED: EditParseError = EditParseError::InvalidArray(ArrayForm::Brackets);

// `['a', NULL, 'b,c']`, or the variant of the element that has no such text.
pub(crate) fn array_text(elements: &[Value]) -> Result<String, &'static str> {
    let texts = elements
        .iter()
        .map(|element| match element {
            Value::Array(inner) => array_text(inner),
            Value::Text(text) => Ok(quoted(text)),
            Value::Bytes(_) => Err(element.variant_name()),
            Value::Other(other) if is_raw(&other.type_name) => {
                server_text(&other.type_name, &other.text).ok_or(element.variant_name())
            }
            _ => literal(element).map_err(|_| element.variant_name()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(format!("[{}]", texts.join(", ")))
}

pub(crate) fn float_array_json(elements: &[Value]) -> Result<String, &'static str> {
    let texts = elements
        .iter()
        .map(|element| match element {
            Value::Array(inner) => float_array_json(inner),
            Value::Null => Ok("null".to_owned()),
            _ => float_json(element).ok_or(element.variant_name()),
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(format!("[{}]", texts.join(", ")))
}

// `{:?}` keeps the point or the exponent. As a whole number, -0 reads as 0 and 1e23 as an empty array.
pub(crate) fn float_json(value: &Value) -> Option<String> {
    let (float, text) = match value {
        Value::Float32(float) => (f64::from(*float), format!("{float:?}")),
        Value::Float64(float) => (*float, format!("{float:?}")),
        _ => return None,
    };
    Some(float_literal(float).map_or(text, |word| format!("\"{word}\"")))
}

// Control characters go as escapes, because a one-line editor drops a line break.
fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for character in text.chars() {
        match character {
            '\\' | '\'' => out.extend(['\\', character]),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ if character.is_control() => {
                for byte in character.encode_utf8(&mut [0; 4]).bytes() {
                    out.push_str(&format!("\\x{byte:02x}"));
                }
            }
            _ => out.push(character),
        }
    }
    out.push('\'');
    out
}

// The cast stores `[300]` in an `Array(UInt8)` as 44 and a NULL in an `Array(String)` as `''`, so the text is read here.
pub(crate) fn read_array(text: &str, column: &ColumnType) -> Result<Value, EditParseError> {
    let parsed = ClickHouseType::parse(&column.name);
    let (mut plan, mut kind, mut dimensions) = (&parsed.plan, &parsed.column_type.kind, 0);
    while let (CellPlan::Array(inner), ColumnKind::Array { element }) = (plan, kind) {
        (plan, kind, dimensions) = (&**inner, &**element, dimensions + 1);
    }
    if dimensions == 0 {
        return Err(MALFORMED);
    }
    let (plan, nullable) = match plan {
        CellPlan::Nullable(inner) => (&**inner, true),
        plan => (plan, false),
    };
    let mut reader = Reader {
        chars: text.trim().chars().peekable(),
        element: ColumnType {
            name: plan.type_name(),
            kind: kind.clone(),
            catalog: None,
            dynamic_storage: false,
            read_form: ReadForm::Native,
        },
        nullable,
    };
    let array = reader.list(dimensions)?;
    match reader.chars.next() {
        None => Ok(array),
        Some(_) => Err(MALFORMED),
    }
}

struct Reader<'t> {
    chars: Peekable<Chars<'t>>,
    element: ColumnType,
    nullable: bool,
}

impl Reader<'_> {
    fn list(&mut self, dimensions: usize) -> Result<Value, EditParseError> {
        let mut items = Vec::new();
        self.chars.next_if_eq(&'[').ok_or(MALFORMED)?;
        self.skip_space();
        if self.chars.next_if_eq(&']').is_some() {
            return Ok(Value::Array(items));
        }
        loop {
            self.skip_space();
            items.push(match dimensions {
                1 => self.item()?,
                _ => self.list(dimensions - 1)?,
            });
            self.skip_space();
            match self.chars.next() {
                Some(',') => {}
                Some(']') => return Ok(Value::Array(items)),
                _ => return Err(MALFORMED),
            }
        }
    }

    fn item(&mut self) -> Result<Value, EditParseError> {
        if self.chars.next_if_eq(&'\'').is_some() {
            return parse_literal_text(&self.string()?, &self.element);
        }
        let in_word = |character: &char| !matches!(*character, ',' | ']') && !character.is_ascii_whitespace();
        let word: String = iter::from_fn(|| self.chars.next_if(in_word)).collect();
        if word.eq_ignore_ascii_case("null") {
            return match self.nullable {
                true => Ok(Value::Null),
                false => Err(EditParseError::Required),
            };
        }
        if word.is_empty() || !(self.element.kind.is_numeric() || matches!(self.element.kind, ColumnKind::Bool(_))) {
            return Err(MALFORMED);
        }
        parse_literal_text(&word, &self.element)
    }

    // An escape can name one byte of a character, so the text is checked at the end.
    fn string(&mut self) -> Result<String, EditParseError> {
        let mut bytes = Vec::new();
        loop {
            match self.chars.next().ok_or(MALFORMED)? {
                '\'' if self.chars.next_if_eq(&'\'').is_some() => bytes.push(b'\''),
                '\'' => return String::from_utf8(bytes).map_err(|_| MALFORMED),
                '\\' => self.escape(&mut bytes)?,
                character => push(character, &mut bytes),
            }
        }
    }

    fn escape(&mut self, bytes: &mut Vec<u8>) -> Result<(), EditParseError> {
        match self.chars.next().ok_or(MALFORMED)? {
            '0' => bytes.push(0),
            'a' => bytes.push(0x07),
            'b' => bytes.push(0x08),
            't' => bytes.push(b'\t'),
            'n' => bytes.push(b'\n'),
            'v' => bytes.push(0x0b),
            'f' => bytes.push(0x0c),
            'r' => bytes.push(b'\r'),
            'e' => bytes.push(0x1b),
            'x' => {
                let digits: String = self.chars.by_ref().take(2).collect();
                match tablepro_core::hex::decode(&digits).as_deref() {
                    Some(&[byte]) => bytes.push(byte),
                    _ => return Err(MALFORMED),
                }
            }
            // The server reads `\N` as nothing and keeps the backslash of an escape it does not know.
            'N' => {}
            character => {
                if !matches!(character, '\\' | '\'' | '"' | '`' | '/' | '=') && !character.is_ascii_control() {
                    bytes.push(b'\\');
                }
                push(character, bytes);
            }
        }
        Ok(())
    }

    fn skip_space(&mut self) {
        while self.chars.next_if(char::is_ascii_whitespace).is_some() {}
    }
}

fn push(character: char, bytes: &mut Vec<u8>) {
    bytes.extend_from_slice(character.encode_utf8(&mut [0; 4]).as_bytes());
}

#[cfg(test)]
mod tests {
    use tablepro_core::column::{IntegerKind, IntegerWidth};

    use super::*;

    fn read(type_name: &str, text: &str) -> Result<Value, EditParseError> {
        read_array(text, &ClickHouseType::parse(type_name).column_type)
    }

    fn rewritten(type_name: &str, text: &str) -> String {
        match read(type_name, text) {
            Ok(Value::Array(elements)) => array_text(&elements).expect("a text"),
            other => panic!("{type_name} {text}: {other:?}"),
        }
    }

    fn strings(texts: &[&str]) -> Result<Value, EditParseError> {
        Ok(Value::Array(
            texts.iter().map(|text| Value::Text((*text).to_owned())).collect(),
        ))
    }

    #[test]
    fn typed_text_is_read_as_the_server_reads_it() {
        for (type_name, typed, written) in [
            ("Array(UInt8)", " [ 1 ,2,\n3 ] ", "[1, 2, 3]"),
            ("Array(UInt8)", "['7']", "[7]"),
            ("Array(Nullable(String))", "['NULL', null]", "['NULL', NULL]"),
            ("Array(LowCardinality(Nullable(String)))", "[NULL]", "[NULL]"),
            ("Array(Array(Bool))", "[[], [TRUE, 0]]", "[[], [true, false]]"),
            (
                "SimpleAggregateFunction(groupArrayArray, Array(Date))",
                "['2024-02-29']",
                "['2024-02-29']",
            ),
            ("Array(Float64)", "[NaN, -inf, 1e2]", "[nan, -inf, 100]"),
            ("Array(IPv4)", "['127.0.0.1']", "['127.0.0.1']"),
        ] {
            assert_eq!(rewritten(type_name, typed), written, "{type_name}");
        }
    }

    #[test]
    fn a_string_keeps_its_characters_on_one_line() {
        let elements = [Value::Text("it's\\ `a`\r\n\t\0\u{7f}\u{85}".to_owned())];
        let text = array_text(&elements).expect("a text");

        assert_eq!(text, r"['it\'s\\ `a`\r\n\t\x00\x7f\xc2\x85']");
        assert_eq!(read("Array(String)", &text), Ok(Value::Array(elements.to_vec())));
        assert_eq!(
            read("Array(String)", r"['a''b', '\q\/\=\N\e\0', '\xc3\xa9']"),
            strings(&["a'b", "\\q/=\u{1b}\0", "é"])
        );
    }

    #[test]
    fn an_element_the_server_would_store_as_another_value_is_refused() {
        let kind = IntegerKind {
            width: IntegerWidth::W8,
            signed: false,
        };
        for (type_name, typed, refused) in [
            ("Array(UInt8)", "[300]", EditParseError::IntegerOutOfRange { kind }),
            ("Array(Date)", "['2024-02-30']", EditParseError::InvalidDate),
            ("Array(String)", "[NULL]", EditParseError::Required),
            (
                "Array(Array(Decimal(10, 2)))",
                "[[1.239]]",
                EditParseError::ScaleExceeded { scale: 2 },
            ),
            (
                "Array(DateTime64(3, 'UTC'))",
                "['2024-01-02 10:00:00.1234']",
                EditParseError::ScaleExceeded { scale: 3 },
            ),
        ] {
            assert_eq!(read(type_name, typed), Err(refused), "{type_name} {typed}");
        }
    }

    #[test]
    fn text_that_is_not_one_whole_array_of_its_type_is_refused() {
        for (type_name, typed) in [
            ("Array(Int8)", ""),
            ("Array(Int8)", "1, 2"),
            ("Array(Int8)", "[1"),
            ("Array(Int8)", "[1]]"),
            ("Array(Int8)", "[1,]"),
            ("Array(Int8)", "[1 2]"),
            ("Array(Int8)", "[[1]]"),
            ("Array(Array(Int8))", "[1]"),
            ("Array(String)", "[a]"),
            ("Array(String)", "['a]"),
            ("Array(String)", "['a' 'b']"),
            ("Array(String)", r"['\xff']"),
            ("Array(String)", r"['\x4g']"),
            ("Array(String)", "['a']) -- "),
            ("String", "['a']"),
        ] {
            assert!(read(type_name, typed).is_err(), "{type_name} {typed}");
        }
        assert_eq!(read("Array(String)", "{a}"), Err(MALFORMED));
    }
}
