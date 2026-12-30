use crate::column::ColumnInfo;
use crate::dialect::SqlDialect;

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
}
