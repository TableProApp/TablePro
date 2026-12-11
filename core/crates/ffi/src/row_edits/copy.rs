use std::sync::Arc;

use tablepro_core::column::{ColumnInfo, ResultColumn};
use tablepro_core::edit::CellInput;
use tablepro_core::grid::copy::{CopyRequest, InClauseRows, InsertCopy, InsertRow};
use tablepro_core::value::Value;

use super::{TableEditor, draft_at, draft_ids};
use crate::error::CoreError;
use crate::results::{GridCopy, GridCopyFormat, ResultSet, copy_kind, picked, render};

// A grid row as a copy reads it: a place among the data rows of the set, or a new row after them.
enum Place {
    Data(u64),
    Draft(u64),
}

impl TableEditor {
    // `order` is the new rows' order, taken once for a copy of many rows.
    fn place(rows: &ResultSet, order: &[u64], place: u64) -> Result<Place, CoreError> {
        let data_rows = rows.row_count();
        if place < data_rows {
            return Ok(Place::Data(place));
        }
        draft_at(order, place - data_rows)
            .map(Place::Draft)
            .ok_or_else(|| CoreError::failed("ffi.out_of_range", format!("no row {place}")))
    }

    // Each place's values under `indices`, as the grid shows them: a data row with its pending edits laid over, a new
    // row with a value the server fills as NULL (core ADR 0093).
    fn shown_rows(&self, rows: &ResultSet, places: &[u64], indices: &[usize]) -> Result<Vec<Vec<Value>>, CoreError> {
        let read = rows.result_columns();
        let laid = {
            let tracker = self.tracker();
            tracker.pending_count() > tracker.drafts().len()
        } && self.check_layout(rows, &read).is_ok();
        let width = indices.iter().max().map_or(0, |last| last + 1);
        let order = draft_ids(&self.tracker());
        places
            .iter()
            .map(|&place| match Self::place(rows, &order, place)? {
                Place::Data(row) => {
                    let pending = match laid {
                        true => self
                            .row_key(rows, &read, row)
                            .map(|key| self.tracker().pending_values(&key, width))
                            .unwrap_or_default(),
                        false => Vec::new(),
                    };
                    Ok(indices
                        .iter()
                        .map(|&column| match pending.iter().find(|(at, _)| *at == column) {
                            Some((_, value)) => value.clone(),
                            None => rows.copy_value(row, column),
                        })
                        .collect())
                }
                Place::Draft(id) => {
                    let values = self.tracker().draft_values(id).unwrap_or_default();
                    Ok(indices
                        .iter()
                        .map(|&column| values.get(column).cloned().unwrap_or(Value::Null))
                        .collect())
                }
            })
            .collect()
    }
}

#[uniffi::export]
impl TableEditor {
    // `places` are grid rows, the set's data rows then the new rows; `columns` are result-column indices in the order
    // the grid shows them. A copy of every row can stall a window, so the app calls this off its UI thread.
    pub fn copy(
        &self,
        rows: Arc<ResultSet>,
        places: Vec<u64>,
        columns: Vec<u32>,
        format: GridCopyFormat,
    ) -> Result<GridCopy, CoreError> {
        let (indices, picked) = picked(&rows, &columns)?;
        render(CopyRequest::Rows {
            columns: picked,
            rows: self.shown_rows(&rows, &places, &indices)?,
            kind: copy_kind(format),
        })
    }

    // Whether Copy as INSERT has a table to write into: a table tab's, or the one a query result traced to.
    pub fn copies_inserts(&self) -> bool {
        !self.table.name.is_empty()
    }

    // The rows as INSERT statements into the table, under `columns`; a new row's leave out what the server fills.
    pub fn copy_as_insert(
        &self,
        rows: Arc<ResultSet>,
        places: Vec<u64>,
        columns: Vec<u32>,
    ) -> Result<GridCopy, CoreError> {
        if !self.copies_inserts() {
            return Err(CoreError::failed("grid.copy.no_table", "the rows are not one table's"));
        }
        let dialect = self
            .session
            .current_dialect()
            .ok_or_else(|| CoreError::failed("ffi.not_connected", "the session has no connection"))?;
        // Rows read with other columns than the catalog's would write each value under another column's name.
        self.check_layout(&rows, &rows.result_columns())?;
        let (indices, _) = picked(&rows, &columns)?;
        // A column past the table's own, as a row id read after them, has no place in the statement.
        let indices: Vec<usize> = indices
            .into_iter()
            .filter(|index| *index < self.columns.len())
            .collect();
        let infos: Arc<[ColumnInfo]> = indices.iter().map(|&index| self.columns[index].clone()).collect();
        let shown = self.shown_rows(&rows, &places, &indices)?;
        let order = draft_ids(&self.tracker());
        let mut inserts = Vec::with_capacity(places.len());
        for (&place, values) in places.iter().zip(shown) {
            inserts.push(match Self::place(&rows, &order, place)? {
                Place::Draft(id) => {
                    let cells = self.tracker().draft_cells(id, &self.columns).unwrap_or_default();
                    InsertRow::Draft(
                        indices
                            .iter()
                            .map(|&index| cells.get(index).cloned().unwrap_or(CellInput::Default))
                            .collect(),
                    )
                }
                Place::Data(_) => InsertRow::Saved(values),
            });
        }
        render(CopyRequest::Insert(InsertCopy {
            dialect,
            table: self.table.clone(),
            columns: infos,
            rows: inserts,
        }))
    }

    // One column's values of the rows as an IN list in the connected engine's spelling.
    pub fn copy_in_clause(&self, rows: Arc<ResultSet>, places: Vec<u64>, column: u32) -> Result<GridCopy, CoreError> {
        let dialect = self
            .session
            .current_dialect()
            .ok_or_else(|| CoreError::failed("ffi.not_connected", "the session has no connection"))?;
        let (indices, picked): (Vec<usize>, Arc<[ResultColumn]>) = picked(&rows, &[column])?;
        render(CopyRequest::InClause {
            dialect,
            values: InClauseRows {
                columns: picked,
                rows: self.shown_rows(&rows, &places, &indices)?,
                column: 0,
            },
        })
    }
}
