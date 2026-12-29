use gtk4::prelude::*;
use gtk4::{self as gtk, glib};
use tablepro_core::Value;
use tablepro_core::column::{BoolStorage, ColumnKind};
use tablepro_core::edit::{CellInput, EditParseError, new_draft_cell, parse_edit_text_with, read_cell};

use super::{EditController, edit_start};
use crate::i18n::{gettext, ngettext_f};
use crate::services::change_tracker::RowKey;
use crate::services::grid::{
    CellPreset, CommitResult, EditStart, GridColumn, cell_presets, commit_input, edit_context,
};
use crate::services::tracker_edit::TrackerEdit;
use crate::ui::data_grid::{DataGrid, GridRow};
use crate::ui::error_text::edit_parse_message;

impl EditController {
    /// Write the column's own spelling of the opposite value.
    pub(super) fn toggle(&self, grid: &DataGrid, row: &GridRow, column: usize) {
        let Some(grid_column) = self.unlocked_column(grid, row, column) else {
            return;
        };
        let ColumnKind::Bool(storage) = grid_column.value_type().kind else {
            return;
        };
        grid.commit_editors();
        let tracked = self.tracked();
        let next = tracked.with_value(row, column, |value, computed| {
            toggled(value, computed.is_some(), storage)
        });
        let start = edit_start(&tracked, row, column);
        self.commit_input(grid, &grid_column, &start, CellInput::Value(next));
    }

    pub(super) fn toggle_target(&self, grid: &DataGrid) {
        if let Some((row, column)) = grid.target().and_then(|target| target.cell) {
            self.toggle(grid, &row, column);
        }
    }

    pub(super) fn set_preset(&self, grid: &DataGrid, preset: CellPreset) {
        self.set_values(grid, |row, column| self.preset_input(grid, row, column, preset));
    }

    pub(super) fn set_values(
        &self,
        grid: &DataGrid,
        mut input: impl FnMut(&GridRow, usize) -> Result<Option<(GridColumn, CellInput)>, String>,
    ) {
        grid.commit_editors();
        let Some(target) = grid.target() else {
            return;
        };
        let Some((_, column)) = target.cell else {
            return;
        };
        let tracked = self.tracked();
        let mut edits = Vec::new();
        let mut skipped = 0;
        let mut refusal = None;
        for row in &target.rows {
            let outcome = match input(row, column) {
                Ok(Some((grid_column, input))) => {
                    let start = edit_start(&tracked, row, column);
                    match commit_input(&grid_column, &start, input) {
                        CommitResult::Edit(edit) => {
                            edits.push(edit);
                            Ok(())
                        }
                        CommitResult::Unchanged => Ok(()),
                        CommitResult::Rejected(error) => Err(Some(edit_parse_message(&error))),
                    }
                }
                Ok(None) => Err(None),
                Err(message) => Err(Some(message)),
            };
            if let Err(message) = outcome {
                skipped += 1;
                refusal = refusal.or(message);
            }
        }
        if !edits.is_empty() {
            self.apply_edits(grid, edits);
        }
        if skipped == target.rows.len()
            && let Some(message) = refusal
        {
            grid.toast(message);
            return;
        }
        if skipped > 0 {
            grid.toast(ngettext_f(
                "{count} row can’t take this value and was left as it was",
                "{count} rows can’t take this value and were left as they were",
                skipped as u32,
                &[("count", &skipped.to_string())],
            ));
        }
    }

    fn preset_input(
        &self,
        grid: &DataGrid,
        row: &GridRow,
        column: usize,
        preset: CellPreset,
    ) -> Result<Option<(GridColumn, CellInput)>, String> {
        let Some(grid_column) = self.unlocked_column(grid, row, column) else {
            return Ok(None);
        };
        let Some(catalog) = grid_column.catalog.as_ref() else {
            return Ok(None);
        };
        let dialect = grid.dialect();
        let presets = cell_presets(&grid_column, &row.id(), grid.sql_dialect().as_deref());
        let input = match preset {
            CellPreset::Empty => parse_edit_text_with("", catalog, edit_context(&row.id()), None, dialect.as_deref())
                .map_err(|error| edit_parse_message(&error)),
            CellPreset::Null if presets.null => Ok(CellInput::Value(Value::Null)),
            CellPreset::Null => Err(edit_parse_message(&EditParseError::Required)),
            CellPreset::Default if presets.default => Ok(CellInput::Default),
            CellPreset::Default => Err(gettext("This cell can’t take the column’s default")),
        }?;
        Ok(Some((grid_column, input)))
    }

    /// Only a table whose rows can be saved takes a new one (D1).
    pub(super) fn insert_row(&self, grid: &DataGrid) {
        if self.policy().is_none_or(|policy| policy.insert.is_err()) {
            return;
        }
        let columns = grid.grid_columns();
        if columns.is_empty() {
            return;
        }
        let cells = columns
            .iter()
            .map(|column| {
                column
                    .catalog
                    .as_ref()
                    .map_or(CellInput::Value(Value::Null), new_draft_cell)
            })
            .collect();
        if let Some(draft_id) = self.insert_drafts(grid, vec![cells]) {
            self.edit_new_row_soon(grid, draft_id);
        }
    }

    /// Copies of the rows as the user sees them, pending edits included.
    /// What the database owns (key, identity, generated) is left to it,
    /// and so is a NULL read where it can stand for a missing value.
    pub(super) fn duplicate_rows(&self, grid: &DataGrid) {
        if self.policy().is_none_or(|policy| policy.duplicate.is_err()) {
            return;
        }
        let Some(target) = grid.target().filter(|target| !target.rows.is_empty()) else {
            return;
        };
        let columns = grid.grid_columns();
        let tracked = self.tracked();
        let dialect = grid.dialect();
        let copies = target
            .rows
            .iter()
            .map(|row| {
                let source = tracked.inputs(row);
                columns
                    .iter()
                    .map(|column| {
                        let input = source
                            .get(column.index)
                            .cloned()
                            .unwrap_or(CellInput::Value(Value::Null));
                        match (&column.catalog, input, dialect.as_deref()) {
                            (Some(catalog), _, _)
                                if catalog.primary_key || catalog.is_auto_increment || catalog.is_generated =>
                            {
                                new_draft_cell(catalog)
                            }
                            (Some(catalog), CellInput::Value(value), Some(dialect))
                                if tracked.shows_read_value(row, column.index) =>
                            {
                                read_cell(value, catalog, dialect)
                            }
                            (_, input, _) => input,
                        }
                    })
                    .collect()
            })
            .collect();
        if let Some(draft_id) = self.insert_drafts(grid, copies) {
            self.edit_new_row_soon(grid, draft_id);
        }
    }

    /// New drafts, one undo step. Returns the one shown on top.
    pub(super) fn insert_drafts(&self, grid: &DataGrid, rows: Vec<Vec<CellInput>>) -> Option<u64> {
        let tracker = self.tracked().tracker().cloned()?;
        grid.commit_editors();
        let delta = tracker.apply(TrackerEdit::InsertDrafts { rows });
        let top = delta.inserted_drafts.last().copied();
        self.apply_delta(&delta);
        top
    }

    /// In an idle callback: GTK aborts updating the list's adjustments
    /// when it scrolls in the tick a first row appears in an empty grid.
    fn edit_new_row_soon(&self, grid: &DataGrid, draft_id: u64) {
        let weak = grid.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(grid) = weak.upgrade()
                && grid.is_mapped()
            {
                grid.edit().edit_row(&grid, &RowKey::Draft(draft_id));
            }
        });
    }

    /// Select the row and edit its first cell that edits inline. A row
    /// with none keeps the focus on the cell the row gave it.
    pub(super) fn edit_row(&self, grid: &DataGrid, key: &RowKey) {
        let Some(row) = grid.store().row_for(key) else {
            return;
        };
        let Some(position) = grid.view_position(&row) else {
            return;
        };
        let view = grid.column_view();
        view.scroll_to(
            position,
            None,
            gtk::ListScrollFlags::FOCUS | gtk::ListScrollFlags::SELECT,
            None,
        );
        // `scroll_to` only marks the row while the focus is outside the
        // list; the grab then takes it there.
        view.grab_focus();
        let column = grid
            .shown_columns()
            .into_iter()
            .find(|column| self.plan(grid, &row, *column).in_place().is_some());
        if let Some(cell) = column.and_then(|column| grid.focus_cell(position, column)) {
            self.edit_in_place(&cell);
        }
    }

    /// Select the first `count` rows, where new rows land, and focus the
    /// first, once the grid has drawn them.
    pub(super) fn select_top_rows_soon(&self, grid: &DataGrid, count: u32) {
        let weak = grid.downgrade();
        glib::idle_add_local_once(move || {
            let Some(grid) = weak.upgrade().filter(|grid| grid.is_mapped()) else {
                return;
            };
            let selection = grid.selection();
            let count = count.min(selection.n_items());
            if count == 0 {
                return;
            }
            selection.select_range(0, count, true);
            let view = grid.column_view();
            view.scroll_to(0, None, gtk::ListScrollFlags::FOCUS, None);
            view.grab_focus();
        });
    }

    pub(super) fn commit_input(&self, grid: &DataGrid, column: &GridColumn, start: &EditStart, input: CellInput) {
        match commit_input(column, start, input) {
            CommitResult::Edit(edit) => self.apply_edit(grid, edit),
            CommitResult::Unchanged => {}
            CommitResult::Rejected(error) => grid.toast(edit_parse_message(&error)),
        }
    }

    /// The column, while the cell takes a value: checked again here, as
    /// a key or a late event can reach a cell locked since.
    pub(super) fn unlocked_column(&self, grid: &DataGrid, row: &GridRow, column: usize) -> Option<GridColumn> {
        let policy = self.policy()?;
        let grid_column = grid.grid_columns().get(column).cloned()?;
        match (policy.cells, self.tracked().lock(&grid_column, row)) {
            (Ok(()), None) => Some(grid_column),
            (_, lock) => {
                tracing::debug!(?lock, column, "refused a change to a locked cell");
                None
            }
        }
    }
}

/// NULL, DEFAULT and a number other than 0 and 1 are neither true nor
/// false, and toggle to true.
pub(super) fn toggled(value: &Value, default: bool, storage: BoolStorage) -> Value {
    let truth = match (default, value) {
        (true, _) => None,
        (false, Value::Bool(flag)) => Some(*flag),
        (false, Value::Int(0) | Value::Int32(0) | Value::UInt(0)) => Some(false),
        (false, Value::Int(1) | Value::Int32(1) | Value::UInt(1)) => Some(true),
        (false, _) => None,
    };
    let next = truth.is_none_or(|truth| !truth);
    match storage {
        BoolStorage::Native => Value::Bool(next),
        // `tinyint(1)` keeps any integer, so a toggle writes 0 or 1.
        BoolStorage::Integer => Value::Int(i64::from(next)),
    }
}
