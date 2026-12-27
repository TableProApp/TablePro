use std::path::Path;
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::held_rows::HeldRows;
use super::sort::Cancelled;
use super::{Cursor, ResultStore, ValueKind};
use crate::cancel_token::{CancelToken, token};
use crate::error::CoreError;
use crate::masking::off_the_caller;
use crate::window_abi::TpCursor;

// One result set of a run, readable while its rows still arrive. A sorted set reads the same rows through an order.
#[derive(Debug, uniffi::Object)]
pub struct ResultSet {
    index: u32,
    store: Arc<ResultStore>,
    order: Option<Arc<[u64]>>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CellTextHead {
    pub text: String,
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CellBytes {
    pub bytes: Vec<u8>,
    pub length: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ResultColumnInfo {
    pub name: String,
    pub type_name: String,
    pub value_kind: ValueKind,
}

impl ResultSet {
    pub(crate) fn new(index: u32, store: Arc<ResultStore>) -> Self {
        Self {
            index,
            store,
            order: None,
        }
    }

    pub(crate) fn result_columns(&self) -> Arc<[tablepro_core::column::ResultColumn]> {
        self.store.columns()
    }

    pub(crate) fn store(&self) -> &Arc<ResultStore> {
        &self.store
    }

    pub(crate) fn extent(&self) -> tablepro_core::export::ResultExtent {
        self.store.extent()
    }

    pub(crate) fn stored_value(&self, row: u64, column: usize) -> Option<tablepro_core::Value> {
        self.store.stored_value(self.stored_row(row), column)
    }

    pub(crate) fn driver_value(&self, row: u64, column: usize) -> Option<tablepro_core::Value> {
        self.store.driver_value(self.stored_row(row), column)
    }

    // The bytes the store keeps for a cell, so a caller can refuse a large value before copying it.
    pub(crate) fn cell_len(&self, row: u64, column: usize) -> Option<usize> {
        self.store.cell_len(self.stored_row(row), column)
    }

    pub(crate) fn cell_kind(&self, row: u64, column: usize) -> Option<Option<ValueKind>> {
        self.store.cell_kind(self.stored_row(row), column)
    }

    pub(crate) fn full_text(&self, row: u64, column: usize) -> Option<Option<String>> {
        self.store.full_text(self.stored_row(row), column)
    }

    pub(crate) fn copy_value(&self, row: u64, column: usize) -> tablepro_core::Value {
        self.store.copy_value(self.stored_row(row), column)
    }

    // The sort's order of the stored rows, for a walk that reads them as the grid shows them.
    pub(super) fn order(&self) -> Option<Arc<[u64]>> {
        self.order.clone()
    }

    fn stored_row(&self, row: u64) -> u64 {
        self.order
            .as_ref()
            .and_then(|order| order.get(usize::try_from(row).ok()?).copied())
            .unwrap_or(row)
    }
}

#[uniffi::export]
impl ResultSet {
    /// Its place among the run's result sets, from 0.
    pub fn index(&self) -> u32 {
        self.index
    }

    pub fn row_count(&self) -> u64 {
        self.store.row_count()
    }

    /// True once every row the set will hold is here.
    pub fn is_finished(&self) -> bool {
        self.store.is_finished()
    }

    /// The bytes the core store keeps for this set's rows, for the app's off-screen budget; zero once spilled (#4556).
    pub fn held_bytes(&self) -> u64 {
        self.store.held_bytes()
    }

    /// Whether the set's rows live in a file instead of the heap. A read brings them back with no query.
    pub fn is_spilled(&self) -> bool {
        self.store.is_spilled()
    }

    /// Writes the set's rows to a file under `cache_dir` and frees the heap, for a result held off screen over the
    /// budget. Returns whether it spilled: a set still filling, already spilled, empty, or holding a value no typed lane
    /// keeps stays resident. The rows read back identical with no query (#4556).
    pub fn spill(&self, cache_dir: String) -> bool {
        match self.store.spill(Path::new(&cache_dir)) {
            Ok(spilled) => spilled,
            Err(error) => {
                tracing::warn!(%error, "a result set could not spill; it stays resident");
                false
            }
        }
    }

    pub fn columns(&self) -> Vec<ResultColumnInfo> {
        self.store.columns().iter().map(ResultColumnInfo::from).collect()
    }

    // The whole value, `None` for null.
    pub fn cell_text(&self, row: u64, column: u32) -> Result<Option<String>, CoreError> {
        usize::try_from(column)
            .ok()
            .and_then(|column| self.store.full_text(self.stored_row(row), column))
            .ok_or_else(|| CoreError::failed("ffi.out_of_range", format!("no cell at row {row}, column {column}")))
    }

    // The first column with a value the driver could not read, whose `cell_text` is empty and is not the value.
    pub fn undecodable_column(&self) -> Option<u32> {
        let rows = HeldRows::of(self);
        let mut scratch = Vec::new();
        let mut unread = |row, column| {
            let cell = rows.cell(row, column, &mut scratch);
            cell.and_then(|cell| cell.kind) == Some(ValueKind::Undecodable)
        };
        let column = (0..rows.width()).find(|&column| (0..rows.len()).any(|row| unread(row, column)))?;
        u32::try_from(column).ok()
    }

    // Whether the driver could not read this value: see `undecodable_column`.
    pub fn is_undecodable(&self, row: u64, column: u32) -> bool {
        let (rows, mut scratch) = (HeldRows::of(self), Vec::new());
        let column = usize::try_from(column).unwrap_or(usize::MAX);
        let cell = rows.cell(row, column, &mut scratch);
        cell.and_then(|cell| cell.kind) == Some(ValueKind::Undecodable)
    }

    // The text a filter on the cell's column reads back as the very value stored, as a followed foreign key builds its
    // filter. `None` for null, and for a value no filter text binds again, such as 'true' in a SQLite BOOLEAN column.
    pub fn filter_text(&self, row: u64, column: u32) -> Result<Option<String>, CoreError> {
        let index = usize::try_from(column).unwrap_or(usize::MAX);
        let read = self.result_columns();
        let Some(read) = read.get(index) else {
            return Err(CoreError::failed(
                "ffi.out_of_range",
                format!("no cell at row {row}, column {column}"),
            ));
        };
        Ok(self
            .stored_value(row, index)
            .filter(|value| !matches!(value, tablepro_core::Value::Null))
            .and_then(|value| tablepro_core::browse::filter_text(&value, &read.column_type)))
    }

    // A value's start for a viewer, read without copying the rest: its text with line breaks kept, or a binary
    // value's hex. `None` for null.
    pub fn cell_text_head(&self, row: u64, column: u32, max_chars: u32) -> Result<Option<CellTextHead>, CoreError> {
        let max_chars = usize::try_from(max_chars).unwrap_or(usize::MAX);
        usize::try_from(column)
            .ok()
            .and_then(|column| self.store.text_head(self.stored_row(row), column, max_chars))
            .map(|head| head.map(|(text, cut)| CellTextHead { text, cut }))
            .ok_or_else(|| CoreError::failed("ffi.out_of_range", format!("no cell at row {row}, column {column}")))
    }

    // A binary value's first `max_bytes` and its whole length, for an image or a hex view; `None` for null or a
    // value that is not binary.
    pub fn cell_bytes(&self, row: u64, column: u32, max_bytes: u64) -> Result<Option<CellBytes>, CoreError> {
        let max_bytes = usize::try_from(max_bytes).unwrap_or(usize::MAX);
        usize::try_from(column)
            .ok()
            .and_then(|column| self.store.binary(self.stored_row(row), column, max_bytes))
            .map(|binary| binary.map(|(bytes, length)| CellBytes { bytes, length }))
            .ok_or_else(|| CoreError::failed("ffi.out_of_range", format!("no cell at row {row}, column {column}")))
    }

    // An address the caller frees with `tablepro_cursor_free`.
    pub fn open_cursor(&self) -> u64 {
        let cursor = Box::into_raw(Box::new(TpCursor::new(Cursor::new(
            self.store.clone(),
            self.order.clone(),
        ))));
        cursor.expose_provenance() as u64
    }

    // For a result whose statement cannot run again for a sort: the rows held now, ties in their arrival order. A
    // million rows take a while, so the sort runs off the caller's thread and a cancel stops it.
    pub async fn sorted(
        &self,
        column: u32,
        ascending: bool,
        cancel: Option<Arc<CancelToken>>,
    ) -> Result<Arc<ResultSet>, CoreError> {
        let (index, store, cancel) = (self.index, self.store.clone(), token(cancel));
        off_the_caller(move || sort_store(index, store, column, ascending, &cancel)).await
    }
}

fn sort_store(
    index: u32,
    store: Arc<ResultStore>,
    column: u32,
    ascending: bool,
    cancel: &CancellationToken,
) -> Result<Arc<ResultSet>, CoreError> {
    let order = match usize::try_from(column).map(|at| store.row_order(at, ascending, &|| cancel.is_cancelled())) {
        Ok(Ok(Some(order))) => order,
        Ok(Err(Cancelled)) => return Err(CoreError::Cancelled),
        Ok(Ok(None)) | Err(_) => {
            return Err(CoreError::failed("ffi.out_of_range", format!("no column {column}")));
        }
    };
    Ok(Arc::new(ResultSet {
        index,
        store,
        order: Some(order.into()),
    }))
}

impl From<&tablepro_core::column::ResultColumn> for ResultColumnInfo {
    fn from(column: &tablepro_core::column::ResultColumn) -> Self {
        Self {
            name: column.name.clone(),
            type_name: column.column_type.name.clone(),
            value_kind: ValueKind::of_column(&column.column_type.kind),
        }
    }
}

#[cfg(test)]
mod tests {
    use tablepro_core::Value;
    use tablepro_core::column::{ColumnType, ResultColumn};
    use tablepro_core::value::{UndecodableReason, UndecodedValue};

    use super::*;

    fn set() -> ResultSet {
        let columns: Arc<[ResultColumn]> = vec![ResultColumn::new("n", ColumnType::untyped_text(""))].into();
        let store = Arc::new(ResultStore::new(columns));
        store.append_rows((0..3).rev().map(|row| vec![Value::Int(row)]).collect());
        store.finish();
        ResultSet::new(0, store)
    }

    #[tokio::test]
    async fn a_sorted_set_reads_the_rows_through_its_order() {
        let set = set();

        let sorted = set.sorted(0, true, None).await.unwrap();

        assert_eq!(sorted.cell_text(0, 0).unwrap().as_deref(), Some("0"));
        assert_eq!(set.cell_text(0, 0).unwrap().as_deref(), Some("2"));
        assert_eq!(set.sorted(1, true, None).await.unwrap_err().code(), "ffi.out_of_range");
    }

    #[test]
    fn a_value_the_driver_could_not_read_names_its_column() {
        let columns: Arc<[ResultColumn]> = ["a", "b"]
            .map(|name| ResultColumn::new(name, ColumnType::untyped_text("")))
            .into();
        let store = Arc::new(ResultStore::new(columns));
        store.append_rows(vec![vec![Value::Int(1), Value::Null]]);
        let set = ResultSet::new(0, store.clone());
        assert_eq!(set.undecodable_column(), None);

        let unread = Value::Undecodable(Box::new(UndecodedValue {
            type_name: "INTERVAL".to_owned(),
            reason: UndecodableReason::OutOfRange,
        }));
        store.append_rows(vec![vec![Value::Text(String::new()), unread]]);

        assert_eq!(set.undecodable_column(), Some(1));
        let unread = [(0, 1), (1, 1)].map(|(row, column)| set.is_undecodable(row, column));
        assert!(unread.contains(&true) && !set.is_undecodable(0, 0) && !set.is_undecodable(9, 9));
        assert_eq!(set.cell_text(1, 1).unwrap().as_deref(), Some(""));
    }

    #[tokio::test]
    async fn a_cancelled_sort_returns_cancelled() {
        let cancel = CancelToken::new();
        cancel.cancel();

        let sorted = set().sorted(0, true, Some(cancel)).await;

        assert!(matches!(sorted, Err(CoreError::Cancelled)), "{sorted:?}");
    }
}
