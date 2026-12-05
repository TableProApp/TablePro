// Rows of one result set, column by column, as the FFI's store keeps them (#4522, ADR 0063). A driver decodes
// each cell straight into its column's typed lane, so a batch never holds a `Vec<Value>` per row.
mod bitmap;
mod column;
mod lane;
#[cfg(test)]
mod tests;

use std::time::{Duration, Instant};

use column::Column;
use lane::Incoming;

use crate::value::{Value, ValueRef};

#[derive(Debug, Clone)]
pub struct ResultBatch {
    columns: Vec<Column>,
    rows: usize,
    bytes: u64,
    row_cap: usize,
    // Set on every batch after a set's first: from then on a batch also goes once it has waited `FLUSH_AFTER`.
    timed: bool,
    opened: Option<Instant>,
    next_check: usize,
    late: bool,
}

impl ResultBatch {
    // The first batch of a set is small, so its first rows show before a large read fills the next.
    pub const FIRST_ROWS: usize = 256;
    pub const MAX_ROWS: usize = 65_536;
    // Bounded in bytes too, so a batch of wide rows is not held long before the sink takes it.
    pub const MAX_BYTES: u64 = 4 * 1024 * 1024;
    // A slow server still shows its rows as they come; this crate's own tests size batches by rows alone.
    #[cfg(not(test))]
    const FLUSH_AFTER: Duration = Duration::from_millis(100);
    #[cfg(test)]
    const FLUSH_AFTER: Duration = Duration::from_secs(3_600);
    // Rows between two looks at the clock.
    const CHECK_EVERY: usize = 64;

    pub fn new(width: usize) -> Self {
        Self::with_row_cap(width, Self::FIRST_ROWS, false)
    }

    fn with_row_cap(width: usize, row_cap: usize, timed: bool) -> Self {
        Self {
            columns: vec![Column::default(); width],
            rows: 0,
            bytes: 0,
            row_cap,
            timed,
            opened: None,
            next_check: Self::CHECK_EVERY,
            late: false,
        }
    }

    // As wide as the widest row: a short row reads as null past its end.
    pub fn from_rows(rows: Vec<Vec<Value>>) -> Self {
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        Self::with_rows(width, rows)
    }

    // A cell past `width` is not kept.
    pub fn with_rows(width: usize, rows: Vec<Vec<Value>>) -> Self {
        let mut batch = Self::new(width);
        for row in rows {
            batch.push_row(row);
        }
        batch
    }

    // Columns past `width` go; a new column reads as null in every row.
    pub fn set_width(&mut self, width: usize) {
        let rows = self.rows;
        self.columns.resize_with(width, Default::default);
        for column in &mut self.columns {
            column.fit(rows);
        }
        self.bytes = self.columns.iter().map(Column::bytes).fold(0, u64::saturating_add);
    }

    pub fn width(&self) -> usize {
        self.columns.len()
    }

    pub fn len(&self) -> usize {
        self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    // What the store keeps for these rows: each lane's slots, offsets and bytes, by length.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    // Whether any cell is a value no typed lane keeps (bits, an array, an opaque or undecodable value, a leap second),
    // which a spill cannot write, so a store holding one stays resident (#4556).
    pub fn holds_opaque_values(&self) -> bool {
        self.columns.iter().any(Column::holds_opaque)
    }

    pub fn row_bytes(&self, row: usize) -> u64 {
        self.columns
            .iter()
            .map(|column| column.cell_bytes(row))
            .fold(0, u64::saturating_add)
    }

    pub fn push_null(&mut self, column: usize) {
        self.push_cell(column, Incoming::Ref(ValueRef::Null));
    }

    // A cell for the row being filled; a column past the batch's width is not kept.
    pub fn push(&mut self, column: usize, value: ValueRef<'_>) {
        let value = match value {
            ValueRef::Value(value) => ValueRef::from(value),
            value => value,
        };
        self.push_cell(column, Incoming::Ref(value));
    }

    pub fn push_value(&mut self, column: usize, value: Value) {
        self.push_cell(column, Incoming::Owned(value));
    }

    fn push_cell(&mut self, index: usize, cell: Incoming<'_>) {
        let Some(column) = self.columns.get_mut(index) else {
            return;
        };
        let before = column.bytes();
        column.push(cell);
        self.bytes = self.bytes.saturating_sub(before).saturating_add(column.bytes());
    }

    // Returns whether the batch is full.
    pub fn push_row(&mut self, row: Vec<Value>) -> bool {
        for (column, value) in row.into_iter().enumerate() {
            self.push_value(column, value);
        }
        self.end_row()
    }

    // A column left without a cell in this row reads as null; a second cell in one row is not kept.
    pub fn end_row(&mut self) -> bool {
        self.end_rows(1)
    }

    // For a driver that fills a column at a time: `count` rows end at once.
    pub fn end_rows(&mut self, count: usize) -> bool {
        self.rows += count;
        let rows = self.rows;
        let mut bytes = 0_u64;
        for column in &mut self.columns {
            column.fit(rows);
            bytes = bytes.saturating_add(column.bytes());
        }
        self.bytes = bytes;
        let opened = *self.opened.get_or_insert_with(Instant::now);
        if self.timed && rows >= self.next_check {
            self.next_check = rows + Self::CHECK_EVERY;
            self.late = opened.elapsed() >= Self::FLUSH_AFTER;
        }
        self.is_full()
    }

    // The first batch of a set fills by rows and bytes alone, so its size does not depend on how fast the rows came.
    pub fn is_full(&self) -> bool {
        self.rows >= self.row_cap || self.bytes >= Self::MAX_BYTES || self.late
    }

    // The rows so far, leaving an empty batch of the same width; a batch filled by rows lets the next hold twice as many.
    // A row not yet ended is not taken.
    pub fn take(&mut self) -> ResultBatch {
        let row_cap = match self.rows >= self.row_cap {
            true => (self.row_cap * 2).min(Self::MAX_ROWS),
            false => self.row_cap,
        };
        let rows = self.rows;
        if self.columns.iter().any(|column| column.len() != rows) {
            self.columns.iter_mut().for_each(|column| column.fit(rows));
            self.bytes = self.columns.iter().map(Column::bytes).fold(0, u64::saturating_add);
        }
        std::mem::replace(self, Self::with_row_cap(self.width(), row_cap, true))
    }

    // Null for a cell past the rows or columns held.
    pub fn cell(&self, row: usize, column: usize) -> ValueRef<'_> {
        match row < self.rows {
            true => self
                .columns
                .get(column)
                .map_or(ValueRef::Null, |column| column.get(row)),
            false => ValueRef::Null,
        }
    }

    pub fn value(&self, row: usize, column: usize) -> Value {
        self.cell(row, column).to_value()
    }

    pub fn row(&self, row: usize) -> Vec<Value> {
        (0..self.width()).map(|column| self.value(row, column)).collect()
    }

    pub fn rows(&self) -> impl ExactSizeIterator<Item = Vec<Value>> + '_ {
        (0..self.rows).map(|row| self.row(row))
    }

    // A value kept whole moves out rather than being copied.
    pub fn into_rows(mut self) -> Vec<Vec<Value>> {
        let mut rows: Vec<Vec<Value>> = (0..self.rows).map(|_| Vec::with_capacity(self.width())).collect();
        for column in &mut self.columns {
            for (index, row) in rows.iter_mut().enumerate() {
                row.push(column.take(index));
            }
        }
        rows
    }

    pub fn truncate(&mut self, rows: usize) {
        if rows >= self.rows {
            return;
        }
        self.rows = rows;
        self.columns.iter_mut().for_each(|column| column.truncate(rows));
        self.bytes = self.columns.iter().map(Column::bytes).fold(0, u64::saturating_add);
    }

    // Hands `other` back when it has another width or a text lane would pass what u32 offsets reach.
    pub fn append(&mut self, other: ResultBatch) -> Result<(), ResultBatch> {
        let fits = other.width() == self.width()
            && self
                .columns
                .iter()
                .zip(&other.columns)
                .all(|(column, next)| column.fits(next));
        if !fits {
            return Err(other);
        }
        if self.rows == 0 {
            *self = Self {
                row_cap: self.row_cap,
                timed: self.timed,
                ..other
            };
            return Ok(());
        }
        let rows = self.rows;
        for (column, next) in self.columns.iter_mut().zip(other.columns) {
            column.extend(next, rows);
        }
        self.rows += other.rows;
        self.bytes = self.columns.iter().map(Column::bytes).fold(0, u64::saturating_add);
        Ok(())
    }

    pub fn shrink_to_fit(&mut self) {
        self.columns.iter_mut().for_each(Column::shrink_to_fit);
    }
}

// A zero-width batch a driver widens once its columns are known (the editor learns them from RowDescription).
impl Default for ResultBatch {
    fn default() -> Self {
        Self::new(0)
    }
}

// Two batches are equal when they hold the same cells, however their lanes were built.
impl PartialEq for ResultBatch {
    fn eq(&self, other: &Self) -> bool {
        self.rows == other.rows
            && self.width() == other.width()
            && (0..self.rows)
                .all(|row| (0..self.width()).all(|column| self.value(row, column) == other.value(row, column)))
    }
}
