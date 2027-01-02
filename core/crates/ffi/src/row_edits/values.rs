use tablepro_core::Value;
use tablepro_core::column::{BoolStorage, ColumnDefault, ColumnInfo, ColumnKind, ReadForm, ResultColumn, TextLength};
use tablepro_core::dialect::{BindTarget, SqlDialect};
use tablepro_core::document::OBJECT_ID_TYPE;
use tablepro_core::edit::{
    CellInput, EditContext, EditParseError, EditText, ReadOnlyReason, array_from_json, edit_text_with, exact_double,
    parse_edit_text, parse_edit_text_with, parse_untyped_number, read_only_reason, read_only_reason_for,
    value_for_column,
};
use tablepro_core::export::value_to_text;
use tablepro_core::hex::encode_lower;
use tablepro_core::sql_syntax::SqlGrammar;
use tablepro_core::value::{JsonText, OtherValue, UndecodableReason, UndecodedValue};

use super::{CellEdit, PendingCell, PendingKind, StorageClass};
use crate::error::CoreError;
use crate::results::{ResultSet, ValueKind};

// What the user put in a cell, as a value of the column. `read` is the value the row holds, whose type typed text keeps
// where the column's own does not decide it.
pub(super) fn cell_input(
    column: &ColumnInfo,
    edit: &CellEdit,
    context: EditContext,
    read: Option<&Value>,
    dialect: Option<&dyn SqlDialect>,
) -> Result<CellInput, EditParseError> {
    let typed = |text: &str| parse_edit_text_with(text, column, context, read, dialect);
    match edit {
        CellEdit::Text { text } => typed(text),
        CellEdit::Null if column.nullable => Ok(CellInput::Value(Value::Null)),
        CellEdit::Null => Err(EditParseError::Required),
        CellEdit::Default => Ok(CellInput::Default),
        CellEdit::Float { value } if keeps_float_storage(column) => exact_float(value)
            .map(|value| CellInput::Value(Value::Float64(value)))
            .ok_or(EditParseError::InvalidFloat),
        CellEdit::Float { value } => typed(value),
        CellEdit::Stored { value, storage } => match kept_as(column, value, *storage) {
            Some(kept) => Ok(CellInput::Value(kept)),
            None => typed(value),
        },
        CellEdit::Toggle { value } => match column.column_type.kind {
            ColumnKind::Bool(BoolStorage::Native) => Ok(CellInput::Value(Value::Bool(*value))),
            ColumnKind::Bool(BoolStorage::Integer) => Ok(CellInput::Value(Value::Int(i64::from(*value)))),
            // The column changed type since the edit was kept.
            _ => typed(if *value { "true" } else { "false" }),
        },
        CellEdit::Bytes { bytes } => match column.column_type.kind {
            ColumnKind::Bytes { .. } => Ok(CellInput::Value(Value::Bytes(bytes.clone()))),
            _ => Err(EditParseError::NotEditable(
                read_only_reason_for(&column.column_type.kind, dialect).unwrap_or(ReadOnlyReason::Bytes),
            )),
        },
    }
}

pub(super) fn pending_cell(
    input: &CellInput,
    column: Option<&ColumnInfo>,
    dialect: Option<&dyn SqlDialect>,
) -> PendingCell {
    match input {
        CellInput::Value(Value::Null) => PendingCell {
            kind: PendingKind::Null,
            text: String::new(),
            float: false,
            toggle: false,
            storage: StorageClass::Declared,
            byte_length: None,
        },
        CellInput::Value(Value::Bytes(bytes))
            if column.is_some_and(|column| matches!(column.column_type.kind, ColumnKind::Bytes { .. })) =>
        {
            PendingCell {
                kind: PendingKind::Value,
                text: hex_head(bytes),
                float: false,
                toggle: false,
                storage: StorageClass::Declared,
                byte_length: Some(bytes.len() as u64),
            }
        }
        CellInput::Value(value) => PendingCell {
            kind: PendingKind::Value,
            text: pending_text(value, column, dialect).unwrap_or_default(),
            float: matches!(value, Value::Float64(_)) && column.is_some_and(keeps_float_storage),
            toggle: matches!(value, Value::Bool(_))
                && column.is_some_and(|column| matches!(column.column_type.kind, ColumnKind::Bool(_))),
            storage: match column {
                // `float` marks a double.
                Some(column) if column.column_type.stores_any_type() && !matches!(value, Value::Float64(_)) => {
                    StorageClass::of(value)
                }
                _ => StorageClass::Declared,
            },
            byte_length: None,
        },
        CellInput::Default | CellInput::Expression(_) => PendingCell {
            kind: PendingKind::Default,
            text: String::new(),
            float: false,
            toggle: false,
            storage: StorageClass::Declared,
            byte_length: None,
        },
    }
}

impl StorageClass {
    pub(crate) fn of(value: &Value) -> Self {
        match value {
            Value::Int32(_) | Value::Int(_) | Value::UInt(_) => Self::Integer,
            Value::Float32(_) | Value::Float64(_) => Self::Real,
            Value::Text(_) => Self::Text,
            // A DECIMAL column of SQLite keeps a number as one of the two above.
            Value::Decimal(decimal) => {
                parse_untyped_number(&decimal.to_string()).map_or(Self::Declared, |number| Self::of(&number))
            }
            _ => Self::Declared,
        }
    }
}

// None where the column's own type decides, or the text is not of that class.
fn kept_as(column: &ColumnInfo, text: &str, storage: StorageClass) -> Option<Value> {
    if !column.column_type.stores_any_type() {
        return None;
    }
    match storage {
        StorageClass::Declared => None,
        StorageClass::Integer => text.parse().ok().map(Value::Int),
        // A key can be typed in another form than the double prints, such as 1.50, but never as a number it would round.
        StorageClass::Real => exact_float(text)
            .or_else(|| exact_double(text).filter(|real| real.is_finite()))
            .map(Value::Float64),
        StorageClass::Text => Some(Value::Text(text.to_owned())),
    }
}

pub(super) const HEAD_BYTES: usize = 64;

// A value's first bytes: the whole of one loaded from a file is megabytes of hex no one reads.
pub(super) fn hex_head(bytes: &[u8]) -> String {
    format!("0x{}", encode_lower(&bytes[..bytes.len().min(HEAD_BYTES)]))
}

// The editor of an unsaved cell starts from this text, so an array has the form it is typed in.
fn pending_text(value: &Value, column: Option<&ColumnInfo>, dialect: Option<&dyn SqlDialect>) -> Option<String> {
    if let (Value::Array(_), Some(column)) = (value, column)
        && let EditText::Editable(text) = edit_text_with(value, &column.column_type, dialect)
    {
        return Some(text);
    }
    value_to_text(value)
}

// A column whose storage class follows each value and whose type is not a float, as SQLite's of no declared type: typed
// text binds there as text, so a double read from it is copied, and put back, as the double.
pub(super) fn keeps_float_storage(column: &ColumnInfo) -> bool {
    column.column_type.dynamic_storage && !matches!(column.column_type.kind, ColumnKind::Float(_))
}

// The double `value_to_text` wrote as this text, and no other text: Rust prints a finite double's shortest round trip.
pub(super) fn exact_float(text: &str) -> Option<f64> {
    let value = match text {
        "NaN" => f64::NAN,
        "Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        _ => text.parse::<f64>().ok().filter(|value| value.is_finite())?,
    };
    (value_to_text(&Value::Float64(value)).as_deref() == Some(text)).then_some(value)
}

// The values a copy takes, as Duplicate copies them: every column but the key and what the server fills, each from its
// pending edit where `edited` says the column has one.
pub(super) fn copies_exactly(
    dialect: Option<&dyn SqlDialect>,
    read: &[ResultColumn],
    columns: &[ColumnInfo],
    rows: &ResultSet,
    row: u64,
    edited: impl Fn(usize) -> bool,
) -> bool {
    columns
        .iter()
        .enumerate()
        .filter(|(_, column)| !column.primary_key && !filled_by_server(column))
        .all(|(index, _)| edited(index) || copied_value(dialect, read, columns, rows, row, index).is_some())
}

// The value a copy of `row` writes in column `index`, or None where none names the stored value exactly: what
// `shown_value` reads, but for a value the server rounded.
pub(super) fn copied_value(
    dialect: Option<&dyn SqlDialect>,
    read: &[ResultColumn],
    columns: &[ColumnInfo],
    rows: &ResultSet,
    row: u64,
    index: usize,
) -> Option<Value> {
    let rounded = read.get(index)?.column_type.read_form == ReadForm::Rounded;
    shown_value(dialect, read, columns, rows, row, index).filter(|value| value.is_null() || !rounded)
}

// The value a cell shows, as its column's own type. A key matches only what `stored_value` reads, but this also takes
// the text of a float or JSON value read typed, as typing it would, where the column is of that type, and the server's
// own text for a type the server declared, such as hstore; a value of another type than its column's (a document store's
// sampled schema), and one the driver could not decode, name nothing.
fn shown_value(
    dialect: Option<&dyn SqlDialect>,
    read: &[ResultColumn],
    columns: &[ColumnInfo],
    rows: &ResultSet,
    row: u64,
    index: usize,
) -> Option<Value> {
    let column = columns.get(index)?;
    let read_type = &read.get(index)?.column_type;
    let as_read = || {
        value_for_column(&rows.driver_value(row, index)?, read_type, &column.column_type)
            .filter(|value| writes_back(dialect, value, column))
    };
    if read_only_reason(&column.column_type.kind).is_some() {
        return as_read();
    }
    if let Some(value) = rows.stored_value(row, index) {
        return value_for_column(&value, read_type, &column.column_type);
    }
    let kind = rows.cell_kind(row, index)??;
    if kind == ValueKind::Undecodable {
        return None;
    }
    if kind == ValueKind::Other && column.column_type.catalog.is_some() {
        return as_read();
    }
    // A document store's JSON column has no declared type, and its text is extended JSON, where a document holding
    // only `$numberLong` would save as a number: only a JSON type the server declared copies by its text.
    let typed = match kind {
        ValueKind::Float => matches!(column.column_type.kind, ColumnKind::Float(_)),
        ValueKind::Json => {
            matches!(column.column_type.kind, ColumnKind::Json { .. }) && column.column_type.catalog.is_some()
        }
        _ => false,
    };
    if !typed {
        // Text typed into a column of no declared type binds as text, so a REAL would come back as TEXT: a float
        // keeps the double it was read as, and any other value there has no copy that keeps its storage class.
        let untyped = kind == ValueKind::Float && keeps_float_storage(column);
        return untyped.then(|| rows.copy_value(row, index));
    }
    let text = rows.full_text(row, index)??;
    let read_value = rows.copy_value(row, index);
    match parse_edit_text(&text, column, EditContext::InsertDraft, Some(&read_value)) {
        Ok(CellInput::Value(value)) if !value.is_null() => {
            (kind != ValueKind::Float || same_double(&value, &read_value)).then_some(value)
        }
        _ => None,
    }
}

// Whether a save writes a value back as it was read, and neither refuses it nor stores another. The literal is asked
// too: DuckDB binds the text of a UNION, which names no member, and refuses it as a literal.
fn writes_back(dialect: Option<&dyn SqlDialect>, value: &Value, column: &ColumnInfo) -> bool {
    if value.is_null() {
        return true;
    }
    let Some(dialect) = dialect else {
        return false;
    };
    let loses = match column.column_type.kind {
        // The read does not say which type the variant held.
        ColumnKind::Variant => true,
        // SQL Server prints a shape without its reference system.
        ColumnKind::Spatial => dialect.grammar().lexes_like() == SqlGrammar::MsSql,
        _ => false,
    };
    !loses
        && dialect.literal(value, &column.column_type).is_ok()
        && dialect
            .placeholder(0, value.clone(), BindTarget::Column(column))
            .is_ok()
}

// A copied cell of a kind with no editor, such as a blob, from the text the overlay gave for it: a relaunch
// puts a new row back cell by cell. Only text that names the value exactly comes back, and only one the save can bind.
pub(super) fn copied_back(dialect: Option<&dyn SqlDialect>, column: &ColumnInfo, edit: &CellEdit) -> Option<CellInput> {
    if filled_by_server(column) || read_only_reason_for(&column.column_type.kind, dialect).is_none() {
        return None;
    }
    let text = match edit {
        CellEdit::Null if column.nullable => return Some(CellInput::Value(Value::Null)),
        CellEdit::Default => return Some(CellInput::Default),
        CellEdit::Text { text } => text,
        // A file's bytes are checked as in a stored row, against the column's length too.
        CellEdit::Null
        | CellEdit::Float { .. }
        | CellEdit::Stored { .. }
        | CellEdit::Toggle { .. }
        | CellEdit::Bytes { .. } => return None,
    };
    let server_text = || {
        Value::Other(Box::new(OtherValue {
            type_name: column.column_type.name.clone(),
            text: text.clone(),
        }))
    };
    let hex_bytes = || tablepro_core::hex::decode(text.strip_prefix("0x")?).map(Value::Bytes);
    let value = match (&column.column_type.kind, column.column_type.read_form) {
        (ColumnKind::Bytes { .. }, _) => hex_bytes()?,
        // An array whose first index is not 1 is the server's own text, not a list.
        (ColumnKind::Array { .. }, ReadForm::Native) => {
            array_from_json(text, &column.column_type).unwrap_or_else(server_text)
        }
        (ColumnKind::Spatial, ReadForm::Native) => hex_bytes().unwrap_or_else(server_text),
        _ => server_text(),
    };
    (value_to_text(&value).as_ref() == Some(text) && writes_back(dialect, &value, column))
        .then_some(CellInput::Value(value))
}

// Whether a float parsed from its text is the double it was read as, bit for bit: text names no NaN's sign or
// payload, and a width the column no longer has can round.
fn same_double(parsed: &Value, read: &Value) -> bool {
    let Value::Float64(read) = read else {
        return false;
    };
    match parsed {
        Value::Float32(parsed) => f64::from(*parsed).to_bits() == read.to_bits(),
        Value::Float64(parsed) => parsed.to_bits() == read.to_bits(),
        _ => false,
    }
}

// The value an edit takes its type from, where `stored_value` names none: a float, and in a document store's sampled
// column a date, a document or an ObjectId, which that column's own type does not read back. It is never written.
pub(super) fn typed_read(rows: &ResultSet, row: u64, index: usize) -> Option<Value> {
    match rows.cell_kind(row, index)?? {
        ValueKind::Float | ValueKind::TimestampWithOffset => Some(rows.copy_value(row, index)),
        ValueKind::Json => JsonText::parse(rows.full_text(row, index)??).ok().map(Value::Json),
        ValueKind::Other => Some(Value::Other(Box::new(OtherValue {
            type_name: OBJECT_ID_TYPE.to_owned(),
            text: rows.full_text(row, index)??,
        }))),
        _ => None,
    }
}

// The original of an edit to a cell `stored` has no typed read for. A float or JSON value is not NULL, so a NULL set
// over it is an edit: the value it shows where one names it, rounded or not, so typing it back drops the edit, the
// double it was read as for a float, and otherwise a value equal to no edit, as its text may spell another type's (a
// document's `{}`).
pub(super) fn unread_original(
    dialect: Option<&dyn SqlDialect>,
    read: &[ResultColumn],
    columns: &[ColumnInfo],
    rows: &ResultSet,
    row: u64,
    index: usize,
) -> Value {
    if let Some(value) = shown_value(dialect, read, columns, rows, row, index) {
        return value;
    }
    match rows.cell_kind(row, index).flatten() {
        None => Value::Null,
        Some(ValueKind::Float) => rows.copy_value(row, index),
        Some(_) => Value::Undecodable(Box::new(UndecodedValue {
            type_name: String::new(),
            reason: UndecodableReason::UnsupportedType,
        })),
    }
}

// What a file loaded into a cell may not hold. The server would store an empty one as NULL on Oracle, for a BLOB too,
// and cut or refuse one past the column's length.
pub(super) fn check_bytes(
    column: &ColumnInfo,
    bytes: &[u8],
    dialect: Option<&dyn SqlDialect>,
) -> Result<(), CoreError> {
    if bytes.is_empty() && dialect.is_some_and(SqlDialect::empty_text_is_null) {
        return Err(CoreError::failed(
            "edit.empty_is_null",
            format!("the server stores an empty value of {} as NULL", column.name),
        ));
    }
    match column.column_type.kind {
        ColumnKind::Bytes {
            length: TextLength::Fixed(limit) | TextLength::Varying(limit),
        } if bytes.len() as u64 > u64::from(limit) => Err(CoreError::failed(
            "edit.bytes_too_long",
            format!("{} holds at most {limit} bytes", column.name),
        )),
        _ => Ok(()),
    }
}

pub(super) fn not_copyable(column: &str, row: u64) -> CoreError {
    CoreError::failed(
        "edit.not_copyable",
        format!("the value of {column} in row {row} cannot be copied exactly"),
    )
}

// A NUL cannot be in an identifier, so no key lookup by name ever lands on this column, and no statement names it.
pub(super) fn unwritable(index: usize, column: &ResultColumn) -> ColumnInfo {
    ColumnInfo {
        name: format!("\0{index}"),
        column_type: column.column_type.clone(),
        nullable: true,
        primary_key: false,
        is_auto_increment: false,
        is_generated: true,
        partition_scoped: false,
        default: ColumnDefault::None,
        comment: None,
    }
}

pub(super) fn editable(column: &ColumnInfo, dialect: Option<&dyn SqlDialect>) -> bool {
    !column.primary_key && editable_in_new_row(column, dialect)
}

pub(super) fn editable_in_new_row(column: &ColumnInfo, dialect: Option<&dyn SqlDialect>) -> bool {
    !filled_by_server(column) && read_only_reason_for(&column.column_type.kind, dialect).is_none()
}

// A copy leaves these to the server. A kind with no editor, such as binary, still copies.
pub(super) fn filled_by_server(column: &ColumnInfo) -> bool {
    column.is_generated || column.is_auto_increment
}

// SQLite and a ClickHouse mutation have no `SET c = DEFAULT`, so only a dialect that parses it offers one.
pub(super) fn takes_default(column: &ColumnInfo, dialect: Option<&dyn SqlDialect>) -> bool {
    !column.default.is_none() && !column.is_generated && dialect.is_some_and(SqlDialect::update_sets_default)
}

pub(super) fn key_value(
    rows: &ResultSet,
    read: &[ResultColumn],
    row: u64,
    index: usize,
    column: &ColumnInfo,
) -> Option<Value> {
    rows.stored_value(row, index)
        .and_then(|value| value_for_column(&value, &read.get(index)?.column_type, &column.column_type))
        .filter(|value| !matches!(value, Value::Null))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tablepro_core::column::{
        CatalogType, ColumnKind, ColumnType, FloatWidth, IntegerKind, IntegerWidth, SqlTypeExpr, TextLength,
    };

    use super::*;
    use crate::results::ResultStore;

    fn catalog(name: &str, kind: ColumnKind) -> ColumnInfo {
        ColumnInfo {
            name: name.to_owned(),
            column_type: ColumnType {
                name: name.to_owned(),
                kind,
                catalog: None,
                dynamic_storage: false,
                read_form: ReadForm::Native,
            },
            nullable: true,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        }
    }

    #[cfg(feature = "postgres")]
    #[test]
    fn an_unsaved_array_shows_the_text_its_editor_reads_back() {
        let dialect =
            tablepro_driver_postgres::PgDialect::new(&tablepro_core::ServerInfo::new("PostgreSQL", "18.0", 18, 0, 0));
        let dialect: Option<&dyn SqlDialect> = Some(&dialect);
        let mut tags = catalog(
            "tags",
            ColumnKind::Array {
                element: Box::new(ColumnKind::Text {
                    length: TextLength::Unbounded,
                }),
            },
        );
        tags.column_type.name = "text[]".to_owned();
        let put = |text: &str, read: Option<&Value>| {
            let edit = CellEdit::Text { text: text.to_owned() };
            cell_input(&tags, &edit, EditContext::UpdateRow, read, dialect).unwrap()
        };

        let pasted = put(r#"["a,b",null]"#, None);
        let shown = pending_cell(&pasted, Some(&tags), dialect);

        assert_eq!(shown.text, r#"{"a,b",NULL}"#);
        let CellInput::Value(value) = &pasted else {
            panic!("a value, not {pasted:?}");
        };
        assert_eq!(put(&shown.text, Some(value)), pasted);
        assert!(editable(&tags, dialect));
        assert!(!editable(&tags, None));
    }

    #[test]
    fn pending_cell_keeps_default_and_null_apart() {
        assert_eq!(
            pending_cell(&CellInput::Value(Value::Null), None, None).kind,
            PendingKind::Null
        );
        assert_eq!(pending_cell(&CellInput::Default, None, None).kind, PendingKind::Default);
        let value = pending_cell(&CellInput::Value(Value::Int(7)), None, None);
        assert_eq!(value.kind, PendingKind::Value);
        assert_eq!(value.text, "7");
    }

    #[test]
    fn only_a_double_in_a_column_of_no_declared_type_is_marked_as_a_float() {
        let mut typed = catalog("ratio", ColumnKind::Float(FloatWidth::F64));
        // SQLite stores a value of a non-STRICT REAL column by its own storage class too.
        typed.column_type.dynamic_storage = true;
        let mut loose = catalog("v", ColumnKind::Other);
        loose.column_type.dynamic_storage = true;
        let double = CellInput::Value(Value::Float64(1.5));

        assert!(pending_cell(&double, Some(&loose), None).float);
        assert!(
            !pending_cell(&double, Some(&typed), None).float,
            "a REAL column parses the text as the same double"
        );
        assert!(!pending_cell(&CellInput::Value(Value::Text("1.5".to_owned())), Some(&loose), None).float);
    }

    #[test]
    fn a_value_put_back_in_a_column_of_any_type_keeps_its_storage_class() {
        let mut loose = catalog("v", ColumnKind::Other);
        loose.column_type.name = String::new();
        loose.column_type.dynamic_storage = true;
        let stored = |text: &str, storage| CellEdit::Stored {
            value: text.to_owned(),
            storage,
        };
        let put = |column: &ColumnInfo, edit: &CellEdit, read: Option<&Value>| {
            cell_input(column, edit, EditContext::UpdateRow, read, None).unwrap()
        };

        let number = put(&loose, &stored("5", StorageClass::Integer), None);
        let text = put(&loose, &stored("7", StorageClass::Text), Some(&Value::Int(5)));
        let real = put(&loose, &stored("1.5", StorageClass::Real), None);

        assert_eq!(number, CellInput::Value(Value::Int(5)));
        assert_eq!(
            text,
            CellInput::Value(Value::Text("7".to_owned())),
            "a text key became a number"
        );
        assert_eq!(real, CellInput::Value(Value::Float64(1.5)));
        assert_eq!(put(&loose, &stored("1.50", StorageClass::Real), None), real);
        for rounded in [
            "0.1234567890123456789",
            "99999999999999999999",
            "9223372036854775808",
            "9007199254740993.5",
            "1e-400",
            "1e400",
        ] {
            let CellInput::Value(kept) = put(&loose, &stored(rounded, StorageClass::Real), None) else {
                panic!("{rounded} is a value");
            };
            assert!(!matches!(kept, Value::Float64(_)), "{rounded} was rounded to {kept:?}");
            assert_eq!(value_to_text(&kept).as_deref(), Some(rounded));
        }
        for input in [&number, &text] {
            let pending = pending_cell(input, Some(&loose), None);
            assert_eq!(
                put(&loose, &stored(&pending.text, pending.storage), Some(&Value::Int(5))),
                *input
            );
        }

        let name = catalog(
            "name",
            ColumnKind::Text {
                length: TextLength::Unbounded,
            },
        );
        assert_eq!(
            put(&name, &stored("5", StorageClass::Integer), None),
            CellInput::Value(Value::Text("5".to_owned())),
            "the column's own type decides"
        );
        assert_eq!(pending_cell(&number, Some(&name), None).storage, StorageClass::Declared);
    }

    #[test]
    fn a_decimal_key_is_stored_as_the_number_sqlite_keeps() {
        let class = |text: &str| StorageClass::of(&Value::Decimal(text.parse().unwrap()));

        assert_eq!(class("7"), StorageClass::Integer);
        assert_eq!(class("7.50"), StorageClass::Real);
        assert_eq!(class("NaN"), StorageClass::Declared);
    }

    #[test]
    fn a_toggle_writes_a_boolean_over_text_and_typed_text_stays_text() {
        let sampled = catalog("bool", ColumnKind::Bool(BoolStorage::Native));
        let read = Value::Text("yes".to_owned());
        let put = |edit: CellEdit| cell_input(&sampled, &edit, EditContext::UpdateRow, Some(&read), None);
        let typed = |text: &str| CellEdit::Text { text: text.to_owned() };

        let toggled = put(CellEdit::Toggle { value: false }).unwrap();
        let kept = put(typed("false")).unwrap();

        assert_eq!(toggled, CellInput::Value(Value::Bool(false)));
        assert_eq!(kept, CellInput::Value(Value::Text("false".to_owned())));
        assert!(
            pending_cell(&toggled, Some(&sampled), None).toggle,
            "a restored toggle would come back as text"
        );
        assert!(!pending_cell(&kept, Some(&sampled), None).toggle);
    }

    #[test]
    fn a_toggle_writes_what_the_column_stores() {
        let stored = |kind| {
            let edit = CellEdit::Toggle { value: true };
            cell_input(&catalog("c", kind), &edit, EditContext::UpdateRow, None, None)
        };

        assert_eq!(
            stored(ColumnKind::Bool(BoolStorage::Integer)),
            Ok(CellInput::Value(Value::Int(1)))
        );
        assert_eq!(
            stored(ColumnKind::Text {
                length: TextLength::Unbounded
            }),
            Ok(CellInput::Value(Value::Text("true".to_owned())))
        );
    }

    #[test]
    fn a_float_edit_takes_only_the_text_a_double_prints_as() {
        assert_eq!(exact_float("1.5"), Some(1.5));
        assert_eq!(exact_float("0.1"), Some(0.1));
        assert_eq!(exact_float("-Infinity"), Some(f64::NEG_INFINITY));
        assert!(exact_float("NaN").is_some_and(f64::is_nan));
        assert_eq!(
            exact_float("1.50"),
            None,
            "another spelling could name a value no copy held"
        );
        assert_eq!(exact_float("1e3"), None);
        assert_eq!(exact_float("inf"), None);
        assert_eq!(exact_float("abc"), None);
    }

    #[test]
    fn server_text_for_a_float_does_not_copy_and_an_integer_s_does() {
        let read: Arc<[ResultColumn]> = vec![
            ResultColumn::new("amount", ColumnType::untyped_text("float8")),
            ResultColumn::new("count", ColumnType::untyped_text("int4")),
        ]
        .into();
        let columns = [
            catalog("amount", ColumnKind::Float(FloatWidth::F64)),
            catalog(
                "count",
                ColumnKind::Integer(IntegerKind {
                    width: IntegerWidth::W32,
                    signed: true,
                }),
            ),
        ];
        let store = Arc::new(ResultStore::new(read.clone()));
        store.append_rows(vec![
            vec![Value::Text("0.1".to_owned()), Value::Text("7".to_owned())],
            vec![Value::Null, Value::Text("8".to_owned())],
        ]);
        let rows = ResultSet::new(0, store);

        assert!(!copies_exactly(None, &read, &columns, &rows, 0, |_| false));
        assert!(copies_exactly(None, &read, &columns, &rows, 1, |_| false));
    }

    #[test]
    fn a_float_the_server_rounded_is_not_copied_and_typing_it_back_is_no_edit() {
        let columns = [catalog("ratio", ColumnKind::Float(FloatWidth::F32))];
        let read: Arc<[ResultColumn]> = vec![ResultColumn::new(
            "ratio",
            ColumnType {
                read_form: ReadForm::Rounded,
                ..columns[0].column_type.clone()
            },
        )]
        .into();
        let store = Arc::new(ResultStore::new(read.clone()));
        store.append_rows(vec![vec![Value::Float32(16_777_200.0)], vec![Value::Null]]);
        let rows = ResultSet::new(0, store);

        assert!(!copies_exactly(None, &read, &columns, &rows, 0, |_| false));
        assert!(copies_exactly(None, &read, &columns, &rows, 0, |index| index == 0));
        assert!(copies_exactly(None, &read, &columns, &rows, 1, |_| false));

        let typed_back = parse_edit_text("16777200", &columns[0], EditContext::UpdateRow, None).unwrap();
        assert_eq!(typed_back, CellInput::Value(Value::Float32(16_777_200.0)));
        assert_eq!(
            unread_original(None, &read, &columns, &rows, 0, 0),
            Value::Float32(16_777_200.0)
        );
    }

    #[test]
    fn a_typed_float_copies_by_its_text_and_an_undecodable_value_only_as_its_pending_edit() {
        let columns = [
            catalog("amount", ColumnKind::Float(FloatWidth::F64)),
            catalog(
                "note",
                ColumnKind::Text {
                    length: TextLength::Unbounded,
                },
            ),
        ];
        let read: Arc<[ResultColumn]> = columns
            .iter()
            .map(|column| ResultColumn::new(column.name.clone(), column.column_type.clone()))
            .collect();
        let undecodable = Value::Undecodable(Box::new(UndecodedValue {
            type_name: "TEXT".to_owned(),
            reason: UndecodableReason::InvalidEncoding,
        }));
        let store = Arc::new(ResultStore::new(read.clone()));
        store.append_rows(vec![
            vec![Value::Float64(0.1), Value::Text("kept".to_owned())],
            vec![Value::Float64(2.5), undecodable],
        ]);
        let rows = ResultSet::new(0, store);

        assert_eq!(
            copied_value(None, &read, &columns, &rows, 0, 0),
            Some(Value::Float64(0.1))
        );
        assert!(copies_exactly(None, &read, &columns, &rows, 0, |_| false));
        assert_eq!(copied_value(None, &read, &columns, &rows, 1, 1), None);
        assert!(!copies_exactly(None, &read, &columns, &rows, 1, |_| false));
        assert!(
            copies_exactly(None, &read, &columns, &rows, 1, |index| index == 1),
            "a pending edit is copied in its place"
        );
    }

    #[test]
    fn a_float_in_a_column_sampled_as_text_is_not_copied_as_text() {
        let columns = [catalog(
            "price",
            ColumnKind::Text {
                length: TextLength::Unbounded,
            },
        )];
        let read: Arc<[ResultColumn]> = [ResultColumn::new(
            "price".to_owned(),
            catalog("price", ColumnKind::Float(FloatWidth::F64)).column_type,
        )]
        .into_iter()
        .collect();
        let store = Arc::new(ResultStore::new(read.clone()));
        store.append_rows(vec![vec![Value::Float64(1.5)]]);
        let rows = ResultSet::new(0, store);

        assert_eq!(copied_value(None, &read, &columns, &rows, 0, 0), None);
        assert!(!copies_exactly(None, &read, &columns, &rows, 0, |_| false));
    }

    // PostgreSQL and MySQL mark a JSON column as stored at the width of each value.
    #[test]
    fn a_json_value_in_a_column_of_dynamic_width_copies_by_its_text() {
        let mut document = catalog("doc", ColumnKind::Json { binary: true });
        document.column_type.dynamic_storage = true;
        document.column_type.catalog = Some(CatalogType {
            declaration: SqlTypeExpr::from_catalog_text("jsonb"),
            cast_target: SqlTypeExpr::from_catalog_text("jsonb"),
        });
        let undeclared = catalog("doc", ColumnKind::Json { binary: false });
        let columns = [document];
        let read: Arc<[ResultColumn]> = columns
            .iter()
            .map(|column| ResultColumn::new(column.name.clone(), column.column_type.clone()))
            .collect();
        let json = JsonText::parse(r#"{"a":1}"#.to_owned()).unwrap();
        let store = Arc::new(ResultStore::new(read.clone()));
        store.append_rows(vec![vec![Value::Json(json)]]);
        let rows = ResultSet::new(0, store);

        assert!(copied_value(None, &read, &columns, &rows, 0, 0).is_some());
        assert!(copies_exactly(None, &read, &columns, &rows, 0, |_| false));
        assert_eq!(
            copied_value(None, &read, &[undeclared], &rows, 0, 0),
            None,
            "a document store's JSON has no declared type, and its text can name another type"
        );
    }

    #[test]
    fn a_float_whose_text_names_other_bits_is_not_copied() {
        let columns = [catalog("ratio", ColumnKind::Float(FloatWidth::F64))];
        let read: Arc<[ResultColumn]> = columns
            .iter()
            .map(|column| ResultColumn::new(column.name.clone(), column.column_type.clone()))
            .collect();
        let store = Arc::new(ResultStore::new(read.clone()));
        store.append_rows(vec![vec![Value::Float64(-f64::NAN)]]);
        let rows = ResultSet::new(0, store);

        assert_eq!(copied_value(None, &read, &columns, &rows, 0, 0), None);
        assert!(!copies_exactly(None, &read, &columns, &rows, 0, |_| false));
    }

    #[test]
    fn bytes_edits_keep_empty_blobs_non_null_and_mark_pending_cells() {
        let blob = catalog(
            "body",
            ColumnKind::Bytes {
                length: TextLength::Unbounded,
            },
        );
        let text_col = catalog(
            "note",
            ColumnKind::Text {
                length: TextLength::Unbounded,
            },
        );
        let filled = CellEdit::Bytes {
            bytes: vec![0x0a, 0xff],
        };
        let empty = CellEdit::Bytes { bytes: Vec::new() };

        let filled_input = cell_input(&blob, &filled, EditContext::UpdateRow, None, None).unwrap();
        let empty_input = cell_input(&blob, &empty, EditContext::UpdateRow, None, None).unwrap();
        let null_input = cell_input(&blob, &CellEdit::Null, EditContext::UpdateRow, None, None).unwrap();
        let refused = cell_input(&text_col, &filled, EditContext::UpdateRow, None, None).unwrap_err();
        let filled_pending = pending_cell(&filled_input, Some(&blob), None);
        let empty_pending = pending_cell(&empty_input, Some(&blob), None);

        assert_eq!(filled_input, CellInput::Value(Value::Bytes(vec![0x0a, 0xff])));
        assert_eq!(empty_input, CellInput::Value(Value::Bytes(Vec::new())));
        assert_eq!(null_input, CellInput::Value(Value::Null));
        assert!(matches!(refused, EditParseError::NotEditable(_)));
        assert_eq!(filled_pending.byte_length, Some(2));
        assert_eq!(filled_pending.text, "0x0aff");
        assert_eq!(empty_pending.kind, PendingKind::Value);
        assert_eq!(empty_pending.byte_length, Some(0));
        assert_eq!(empty_pending.text, "0x");
    }

    #[test]
    fn a_large_pending_value_is_shown_by_its_first_bytes() {
        let blob = catalog(
            "body",
            ColumnKind::Bytes {
                length: TextLength::Unbounded,
            },
        );

        let pending = pending_cell(&CellInput::Value(Value::Bytes(vec![0xab; 1_000])), Some(&blob), None);

        assert_eq!(pending.byte_length, Some(1_000));
        assert_eq!(pending.text, format!("0x{}", "ab".repeat(HEAD_BYTES)));
    }

    #[cfg(feature = "oracle")]
    #[test]
    fn an_empty_file_is_refused_where_the_server_stores_it_as_null() {
        let raw = catalog(
            "BODY",
            ColumnKind::Bytes {
                length: TextLength::Varying(16),
            },
        );
        let oracle = tablepro_driver_oracle::OracleDialect::new(23);

        assert!(check_bytes(&raw, &[1], Some(&oracle)).is_ok());
        assert_eq!(
            check_bytes(&raw, &[], Some(&oracle)).unwrap_err().code(),
            "edit.empty_is_null"
        );
        assert!(check_bytes(&raw, &[], None).is_ok());
    }

    #[test]
    fn a_file_longer_than_its_column_is_refused() {
        let refused = |length: TextLength, bytes: usize| {
            check_bytes(&catalog("digest", ColumnKind::Bytes { length }), &vec![1; bytes], None)
                .err()
                .map(|error| error.code().to_owned())
        };

        for length in [TextLength::Fixed(4), TextLength::Varying(4)] {
            assert_eq!(refused(length, 4), None);
            assert_eq!(refused(length, 5), Some("edit.bytes_too_long".to_owned()));
        }
        assert_eq!(refused(TextLength::Unbounded, 5), None);
    }

    #[test]
    fn a_file_put_in_a_new_row_is_left_to_the_same_check() {
        let column = catalog(
            "digest",
            ColumnKind::Bytes {
                length: TextLength::Varying(4),
            },
        );
        for bytes in [vec![], vec![1; 5]] {
            assert!(copied_back(None, &column, &CellEdit::Bytes { bytes }).is_none());
        }
    }
}
