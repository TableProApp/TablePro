use std::collections::HashMap;
use std::fmt;

use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer};
use serde_json::Value as JsonValue;
use thiserror::Error;

use crate::column::ColumnKind;
use crate::dialect::SqlDialect;
use crate::edit::{CellInput, parse_literal_text};
use crate::value::Value;

use super::{CsvRowError, ImportColumn, MAX_FIELDS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonImportFormat {
    /// A JSON array of objects (`[{"id": 1}, ...]`).
    Array,
    /// One JSON object per non-empty line (JSON Lines / NDJSON).
    Lines,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum JsonImportError {
    #[error("the file is not valid UTF-8 at byte {offset}")]
    NotUtf8 { offset: usize },

    #[error("the file could not be read as JSON")]
    Malformed { line: Option<u64> },

    #[error("expected a JSON array of objects")]
    ExpectedArray,

    #[error("line {line} must be a JSON object")]
    ExpectedObject { line: u64 },

    #[error("the file has no fields to import")]
    NoColumns,

    #[error("line {line} has more than {limit} fields")]
    TooManyFields { line: u64, limit: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonCell {
    /// The key was absent from this object, so the column keeps its default.
    Missing,
    /// The key was explicitly set to JSON `null`.
    Null,
    /// A JSON string value; kept distinct so JSON/JSONB columns preserve quotes.
    String(String),
    /// Scalar text (numbers, booleans) or compact JSON for nested values.
    Text(String),
}

impl JsonCell {
    /// Preview display text matching the grid/import dialogs.
    pub fn preview_text(&self) -> String {
        match self {
            Self::Missing | Self::Null => String::new(),
            Self::String(text) | Self::Text(text) => text.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct JsonSheet {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<JsonCell>>,
    /// 1-based record index for arrays, or 1-based file line number for JSON Lines.
    pub lines: Vec<usize>,
    pub truncated: bool,
}

/// Reads `bytes` as a JSON array of objects or JSON Lines. `limit` caps the rows returned for previews.
pub fn read_json(bytes: &[u8], format: JsonImportFormat, limit: Option<usize>) -> Result<JsonSheet, JsonImportError> {
    let text = std::str::from_utf8(bytes).map_err(|error| JsonImportError::NotUtf8 {
        offset: error.valid_up_to(),
    })?;
    let mut header_index: HashMap<String, usize> = HashMap::new();
    let mut headers: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<JsonCell>> = Vec::new();
    let mut lines: Vec<usize> = Vec::new();
    let mut truncated = false;

    match format {
        JsonImportFormat::Array => {
            let (items, more) = deserialize_array(text, limit)?;
            truncated = more;
            for (index, item) in items.into_iter().enumerate() {
                let record = index + 1;
                let JsonRecord::Object(entries) = item else {
                    return Err(JsonImportError::ExpectedObject { line: record as u64 });
                };
                push_object(
                    entries,
                    record as u64,
                    &mut header_index,
                    &mut headers,
                    &mut rows,
                    &mut lines,
                )?;
            }
        }
        JsonImportFormat::Lines => {
            for (index, raw_line) in text.lines().enumerate() {
                let trimmed = raw_line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(limit) = limit
                    && rows.len() >= limit
                {
                    truncated = true;
                    break;
                }
                let line_number = index + 1;
                let item: JsonRecord = serde_json::from_str(trimmed).map_err(|_| JsonImportError::Malformed {
                    line: Some(line_number as u64),
                })?;
                let JsonRecord::Object(entries) = item else {
                    return Err(JsonImportError::ExpectedObject {
                        line: line_number as u64,
                    });
                };
                push_object(
                    entries,
                    line_number as u64,
                    &mut header_index,
                    &mut headers,
                    &mut rows,
                    &mut lines,
                )?;
            }
        }
    }

    if headers.is_empty() && !rows.is_empty() {
        return Err(JsonImportError::NoColumns);
    }

    // Pad earlier rows so every row matches `headers.len()` with `Missing` for later-discovered keys.
    let width = headers.len();
    for row in &mut rows {
        if row.len() < width {
            row.resize(width, JsonCell::Missing);
        }
    }

    Ok(JsonSheet {
        headers,
        rows,
        lines,
        truncated,
    })
}

fn line_at(text: &str, offset: usize) -> u64 {
    text.as_bytes()
        .iter()
        .take(offset)
        .filter(|byte| **byte == b'\n')
        .count() as u64
        + 1
}

fn deserialize_array(text: &str, limit: Option<usize>) -> Result<(Vec<JsonRecord>, bool), JsonImportError> {
    let mut offset = text.len() - text.trim_start().len();
    let Some(first) = text.as_bytes().get(offset).copied() else {
        return Err(JsonImportError::Malformed { line: Some(1) });
    };
    if first != b'[' {
        return match serde_json::from_str::<de::IgnoredAny>(text) {
            Ok(_) => Err(JsonImportError::ExpectedArray),
            Err(error) => Err(JsonImportError::Malformed {
                line: Some(error.line() as u64),
            }),
        };
    }
    offset += 1;
    let mut items = Vec::new();
    let mut expect_item = false;
    loop {
        let rest = text[offset..].trim_start();
        offset = text.len() - rest.len();
        let Some(next) = rest.as_bytes().first().copied() else {
            return Err(JsonImportError::Malformed {
                line: Some(line_at(text, offset)),
            });
        };
        if next == b']' && !expect_item {
            offset += 1;
            if !text[offset..].trim().is_empty() {
                return Err(JsonImportError::Malformed {
                    line: Some(line_at(text, offset)),
                });
            }
            return Ok((items, false));
        }
        if let Some(limit) = limit
            && items.len() >= limit
        {
            return Ok((items, true));
        }
        let mut stream = serde_json::Deserializer::from_str(rest).into_iter::<JsonRecord>();
        let Some(result) = stream.next() else {
            return Err(JsonImportError::Malformed {
                line: Some(line_at(text, offset)),
            });
        };
        let item = result.map_err(|error| JsonImportError::Malformed {
            line: Some(line_at(text, offset) + error.line() as u64 - 1),
        })?;
        offset += stream.byte_offset();
        items.push(item);

        let after = text[offset..].trim_start();
        offset = text.len() - after.len();
        match after.as_bytes().first().copied() {
            Some(b',') => {
                offset += 1;
                expect_item = true;
            }
            Some(b']') => {
                offset += 1;
                if !text[offset..].trim().is_empty() {
                    return Err(JsonImportError::Malformed {
                        line: Some(line_at(text, offset)),
                    });
                }
                return Ok((items, false));
            }
            _ => {
                return Err(JsonImportError::Malformed {
                    line: Some(line_at(text, offset)),
                });
            }
        }
    }
}

enum JsonRecord {
    // Preserves file key order instead of sorting through serde_json::Map.
    Object(Vec<(String, JsonValue)>),
    Other,
}

impl<'de> Deserialize<'de> for JsonRecord {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct RecordVisitor;

        impl<'de> Visitor<'de> for RecordVisitor {
            type Value = JsonRecord;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
            where
                A: MapAccess<'de>,
            {
                let mut entries = Vec::new();
                while let Some((key, value)) = map.next_entry::<String, JsonValue>()? {
                    entries.push((key, value));
                }
                Ok(JsonRecord::Object(entries))
            }

            fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                while seq.next_element::<de::IgnoredAny>()?.is_some() {}
                Ok(JsonRecord::Other)
            }

            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(JsonRecord::Other)
            }

            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(JsonRecord::Other)
            }

            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(JsonRecord::Other)
            }

            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(JsonRecord::Other)
            }

            fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                Ok(JsonRecord::Other)
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(JsonRecord::Other)
            }
        }

        deserializer.deserialize_any(RecordVisitor)
    }
}

fn push_object(
    entries: Vec<(String, JsonValue)>,
    line: u64,
    header_index: &mut HashMap<String, usize>,
    headers: &mut Vec<String>,
    rows: &mut Vec<Vec<JsonCell>>,
    lines: &mut Vec<usize>,
) -> Result<(), JsonImportError> {
    let mut row = vec![JsonCell::Missing; headers.len()];
    for (key, value) in entries {
        let index = if let Some(&existing) = header_index.get(&key) {
            existing
        } else {
            if headers.len() >= MAX_FIELDS {
                return Err(JsonImportError::TooManyFields {
                    line,
                    limit: MAX_FIELDS,
                });
            }
            let next = headers.len();
            headers.push(key.clone());
            header_index.insert(key, next);
            row.push(JsonCell::Missing);
            next
        };
        row[index] = to_json_cell(value);
    }
    rows.push(row);
    lines.push(line as usize);
    Ok(())
}

fn to_json_cell(value: JsonValue) -> JsonCell {
    match value {
        JsonValue::Null => JsonCell::Null,
        JsonValue::Bool(flag) => JsonCell::Text(if flag { "true" } else { "false" }.to_owned()),
        JsonValue::Number(number) => JsonCell::Text(number.to_string()),
        JsonValue::String(text) => JsonCell::String(text),
        nested @ (JsonValue::Array(_) | JsonValue::Object(_)) => {
            JsonCell::Text(serde_json::to_string(&nested).unwrap_or_default())
        }
    }
}

/// Converts one JSON record into `CellInput`s for `plan_import`.
pub fn json_row_to_cells(
    row: &[JsonCell],
    mapping: &[Option<usize>],
    columns: &[ImportColumn],
    line: usize,
    dialect: &dyn SqlDialect,
) -> Result<Vec<CellInput>, CsvRowError> {
    columns
        .iter()
        .zip(mapping)
        .map(|(column, field)| {
            let Some(cell) = field.filter(|_| !column.server_filled).and_then(|index| row.get(index)) else {
                return Ok(CellInput::Default);
            };
            match cell {
                JsonCell::Missing => Ok(CellInput::Default),
                JsonCell::Null => {
                    if !column.info.nullable && !column.info.default.is_none() {
                        Ok(CellInput::Default)
                    } else {
                        Ok(CellInput::Value(Value::Null))
                    }
                }
                JsonCell::String(text) => {
                    let parsed = if matches!(column.info.column_type.kind, ColumnKind::Json { .. }) {
                        // Preserve quotes so strings like "123" stay JSON strings instead of becoming numbers.
                        let encoded = serde_json::to_string(text).unwrap_or_default();
                        parse_literal_text(&encoded, &column.info.column_type).map(CellInput::Value)
                    } else if text.is_empty() && column.info.column_type.kind.accepts_empty_string() {
                        Ok(CellInput::Value(Value::Text(String::new())))
                    } else {
                        parse_literal_text(text, &column.info.column_type).map(CellInput::Value)
                    };
                    parsed
                        .and_then(|input| {
                            if let CellInput::Value(value) = &input {
                                dialect.refuse_misfit(value, &column.info.column_type)?;
                            }
                            Ok(input)
                        })
                        .map_err(|reason| CsvRowError {
                            line,
                            column: column.info.name.clone(),
                            text: text.clone(),
                            reason,
                        })
                }
                JsonCell::Text(text) => {
                    let parsed = if text.is_empty() && column.info.column_type.kind.accepts_empty_string() {
                        Ok(CellInput::Value(Value::Text(String::new())))
                    } else {
                        parse_literal_text(text, &column.info.column_type).map(CellInput::Value)
                    };
                    parsed
                        .and_then(|input| {
                            if let CellInput::Value(value) = &input {
                                dialect.refuse_misfit(value, &column.info.column_type)?;
                            }
                            Ok(input)
                        })
                        .map_err(|reason| CsvRowError {
                            line,
                            column: column.info.name.clone(),
                            text: text.clone(),
                            reason,
                        })
                }
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn array_import_preserves_missing_null_scalars_and_nested_json() {
        let input = br#"[
            {"id": 1, "name": "Ada", "meta": {"role": "admin"}, "tags": ["a", "b"]},
            {"id": 2, "name": null, "active": true}
        ]"#;

        let sheet = read_json(input, JsonImportFormat::Array, None).unwrap();

        assert_eq!(sheet.headers, ["id", "name", "meta", "tags", "active"]);
        assert_eq!(sheet.lines, [1, 2]);
        assert!(!sheet.truncated);
        assert_eq!(
            sheet.rows[0],
            [
                JsonCell::Text("1".to_owned()),
                JsonCell::String("Ada".to_owned()),
                JsonCell::Text(r#"{"role":"admin"}"#.to_owned()),
                JsonCell::Text(r#"["a","b"]"#.to_owned()),
                JsonCell::Missing,
            ]
        );
        assert_eq!(
            sheet.rows[1],
            [
                JsonCell::Text("2".to_owned()),
                JsonCell::Null,
                JsonCell::Missing,
                JsonCell::Missing,
                JsonCell::Text("true".to_owned()),
            ]
        );
    }

    #[test]
    fn json_lines_skips_blank_lines_and_keeps_exact_line_numbers() {
        let input = b"\n{\"id\": 1}\n\n{\"id\": 2, \"note\": \"hi\"}\n";

        let sheet = read_json(input, JsonImportFormat::Lines, None).unwrap();

        assert_eq!(sheet.headers, ["id", "note"]);
        assert_eq!(sheet.lines, [2, 4]);
        assert_eq!(sheet.rows[0], [JsonCell::Text("1".to_owned()), JsonCell::Missing]);
        assert_eq!(
            sheet.rows[1],
            [JsonCell::Text("2".to_owned()), JsonCell::String("hi".to_owned())]
        );
    }

    #[test]
    fn json_lines_reports_bad_line_and_non_object_elements() {
        assert_eq!(
            read_json(b"{\"id\":1}\nnot json\n", JsonImportFormat::Lines, None).unwrap_err(),
            JsonImportError::Malformed { line: Some(2) }
        );
        assert_eq!(
            read_json(b"{\"id\":1}\n[1,2]\n", JsonImportFormat::Lines, None).unwrap_err(),
            JsonImportError::ExpectedObject { line: 2 }
        );
        assert_eq!(
            read_json(br#"{"id":1}"#, JsonImportFormat::Array, None).unwrap_err(),
            JsonImportError::ExpectedArray
        );
    }

    #[test]
    fn preview_truncates_and_empty_array_returns_empty_sheet() {
        let input = br#"[{"id":1},{"id":2},{"id":3}]"#;
        let preview = read_json(input, JsonImportFormat::Array, Some(2)).unwrap();
        assert_eq!(preview.rows.len(), 2);
        assert!(preview.truncated);

        let empty = read_json(b"[]", JsonImportFormat::Array, None).unwrap();
        assert!(empty.rows.is_empty());
        assert!(!empty.truncated);

        // Preview stops after `limit` elements and does not parse malformed elements past the window.
        let streaming = br#"[{"id":1},{"id":2},not_json]"#;
        let stopped = read_json(streaming, JsonImportFormat::Array, Some(1)).unwrap();
        assert_eq!(stopped.rows.len(), 1);
        assert!(stopped.truncated);
    }

    #[test]
    fn duplicate_keys_keep_last_value_and_row_to_cells_handles_defaults_nulls_and_json_strings() {
        use crate::column::{ColumnDefault, ColumnInfo, ColumnType, IntegerKind, IntegerWidth, ReadForm, TextLength};
        use crate::dialect::TestDialect;
        use crate::value::JsonText;

        let dup = read_json(br#"[{"id":1,"id":2}]"#, JsonImportFormat::Array, None).unwrap();
        assert_eq!(dup.headers, ["id"]);
        assert_eq!(dup.rows[0], [JsonCell::Text("2".to_owned())]);

        let col =
            |name: &str, kind: ColumnKind, nullable: bool, default: ColumnDefault, server_filled: bool| ImportColumn {
                info: ColumnInfo {
                    name: name.to_owned(),
                    column_type: ColumnType {
                        name: name.to_owned(),
                        kind,
                        catalog: None,
                        dynamic_storage: true,
                        read_form: ReadForm::Native,
                    },
                    nullable,
                    primary_key: false,
                    is_auto_increment: false,
                    is_generated: false,
                    partition_scoped: false,
                    default,
                    comment: None,
                },
                server_filled,
            };

        let i64_kind = ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W64,
            signed: true,
        });
        let columns = [
            col("id", i64_kind.clone(), false, ColumnDefault::None, true),
            col("count", i64_kind, false, ColumnDefault::Unseen, false),
            col(
                "note",
                ColumnKind::Text {
                    length: TextLength::Unbounded,
                },
                true,
                ColumnDefault::None,
                false,
            ),
            col(
                "payload",
                ColumnKind::Json { binary: false },
                true,
                ColumnDefault::None,
                false,
            ),
        ];
        let dialect = TestDialect::default();

        let cells = json_row_to_cells(
            &[
                JsonCell::Text("99".to_owned()),
                JsonCell::Null,
                JsonCell::String(String::new()),
                JsonCell::String("123".to_owned()),
            ],
            &[Some(0), Some(1), Some(2), Some(3)],
            &columns,
            1,
            &dialect,
        )
        .unwrap();
        assert_eq!(
            cells,
            [
                CellInput::Default,
                CellInput::Default,
                CellInput::Value(Value::Text(String::new())),
                CellInput::Value(Value::Json(JsonText::parse(r#""123""#.to_owned()).unwrap())),
            ]
        );

        let missing_and_null = json_row_to_cells(
            &[JsonCell::Missing, JsonCell::Null],
            &[None, Some(0), Some(1), None],
            &columns,
            2,
            &dialect,
        )
        .unwrap();
        assert_eq!(
            missing_and_null,
            [
                CellInput::Default,
                CellInput::Default,
                CellInput::Value(Value::Null),
                CellInput::Default,
            ]
        );

        let bad_int = json_row_to_cells(
            &[JsonCell::String(String::new())],
            &[None, Some(0), None, None],
            &columns,
            3,
            &dialect,
        )
        .unwrap_err();
        assert_eq!(bad_int.line, 3);
        assert_eq!(bad_int.column, "count");
    }

    #[test]
    fn invalid_utf8_and_too_many_fields_are_refused() {
        assert_eq!(
            read_json(&[0xff, 0xfe], JsonImportFormat::Array, None).unwrap_err(),
            JsonImportError::NotUtf8 { offset: 0 }
        );

        let mut wide = String::from("{");
        for i in 0..=MAX_FIELDS {
            if i > 0 {
                wide.push(',');
            }
            wide.push_str(&format!("\"c{i}\":1"));
        }
        wide.push('}');
        assert_eq!(
            read_json(wide.as_bytes(), JsonImportFormat::Lines, None).unwrap_err(),
            JsonImportError::TooManyFields {
                line: 1,
                limit: MAX_FIELDS,
            }
        );
    }
}
