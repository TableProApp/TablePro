use tablepro_core::Value;
pub use tablepro_core::grid::find::FindMatch;
use tablepro_core::grid::find::{FindColumn, FindRow};
use tablepro_linux_platform::settings::DateFormat;

use super::date_display::core_format;
use super::{GridColumn, RowSnapshot};

impl FindRow for RowSnapshot {
    fn value(&self, column: usize) -> &Value {
        RowSnapshot::value(self, column)
    }
}

/// The core's find over the grid's rows, along the columns in `order`, the
/// positions in `columns` as displayed.
pub fn find_matches(
    query: &str,
    rows: &[RowSnapshot],
    columns: &[GridColumn],
    order: &[usize],
    date_format: DateFormat,
    cancelled: &dyn Fn() -> bool,
) -> Vec<FindMatch> {
    let shown: Vec<FindColumn<'_>> = order
        .iter()
        .filter_map(|position| columns.get(*position))
        .map(|column| FindColumn {
            index: column.index,
            column_type: &column.column_type,
        })
        .collect();
    tablepro_core::grid::find::find_matches(query, rows, &shown, core_format(date_format), usize::MAX, cancelled)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tablepro_core::Value;
    use tablepro_core::column::ColumnKind;

    use super::FindMatch;
    use crate::services::grid::test_columns::result_only;
    use crate::services::grid::{GridColumn, RowSnapshot};
    use tablepro_linux_platform::settings::DateFormat;

    fn columns(count: usize) -> Vec<GridColumn> {
        (0..count)
            .map(|index| GridColumn {
                index,
                ..result_only(&format!("c{index}"), ColumnKind::Other)
            })
            .collect()
    }

    fn row(values: &[Value]) -> RowSnapshot {
        RowSnapshot::new(Arc::from(values.to_vec()), Vec::new())
    }

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    fn at(row: usize, column: usize) -> FindMatch {
        FindMatch { row, column }
    }

    fn find(query: &str, rows: &[RowSnapshot], order: &[usize]) -> Vec<FindMatch> {
        super::find_matches(query, rows, &columns(3), order, DateFormat::Iso, &|| false)
    }

    #[test]
    fn matches_come_in_row_order_then_display_order_and_skip_hidden_columns() {
        let rows = [
            row(&[text("apple"), text("Pineapple"), text("pear")]),
            row(&[text("grape"), Value::Int(42), text("APPLE pie")]),
        ];

        assert_eq!(find("apple", &rows, &[2, 0, 1]), vec![at(0, 0), at(0, 1), at(1, 2)]);
        assert_eq!(find("apple", &rows, &[1]), vec![at(0, 1)]);
        assert_eq!(
            find("4", &rows, &[0, 1, 2]),
            vec![at(1, 1)],
            "a number matches as it is shown"
        );
    }

    #[test]
    fn a_pending_value_is_searched_in_place_of_the_stored_one() {
        let pending = RowSnapshot::new(Arc::from(vec![text("old")]), vec![(0, text("new"))]);

        assert_eq!(find("new", std::slice::from_ref(&pending), &[0]), vec![at(0, 0)]);
        assert!(find("old", &[pending], &[0]).is_empty());
    }

    #[test]
    fn date_matches_use_the_explicit_format_without_changing_null_rules() {
        use tablepro_core::value::Temporal;
        let day = chrono::NaiveDate::from_ymd_opt(2024, 12, 31).expect("a date");
        let rows = [row(&[Value::Date(Temporal::Finite(day))]), row(&[Value::Null])];
        let column = result_only("day", ColumnKind::Date);
        let columns = [column];
        assert_eq!(
            super::find_matches("31/12/2024", &rows, &columns, &[0], DateFormat::EuShort, &|| false),
            vec![at(0, 0)]
        );
        assert!(super::find_matches("31/12/2024", &rows, &columns, &[0], DateFormat::Iso, &|| false).is_empty());
        assert!(super::find_matches("NULL", &rows, &columns, &[0], DateFormat::EuShort, &|| false).is_empty());
    }
}
