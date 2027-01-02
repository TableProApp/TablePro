use std::borrow::Cow;
use std::sync::{Arc, Mutex, PoisonError};

use tablepro_core::column::ResultColumn;
use tablepro_core::grid::highlight::{HighlightRule, HighlightRules, HighlightValue};
use uuid::Uuid;

use super::ResultSet;
use super::cell_view::Cell;
use super::find::text;
use super::held_rows::{HeldRows, Pending};
use super::value_kind::ValueKind;
use crate::highlight::{HighlightColorTag, HighlightRuleRecord, rule_of};
use crate::row_edits::{GridOverlay, PendingCell, PendingKind, StorageClass};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct CellTint {
    // The column's place in the set.
    pub column: u32,
    pub color: HighlightColorTag,
}

// A row's highlight: the colour of its row rule, and the cells their own rules colour, which win over it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RowTint {
    pub row: u64,
    pub color: Option<HighlightColorTag>,
    pub cells: Vec<CellTint>,
}

// A set's highlight rules, compiled against its columns and matched against the whole values it holds, the pending
// edits laid over them, never the text a cell cut.
#[derive(uniffi::Object)]
pub struct GridHighlighter {
    set: Arc<ResultSet>,
    rules: Vec<HighlightRule>,
    compiled: Mutex<Arc<Compiled>>,
    // Held only to swap, so a read under way never keeps the UI thread's next overlay waiting.
    pending: Mutex<Arc<Pending>>,
}

// Rules compiled against the columns as the set named them then.
struct Compiled {
    columns: Arc<[ResultColumn]>,
    rules: HighlightRules,
}

impl Compiled {
    fn new(rules: &[HighlightRule], columns: Arc<[ResultColumn]>) -> Arc<Self> {
        let compiled = HighlightRules::compile(rules, &columns[..]);
        Arc::new(Self {
            columns,
            rules: compiled,
        })
    }
}

#[uniffi::export]
impl ResultSet {
    // A rule names its column by name and occurrence; one naming a column the set lacks waits and colours nothing.
    pub fn highlighter(self: Arc<Self>, rules: Vec<HighlightRuleRecord>) -> Arc<GridHighlighter> {
        let rules: Vec<_> = rules.into_iter().map(|rule| rule_of(rule, Uuid::nil())).collect();
        let compiled = Compiled::new(&rules, self.result_columns());
        Arc::new(GridHighlighter {
            set: self,
            rules,
            compiled: Mutex::new(compiled),
            pending: Mutex::new(Arc::default()),
        })
    }
}

#[uniffi::export]
impl GridHighlighter {
    // No rule of the set's can colour a row.
    pub fn is_empty(&self) -> bool {
        self.compiled().rules.is_empty()
    }

    // The edits the grid draws now, which the rules read in place of the stored values.
    pub fn set_overlay(&self, overlay: GridOverlay) {
        *self.pending.lock().unwrap_or_else(PoisonError::into_inner) = Arc::new(overlay.into());
    }

    // The rows from `first` that a rule colours, for the rows a grid draws; new rows follow the data rows.
    pub fn rows(&self, first: u64, count: u64) -> Vec<RowTint> {
        let compiled = self.compiled();
        if compiled.rules.is_empty() {
            return Vec::new();
        }
        let held = HeldRows::of(&self.set);
        let pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let end = first
            .saturating_add(count)
            .min(held.len().saturating_add(pending.draft_count()));
        let mut tints = Vec::new();
        let mut scratch = Vec::new();
        for row in first..end {
            let mut values = vec![HighlightValue::Unavailable; held.width()];
            for column in compiled.rules.columns() {
                let value = match (row < held.len(), pending.cell(row, column)) {
                    (true, Some(edited)) => edited_value(edited),
                    (true, None) => held
                        .cell(row, column, &mut scratch)
                        .map_or(HighlightValue::Unavailable, stored_value),
                    (false, _) => pending
                        .draft_cell(row - held.len(), column)
                        .map_or(HighlightValue::Unavailable, edited_value),
                };
                if let Some(slot) = values.get_mut(column) {
                    *slot = value;
                }
            }
            let found = compiled.rules.highlight(&values);
            if found.is_none() {
                continue;
            }
            tints.push(RowTint {
                row,
                color: found.row.map(HighlightColorTag::from),
                cells: found
                    .cells
                    .iter()
                    .map(|(column, color)| CellTint {
                        column: u32::try_from(*column).unwrap_or(u32::MAX),
                        color: (*color).into(),
                    })
                    .collect(),
            });
        }
        tints
    }
}

impl GridHighlighter {
    // A streamed result can name its column types after its first rows; a numeric rule then compares as numbers.
    fn compiled(&self) -> Arc<Compiled> {
        let columns = self.set.result_columns();
        let mut compiled = self.compiled.lock().unwrap_or_else(PoisonError::into_inner);
        if !Arc::ptr_eq(&compiled.columns, &columns) {
            *compiled = Compiled::new(&self.rules, columns);
        }
        compiled.clone()
    }
}

// A blob has no text a rule reads, and an unreadable value is no value at all, so neither is NULL.
fn stored_value(cell: Cell<'_>) -> HighlightValue<'static> {
    match cell.kind {
        None => HighlightValue::Null,
        Some(ValueKind::Bytes) => HighlightValue::NonText,
        Some(ValueKind::Undecodable) => HighlightValue::Unavailable,
        Some(_) => HighlightValue::Text(Cow::Owned(text(cell.bytes).into_owned())),
    }
}

// DEFAULT is the server's to fill, so no rule reads it yet.
fn edited_value(cell: &PendingCell) -> HighlightValue<'static> {
    match cell.kind {
        PendingKind::Value if cell.byte_length.is_some() => HighlightValue::NonText,
        PendingKind::Value => HighlightValue::Text(Cow::Owned(cell.text.clone())),
        PendingKind::Null => HighlightValue::Null,
        PendingKind::Default => HighlightValue::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::Value;
    use tablepro_core::column::{ColumnType, ResultColumn, classify_type_name};

    use super::*;
    use crate::filter::{FilterOpTag, FilterValueArg};
    use crate::highlight::{HighlightTargetTag, highlight_rule_new};
    use crate::results::ResultStore;
    use crate::row_edits::{OverlayCell, OverlayRow};

    fn set() -> Arc<ResultSet> {
        let columns: Arc<[ResultColumn]> = vec![
            ResultColumn::new(
                "amount",
                ColumnType {
                    kind: classify_type_name("numeric"),
                    ..ColumnType::untyped_text("numeric")
                },
            ),
            ResultColumn::new("status", ColumnType::untyped_text("text")),
            ResultColumn::new("status", ColumnType::untyped_text("text")),
        ]
        .into();
        let store = Arc::new(ResultStore::new(columns));
        store.append_rows(vec![
            vec![Value::Int(5), Value::Text("ok".to_owned()), Value::Null],
            vec![
                Value::Int(250),
                Value::Text("error".to_owned()),
                Value::Text("late".to_owned()),
            ],
            vec![Value::Int(10), Value::Null, Value::Bytes(vec![1])],
        ]);
        store.finish();
        Arc::new(ResultSet::new(0, store))
    }

    fn rule(column: &str, op: FilterOpTag, value: Option<&str>) -> HighlightRuleRecord {
        HighlightRuleRecord {
            op,
            value: value.map(|value| FilterValueArg::Single {
                value: value.to_owned(),
            }),
            ..highlight_rule_new(column.to_owned())
        }
    }

    #[test]
    fn row_and_cell_rules_colour_the_rows_they_hold_for() {
        let row = HighlightRuleRecord {
            color: HighlightColorTag::Red,
            ..rule("status", FilterOpTag::Eq, Some("ERROR"))
        };
        let cell = HighlightRuleRecord {
            color: HighlightColorTag::Green,
            target: HighlightTargetTag::Cell,
            ..rule("amount", FilterOpTag::Gt, Some("9"))
        };

        let tints = set().highlighter(vec![row, cell]).rows(0, 10);

        assert_eq!(
            tints,
            [
                RowTint {
                    row: 1,
                    color: Some(HighlightColorTag::Red),
                    cells: vec![CellTint {
                        column: 0,
                        color: HighlightColorTag::Green
                    }],
                },
                RowTint {
                    row: 2,
                    color: None,
                    cells: vec![CellTint {
                        column: 0,
                        color: HighlightColorTag::Green
                    }],
                },
            ],
            "250 and 10 are more than 9 as numbers"
        );
    }

    #[test]
    fn the_second_column_of_a_name_takes_its_rule_and_null_is_not_a_blob() {
        let second = HighlightRuleRecord {
            column_occurrence: 1,
            ..rule("status", FilterOpTag::IsNull, None)
        };

        let tints = set().highlighter(vec![second]).rows(0, 10);

        assert_eq!(tints.iter().map(|tint| tint.row).collect::<Vec<_>>(), [0]);
    }

    #[test]
    fn pending_values_and_new_rows_are_read_in_place_of_the_stored_ones() {
        let highlighter = set().highlighter(vec![rule("status", FilterOpTag::Eq, Some("error"))]);
        highlighter.set_overlay(GridOverlay {
            cells: vec![
                OverlayCell {
                    row: 0,
                    column: 1,
                    cell: PendingCell {
                        kind: PendingKind::Value,
                        text: "error".to_owned(),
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
                        kind: PendingKind::Default,
                        text: String::new(),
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
                        kind: PendingKind::Value,
                        text: "1".to_owned(),
                        float: false,
                        toggle: false,
                        storage: StorageClass::Declared,
                        byte_length: None,
                    },
                    PendingCell {
                        kind: PendingKind::Value,
                        text: "Error".to_owned(),
                        float: false,
                        toggle: false,
                        storage: StorageClass::Declared,
                        byte_length: None,
                    },
                ],
            }],
        });

        let rows: Vec<u64> = highlighter.rows(0, 10).iter().map(|tint| tint.row).collect();

        assert_eq!(rows, [0, 3]);
        assert_eq!(highlighter.rows(3, 1).len(), 1);
        assert!(highlighter.rows(4, 5).is_empty());
    }

    #[test]
    fn a_loaded_file_is_no_text_to_a_rule() {
        let highlighter = set().highlighter(vec![rule("status", FilterOpTag::Eq, Some("0xabab"))]);
        let pending = |byte_length| GridOverlay {
            cells: vec![OverlayCell {
                row: 0,
                column: 1,
                cell: PendingCell {
                    kind: PendingKind::Value,
                    text: "0xabab".to_owned(),
                    float: false,
                    toggle: false,
                    storage: StorageClass::Declared,
                    byte_length,
                },
            }],
            modified_rows: vec![0],
            deleted_rows: Vec::new(),
            drafts: Vec::new(),
        };

        highlighter.set_overlay(pending(None));
        assert_eq!(highlighter.rows(0, 1).len(), 1);
        highlighter.set_overlay(pending(Some(2)));
        assert!(highlighter.rows(0, 1).is_empty());
    }

    #[test]
    fn columns_resolved_after_the_first_rows_compile_the_rules_again() {
        let columns: Arc<[ResultColumn]> = vec![ResultColumn::new("n", ColumnType::untyped_text(""))].into();
        let store = Arc::new(ResultStore::new(columns));
        store.append_rows(vec![vec![Value::Int(1)]]);
        let set = Arc::new(ResultSet::new(0, store.clone()));
        let highlighter = set.highlighter(vec![rule("n", FilterOpTag::Eq, Some("1.0"))]);
        assert!(highlighter.rows(0, 1).is_empty(), "text compares as text");

        store.resolve_columns(
            vec![ResultColumn::new(
                "n",
                ColumnType {
                    kind: classify_type_name("numeric"),
                    ..ColumnType::untyped_text("numeric")
                },
            )]
            .into(),
        );

        assert_eq!(highlighter.rows(0, 1).len(), 1, "a numeric column compares as numbers");
    }

    #[test]
    fn a_disabled_or_unresolved_rule_leaves_the_highlighter_empty() {
        let off = HighlightRuleRecord {
            enabled: false,
            ..rule("status", FilterOpTag::Eq, Some("ok"))
        };
        let elsewhere = rule("missing", FilterOpTag::Eq, Some("ok"));

        let highlighter = set().highlighter(vec![off, elsewhere]);

        assert!(highlighter.is_empty());
        assert!(highlighter.rows(0, 10).is_empty());
    }
}
