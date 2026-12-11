use std::sync::Arc;

use tablepro_core::column::{ColumnInfo, ResultColumn};
use tablepro_core::edit::CellInput;
use tablepro_core::edits::{RowKey, RowState};
use tablepro_core::grid::copy::{CopyRequest, InClauseRows, InsertCopy, InsertRow};
use tablepro_core::value::Value;

use super::{TableEditor, draft_at, draft_ids};
use crate::error::CoreError;
use crate::results::{GridCopy, GridCopyFormat, ResultSet, copy_kind, picked, render};

// What a copy reads of one grid row from the tracker.
enum Shown {
    // A data row and its pending values among the copied columns.
    Data { row: u64, pending: Vec<(usize, Value)> },
    // A new row's values, a value the server fills as NULL, and the cells its INSERT writes.
    Draft { values: Vec<Value>, cells: Vec<CellInput> },
}

impl Shown {
    fn values(&self, rows: &ResultSet, indices: &[usize]) -> Vec<Value> {
        match self {
            Self::Data { row, pending } => indices
                .iter()
                .map(|&column| match pending.iter().find(|(at, _)| *at == column) {
                    Some((_, value)) => value.clone(),
                    None => rows.copy_value(*row, column),
                })
                .collect(),
            Self::Draft { values, .. } => indices
                .iter()
                .map(|&column| values.get(column).cloned().unwrap_or(Value::Null))
                .collect(),
        }
    }
}

impl TableEditor {
    // Each place as the grid shows it, read under one hold of the tracker so an undo or an edit made while a large
    // copy runs cannot mix two states or drop a new row (core ADR 0093). The keys are read off the hold: they come
    // from the stored rows, which no edit changes.
    fn snapshot(&self, rows: &ResultSet, places: &[u64], indices: &[usize]) -> Result<Vec<Shown>, CoreError> {
        let read = rows.result_columns();
        let data_rows = rows.row_count();
        let has_updates = {
            let tracker = self.tracker();
            tracker.pending_count() > tracker.drafts().len()
        };
        let keys: Vec<Option<RowKey>> = match has_updates && self.check_layout(rows, &read).is_ok() {
            true => places
                .iter()
                .map(|&place| match place < data_rows {
                    true => self.row_key(rows, &read, place).ok(),
                    false => None,
                })
                .collect(),
            false => vec![None; places.len()],
        };
        let width = indices.iter().max().map_or(0, |last| last + 1);
        let tracker = self.tracker();
        let order = draft_ids(&tracker);
        places
            .iter()
            .zip(keys)
            .map(|(&place, key)| {
                if place < data_rows {
                    // A row marked for delete shows what was read, as the overlay draws it; its edits wait for an undo.
                    let pending = key
                        .filter(|key| tracker.row_state(key) != RowState::PendingDelete)
                        .map_or_else(Vec::new, |key| tracker.pending_values(&key, width));
                    return Ok(Shown::Data { row: place, pending });
                }
                let missing = || CoreError::failed("ffi.out_of_range", format!("no row {place}"));
                let id = draft_at(&order, place - data_rows).ok_or_else(missing)?;
                Ok(Shown::Draft {
                    values: tracker.draft_values(id).ok_or_else(missing)?,
                    cells: tracker.draft_cells(id, &self.columns).ok_or_else(missing)?,
                })
            })
            .collect()
    }

    fn shown_rows(&self, rows: &ResultSet, places: &[u64], indices: &[usize]) -> Result<Vec<Vec<Value>>, CoreError> {
        Ok(self
            .snapshot(rows, places, indices)?
            .iter()
            .map(|shown| shown.values(rows, indices))
            .collect())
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
        let inserts = self
            .snapshot(&rows, &places, &indices)?
            .into_iter()
            .map(|shown| match shown {
                Shown::Draft { cells, .. } => InsertRow::Draft(
                    indices
                        .iter()
                        .map(|&index| cells.get(index).cloned().unwrap_or(CellInput::Default))
                        .collect(),
                ),
                data => InsertRow::Saved(data.values(&rows, &indices)),
            })
            .collect();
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
