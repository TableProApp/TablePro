use std::borrow::Cow;
use std::sync::Arc;

use tablepro_core::grid::DateFormat;
use tablepro_core::grid::find::{CANCEL_STRIDE, Needle};
use tokio_util::sync::CancellationToken;

use super::cell_view::Cell;
use super::held_rows::{HeldRows, Pending};
use super::value_kind::ValueKind;
use super::{GridDateFormat, ResultSet};
use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;
use crate::masking::off_the_caller;
use crate::row_edits::{GridOverlay, PendingCell, PendingKind, StorageClass};

// Past this many matches a search stops and says so, so a one-letter search of a million rows stays bounded.
const MATCH_LIMIT: usize = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FoundCell {
    pub row: u64,
    // The column's place in the set.
    pub column: u32,
}

// The cells a find bar's text is in, row by row and along each row in the order the grid shows its columns.
#[derive(Debug, uniffi::Object)]
pub struct GridFind {
    matches: Vec<FoundCell>,
    cut: bool,
}

#[uniffi::export]
impl ResultSet {
    // Searches every row the set holds, not only those on screen, with the pending edits in `overlay` in place of the
    // stored values and its new rows after the data rows. `columns` are the set's columns in the order the grid shows
    // them; a hidden column is left out. A value with no text of its own never matches. A date matches as the grid
    // lays it out in `date_format`.
    pub async fn find(
        self: Arc<Self>,
        query: String,
        columns: Vec<u32>,
        overlay: GridOverlay,
        date_format: GridDateFormat,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<GridFind>, CoreError> {
        let cancel = token(cancel);
        off_the_caller(move || search(&self, &query, &columns, overlay.into(), date_format.into(), &cancel)).await
    }
}

#[uniffi::export]
impl GridFind {
    pub fn count(&self) -> u64 {
        self.matches.len() as u64
    }

    // The search stopped at its limit, so the count is a floor.
    pub fn is_cut(&self) -> bool {
        self.cut
    }

    pub fn get(&self, index: u64) -> Option<FoundCell> {
        self.matches.get(usize::try_from(index).ok()?).copied()
    }

    // The first match in `row` or below it, else the first of all; `None` when nothing matched.
    pub fn first_from(&self, row: u64) -> Option<u64> {
        if self.matches.is_empty() {
            return None;
        }
        let at = self.matches.partition_point(|found| found.row < row);
        Some(if at == self.matches.len() { 0 } else { at as u64 })
    }

    pub fn index_of(&self, row: u64, column: u32) -> Option<u64> {
        let start = self.matches.partition_point(|found| found.row < row);
        self.matches[start..]
            .iter()
            .take_while(|found| found.row == row)
            .position(|found| found.column == column)
            .map(|offset| (start + offset) as u64)
    }

    // The matches in `count` rows from `first`, for the rows a grid draws.
    pub fn in_rows(&self, first: u64, count: u64) -> Vec<FoundCell> {
        let end = first.saturating_add(count);
        let start = self.matches.partition_point(|found| found.row < first);
        self.matches[start..]
            .iter()
            .take_while(|found| found.row < end)
            .copied()
            .collect()
    }
}

fn search(
    set: &ResultSet,
    query: &str,
    columns: &[u32],
    pending: Pending,
    date_format: DateFormat,
    cancel: &CancellationToken,
) -> Result<Arc<GridFind>, CoreError> {
    let Some(needle) = Needle::new(query) else {
        return Ok(Arc::new(GridFind {
            matches: Vec::new(),
            cut: false,
        }));
    };
    let rows = HeldRows::of(set);
    let columns: Vec<usize> = columns
        .iter()
        .filter_map(|column| usize::try_from(*column).ok())
        .filter(|column| *column < rows.width())
        .collect();
    let total = rows.len() + pending.draft_count();
    let mut matches = Vec::new();
    let mut scratch = Vec::new();
    for row in 0..total {
        if row % CANCEL_STRIDE as u64 == 0 && cancel.is_cancelled() {
            return Err(CoreError::Cancelled);
        }
        for &column in &columns {
            let found = match (row < rows.len(), pending.cell(row, column)) {
                (true, Some(edited)) => edited_holds(&needle, edited),
                (true, None) => rows
                    .shown_cell(row, column, date_format, &mut scratch)
                    .is_some_and(|cell| stored_holds(&needle, cell)),
                (false, _) => pending
                    .draft_cell(row - rows.len(), column)
                    .is_some_and(|edited| edited_holds(&needle, edited)),
            };
            if found {
                matches.push(FoundCell {
                    row,
                    column: u32::try_from(column).unwrap_or(u32::MAX),
                });
                if matches.len() >= MATCH_LIMIT {
                    return Ok(Arc::new(GridFind { matches, cut: true }));
                }
            }
        }
    }
    Ok(Arc::new(GridFind { matches, cut: false }))
}

// The core's rule for a value with no text of its own: NULL, a blob and an unreadable value never match.
fn stored_holds(needle: &Needle, cell: Cell<'_>) -> bool {
    match cell.kind {
        None | Some(ValueKind::Bytes | ValueKind::Undecodable) => false,
        Some(_) => needle.is_in(&text(cell.bytes)),
    }
}

fn edited_holds(needle: &Needle, cell: &PendingCell) -> bool {
    cell.kind == PendingKind::Value && cell.byte_length.is_none() && needle.is_in(&cell.text)
}

pub(super) fn text(bytes: &[u8]) -> Cow<'_, str> {
    String::from_utf8_lossy(bytes)
}

#[cfg(test)]
mod tests {
    use tablepro_core::Value;
    use tablepro_core::column::{ColumnType, ResultColumn, classify_type_name};

    use super::*;
    use crate::results::ResultStore;
    use crate::row_edits::{OverlayCell, OverlayRow};

    fn set(rows: Vec<Vec<Value>>) -> Arc<ResultSet> {
        let columns: Arc<[ResultColumn]> = vec![
            ResultColumn::new(
                "id",
                ColumnType {
                    kind: classify_type_name("integer"),
                    ..ColumnType::untyped_text("integer")
                },
            ),
            ResultColumn::new("fruit", ColumnType::untyped_text("text")),
            ResultColumn::new("note", ColumnType::untyped_text("text")),
        ]
        .into();
        let store = Arc::new(ResultStore::new(columns));
        store.append_rows(rows);
        store.finish();
        Arc::new(ResultSet::new(0, store))
    }

    fn text_value(value: &str) -> Value {
        Value::Text(value.to_owned())
    }

    fn orchard() -> Arc<ResultSet> {
        set(vec![
            vec![Value::Int(1), text_value("apple"), text_value("-")],
            vec![Value::Int(2), text_value("pear"), text_value("apple tart")],
            vec![Value::Int(3), text_value("Apple pie"), text_value("green APPLE")],
            vec![Value::Int(4), Value::Null, Value::Bytes(b"apple".to_vec())],
        ])
    }

    fn none() -> GridOverlay {
        GridOverlay {
            cells: Vec::new(),
            modified_rows: Vec::new(),
            deleted_rows: Vec::new(),
            drafts: Vec::new(),
        }
    }

    fn at(row: u64, column: u32) -> FoundCell {
        FoundCell { row, column }
    }

    fn all(find: &GridFind) -> Vec<FoundCell> {
        (0..find.count()).filter_map(|index| find.get(index)).collect()
    }

    #[tokio::test]
    async fn every_row_is_searched_in_the_order_the_grid_shows_its_columns() {
        let found = orchard()
            .find("APPLE".to_owned(), vec![2, 1], none(), GridDateFormat::Iso, None)
            .await
            .unwrap();

        assert_eq!(all(&found), [at(0, 1), at(1, 2), at(2, 2), at(2, 1)]);
        assert!(!found.is_cut());
        assert_eq!(found.first_from(2), Some(2));
        assert_eq!(
            found.first_from(9),
            Some(0),
            "past the last match it wraps to the first"
        );
        assert_eq!(found.index_of(2, 1), Some(3));
        assert_eq!(found.index_of(1, 1), None);
        assert_eq!(found.in_rows(1, 2), [at(1, 2), at(2, 2), at(2, 1)]);
    }

    #[tokio::test]
    async fn a_number_matches_as_shown_and_a_hidden_column_is_left_out() {
        let found = orchard()
            .find("3".to_owned(), vec![0, 1, 2], none(), GridDateFormat::Iso, None)
            .await
            .unwrap();
        assert_eq!(all(&found), [at(2, 0)]);

        let hidden = orchard()
            .find("apple".to_owned(), vec![2], none(), GridDateFormat::Iso, None)
            .await
            .unwrap();
        assert_eq!(all(&hidden), [at(1, 2), at(2, 2)]);
    }

    #[tokio::test]
    async fn pending_values_replace_the_stored_ones_and_new_rows_follow_the_data() {
        let overlay = GridOverlay {
            cells: vec![
                OverlayCell {
                    row: 0,
                    column: 1,
                    cell: PendingCell {
                        kind: PendingKind::Value,
                        text: "plum".to_owned(),
                        float: false,
                        toggle: false,
                        storage: StorageClass::Declared,
                        byte_length: None,
                    },
                },
                OverlayCell {
                    row: 1,
                    column: 1,
                    cell: PendingCell {
                        kind: PendingKind::Value,
                        text: "crab apple".to_owned(),
                        float: false,
                        toggle: false,
                        storage: StorageClass::Declared,
                        byte_length: None,
                    },
                },
            ],
            modified_rows: vec![0, 1],
            deleted_rows: Vec::new(),
            drafts: vec![OverlayRow {
                cells: vec![
                    PendingCell {
                        kind: PendingKind::Default,
                        text: String::new(),
                        float: false,
                        toggle: false,
                        storage: StorageClass::Declared,
                        byte_length: None,
                    },
                    PendingCell {
                        kind: PendingKind::Value,
                        text: "apple".to_owned(),
                        float: false,
                        toggle: false,
                        storage: StorageClass::Declared,
                        byte_length: None,
                    },
                ],
            }],
        };

        let found = orchard()
            .find("apple".to_owned(), vec![1, 2], overlay, GridDateFormat::Iso, None)
            .await
            .unwrap();

        assert_eq!(all(&found), [at(1, 1), at(1, 2), at(2, 1), at(2, 2), at(4, 1)]);
    }

    #[tokio::test]
    async fn the_hex_of_a_loaded_file_is_no_text_to_find() {
        let overlay = GridOverlay {
            cells: vec![OverlayCell {
                row: 0,
                column: 1,
                cell: PendingCell {
                    kind: PendingKind::Value,
                    text: "0xabab".to_owned(),
                    float: false,
                    toggle: false,
                    storage: StorageClass::Declared,
                    byte_length: Some(2),
                },
            }],
            modified_rows: vec![0],
            deleted_rows: Vec::new(),
            drafts: Vec::new(),
        };

        let found = orchard()
            .find("abab".to_owned(), vec![1], overlay, GridDateFormat::Iso, None)
            .await
            .unwrap();

        assert_eq!(all(&found), []);
    }

    #[tokio::test]
    async fn a_sorted_set_is_searched_in_its_order() {
        let sorted = orchard().sorted(1, false, None).await.unwrap();

        let found = sorted
            .find("pear".to_owned(), vec![1], none(), GridDateFormat::Iso, None)
            .await
            .unwrap();

        assert_eq!(all(&found), [at(0, 1)]);
    }

    #[tokio::test]
    async fn an_empty_query_finds_nothing_and_a_cancel_stops_the_search() {
        let empty = orchard()
            .find(String::new(), vec![1], none(), GridDateFormat::Iso, None)
            .await
            .unwrap();
        assert_eq!(empty.count(), 0);
        assert_eq!(empty.first_from(0), None);

        let cancel = CancelToken::new();
        cancel.cancel();
        let stopped = orchard()
            .find("apple".to_owned(), vec![1], none(), GridDateFormat::Iso, Some(cancel))
            .await;
        assert!(matches!(stopped, Err(CoreError::Cancelled)), "{stopped:?}");
    }

    #[tokio::test]
    async fn a_date_matches_as_the_grid_lays_it_out() {
        let day = chrono::NaiveDate::from_ymd_opt(2024, 12, 31).unwrap();
        let dates = set(vec![
            vec![
                Value::Int(1),
                Value::Date(tablepro_core::value::Temporal::Finite(day)),
                text_value("2024-12-31"),
            ],
            vec![Value::Int(2), Value::Null, text_value("31/12/2024")],
        ]);
        let find = |query: &str, format| dates.clone().find(query.to_owned(), vec![1, 2], none(), format, None);

        let european = find("31/12", GridDateFormat::EuShort).await.unwrap();
        let iso = find("31/12", GridDateFormat::Iso).await.unwrap();
        let typed = find("2024-12", GridDateFormat::EuShort).await.unwrap();

        assert_eq!(all(&european), [at(0, 1), at(1, 2)]);
        assert_eq!(all(&iso), [at(1, 2)]);
        assert_eq!(
            all(&typed),
            [at(0, 2)],
            "text stays as typed; the date reads 31/12/2024"
        );
    }
}
