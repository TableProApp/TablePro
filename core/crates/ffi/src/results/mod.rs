// The design: core/docs/decisions/0003-result-windows-for-native-grids.md.

#[doc(hidden)]
pub mod bench;
#[cfg(test)]
mod cell_matrix;
mod cell_text;
mod cell_view;
mod cursor;
mod date_format;
mod find;
mod grid_copy;
mod held_rows;
mod highlight;
mod result_set;
mod sort;
mod spill;
mod store;
mod value_kind;

pub(crate) use cursor::Cursor;
pub use date_format::GridDateFormat;
pub use find::{FoundCell, GridFind};
pub use grid_copy::{GridCopy, GridCopyFormat, grid_cells_format};
pub(crate) use grid_copy::{copy_as_insert, copy_as_values, copy_in_clause, copy_kind, picked, render};
pub use highlight::{CellTint, GridHighlighter, RowTint};
pub use result_set::{CellBytes, CellTextHead, ResultColumnInfo, ResultSet};
pub(crate) use store::ResultStore;
pub use value_kind::ValueKind;

// As a grid cell shows a text: on one line, and cut at `max_chars`.
pub(crate) fn one_line(text: &str, max_chars: usize) -> String {
    let mut shown = Vec::new();
    cell_text::display(ValueKind::Text, text.as_bytes(), max_chars, &mut shown);
    String::from_utf8_lossy(&shown).into_owned()
}
