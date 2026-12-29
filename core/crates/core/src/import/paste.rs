use crate::column::{ColumnInfo, ColumnKind};
use crate::dialect::SqlDialect;
use crate::edit::EditParseError;
use crate::value::Value;

use super::pasted_table::parse_json_array;
use super::{CsvRowError, ImportError, MAX_CSV_FILE_BYTES, PastedRows, PastedTable};

// Each pasted row becomes a pending row the grid holds, so a paste past this asks first; Import CSV is the tool for more.
pub const PASTE_CONFIRM_ROWS: usize = 1_000;

// The cells a grid copy offers beside its text, else the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasteSource {
    Cells(Vec<u8>),
    Text(String),
}

impl PasteSource {
    fn len(&self) -> usize {
        match self {
            Self::Cells(json) => json.len(),
            Self::Text(text) => text.len(),
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum PasteRead {
    // No rows in it.
    Nothing,
    // More than a paste reads at once.
    TooLarge,
    // One value alone, for the cell the paste starts at; `None` is a NULL.
    Value(Option<String>),
    Rows(PastedRows),
    Unreadable(ImportError),
    Refused(CsvRowError),
}

// What the clipboard holds read against `columns`, the fields going to `in_order` (the columns as the grid shows them,
// from the one the paste starts at). With a cell to start at, one value alone is that cell's.
pub fn read_paste(
    source: &PasteSource,
    columns: &[ColumnInfo],
    in_order: &[usize],
    at_cell: bool,
    dialect: Option<&dyn SqlDialect>,
) -> PasteRead {
    // Another program's clipboard can hold anything; the app may have read it whole.
    if source.len() > MAX_CSV_FILE_BYTES {
        return PasteRead::TooLarge;
    }
    let read = match source {
        PasteSource::Cells(json) => PastedTable::from_cells(json),
        PasteSource::Text(text) => PastedTable::read(text),
    };
    let table = match read {
        Ok(table) => table,
        Err(error) => return PasteRead::Unreadable(error),
    };
    if table.is_empty() {
        return PasteRead::Nothing;
    }
    if table.too_large_for(columns.len()) {
        return PasteRead::TooLarge;
    }
    if at_cell && let Some(value) = table.single_value() {
        if let Some(text) = value
            && text.trim_start().starts_with('[')
            && let Some(column) = in_order.first().and_then(|&index| columns.get(index))
            && matches!(column.column_type.kind, ColumnKind::Array { .. })
            && let Some(array) = dialect.and_then(SqlDialect::array_text)
        {
            return match parse_json_array(text.trim(), &column.column_type) {
                Ok(Value::Array(elements)) => match array.format_array(&elements, &column.column_type) {
                    Ok(formatted) => PasteRead::Value(Some(formatted)),
                    Err(reason) => PasteRead::Refused(CsvRowError {
                        line: 1,
                        column: column.name.clone(),
                        text: text.to_owned(),
                        reason: EditParseError::InvalidArray {
                            reason: format!("{reason:?}"),
                        },
                    }),
                },
                Ok(_) => PasteRead::Value(Some(text.to_owned())),
                Err(reason) => PasteRead::Refused(CsvRowError {
                    line: 1,
                    column: column.name.clone(),
                    text: text.to_owned(),
                    reason,
                }),
            };
        }
        return PasteRead::Value(value.map(str::to_owned));
    }
    match table.rows(columns, in_order, dialect) {
        Ok(rows) => PasteRead::Rows(rows),
        Err(error) => PasteRead::Refused(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::column::{ColumnDefault, ColumnKind, ColumnType, IntegerKind, IntegerWidth, ReadForm, TextLength};
    use crate::edit::{CellInput, EditParseError};
    use crate::value::Value;

    fn column(name: &str, kind: ColumnKind) -> ColumnInfo {
        ColumnInfo {
            name: name.to_owned(),
            column_type: ColumnType {
                name: "t".to_owned(),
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

    fn columns() -> Vec<ColumnInfo> {
        vec![
            column(
                "name",
                ColumnKind::Text {
                    length: TextLength::Unbounded,
                },
            ),
            column(
                "age",
                ColumnKind::Integer(IntegerKind {
                    width: IntegerWidth::W32,
                    signed: true,
                }),
            ),
        ]
    }

    fn text(text: &str) -> PasteSource {
        PasteSource::Text(text.to_owned())
    }

    #[test]
    fn rows_fill_the_columns_in_the_order_given() {
        let read = read_paste(&text("Ada\t36\nGrace\t45\n"), &columns(), &[0, 1], true, None);

        let PasteRead::Rows(rows) = read else {
            panic!("rows, not {read:?}");
        };
        assert_eq!(rows.rows.len(), 2);
        assert_eq!(rows.rows[1][1], CellInput::Value(Value::Int(45)));
    }

    #[test]
    fn one_value_goes_to_the_cell_and_rows_with_no_cell_to_start_at() {
        assert_eq!(
            read_paste(&text("Ada"), &columns(), &[0, 1], true, None),
            PasteRead::Value(Some("Ada".to_owned()))
        );
        assert_eq!(
            read_paste(&text("NULL"), &columns(), &[0, 1], true, None),
            PasteRead::Value(None)
        );
        assert!(matches!(
            read_paste(&text("Ada"), &columns(), &[0, 1], false, None),
            PasteRead::Rows(_)
        ));
    }

    #[test]
    fn empty_text_is_nothing_and_a_value_the_column_cannot_read_is_refused() {
        assert_eq!(
            read_paste(&text("\n\n"), &columns(), &[0, 1], true, None),
            PasteRead::Nothing
        );

        let read = read_paste(&text("Ada\tforty\nGrace\t45\n"), &columns(), &[0, 1], true, None);

        let PasteRead::Refused(error) = read else {
            panic!("refused, not {read:?}");
        };
        assert_eq!((error.line, error.column.as_str()), (1, "age"));
        assert_eq!(error.reason, EditParseError::InvalidInteger);
    }

    #[test]
    fn more_than_a_paste_reads_is_too_large() {
        let past = "x".repeat(MAX_CSV_FILE_BYTES + 1);

        assert_eq!(
            read_paste(&text(&past), &columns(), &[0, 1], false, None),
            PasteRead::TooLarge
        );
        assert_eq!(
            read_paste(&PasteSource::Cells(past.into_bytes()), &columns(), &[0, 1], false, None),
            PasteRead::TooLarge
        );
    }

    #[test]
    fn cells_that_are_not_a_copy_are_unreadable() {
        assert!(matches!(
            read_paste(
                &PasteSource::Cells(b"{\"rows\": 3}".to_vec()),
                &columns(),
                &[0, 1],
                false,
                None
            ),
            PasteRead::Unreadable(ImportError::Malformed { .. })
        ));
    }

    #[derive(Debug)]
    struct TestArrayFormat;

    impl crate::edit::ArrayTextDialect for TestArrayFormat {
        fn format_array(
            &self,
            elements: &[Value],
            _column: &ColumnType,
        ) -> Result<String, crate::value::UndecodableReason> {
            let items: Vec<String> = elements
                .iter()
                .map(|value| match value {
                    Value::Text(text) => text.clone(),
                    Value::Null => "NULL".to_owned(),
                    _ => "?".to_owned(),
                })
                .collect();
            Ok(format!("{{{}}}", items.join(",")))
        }

        fn parse_array(&self, _text: &str, _column: &ColumnType) -> Result<Value, EditParseError> {
            Err(EditParseError::InvalidArray {
                reason: "unused".to_owned(),
            })
        }
    }

    #[derive(Debug)]
    struct TestArrayDialect;

    impl SqlDialect for TestArrayDialect {
        fn capabilities(&self) -> crate::dialect::DialectCapabilities {
            crate::dialect::DialectCapabilities {
                exact_row_counts: true,
                insert_conflict: crate::dialect::InsertConflict::Refused,
            }
        }
        fn grammar(&self) -> crate::sql_syntax::SqlGrammar {
            crate::sql_syntax::SqlGrammar::PostgreSql
        }
        fn quote_identifier(&self, name: &str) -> String {
            name.to_owned()
        }
        fn placeholder(
            &self,
            _ordinal: usize,
            _value: Value,
            _target: crate::dialect::BindTarget<'_>,
        ) -> Result<crate::dialect::Placeholder, crate::dialect::BindError> {
            unreachable!()
        }
        fn literal(&self, _value: &Value, _column: &ColumnType) -> Result<String, crate::dialect::LiteralError> {
            unreachable!()
        }
        fn escape_like_text(&self, text: &str) -> String {
            text.to_owned()
        }
        fn row_window(&self, _order_by: Option<&str>, _limit: u64, _offset: u64) -> String {
            String::new()
        }
        fn row_value_after(
            &self,
            _key_sql: &[String],
            _markers: &[String],
            _direction: crate::dialect::KeysetDirection,
        ) -> String {
            String::new()
        }
        fn engine_row_id(&self, _id: crate::meta::EngineRowId) -> Option<String> {
            None
        }
        fn engine_row_id_column(&self, _part: crate::meta::EngineRowIdPart) -> Option<String> {
            None
        }
        fn parse_type(&self, _text: &str) -> Result<ColumnType, crate::sql_syntax::TypeSyntaxError> {
            unreachable!()
        }
        fn parse_expression(
            &self,
            _text: &str,
        ) -> Result<crate::column::SqlExpression, crate::sql_syntax::ExpressionSyntaxError> {
            unreachable!()
        }
        fn history_recording(&self, _sql: &str) -> crate::sql_syntax::HistoryRecording {
            crate::sql_syntax::HistoryRecording::Record
        }
        fn array_text(&self) -> Option<&dyn crate::edit::ArrayTextDialect> {
            Some(&TestArrayFormat)
        }
    }

    #[test]
    fn single_cell_json_array_paste_normalizes_to_server_form() {
        let mut tags = column(
            "tags",
            ColumnKind::Array {
                element: Box::new(ColumnKind::Text {
                    length: TextLength::Unbounded,
                }),
            },
        );
        tags.column_type.name = "text[]".to_owned();
        let columns = [tags];
        let dialect = TestArrayDialect;

        assert_eq!(
            read_paste(&text(r#"["a","b"]"#), &columns, &[0], true, Some(&dialect)),
            PasteRead::Value(Some("{a,b}".to_owned()))
        );
        assert_eq!(
            read_paste(&text(r#"["a","b"]"#), &columns, &[0], true, None),
            PasteRead::Value(Some(r#"["a","b"]"#.to_owned()))
        );
        let refused = read_paste(&text("[bad"), &columns, &[0], true, Some(&dialect));
        assert!(matches!(
            refused,
            PasteRead::Refused(CsvRowError {
                reason: EditParseError::InvalidArray { .. },
                ..
            })
        ));
    }
}
