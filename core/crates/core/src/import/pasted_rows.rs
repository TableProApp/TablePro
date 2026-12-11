use crate::column::ColumnInfo;
use crate::dialect::SqlDialect;
use crate::edit::{CellInput, read_cell};
use crate::value::Value;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PastedRows {
    pub rows: Vec<Vec<CellInput>>,
    /// Values the paste found no column to put in: past the last
    /// column, under a header no column has, or in a column the server
    /// fills or the grid cannot edit.
    pub skipped: usize,
}

impl PastedRows {
    // A pasted NULL is a value read elsewhere, which a document engine reads for a field a row lacks.
    pub fn read_nulls(&mut self, columns: &[ColumnInfo], dialect: &dyn SqlDialect) {
        for row in &mut self.rows {
            for (cell, column) in row.iter_mut().zip(columns) {
                if matches!(cell, CellInput::Value(Value::Null)) {
                    *cell = read_cell(Value::Null, column, dialect);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::column::{ColumnDefault, ColumnType, SqlExpression};
    use crate::dialect::TestDialect;

    fn field(default: ColumnDefault) -> ColumnInfo {
        ColumnInfo {
            name: "email".to_owned(),
            column_type: ColumnType::untyped_text("string"),
            nullable: true,
            primary_key: false,
            is_auto_increment: false,
            is_generated: false,
            partition_scoped: false,
            default,
            comment: None,
        }
    }

    #[test]
    fn a_null_where_a_missing_field_reads_as_null_takes_the_new_row_s_cell() {
        let columns = [field(ColumnDefault::Expression(SqlExpression::from_catalog_text(
            "now()",
        )))];
        let null = || PastedRows {
            rows: vec![vec![CellInput::Value(Value::Null)]],
            skipped: 0,
        };
        let mut document = null();
        let mut table = null();

        document.read_nulls(&columns, &TestDialect::default().reading_missing_as_null());
        table.read_nulls(&columns, &TestDialect::default());

        assert_eq!(document.rows[0][0], CellInput::Default);
        assert_eq!(table.rows[0][0], CellInput::Value(Value::Null));
    }
}
