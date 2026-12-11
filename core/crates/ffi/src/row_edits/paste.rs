use std::borrow::Cow;
use std::sync::{Arc, Mutex, PoisonError};

use tablepro_core::column::ColumnInfo;
use tablepro_core::edits::TrackerEdit;
use tablepro_core::import::{
    ImportError, PASTE_CONFIRM_ROWS, PasteRead as CoreRead, PasteSource as CoreSource, PastedRows as CoreRows,
    read_paste,
};

use super::{Layout, PendingSummary, TableEditor};
use crate::error::CoreError;
use crate::import::CsvRowFault;

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PasteSource {
    // The cells a grid copy offered beside its text (`grid_cells_format`), which keep each value and NULL as they were.
    Cells { json: String },
    Text { text: String },
}

#[derive(uniffi::Enum)]
pub enum PasteRead {
    // No rows in it.
    Nothing,
    // More than a paste reads at once; Import CSV takes large amounts of data.
    TooLarge,
    // One value alone, for the cell the paste started at; None is a NULL.
    Value { text: Option<String> },
    Rows { rows: Arc<PastedRows> },
    // A line with more fields than any table has.
    TooWide { line: u64, limit: u64 },
    Unreadable,
    // A value its column cannot read, by its line, column, text and the cell edit's code.
    Refused { fault: CsvRowFault },
}

// Rows read against one editor's columns, held for its `insert_pasted` so they cross the boundary once.
#[derive(uniffi::Object)]
pub struct PastedRows {
    editor: u64,
    count: u64,
    skipped: u64,
    rows: Mutex<Option<CoreRows>>,
}

#[uniffi::export]
impl PastedRows {
    pub fn count(&self) -> u64 {
        self.count
    }

    // Values no column could take: past the last column, under a header no column has, or for one the server fills.
    pub fn skipped(&self) -> u64 {
        self.skipped
    }

    // Each row becomes a pending row, so a paste this large asks first.
    pub fn asks_first(&self) -> bool {
        self.count > PASTE_CONFIRM_ROWS as u64
    }
}

impl TableEditor {
    // The columns under the names the grid shows, which a copy of its rows names: a query result's as it read them,
    // aliases included, so a copied cell finds the column it came from.
    fn named_as_read(&self) -> Cow<'_, [ColumnInfo]> {
        match &self.layout {
            Layout::Page => Cow::Borrowed(&self.columns),
            Layout::Result { read, .. } => Cow::Owned(
                self.columns
                    .iter()
                    .zip(read.iter())
                    .map(|(column, read)| ColumnInfo {
                        name: read.name.clone(),
                        ..column.clone()
                    })
                    .collect(),
            ),
        }
    }
}

#[uniffi::export]
impl TableEditor {
    // `in_order` are result-column indices as the grid shows them, from the one the paste starts at; with `at_cell`,
    // one value alone is that cell's. Reading a large paste takes a while, so the app calls this off its UI thread.
    pub fn read_paste(&self, source: PasteSource, in_order: Vec<u32>, at_cell: bool) -> PasteRead {
        let source = match source {
            PasteSource::Cells { json } => CoreSource::Cells(json.into_bytes()),
            PasteSource::Text { text } => CoreSource::Text(text),
        };
        let in_order: Vec<usize> = in_order
            .into_iter()
            .filter_map(|column| usize::try_from(column).ok())
            .collect();
        match read_paste(&source, &self.named_as_read(), &in_order, at_cell) {
            CoreRead::Nothing => PasteRead::Nothing,
            CoreRead::TooLarge => PasteRead::TooLarge,
            CoreRead::Value(text) => PasteRead::Value { text },
            CoreRead::Rows(rows) => PasteRead::Rows {
                rows: Arc::new(PastedRows {
                    editor: self.id,
                    count: rows.rows.len() as u64,
                    skipped: rows.skipped as u64,
                    rows: Mutex::new(Some(rows)),
                }),
            },
            CoreRead::Unreadable(ImportError::TooManyFields { line, limit }) => PasteRead::TooWide {
                line,
                limit: limit as u64,
            },
            CoreRead::Unreadable(_) => PasteRead::Unreadable,
            CoreRead::Refused(error) => PasteRead::Refused { fault: error.into() },
        }
    }

    // The rows as new rows after the data, one undo step however many. Rows read by another editor, as one opened
    // again after a refresh, are refused: the columns they were read against may have changed.
    pub fn insert_pasted(&self, rows: Arc<PastedRows>) -> Result<PendingSummary, CoreError> {
        self.require_unlocked()?;
        if rows.editor != self.id {
            return Err(CoreError::failed(
                "edit.paste_changed",
                "the rows were read against other columns than the editor has",
            ));
        }
        let Some(mut pasted) = rows.rows.lock().unwrap_or_else(PoisonError::into_inner).take() else {
            return Err(CoreError::failed("edit.paste_changed", "the rows were already pasted"));
        };
        if let Some(dialect) = self.session.current_dialect() {
            pasted.read_nulls(&self.columns, &*dialect);
        }
        let mut tracker = self.tracker();
        let _ = tracker.apply(TrackerEdit::InsertDrafts { rows: pasted.rows });
        Ok(self.summary(&tracker))
    }
}
