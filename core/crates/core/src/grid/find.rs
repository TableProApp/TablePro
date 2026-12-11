// A cell matches when its whole value holds the text, ignoring case. A value with no text of its own (NULL, a blob, an
// unreadable value) never matches, so no placeholder an app words is ever found.

use crate::column::ColumnType;
use crate::grid::DateFormat;
use crate::grid::display::whole_text;
use crate::value::Value;

// Rows searched between two looks at the cancel.
pub const CANCEL_STRIDE: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindMatch {
    pub row: usize,
    // The column's index in a row.
    pub column: usize,
}

// Folded once rather than for every cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Needle {
    folded: String,
    ascii: bool,
}

impl Needle {
    // An empty query finds nothing.
    pub fn new(query: &str) -> Option<Self> {
        if query.is_empty() {
            return None;
        }
        let folded = query.to_lowercase();
        let ascii = folded.is_ascii();
        Some(Self { folded, ascii })
    }

    // Case folds as `str::to_lowercase` folds it.
    pub fn is_in(&self, text: &str) -> bool {
        if text.is_ascii() {
            // ASCII folds only to ASCII, so a needle outside it is never in the text.
            return self.ascii && ascii_contains(text.as_bytes(), self.folded.as_bytes());
        }
        text.to_lowercase().contains(&self.folded)
    }
}

// `needle` is already lowercase.
fn ascii_contains(text: &[u8], needle: &[u8]) -> bool {
    if needle.len() > text.len() {
        return false;
    }
    text.windows(needle.len())
        .any(|window| window.iter().zip(needle).all(|(a, b)| a.to_ascii_lowercase() == *b))
}

// A row with its pending values laid over the stored ones; NULL past its end.
pub trait FindRow {
    fn value(&self, column: usize) -> &Value;
}

// A shown column; `index` is where its value sits in a row.
#[derive(Debug, Clone, Copy)]
pub struct FindColumn<'a> {
    pub index: usize,
    pub column_type: &'a ColumnType,
}

// Row by row, then along `columns` in the order the grid shows them, with dates laid out as the grid shows them. A
// cancel or `limit` stops it with what it found.
pub fn find_matches<R: FindRow>(
    query: &str,
    rows: &[R],
    columns: &[FindColumn<'_>],
    date_format: DateFormat,
    limit: usize,
    cancelled: &dyn Fn() -> bool,
) -> Vec<FindMatch> {
    let Some(needle) = Needle::new(query) else {
        return Vec::new();
    };
    let mut scratch = String::new();
    let mut matches = Vec::new();
    for (row_index, row) in rows.iter().enumerate() {
        if row_index % CANCEL_STRIDE == 0 && cancelled() {
            break;
        }
        for column in columns {
            let value = row.value(column.index);
            let Some(text) = whole_text(value, column.column_type, date_format, &mut scratch) else {
                continue;
            };
            if needle.is_in(text) {
                matches.push(FindMatch {
                    row: row_index,
                    column: column.index,
                });
                if matches.len() >= limit {
                    return matches;
                }
            }
        }
    }
    matches
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::column::ColumnKind;
    use crate::value::Temporal;

    struct Row(Vec<Value>);

    static NULL: Value = Value::Null;

    impl FindRow for Row {
        fn value(&self, column: usize) -> &Value {
            self.0.get(column).unwrap_or(&NULL)
        }
    }

    fn text_type() -> ColumnType {
        ColumnType::untyped_text("text")
    }

    fn find(query: &str, rows: &[Row], order: &[usize], cancelled: &dyn Fn() -> bool) -> Vec<FindMatch> {
        let column = text_type();
        let columns: Vec<FindColumn<'_>> = order
            .iter()
            .map(|index| FindColumn {
                index: *index,
                column_type: &column,
            })
            .collect();
        find_matches(query, rows, &columns, DateFormat::Iso, usize::MAX, cancelled)
    }

    fn text(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    fn at(row: usize, column: usize) -> FindMatch {
        FindMatch { row, column }
    }

    #[test]
    fn a_long_value_matches_past_the_cells_cut() {
        let long = format!("{}needle", "x".repeat(2_000));
        let rows = [Row(vec![text(&long)]), Row(vec![text(&"y".repeat(2_000))])];

        assert_eq!(find("needle", &rows, &[0], &|| false), vec![at(0, 0)]);
        assert!(find("more bytes", &rows, &[0], &|| false).is_empty());
    }

    #[test]
    fn matches_come_in_row_order_then_display_order() {
        let rows = [
            Row(vec![text("apple"), text("Pineapple"), text("pear")]),
            Row(vec![text("grape"), Value::Int(42), text("APPLE pie")]),
        ];

        assert_eq!(
            find("apple", &rows, &[2, 0, 1], &|| false),
            vec![at(0, 0), at(0, 1), at(1, 2)]
        );
        assert_eq!(
            find("4", &rows, &[0, 1, 2], &|| false),
            vec![at(1, 1)],
            "a number matches as it is shown"
        );
    }

    #[test]
    fn null_a_blob_an_unreadable_value_and_an_empty_query_never_match() {
        let rows = [Row(vec![
            Value::Null,
            text("null"),
            Value::Bytes(b"bytes".to_vec()),
            Value::Undecodable(
                crate::value::UndecodedValue {
                    type_name: "money".to_owned(),
                    reason: crate::value::UndecodableReason::UnsupportedType,
                }
                .into(),
            ),
        ])];

        assert_eq!(find("null", &rows, &[0, 1, 2, 3], &|| false), vec![at(0, 1)]);
        assert!(find("byte", &rows, &[0, 1, 2, 3], &|| false).is_empty());
        assert!(find("money", &rows, &[0, 1, 2, 3], &|| false).is_empty());
        assert!(find("", &rows, &[0, 1], &|| false).is_empty());
    }

    #[test]
    fn case_folds_past_ascii() {
        let rows = [Row(vec![text("Ärger"), text("straße"), text("Kelvin")])];

        assert_eq!(find("äR", &rows, &[0, 1, 2], &|| false), vec![at(0, 0)]);
        assert_eq!(find("STRAßE", &rows, &[0, 1, 2], &|| false), vec![at(0, 1)]);
        // The Kelvin sign folds to an ASCII k.
        assert_eq!(find("\u{212a}elvin", &rows, &[0, 1, 2], &|| false), vec![at(0, 2)]);
        assert!(find("é", &rows, &[0, 1, 2], &|| false).is_empty());
    }

    #[test]
    fn a_hidden_column_is_not_searched() {
        let rows = [Row(vec![text("x"), text("x")])];

        assert_eq!(find("x", &rows, &[1], &|| false), vec![at(0, 1)]);
    }

    #[test]
    fn a_cancel_stops_at_the_next_check_with_what_it_found() {
        let rows: Vec<Row> = (0..1_000).map(|_| Row(vec![text("hit")])).collect();
        let checks = Cell::new(0);
        let cancelled = || {
            checks.set(checks.get() + 1);
            checks.get() > 1
        };

        let found = find("hit", &rows, &[0], &cancelled);

        assert_eq!(found.len(), CANCEL_STRIDE, "rows past the cancel were searched");
        assert_eq!(checks.get(), 2);
        assert_eq!(find("hit", &rows, &[0], &|| true), Vec::new());
    }

    #[test]
    fn the_search_stops_at_its_limit() {
        let rows: Vec<Row> = (0..10).map(|_| Row(vec![text("hit"), text("hit")])).collect();
        let column = text_type();
        let columns = [0, 1].map(|index| FindColumn {
            index,
            column_type: &column,
        });

        let found = find_matches("hit", &rows, &columns, DateFormat::Iso, 3, &|| false);

        assert_eq!(found, vec![at(0, 0), at(0, 1), at(1, 0)]);
    }

    #[test]
    fn dates_match_as_the_date_format_lays_them_out() {
        let day = chrono::NaiveDate::from_ymd_opt(2024, 12, 31).expect("a date");
        let rows = [Row(vec![Value::Date(Temporal::Finite(day))]), Row(vec![Value::Null])];
        let column = ColumnType {
            kind: ColumnKind::Date,
            ..ColumnType::untyped_text("date")
        };
        let columns = [FindColumn {
            index: 0,
            column_type: &column,
        }];

        assert_eq!(
            find_matches("31/12/2024", &rows, &columns, DateFormat::EuShort, usize::MAX, &|| {
                false
            }),
            vec![at(0, 0)]
        );
        assert!(find_matches("31/12/2024", &rows, &columns, DateFormat::Iso, usize::MAX, &|| false).is_empty());
        assert!(find_matches("NULL", &rows, &columns, DateFormat::EuShort, usize::MAX, &|| false).is_empty());
    }

    #[test]
    fn the_needle_folds_ascii_without_a_copy_and_matches_as_to_lowercase_does() {
        let needle = Needle::new("AbC").expect("a needle");
        assert!(needle.is_in("xxabcxx"));
        assert!(needle.is_in("XABC"));
        assert!(!needle.is_in("ab"));
        assert!(needle.is_in("ÀABC"));
        assert!(Needle::new("").is_none());
    }
}
