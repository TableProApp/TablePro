use std::collections::HashMap;
use std::sync::Arc;

use tablepro_core::grid::DateFormat;

use super::ResultSet;
use super::cell_view::Cell;
use super::store::Chunk;
use crate::row_edits::{GridOverlay, PendingCell, PendingKind, StorageClass};

// The rows a set holds now, in the order its grid shows them, read without the store's lock.
pub(super) struct HeldRows {
    chunks: Vec<Arc<Chunk>>,
    order: Option<Arc<[u64]>>,
    rows: u64,
    width: usize,
}

impl HeldRows {
    pub(super) fn of(set: &ResultSet) -> Self {
        let (chunks, width) = set.store().held_chunks();
        let rows = chunks.iter().map(|chunk| chunk.len() as u64).sum();
        Self {
            chunks,
            order: set.order(),
            rows,
            width,
        }
    }

    pub(super) fn len(&self) -> u64 {
        self.rows
    }

    pub(super) fn width(&self) -> usize {
        self.width
    }

    // `row` as the grid shows it, through a sort's order; a row that arrived after the sort reads as itself.
    pub(super) fn cell<'a>(&'a self, row: u64, column: usize, scratch: &'a mut Vec<u8>) -> Option<Cell<'a>> {
        let (chunk, local) = self.locate(row)?;
        chunk.cell(local, column, scratch)
    }

    // As `cell`, with dates laid out as the grid shows them.
    pub(super) fn shown_cell<'a>(
        &'a self,
        row: u64,
        column: usize,
        format: DateFormat,
        scratch: &'a mut Vec<u8>,
    ) -> Option<Cell<'a>> {
        let (chunk, local) = self.locate(row)?;
        chunk.shown_cell(local, column, format, scratch)
    }

    fn locate(&self, row: u64) -> Option<(&Chunk, usize)> {
        let stored = self
            .order
            .as_ref()
            .and_then(|order| order.get(usize::try_from(row).ok()?).copied())
            .unwrap_or(row);
        if stored >= self.rows {
            return None;
        }
        let index = self
            .chunks
            .partition_point(|chunk| chunk.start + chunk.len() as u64 <= stored);
        let chunk = self.chunks.get(index)?;
        let local = usize::try_from(stored.checked_sub(chunk.start)?).ok()?;
        Some((&**chunk, local))
    }
}

// The pending edits a grid draws over the rows, by place: a changed cell of a data row, and new rows after the data
// rows, one cell per column.
#[derive(Default)]
pub(super) struct Pending {
    cells: HashMap<(u64, u32), PendingCell>,
    drafts: Vec<Vec<PendingCell>>,
}

impl Pending {
    pub(super) fn draft_count(&self) -> u64 {
        self.drafts.len() as u64
    }

    pub(super) fn cell(&self, row: u64, column: usize) -> Option<&PendingCell> {
        self.cells.get(&(row, u32::try_from(column).ok()?))
    }

    // A draft cell past the row's end reads as NULL, as the grid draws it.
    pub(super) fn draft_cell(&self, draft: u64, column: usize) -> Option<&PendingCell> {
        static NULL: PendingCell = PendingCell {
            kind: PendingKind::Null,
            text: String::new(),
            float: false,
            toggle: false,
            storage: StorageClass::Declared,
            byte_length: None,
        };
        let row = self.drafts.get(usize::try_from(draft).ok()?)?;
        Some(row.get(column).unwrap_or(&NULL))
    }
}

impl From<GridOverlay> for Pending {
    fn from(overlay: GridOverlay) -> Self {
        Self {
            cells: overlay
                .cells
                .into_iter()
                .map(|cell| ((cell.row, cell.column), cell.cell))
                .collect(),
            drafts: overlay.drafts.into_iter().map(|row| row.cells).collect(),
        }
    }
}
