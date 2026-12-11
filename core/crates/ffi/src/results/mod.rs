// The design: core/docs/decisions/0003-result-windows-for-native-grids.md.

#[doc(hidden)]
pub mod bench;
#[cfg(test)]
mod cell_matrix;
mod cell_text;
mod cell_view;
mod cursor;
mod grid_copy;
mod result_set;
mod sort;
mod spill;
mod store;
mod value_kind;

pub(crate) use cursor::Cursor;
pub use grid_copy::{GridCopy, GridCopyFormat, grid_cells_format};
pub(crate) use grid_copy::{copy_as_insert, copy_as_values, copy_in_clause, copy_kind, picked, render};
pub use result_set::{CellBytes, CellTextHead, ResultColumnInfo, ResultSet};
pub(crate) use store::ResultStore;
pub use value_kind::ValueKind;
