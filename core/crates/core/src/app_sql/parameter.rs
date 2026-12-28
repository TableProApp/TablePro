use chrono::NaiveDate;

use super::AppSqlError;
use crate::column::{BoolStorage, ColumnDefault, ColumnInfo, ColumnKind, ColumnType, ReadForm, TextLength};
use crate::dialect::SqlDialect;
use crate::edit::{EditParseError, parse_literal_text};
use crate::value::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppValue {
    Null,
    Text(String),
    Bytes(Vec<u8>),
}

// What the person said a value is, where no column does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppValueKind {
    Text,
    Number,
    Boolean,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppParameter {
    pub value: AppValue,
    pub kind: Option<AppValueKind>,
    // The type of the column it goes into or is compared with, which counts before `kind`.
    pub type_name: Option<String>,
}

impl AppParameter {
    pub fn untyped(value: AppValue) -> Self {
        Self {
            value,
            kind: None,
            type_name: None,
        }
    }

    pub fn literal(&self, dialect: &dyn SqlDialect) -> Result<String, AppSqlError> {
        let (value, column) = self.read(dialect);
        Ok(dialect.literal(&value, &column.column_type)?)
    }

    pub(super) fn read(&self, dialect: &dyn SqlDialect) -> (Value, ColumnInfo) {
        let (value, column_type) = match (&self.value, &self.type_name) {
            (AppValue::Null, _) => (Value::Null, plain(TEXT)),
            (AppValue::Bytes(bytes), _) => (Value::Bytes(bytes.clone()), plain(BYTES)),
            (AppValue::Text(text), Some(name)) => typed_text(text, name, dialect),
            (AppValue::Text(text), None) => said_text(text, self.kind, dialect),
        };
        (value, column(column_type))
    }
}

const TEXT: ColumnKind = ColumnKind::Text {
    length: TextLength::Unbounded,
};
const BYTES: ColumnKind = ColumnKind::Bytes {
    length: TextLength::Unbounded,
};
const NUMBER: ColumnKind = ColumnKind::Decimal {
    precision: None,
    scale: None,
};

// Text the type does not take goes to the server as it is, which knows what is wrong with it.
pub(super) fn typed_text(text: &str, type_name: &str, dialect: &dyn SqlDialect) -> (Value, ColumnType) {
    let Ok(column) = dialect.parse_type(type_name) else {
        return (Value::Text(text.to_owned()), plain(TEXT));
    };
    if is_dated(&column) && has_short_year(text) {
        return (Value::Text(text.to_owned()), plain(TEXT));
    }
    match parse_literal_text(text, &column) {
        Ok(value) => (value, column),
        // A moment in the session's zone, which the server knows.
        Err(EditParseError::OffsetRequired) => (Value::Text(text.to_owned()), column),
        Err(EditParseError::InvalidOffsetTimestamp) if is_date_alone(text) => (Value::Text(text.to_owned()), column),
        // `1.5` for a NUMBER(10,0), which the server rounds.
        Err(_) if column.kind.is_numeric() => {
            number(text.trim()).unwrap_or_else(|| (Value::Text(text.to_owned()), plain(TEXT)))
        }
        Err(_) => (Value::Text(text.to_owned()), plain(TEXT)),
    }
}

fn is_dated(column: &ColumnType) -> bool {
    matches!(column.kind, ColumnKind::Date | ColumnKind::Timestamp { .. })
}

// `31-12-24` parses as the year 31. Which century it means, or which part is the year, is the session's to say.
fn has_short_year(text: &str) -> bool {
    let text = text.trim();
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let year = digits.bytes().take_while(u8::is_ascii_digit).count();
    (1..4).contains(&year)
}

fn is_date_alone(text: &str) -> bool {
    NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").is_ok()
}

pub(super) fn said_text(text: &str, kind: Option<AppValueKind>, dialect: &dyn SqlDialect) -> (Value, ColumnType) {
    let read = match kind {
        Some(AppValueKind::Text) => None,
        Some(AppValueKind::Number) => number(text.trim()),
        Some(AppValueKind::Boolean) if dialect.has_boolean_type() => boolean(text.trim()),
        Some(AppValueKind::Boolean) => None,
        // No number reads as `00123` or `-007`: such text is a code.
        None => Some(text).filter(|text| !opens_with_padding(text)).and_then(number),
    };
    read.unwrap_or_else(|| (Value::Text(text.to_owned()), plain(TEXT)))
}

// Longer text of digits alone is a document or a code, which no engine keeps as a number.
const LONGEST_NUMBER: usize = 128;

fn number(text: &str) -> Option<(Value, ColumnType)> {
    if text.len() > LONGEST_NUMBER {
        return None;
    }
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let spelled = digits.starts_with(|first: char| first.is_ascii_digit() || first == '.')
        && digits.contains(|character: char| character.is_ascii_digit());
    let value = spelled.then(|| parse_literal_text(text, &plain(NUMBER)).ok())??;
    Some((value, plain(NUMBER)))
}

fn boolean(text: &str) -> Option<(Value, ColumnType)> {
    let flag = match text.to_ascii_lowercase().as_str() {
        "true" | "t" | "yes" | "y" | "on" | "1" => true,
        "false" | "f" | "no" | "n" | "off" | "0" => false,
        _ => return None,
    };
    Some((Value::Bool(flag), plain(ColumnKind::Bool(BoolStorage::Native))))
}

fn opens_with_padding(text: &str) -> bool {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    matches!(digits.as_bytes(), [b'0', next, ..] if next.is_ascii_digit())
}

fn plain(kind: ColumnKind) -> ColumnType {
    ColumnType {
        name: String::new(),
        kind,
        catalog: None,
        dynamic_storage: false,
        read_form: ReadForm::Native,
    }
}

pub(super) fn column(column_type: ColumnType) -> ColumnInfo {
    ColumnInfo {
        name: String::new(),
        column_type,
        nullable: true,
        primary_key: false,
        is_auto_increment: false,
        is_generated: false,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: None,
    }
}
