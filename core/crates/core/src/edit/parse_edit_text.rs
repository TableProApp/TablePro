use crate::column::{ColumnInfo, ColumnKind, ColumnType, ReadForm};
use crate::dialect::SqlDialect;
use crate::value::Value;

use super::edit_text::{array_text, edit_text_with};
use super::parse_literal_text::parse_as_read;
use super::{
    ArrayTextDialect, CellInput, EditContext, EditParseError, EditText, EmptyInputMeaning, ReadOnlyReason,
    array_from_json, empty_input_meaning, parse_literal_text,
};

pub fn parse_edit_text(
    input: &str,
    column: &ColumnInfo,
    context: EditContext,
    read: Option<&Value>,
) -> Result<CellInput, EditParseError> {
    parse_edit_text_with(input, column, context, read, None)
}

/// `parse_edit_text`, with an array in the text `dialect` has for one or
/// in the JSON a grid copy writes.
pub fn parse_edit_text_with(
    input: &str,
    column: &ColumnInfo,
    context: EditContext,
    read: Option<&Value>,
    dialect: Option<&dyn SqlDialect>,
) -> Result<CellInput, EditParseError> {
    let array = array_text(&column.column_type.kind, dialect);
    if input.trim().eq_ignore_ascii_case("null") && (array.is_some() || column.column_type.kind.reads_null_word(input))
    {
        return if column.nullable {
            Ok(CellInput::Value(Value::Null))
        } else {
            Err(EditParseError::Required)
        };
    }
    let accepts_empty = column.column_type.kind.accepts_empty_string();
    let empty = input.is_empty() || (!accepts_empty && input.trim().is_empty());
    if !empty {
        if let Some(array) = array {
            let kept = read.filter(|read| {
                matches!(edit_text_with(read, &column.column_type, dialect), EditText::Editable(text) if text == input)
            });
            return match kept {
                Some(read) => Ok(CellInput::Value(read.clone())),
                None => parse_array(input, &column.column_type, array, dialect).map(CellInput::Value),
            };
        }
        if let Some(value) = read.and_then(|read| parse_as_read(input, read, &column.column_type)) {
            return Ok(CellInput::Value(value));
        }
        let value = parse_literal_text(input, &column.column_type)?;
        refuse_misfit(&value, &column.column_type, dialect)?;
        return Ok(CellInput::Value(value));
    }
    match empty_input_meaning(column, context) {
        EmptyInputMeaning::EmptyText => Ok(CellInput::Value(Value::Text(String::new()))),
        EmptyInputMeaning::Default => Ok(CellInput::Default),
        EmptyInputMeaning::Null => Ok(CellInput::Value(Value::Null)),
        EmptyInputMeaning::Required => Err(EditParseError::Required),
    }
}

fn refuse_misfit(value: &Value, column: &ColumnType, dialect: Option<&dyn SqlDialect>) -> Result<(), EditParseError> {
    dialect.map_or(Ok(()), |dialect| dialect.refuse_misfit(value, column))
}

fn parse_array(
    input: &str,
    column: &ColumnType,
    array: &dyn ArrayTextDialect,
    dialect: Option<&dyn SqlDialect>,
) -> Result<Value, EditParseError> {
    let Some(copied @ Value::Array(elements)) = &array_from_json(input, column) else {
        let read = array.read_array(input, column)?;
        refuse_misfit(&read, column, dialect)?;
        return Ok(read);
    };
    let text = array
        .format_array(elements, column)
        .map_err(|_| EditParseError::NotEditable(ReadOnlyReason::Composite))?;
    // A copy can hold a date as text, so the check takes what the text reads as.
    refuse_misfit(&array.read_array(&text, column)?, column, dialect)?;
    Ok(copied.clone())
}

/// The server refuses an element that is too long, but rounds a number or
/// a time to the digits the column declares, so those are read here as a
/// cell of one value is.
pub fn refuse_rounding(elements: &[Option<String>], column: &ColumnType) -> Result<(), EditParseError> {
    let mut kind = &column.kind;
    while let ColumnKind::Array { element } = kind {
        kind = element;
    }
    if kind.decimal_scale().is_none() && kind.fractional_digits().is_none() {
        return Ok(());
    }
    let element = ColumnType {
        name: column.name.clone(),
        kind: kind.clone(),
        catalog: None,
        dynamic_storage: false,
        read_form: ReadForm::Native,
    };
    elements
        .iter()
        .flatten()
        .try_for_each(|text| parse_literal_text(text, &element).map(drop))
}

#[cfg(test)]
mod tests {
    use crate::column::{
        BoolStorage, CatalogType, ColumnDefault, ColumnKind, ColumnType, FloatWidth, IntegerKind, IntegerWidth,
        ReadForm, SqlExpression, SqlTypeExpr, TemporalZone, TextLength,
    };
    use crate::dialect::TestDialect;
    use crate::value::{JsonText, OtherValue};

    use super::*;
    use crate::edit::ArrayForm;

    fn column(kind: ColumnKind, nullable: bool) -> ColumnInfo {
        ColumnInfo {
            name: "c".to_owned(),
            column_type: ColumnType {
                name: "t".to_owned(),
                kind,
                catalog: None,
                dynamic_storage: false,
                read_form: ReadForm::Native,
            },
            nullable,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default: ColumnDefault::None,
            comment: None,
        }
    }

    fn integer(nullable: bool) -> ColumnInfo {
        column(
            ColumnKind::Integer(IntegerKind {
                width: IntegerWidth::W32,
                signed: true,
            }),
            nullable,
        )
    }

    #[test]
    fn empty_text_is_a_value_where_the_column_can_hold_it() {
        let text = column(
            ColumnKind::Text {
                length: TextLength::Unbounded,
            },
            false,
        );

        for context in [EditContext::InsertDraft, EditContext::UpdateRow] {
            assert_eq!(
                parse_edit_text("", &text, context, None),
                Ok(CellInput::Value(Value::Text(String::new())))
            );
        }
        assert_eq!(
            parse_edit_text("  ", &text, EditContext::UpdateRow, None),
            Ok(CellInput::Value(Value::Text("  ".to_owned()))),
            "spaces in a text column were thrown away"
        );
    }

    #[test]
    fn the_null_word_is_null_where_the_type_cannot_hold_it() {
        let inet = column(ColumnKind::Network(crate::column::NetworkFamily::Inet), true);
        let json = column(ColumnKind::Json { binary: true }, true);
        let set = column(
            ColumnKind::Enum {
                labels: vec!["a".to_owned(), "b".to_owned()],
                multiple: true,
            },
            true,
        );

        for input in ["NULL", "null", " Null "] {
            assert_eq!(
                parse_edit_text(input, &integer(true), EditContext::UpdateRow, None),
                Ok(CellInput::Value(Value::Null)),
                "{input:?} in a number column"
            );
        }
        assert_eq!(
            parse_edit_text("NULL", &inet, EditContext::UpdateRow, None),
            Ok(CellInput::Value(Value::Null))
        );
        assert_eq!(
            parse_edit_text("NULL", &set, EditContext::UpdateRow, None),
            Ok(CellInput::Value(Value::Null))
        );
        assert_eq!(
            parse_edit_text("NULL", &json, EditContext::UpdateRow, None),
            Ok(CellInput::Value(Value::Null))
        );
        assert_eq!(
            parse_edit_text("NULL", &integer(false), EditContext::UpdateRow, None),
            Err(EditParseError::Required),
            "a NOT NULL column took NULL"
        );
    }

    #[test]
    fn the_null_word_stays_a_value_where_the_type_holds_it() {
        let text = column(
            ColumnKind::Text {
                length: TextLength::Unbounded,
            },
            false,
        );
        let enumeration = column(
            ColumnKind::Enum {
                labels: vec!["NULL".to_owned(), "a".to_owned()],
                multiple: false,
            },
            true,
        );
        let padded = column(
            ColumnKind::Enum {
                labels: vec![" NULL ".to_owned(), "a".to_owned()],
                multiple: false,
            },
            true,
        );
        let json = column(ColumnKind::Json { binary: true }, true);

        assert_eq!(
            parse_edit_text("NULL", &text, EditContext::UpdateRow, None),
            Ok(CellInput::Value(Value::Text("NULL".to_owned())))
        );
        assert_eq!(
            parse_edit_text("null", &enumeration, EditContext::UpdateRow, None),
            Ok(CellInput::Value(Value::Text("null".to_owned())))
        );
        assert_eq!(
            parse_edit_text(" NULL ", &padded, EditContext::UpdateRow, None),
            Ok(CellInput::Value(Value::Text(" NULL ".to_owned()))),
            "a label with spaces round it became NULL"
        );
        assert!(
            matches!(
                parse_edit_text("null", &json, EditContext::UpdateRow, None),
                Ok(CellInput::Value(Value::Json(_)))
            ),
            "JSON's own null became SQL NULL"
        );
        assert!(parse_edit_text("NULLS", &integer(true), EditContext::UpdateRow, None).is_err());
    }

    fn array(element: ColumnKind) -> ColumnInfo {
        column(
            ColumnKind::Array {
                element: Box::new(element),
            },
            true,
        )
    }

    fn typed_array(input: &str, column: &ColumnInfo, read: Option<&Value>) -> Result<CellInput, EditParseError> {
        let dialect = TestDialect::default().with_array_text();
        parse_edit_text_with(input, column, EditContext::UpdateRow, read, Some(&dialect))
    }

    #[test]
    fn a_value_the_engine_would_store_as_another_one_is_refused() {
        let dialect = TestDialect::default().holding_dates_from(1970);
        let typed = |input: &str| {
            let day = column(ColumnKind::Date, true);
            parse_edit_text_with(input, &day, EditContext::UpdateRow, None, Some(&dialect))
        };

        assert_eq!(typed("1969-12-31"), Err(EditParseError::DateOutOfRange));
        assert!(matches!(typed("1970-01-01"), Ok(CellInput::Value(Value::Date(_)))));
    }

    #[test]
    fn an_array_goes_to_the_server_as_it_was_typed() {
        let texts = array(ColumnKind::Text {
            length: TextLength::Varying(3),
        });
        let server_text = |text: &str| {
            Ok(CellInput::Value(Value::Other(Box::new(OtherValue {
                type_name: "t".to_owned(),
                text: text.to_owned(),
            }))))
        };

        assert_eq!(
            typed_array("{ a ,long text}", &texts, None),
            server_text("{ a ,long text}")
        );
        assert_eq!(
            typed_array("a,b", &texts, None),
            Err(EditParseError::InvalidArray(ArrayForm::Braces))
        );
        assert_eq!(typed_array("null", &texts, None), Ok(CellInput::Value(Value::Null)));
        assert_eq!(typed_array("", &texts, None), Ok(CellInput::Value(Value::Null)));
        assert_eq!(
            parse_edit_text("{a}", &texts, EditContext::UpdateRow, None),
            Err(EditParseError::NotEditable(ReadOnlyReason::Composite)),
            "an engine with no text for arrays"
        );
    }

    #[test]
    fn an_array_left_as_it_was_stays_the_value_read() {
        let texts = array(ColumnKind::Text {
            length: TextLength::Unbounded,
        });
        let read = Value::Array(vec![Value::Text("a".to_owned()), Value::Null]);

        assert_eq!(
            typed_array("{a,NULL}", &texts, Some(&read)),
            Ok(CellInput::Value(read.clone()))
        );
    }

    #[test]
    fn a_copied_array_pastes_as_its_elements() {
        let texts = array(ColumnKind::Text {
            length: TextLength::Unbounded,
        });

        assert_eq!(
            typed_array(r#"["a",null]"#, &texts, None),
            Ok(CellInput::Value(Value::Array(vec![
                Value::Text("a".to_owned()),
                Value::Null
            ])))
        );
        assert_eq!(
            typed_array("[1,2]", &texts, None),
            Err(EditParseError::InvalidArray(ArrayForm::Braces))
        );
    }

    #[test]
    fn an_array_element_the_server_would_round_is_refused() {
        let decimals = array(ColumnKind::Array {
            element: Box::new(ColumnKind::Decimal {
                precision: Some(5),
                scale: Some(2),
            }),
        });
        let seconds = array(ColumnKind::Timestamp {
            fractional_digits: Some(0),
            zone: TemporalZone::Naive,
        });

        assert!(typed_array("{1.23,NULL}", &decimals, None).is_ok());
        for text in ["{1.23,1.239}", r#"["1.239"]"#] {
            assert_eq!(
                typed_array(text, &decimals, None),
                Err(EditParseError::ScaleExceeded { scale: 2 }),
                "{text}"
            );
        }
        assert!(typed_array("{2024-01-02 10:00:00}", &seconds, None).is_ok());
        assert!(typed_array("{2024-01-02 10:00:00.6}", &seconds, None).is_err());
    }

    #[test]
    fn an_empty_set_is_a_value_and_an_empty_enum_is_not() {
        let set = column(
            ColumnKind::Enum {
                labels: vec!["a".to_owned(), "b".to_owned()],
                multiple: true,
            },
            true,
        );
        let enumeration = column(
            ColumnKind::Enum {
                labels: vec!["a".to_owned(), "b".to_owned()],
                multiple: false,
            },
            true,
        );

        assert_eq!(
            parse_edit_text("", &set, EditContext::UpdateRow, None),
            Ok(CellInput::Value(Value::Text(String::new()))),
            "clearing a set wrote NULL instead of the empty set"
        );
        assert_eq!(
            parse_edit_text("", &enumeration, EditContext::UpdateRow, None),
            Ok(CellInput::Value(Value::Null))
        );
    }

    #[test]
    fn an_empty_draft_cell_asks_for_the_servers_default() {
        let mut defaulted = integer(false);
        defaulted.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("0"));
        let mut serial = integer(false);
        serial.is_auto_increment = true;

        assert_eq!(
            parse_edit_text("", &defaulted, EditContext::InsertDraft, None),
            Ok(CellInput::Default)
        );
        assert_eq!(
            parse_edit_text(" ", &serial, EditContext::InsertDraft, None),
            Ok(CellInput::Default)
        );
        assert_eq!(
            parse_edit_text("", &integer(true), EditContext::InsertDraft, None),
            Ok(CellInput::Value(Value::Null))
        );
        assert_eq!(
            parse_edit_text("", &integer(false), EditContext::InsertDraft, None),
            Err(EditParseError::Required)
        );
    }

    #[test]
    fn an_existing_row_never_gets_a_default_from_an_empty_cell() {
        let mut defaulted = integer(false);
        defaulted.default = ColumnDefault::Expression(SqlExpression::from_catalog_text("0"));

        assert_eq!(
            parse_edit_text("", &defaulted, EditContext::UpdateRow, None),
            Err(EditParseError::Required),
            "an UPDATE writing NULL into a NOT NULL column"
        );
        assert_eq!(
            parse_edit_text("", &integer(true), EditContext::UpdateRow, None),
            Ok(CellInput::Value(Value::Null))
        );
    }

    #[test]
    fn typed_text_parses_as_the_columns_type() {
        assert_eq!(
            parse_edit_text("42", &integer(false), EditContext::UpdateRow, None),
            Ok(CellInput::Value(Value::Int(42)))
        );
        assert_eq!(
            parse_edit_text("4x", &integer(false), EditContext::UpdateRow, None),
            Err(EditParseError::InvalidInteger)
        );
    }

    fn edited(input: &str, column: &ColumnInfo, read: Value) -> Result<CellInput, EditParseError> {
        parse_edit_text(input, column, EditContext::UpdateRow, Some(&read))
    }

    fn decimal(text: &str) -> Value {
        Value::Decimal(text.parse().expect("a decimal"))
    }

    #[test]
    fn a_number_a_sampled_column_does_not_type_parses_as_the_number_it_is() {
        let double = column(ColumnKind::Float(FloatWidth::F64), true);
        let decimal_column = column(
            ColumnKind::Decimal {
                precision: Some(34),
                scale: None,
            },
            true,
        );

        assert_eq!(
            edited("4", &double, Value::Int32(3)),
            Ok(CellInput::Value(Value::Int32(4)))
        );
        assert_eq!(
            edited("4.5", &double, Value::Int32(3)),
            Ok(CellInput::Value(Value::Float64(4.5)))
        );
        assert_eq!(
            edited("9007199254740995", &double, Value::Int(9_007_199_254_740_993)),
            Ok(CellInput::Value(Value::Int(9_007_199_254_740_995))),
            "a long in a double field lost its digits"
        );
        assert_eq!(
            edited("0.1", &decimal_column, Value::Float64(2.5)),
            Ok(CellInput::Value(Value::Float64(0.1)))
        );
        assert_eq!(
            edited("9007199254740993", &decimal_column, Value::Float64(2.5)),
            Ok(CellInput::Value(decimal("9007199254740993"))),
            "a number no double holds was rounded to one"
        );
    }

    fn text_field() -> ColumnInfo {
        column(
            ColumnKind::Text {
                length: TextLength::Unbounded,
            },
            true,
        )
    }

    fn date_field() -> ColumnInfo {
        column(
            ColumnKind::Timestamp {
                fractional_digits: Some(3),
                zone: TemporalZone::Offset,
            },
            true,
        )
    }

    fn object_id(text: &str) -> Value {
        Value::Other(Box::new(OtherValue {
            type_name: "objectId".to_owned(),
            text: text.to_owned(),
        }))
    }

    #[test]
    fn text_a_sampled_column_does_not_type_stays_text() {
        let read = || Value::Text("02500".to_owned());
        let kept = |text: &str| Ok(CellInput::Value(Value::Text(text.to_owned())));

        for sampled in [
            integer(true),
            column(ColumnKind::Bool(BoolStorage::Native), true),
            column(ColumnKind::Uuid, true),
            column(ColumnKind::Other, true),
            date_field(),
        ] {
            for text in ["01234", "K1A 0B1", " padded "] {
                assert_eq!(
                    edited(text, &sampled, read()),
                    kept(text),
                    "{:?}",
                    sampled.column_type.kind
                );
            }
            assert_eq!(
                parse_edit_text("NULL", &integer(true), EditContext::UpdateRow, Some(&read())),
                Ok(CellInput::Value(Value::Null))
            );
        }
        let mut declared = integer(true);
        declared.column_type.catalog = Some(CatalogType {
            declaration: SqlTypeExpr::from_catalog_text("integer"),
            cast_target: SqlTypeExpr::from_catalog_text("integer"),
        });
        assert_eq!(
            edited("K1A 0B1", &declared, read()),
            Err(EditParseError::InvalidInteger),
            "a column the server typed took text"
        );
    }

    #[test]
    fn a_value_in_a_field_sampled_as_text_keeps_its_type() {
        let json = |text: &str| Value::Json(JsonText::parse(text.to_owned()).expect("JSON"));
        let instant = |text: &str| crate::edit::parse_timestamp_with_offset(text).expect("an instant");
        let text = |text: &str| Value::Text(text.to_owned());
        let id = "5f1d7a0c9b1e8b2a3c4d5e6f";
        for (read, input, expected) in [
            (Value::Int32(5), "6", Value::Int32(6)),
            (Value::Int32(5), "3000000000", Value::Int(3_000_000_000)),
            (Value::Int32(5), "2.5", Value::Float64(2.5)),
            (Value::Float64(2.5), "4", Value::Float64(4.0)),
            (Value::Float64(2.5), ".5", Value::Float64(0.5)),
            (
                Value::Float64(2.5),
                "3.14159265358979323846",
                Value::Float64(std::f64::consts::PI),
            ),
            (Value::Int32(5), "+84901234567", text("+84901234567")),
            (Value::Int32(5), "six", text("six")),
            (Value::Int32(2500), "02500", text("02500")),
            (Value::Bool(true), "false", Value::Bool(false)),
            (Value::Bool(true), "no", text("no")),
            (
                instant("2024-01-01 00:00:00Z"),
                "2024-01-02 00:00:00Z",
                instant("2024-01-02 00:00:00Z"),
            ),
            (json("{\"a\": 1}"), "{\"a\": 2}", json("{\"a\": 2}")),
            (object_id("5f1d7a0c9b1e8b2a3c4d5e6a"), id, object_id(id)),
            (object_id(id), "nobody", text("nobody")),
        ] {
            assert_eq!(
                edited(input, &text_field(), read.clone()),
                Ok(CellInput::Value(expected)),
                "{input} over {read:?}"
            );
        }
    }

    // As SQLite reads a column of a table that is not STRICT.
    fn sqlite(declared: &str, kind: ColumnKind) -> ColumnInfo {
        let mut info = column(kind, true);
        info.column_type.name = declared.to_owned();
        info.column_type.dynamic_storage = true;
        info.column_type.catalog = Some(CatalogType {
            declaration: SqlTypeExpr::from_catalog_text(declared),
            cast_target: SqlTypeExpr::from_catalog_text(declared),
        });
        info
    }

    #[test]
    fn a_number_in_a_column_of_no_declared_type_stays_a_number() {
        let typed = |text: &str| {
            Value::Other(Box::new(OtherValue {
                type_name: String::new(),
                text: text.to_owned(),
            }))
        };
        let loose = sqlite("", ColumnKind::Other);
        for (read, input, expected) in [
            (Value::Int(10), "11", Value::Int(11)),
            (Value::Int(10), "2.5", Value::Float64(2.5)),
            (Value::Float64(1.5), "4", Value::Float64(4.0)),
            (
                Value::Float64(1.5),
                "9007199254740993",
                Value::Int(9_007_199_254_740_993),
            ),
            (Value::Int(10), "eleven", typed("eleven")),
            (Value::Int(10), "nan", typed("nan")),
            (Value::Int(2500), "02500", typed("02500")),
            (Value::Int(10), "0", Value::Int(0)),
            (Value::Float64(1.5), "-0.5", Value::Float64(-0.5)),
            (Value::Float64(1.5), ".5", Value::Float64(0.5)),
            (Value::Int(10), "-.5", Value::Float64(-0.5)),
            (Value::Int(10), "1e3", Value::Float64(1000.0)),
            (
                Value::Float64(1.5),
                "3.14159265358979323846",
                Value::Float64(std::f64::consts::PI),
            ),
            (Value::Int(10), "0.10000000000000000001", Value::Float64(0.1)),
            (Value::Int(10), "99999999999999999999", typed("99999999999999999999")),
            (Value::Int(10), "+84901234567", typed("+84901234567")),
            (Value::Int(10), "1.2.3", typed("1.2.3")),
            (Value::Int(10), ".", typed(".")),
            (Value::Int(10), "1e999", typed("1e999")),
            (Value::Text("10".to_owned()), "11", typed("11")),
            (Value::Null, "11", typed("11")),
        ] {
            assert_eq!(
                edited(input, &loose, read.clone()),
                Ok(CellInput::Value(expected)),
                "{input} over {read:?}"
            );
        }
    }

    #[test]
    fn a_number_sqlite_keeps_against_the_declared_type_stays_a_number() {
        let whole = sqlite("INTEGER", integer(true).column_type.kind);
        let moment = sqlite(
            "DATETIME",
            ColumnKind::Timestamp {
                fractional_digits: None,
                zone: TemporalZone::Naive,
            },
        );

        assert_eq!(
            edited("8.99", &whole, Value::Float64(9.99)),
            Ok(CellInput::Value(Value::Float64(8.99)))
        );
        assert_eq!(
            edited(".5", &whole, Value::Float64(9.99)),
            Ok(CellInput::Value(Value::Float64(0.5)))
        );
        assert!(matches!(
            edited("99999999999999999999", &whole, Value::Float64(9.99)),
            Err(EditParseError::IntegerOutOfRange { .. })
        ));
        assert_eq!(
            edited("1710037801", &moment, Value::Int(1_710_037_800)),
            Ok(CellInput::Value(Value::Int(1_710_037_801)))
        );
        assert_eq!(
            edited("2024-03-10", &moment, Value::Int(1_710_037_800)),
            Ok(CellInput::Value(Value::Text("2024-03-10".to_owned())))
        );
        assert_eq!(
            edited("8.99", &whole, Value::Int(9)),
            Err(EditParseError::InvalidInteger)
        );
    }

    #[test]
    fn a_number_only_the_server_names_the_type_of_is_sent_as_its_text() {
        // PostgreSQL's oid: read as an integer, bound as text cast to the type.
        let oid = sqlite("oid", ColumnKind::Other);

        assert!(matches!(
            edited("11", &oid, Value::Int(10)),
            Ok(CellInput::Value(Value::Other(_)))
        ));
    }

    #[test]
    fn a_long_past_the_sample_of_an_int_field_is_not_refused() {
        assert_eq!(
            edited("5000000001", &integer(true), Value::Int(5_000_000_000)),
            Ok(CellInput::Value(Value::Int(5_000_000_001)))
        );
        assert_eq!(
            edited("5000000001", &integer(true), Value::Int(1)),
            Err(EditParseError::IntegerOutOfRange {
                kind: IntegerKind {
                    width: IntegerWidth::W32,
                    signed: true,
                },
            }),
            "a value the column holds lifted the column's range"
        );
        assert_eq!(
            edited("5000000001", &integer(true), Value::Null),
            parse_edit_text("5000000001", &integer(true), EditContext::UpdateRow, None)
        );
    }
}
