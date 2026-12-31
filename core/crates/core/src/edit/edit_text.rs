use crate::column::{ColumnKind, ColumnType};
use crate::dialect::SqlDialect;
use crate::export::value_text;
use crate::value::Value;

use super::result_target::text_is_exact;
use super::{ArrayTextDialect, EditParseError, ReadOnlyReason};

/// What a cell editor starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditText {
    Editable(String),
    ReadOnly(ReadOnlyReason),
}

/// The full text of a value, for filling an editor.
///
/// Never the grid's display text: that is truncated and shortened, and
/// committing it would write the shortened form back. A value with no
/// text form the parser could read back is read-only.
pub fn edit_text(value: &Value, column: &ColumnType) -> EditText {
    edit_text_with(value, column, None)
}

/// `edit_text`, with an array in the text `dialect` has for one.
pub fn edit_text_with(value: &Value, column: &ColumnType, dialect: Option<&dyn SqlDialect>) -> EditText {
    if let Some(array) = array_text(&column.kind, dialect) {
        return array_edit_text(value, column, array);
    }
    if let Some(reason) = read_only_reason(&column.kind) {
        return EditText::ReadOnly(reason);
    }
    match value {
        Value::Null => EditText::Editable(String::new()),
        Value::Undecodable(_) => EditText::ReadOnly(ReadOnlyReason::Undecodable),
        // A dynamically typed column can hold a blob whatever it
        // declares.
        Value::Bytes(_) => EditText::ReadOnly(ReadOnlyReason::Bytes),
        other => match value_text(other, column) {
            Some(text) => EditText::Editable(text),
            None => EditText::ReadOnly(ReadOnlyReason::Undecodable),
        },
    }
}

fn array_edit_text(value: &Value, column: &ColumnType, array: &dyn ArrayTextDialect) -> EditText {
    let text = match value {
        Value::Null => return EditText::Editable(String::new()),
        Value::Array(elements) => array.format_array(elements, column).ok(),
        // Every element is written back, and the session's settings shape how these read.
        Value::Text(_) if !text_is_exact(&column.kind) => return EditText::ReadOnly(ReadOnlyReason::Composite),
        // The server's own text for what is no list here, such as an array whose first index is not 1.
        other => value_text(other, column),
    };
    match text {
        Some(text) => match array.read_array(&text, column) {
            Err(EditParseError::InvalidArray(_)) => EditText::ReadOnly(ReadOnlyReason::Composite),
            _ => EditText::Editable(text),
        },
        None => EditText::ReadOnly(ReadOnlyReason::Undecodable),
    }
}

pub(super) fn array_text<'a>(
    kind: &ColumnKind,
    dialect: Option<&'a dyn SqlDialect>,
) -> Option<&'a dyn ArrayTextDialect> {
    match kind {
        ColumnKind::Array { element } => dialect?.array_text().filter(|array| array.edits_arrays_of(element)),
        _ => None,
    }
}

/// The kinds whose values have no text the parser takes back. Matches
/// what `parse_literal_text` refuses, so a cell that opens can commit.
pub fn read_only_reason(kind: &ColumnKind) -> Option<ReadOnlyReason> {
    match kind {
        ColumnKind::Bytes { .. } => Some(ReadOnlyReason::Bytes),
        ColumnKind::Spatial => Some(ReadOnlyReason::Spatial),
        ColumnKind::Variant => Some(ReadOnlyReason::Variant),
        ColumnKind::Array { .. } | ColumnKind::Composite => Some(ReadOnlyReason::Composite),
        _ => None,
    }
}

/// `read_only_reason`, with arrays open where `dialect` has a text for them.
pub fn read_only_reason_for(kind: &ColumnKind, dialect: Option<&dyn SqlDialect>) -> Option<ReadOnlyReason> {
    match array_text(kind, dialect) {
        Some(_) => None,
        None => read_only_reason(kind),
    }
}

#[cfg(test)]
mod tests {
    use crate::column::{FloatWidth, ReadForm, TemporalZone, TextLength};
    use crate::dialect::TestDialect;
    use crate::value::{Temporal, UndecodableReason, UndecodedValue};

    use super::*;

    fn column(kind: ColumnKind) -> ColumnType {
        ColumnType {
            name: "t".to_owned(),
            kind,
            catalog: None,
            dynamic_storage: false,
            read_form: ReadForm::Native,
        }
    }

    #[test]
    fn edit_text_is_never_truncated() {
        let long = "x".repeat(20_000);
        let text = column(ColumnKind::Text {
            length: TextLength::Unbounded,
        });

        assert_eq!(edit_text(&Value::Text(long.clone()), &text), EditText::Editable(long));
    }

    #[test]
    fn an_array_opens_in_the_text_the_engine_writes_and_nowhere_else() {
        let dialect = TestDialect::default().with_array_text();
        let array = |element| {
            column(ColumnKind::Array {
                element: Box::new(element),
            })
        };
        let texts = array(ColumnKind::Text {
            length: TextLength::Unbounded,
        });
        let floats = array(ColumnKind::Float(FloatWidth::F64));
        let list = Value::Array(vec![Value::Text("a".to_owned()), Value::Null]);
        let text = |text: &str| Value::Text(text.to_owned());
        let refused = EditText::ReadOnly(ReadOnlyReason::Composite);

        assert_eq!(
            edit_text_with(&list, &texts, Some(&dialect)),
            EditText::Editable("{a,NULL}".to_owned())
        );
        assert_eq!(
            edit_text_with(&text("{a}"), &texts, Some(&dialect)),
            EditText::Editable("{a}".to_owned())
        );
        assert_eq!(edit_text_with(&text("1 2"), &texts, Some(&dialect)), refused);
        assert_eq!(
            edit_text_with(&text("{0.1}"), &floats, Some(&dialect)),
            refused,
            "the session may have cut its digits"
        );
        assert_eq!(edit_text(&list, &texts), refused);
    }

    #[test]
    fn a_timestamp_keeps_its_declared_fraction() {
        let stamp = column(ColumnKind::Timestamp {
            fractional_digits: Some(6),
            zone: TemporalZone::Naive,
        });
        let value = Value::Timestamp(Temporal::Finite(
            chrono::NaiveDate::from_ymd_opt(2024, 6, 15)
                .and_then(|date| date.and_hms_micro_opt(12, 0, 0, 100_000))
                .expect("a timestamp"),
        ));

        assert_eq!(
            edit_text(&value, &stamp),
            EditText::Editable("2024-06-15 12:00:00.100000".to_owned())
        );
    }

    #[test]
    fn a_float_round_trips_in_its_shortest_form() {
        let float = column(ColumnKind::Float(FloatWidth::F64));

        assert_eq!(
            edit_text(&Value::Float64(0.1), &float),
            EditText::Editable("0.1".to_owned())
        );
    }

    #[test]
    fn values_without_a_text_form_are_read_only() {
        let text = column(ColumnKind::Text {
            length: TextLength::Unbounded,
        });
        let undecodable = Value::Undecodable(Box::new(UndecodedValue {
            type_name: "geography".to_owned(),
            reason: UndecodableReason::UnsupportedType,
        }));

        assert_eq!(
            edit_text(&undecodable, &text),
            EditText::ReadOnly(ReadOnlyReason::Undecodable)
        );
        assert_eq!(
            edit_text(&Value::Bytes(vec![1]), &text),
            EditText::ReadOnly(ReadOnlyReason::Bytes)
        );
        assert_eq!(
            edit_text(&Value::Null, &column(ColumnKind::Spatial)),
            EditText::ReadOnly(ReadOnlyReason::Spatial)
        );
        assert_eq!(edit_text(&Value::Null, &text), EditText::Editable(String::new()));
    }
}
