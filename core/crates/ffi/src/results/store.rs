use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use memmap2::Mmap;
use tablepro_core::column::ResultColumn;
use tablepro_core::export::ResultExtent;
use tablepro_core::grid::DateFormat;
use tablepro_core::value::order::sorts_as_text;
use tablepro_core::{ResultBatch, Truncation, Value};

use super::cell_view::{Cell, cell_value, shown, stored_value, view};
use super::sort::{self, Cancelled};
use super::{ValueKind, cell_text, spill};

// A slow stream sends small batches; they join the chunk before them until it holds this many rows.
const JOIN_BELOW_ROWS: usize = 4_096;

// One lock, so a window reads its rows and the row count from the same moment.
#[derive(Debug)]
pub(crate) struct ResultStore {
    state: RwLock<StoreState>,
    // Reads mark themselves before they wait for the state lock, so a spill in progress can stop instead of making
    // the read wait for the file. The mark is held until the lock is acquired; an active reader needs no mark.
    read_waiters: AtomicUsize,
    // What the off-screen budget asks, written beside the state under its write lock, so a budget pass over every
    // result never waits for a spill and never stops one. The bytes are kept once the set is finished.
    finished: AtomicBool,
    spilled: AtomicBool,
    finished_bytes: AtomicU64,
    // Set while the rows are read back from the spill file. The budget's reads wait for that, as its bytes are known
    // only once the chunks exist. They wait on this flag and not the state lock, so they never wait for a spill.
    reading_back: Mutex<bool>,
    read_back_done: Condvar,
}

#[derive(Debug)]
pub(super) struct StoreState {
    pub(super) columns: Arc<[ResultColumn]>,
    pub(super) kinds: Vec<ValueKind>,
    pub(super) chunks: Vec<Arc<Chunk>>,
    pub(super) rows: u64,
    pub(super) finished: bool,
    // As the set's end reported them: every row when counted, and whether rows may follow those held.
    pub(super) total: Option<u64>,
    pub(super) cut: bool,
    // Set while the set's rows live in a file instead of the heap; a read rebuilds the chunks from it (#4556).
    spilled: Option<Spilled>,
}

// A spilled set's file, mapped read-only so its pages are clean and file-backed. Dropped when the set reads its rows
// back in, which unmaps the file and removes it.
#[derive(Debug)]
struct Spilled {
    map: Mmap,
    path: PathBuf,
}

impl Drop for Spilled {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

// The mark one read holds until it has the state lock; a spill checks the count before and during its write.
struct ReadWaiter<'a>(&'a AtomicUsize);

impl Drop for ReadWaiter<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

// A spill file that is not a finished `Spilled` yet, so an error, an abort or an unsupported value leaves nothing
// behind. Every handle on the file is closed before this guard runs, which Windows needs before it removes the file.
#[derive(Debug)]
struct PartialSpill {
    path: PathBuf,
    armed: bool,
}

impl PartialSpill {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn keep(&mut self) {
        self.armed = false;
    }
}

impl Drop for PartialSpill {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

// A batch as the driver sent it. A sort reads chunks without the lock, so one a sort holds is never written again.
#[derive(Debug)]
pub(super) struct Chunk {
    pub(super) start: u64,
    // The columns as the rows arrived, so a later `ColumnsResolved` does not change text already shown.
    pub(super) columns: Arc<[ResultColumn]>,
    pub(super) batch: ResultBatch,
}

impl Chunk {
    pub(super) fn len(&self) -> usize {
        self.batch.len()
    }

    pub(super) fn cell<'a>(&'a self, row: usize, column: usize, scratch: &'a mut Vec<u8>) -> Option<Cell<'a>> {
        let read = self.columns.get(column)?;
        Some(view(self.batch.cell(row, column), &read.column_type, scratch))
    }

    // As `cell`, with dates laid out as the grid shows them.
    pub(super) fn shown_cell<'a>(
        &'a self,
        row: usize,
        column: usize,
        format: DateFormat,
        scratch: &'a mut Vec<u8>,
    ) -> Option<Cell<'a>> {
        let read = self.columns.get(column)?;
        Some(shown(self.batch.cell(row, column), &read.column_type, format, scratch))
    }

    fn takes(&self, columns: &Arc<[ResultColumn]>, batch: &ResultBatch) -> bool {
        Arc::ptr_eq(&self.columns, columns)
            && self.len() < JOIN_BELOW_ROWS
            && self.len() + batch.len() <= ResultBatch::MAX_ROWS
            && self.batch.bytes().saturating_add(batch.bytes()) <= ResultBatch::MAX_BYTES
    }
}

impl ResultStore {
    pub(crate) fn new(columns: Arc<[ResultColumn]>) -> Self {
        Self {
            state: RwLock::new(StoreState {
                kinds: kinds_of(&columns),
                columns,
                chunks: Vec::new(),
                rows: 0,
                finished: false,
                total: None,
                cut: false,
                spilled: None,
            }),
            read_waiters: AtomicUsize::new(0),
            finished: AtomicBool::new(false),
            spilled: AtomicBool::new(false),
            finished_bytes: AtomicU64::new(0),
            reading_back: Mutex::new(false),
            read_back_done: Condvar::new(),
        }
    }

    fn set_reading_back(&self, reading: bool) {
        *self.reading_back.lock().unwrap_or_else(PoisonError::into_inner) = reading;
        if !reading {
            self.read_back_done.notify_all();
        }
    }

    fn wait_for_read_back(&self) {
        let mut reading = self.reading_back.lock().unwrap_or_else(PoisonError::into_inner);
        while *reading {
            reading = self
                .read_back_done
                .wait(reading)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    // Called with the write lock held after the set finishes, spills or reads its rows back in.
    fn publish(&self, state: &StoreState) {
        self.finished_bytes.store(state.held_bytes(), Ordering::Release);
        self.spilled.store(state.spilled.is_some(), Ordering::Release);
        self.finished.store(state.finished, Ordering::Release);
    }

    pub(super) fn read(&self) -> RwLockReadGuard<'_, StoreState> {
        self.read_waiters.fetch_add(1, Ordering::Acquire);
        let _waiting = ReadWaiter(&self.read_waiters);
        self.state.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, StoreState> {
        self.state.write().unwrap_or_else(PoisonError::into_inner)
    }

    // A read that needs the chunks. If the set is spilled, its rows are read back from the file first, so the window pack
    // that draws a returning tab rehydrates it with no query. Metadata reads (row count, columns, extent, held bytes)
    // never call this, so summing the off-screen budget never pulls a spilled set back into the heap. The loop reacquires
    // the lock after each unspill, so a concurrent re-spill between the unspill and the read can never hand back a guard
    // whose chunks are gone.
    pub(super) fn resident(&self) -> RwLockReadGuard<'_, StoreState> {
        loop {
            {
                let state = self.read();
                if state.spilled.is_none() {
                    return state;
                }
            }
            self.unspill();
        }
    }

    fn unspill(&self) {
        let mut state = self.write();
        self.read_back(&mut state);
    }

    fn read_back(&self, state: &mut StoreState) {
        let Some(spilled) = state.spilled.take() else {
            return;
        };
        self.set_reading_back(true);
        let width = state.columns.len();
        let columns = state.columns.clone();
        let batches = spill::read_batches(&spilled.map, width).unwrap_or_default();
        let mut chunks = Vec::with_capacity(batches.len());
        let mut start = 0;
        for batch in batches {
            let rows = batch.len() as u64;
            chunks.push(Arc::new(Chunk {
                start,
                columns: columns.clone(),
                batch,
            }));
            start += rows;
        }
        state.chunks = chunks;
        self.publish(state);
        self.set_reading_back(false);
        // `spilled` drops here: the file is unmapped and removed.
    }

    pub(crate) fn is_spilled(&self) -> bool {
        self.wait_for_read_back();
        self.spilled.load(Ordering::Acquire)
    }

    // Writes the held chunks to a file in `dir`, maps it read-only and frees the heap buffers, so an off-screen result's
    // rows become clean, file-backed pages the kernel can drop and re-read and `held_bytes` falls to zero. The rows read
    // back identical with no query (#4556, core ADR 0063). Returns whether it spilled: a set still filling, already
    // spilled, empty, holding a value no typed lane keeps, or whose chunks no longer share the resolved columns stays
    // resident.
    pub(crate) fn spill(&self, dir: &Path) -> io::Result<bool> {
        self.spill_until(dir, || self.read_waiters.load(Ordering::Acquire) > 0)
    }

    // The stop hook is a parameter so a test can end a spill after a known cell and check that its partial file went.
    fn spill_until(&self, dir: &Path, mut abort: impl FnMut() -> bool) -> io::Result<bool> {
        let mut state = self.write();
        if state.spilled.is_some() || !state.finished || state.chunks.is_empty() || !state.spillable() {
            return Ok(false);
        }
        // A read already waits for this lock, so writing the file would only hold it longer.
        if abort() {
            return Ok(false);
        }
        std::fs::create_dir_all(dir)?;
        let path = dir.join(format!("tablepro-result-{}.spill", uuid::Uuid::new_v4()));
        let mut partial = PartialSpill::new(path.clone());
        let map = match Self::write_spill(&state, &path, &mut abort) {
            Ok(Some(map)) => map,
            outcome => {
                // The waiting read takes the lock before the partial file is removed.
                drop(state);
                drop(partial);
                return outcome.map(|_| false);
            }
        };
        state.chunks = Vec::new();
        state.spilled = Some(Spilled { map, path });
        self.publish(&state);
        partial.keep();
        Ok(true)
    }

    // Writes the set to `path` and maps it, or stops once `abort` says a read waits. `None` when it stopped or met a
    // value no typed lane keeps. Every handle on the file is closed on return, so the caller can remove it.
    fn write_spill(state: &StoreState, path: &Path, abort: &mut impl FnMut() -> bool) -> io::Result<Option<Mmap>> {
        let mut writer = io::BufWriter::new(File::create(path)?);
        let written = Self::write_rows(&mut writer, state, abort);
        if !matches!(written, Ok(true)) {
            // The buffered bytes go with the writer instead of into a file that is about to be removed.
            drop(writer.into_parts());
            return written.map(|_| None);
        }
        let file = match writer.into_inner() {
            Ok(file) => file,
            Err(error) => {
                let (error, writer) = error.into_parts();
                drop(writer.into_parts());
                return Err(error);
            }
        };
        if abort() {
            return Ok(None);
        }
        file.sync_all()?;
        drop(file);
        if abort() {
            return Ok(None);
        }
        // Reopened read-only, since a read-only map needs a readable descriptor.
        let file = File::open(path)?;
        // Safety: the file is fully written and is removed only once this map is dropped.
        let map = unsafe { Mmap::map(&file)? };
        // A read that came while the file was mapped would otherwise read every row back from it.
        if abort() {
            return Ok(None);
        }
        Ok(Some(map))
    }

    // False once `abort` says a read waits, or at a value no typed lane keeps.
    fn write_rows(writer: &mut impl Write, state: &StoreState, abort: &mut impl FnMut() -> bool) -> io::Result<bool> {
        let width = state.columns.len();
        spill::write_header(writer, width as u32, state.rows)?;
        for chunk in &state.chunks {
            for row in 0..chunk.len() {
                for column in 0..width {
                    if abort() || !spill::write_cell(writer, chunk.batch.cell(row, column))? {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    pub(crate) fn columns(&self) -> Arc<[ResultColumn]> {
        self.read().columns.clone()
    }

    pub(crate) fn row_count(&self) -> u64 {
        self.read().rows
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.wait_for_read_back();
        self.finished.load(Ordering::Acquire)
    }

    // A set whose column count changes after its first row keeps the columns it had.
    pub(crate) fn resolve_columns(&self, columns: Arc<[ResultColumn]>) {
        let mut state = self.write();
        if columns.len() != state.columns.len() && state.rows > 0 {
            tracing::warn!(
                before = state.columns.len(),
                after = columns.len(),
                "a result set changed its column count after rows arrived"
            );
            return;
        }
        state.kinds = kinds_of(&columns);
        state.columns = columns;
    }

    // The batch is kept as it came, so the lock is held for no work per cell and a window never waits on that.
    pub(crate) fn append(&self, mut batch: ResultBatch) -> u64 {
        if batch.is_empty() {
            return self.row_count();
        }
        if self.is_spilled() {
            // A finished set does not grow, so this never runs for a spilled one; kept so an append is never lost.
            self.unspill();
        }
        let width = self.read().columns.len();
        if batch.width() != width {
            batch.set_width(width);
        }
        let mut state = self.write();
        let columns = state.columns.clone();
        if batch.width() != columns.len() {
            // Columns resolved while the batch waited for the lock.
            batch.set_width(columns.len());
        }
        let rows = batch.len() as u64;
        let left = match state.chunks.last_mut() {
            Some(last) if last.takes(&columns, &batch) => match Arc::get_mut(last) {
                Some(chunk) => chunk.batch.append(batch).err(),
                None => Some(batch),
            },
            _ => Some(batch),
        };
        if let Some(batch) = left {
            // Nothing joins a chunk once another follows it.
            if let Some(before) = state.chunks.last_mut().and_then(Arc::get_mut) {
                before.batch.shrink_to_fit();
            }
            let start = state.rows;
            state.chunks.push(Arc::new(Chunk { start, columns, batch }));
        }
        state.rows += rows;
        state.rows
    }

    // Rows a caller holds as values: a share's preview, a key's page, a script's set.
    pub(crate) fn append_rows(&self, rows: Vec<Vec<Value>>) -> u64 {
        let mut batch = ResultBatch::new(self.read().columns.len());
        for row in rows {
            if batch.push_row(row) {
                self.append(batch.take());
            }
        }
        self.append(batch)
    }

    // What the chunks keep, as the byte limit charges it. Zero while spilled: the rows are clean, file-backed pages, so
    // the off-screen budget stops counting a set once it has spilled.
    pub(crate) fn held_bytes(&self) -> u64 {
        if self.is_finished() {
            return self.finished_bytes.load(Ordering::Acquire);
        }
        // A set still filling never spills, so this lock waits only for an append.
        self.state.read().unwrap_or_else(PoisonError::into_inner).held_bytes()
    }

    #[cfg(test)]
    pub(crate) fn finish(&self) {
        self.finish_as(None, Truncation::Complete);
    }

    pub(crate) fn finish_as(&self, total_rows: Option<u64>, truncation: Truncation) {
        let mut state = self.write();
        state.finished = true;
        state.total = total_rows;
        state.cut = truncation != Truncation::Complete;
        state.shrink_last();
        self.publish(&state);
    }

    // A script run's set ended; `cut` says rows it held were dropped, by the driver or the run's budget.
    pub(crate) fn finish_cut(&self, total_rows: Option<u64>, cut: bool) {
        let mut state = self.write();
        state.finished = true;
        state.total = total_rows;
        state.cut = cut;
        state.shrink_last();
        self.publish(&state);
    }

    // The run ended, as a cancel or an error ends it, before the set said it was finished: rows may follow.
    pub(crate) fn finish_with_run(&self) {
        let mut state = self.write();
        if !state.finished {
            state.finished = true;
            state.cut = true;
        }
        state.shrink_last();
        self.publish(&state);
    }

    pub(crate) fn extent(&self) -> ResultExtent {
        let state = self.read();
        ResultExtent {
            held: state.rows,
            total: state.total,
            cut: state.cut,
        }
    }

    // `Some(None)` for null, and every byte of a binary value as hex.
    pub(crate) fn full_text(&self, row: u64, column: usize) -> Option<Option<String>> {
        let state = self.resident();
        let mut scratch = Vec::new();
        let cell = state.cell(row, column, &mut scratch)?;
        Some(cell.kind.map(|kind| cell_text::full(kind, cell.bytes)))
    }

    // `Some(None)` for null; otherwise the start of what `full_text` gives, and whether it was cut.
    pub(crate) fn text_head(&self, row: u64, column: usize, max_chars: usize) -> Option<Option<(String, bool)>> {
        let state = self.resident();
        let mut scratch = Vec::new();
        let cell = state.cell(row, column, &mut scratch)?;
        Some(cell.kind.map(|kind| cell_text::head(kind, cell.bytes, max_chars)))
    }

    // `Some(None)` for null or a value that is not binary; otherwise its first `max_bytes` and its whole length.
    pub(crate) fn binary(&self, row: u64, column: usize, max_bytes: usize) -> Option<Option<(Vec<u8>, u64)>> {
        let state = self.resident();
        let mut scratch = Vec::new();
        let cell = state.cell(row, column, &mut scratch)?;
        Some((cell.kind == Some(ValueKind::Bytes)).then(|| {
            let kept = &cell.bytes[..cell.bytes.len().min(max_bytes)];
            (kept.to_vec(), cell.bytes.len() as u64)
        }))
    }
}

impl ResultStore {
    // `None` when the cell is not there or its value cannot be named exactly (`stored_value`).
    pub(crate) fn stored_value(&self, row: u64, column: usize) -> Option<Value> {
        let state = self.resident();
        let read = &state.columns.get(column)?.column_type;
        let mut scratch = Vec::new();
        stored_value(state.cell(row, column, &mut scratch)?, read)
    }

    // The value as the driver gave it, whatever text the grid shows for it.
    pub(crate) fn driver_value(&self, row: u64, column: usize) -> Option<Value> {
        let state = self.resident();
        let (chunk, local) = state.locate(row)?;
        (column < chunk.columns.len()).then(|| chunk.batch.cell(local, column).to_value())
    }

    pub(crate) fn cell_len(&self, row: u64, column: usize) -> Option<usize> {
        let state = self.resident();
        let mut scratch = Vec::new();
        Some(state.cell(row, column, &mut scratch)?.bytes.len())
    }

    // The value a copy renders: `cell_value` reads back the text the grid
    // showed, so a copy writes what the user saw. Null for a cell past the
    // held rows.
    pub(crate) fn copy_value(&self, row: u64, column: usize) -> Value {
        let state = self.resident();
        let mut scratch = Vec::new();
        match state.cell(row, column, &mut scratch) {
            Some(cell) => cell_value(cell),
            None => Value::Null,
        }
    }

    // The kind of the value in a cell, `None` for null; a dynamically typed column can hold any.
    pub(crate) fn cell_kind(&self, row: u64, column: usize) -> Option<Option<ValueKind>> {
        let state = self.resident();
        let mut scratch = Vec::new();
        Some(state.cell(row, column, &mut scratch)?.kind)
    }
}

impl ResultStore {
    // The chunks held now, for a walk over every row. A chunk others hold is never written again, so the walk needs no
    // lock and an append never waits on it.
    pub(super) fn held_chunks(&self) -> (Vec<Arc<Chunk>>, usize) {
        let state = self.resident();
        (state.chunks.clone(), state.columns.len())
    }

    // The rows held now, in a column's order; rows that arrive later follow them as they came. The lock is held only
    // to take the chunks, so an append never waits on a sort; `None` for a column the set does not have.
    pub(crate) fn row_order(
        &self,
        column: usize,
        ascending: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Vec<u64>>, Cancelled> {
        let (chunks, as_text) = {
            let state = self.resident();
            let Some(read) = state.columns.get(column) else {
                return Ok(None);
            };
            (state.chunks.clone(), sorts_as_text(&read.column_type))
        };
        sort::row_order(&chunks, column, as_text, ascending, cancelled).map(Some)
    }
}

impl StoreState {
    pub(super) fn locate(&self, row: u64) -> Option<(&Chunk, usize)> {
        if row >= self.rows {
            return None;
        }
        let index = self
            .chunks
            .partition_point(|chunk| chunk.start + chunk.len() as u64 <= row);
        let chunk = self.chunks.get(index)?;
        let local = usize::try_from(row - chunk.start).ok()?;
        Some((&**chunk, local))
    }

    fn cell<'a>(&'a self, row: u64, column: usize, scratch: &'a mut Vec<u8>) -> Option<Cell<'a>> {
        let (chunk, local) = self.locate(row)?;
        chunk.cell(local, column, scratch)
    }

    // A set the last chunk holds would otherwise keep the slack its lanes grew by; one a sort holds keeps it.
    fn held_bytes(&self) -> u64 {
        if self.spilled.is_some() {
            return 0;
        }
        self.chunks
            .iter()
            .map(|chunk| chunk.batch.bytes())
            .fold(0, u64::saturating_add)
    }

    fn shrink_last(&mut self) {
        if let Some(last) = self.chunks.last_mut().and_then(Arc::get_mut) {
            last.batch.shrink_to_fit();
        }
    }

    // Every chunk shares the resolved columns (none predates a mid-stream `ColumnsResolved` that changed them) and holds
    // no value a spill cannot write.
    fn spillable(&self) -> bool {
        self.chunks
            .iter()
            .all(|chunk| Arc::ptr_eq(&chunk.columns, &self.columns) && !chunk.batch.holds_opaque_values())
    }
}

fn kinds_of(columns: &[ResultColumn]) -> Vec<ValueKind> {
    columns
        .iter()
        .map(|column| ValueKind::of_column(&column.column_type.kind))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use chrono::DateTime;
    use tablepro_core::column::{ColumnKind, ColumnType, IntegerKind, IntegerWidth, ReadForm, TimeRange};
    use tablepro_core::value::order::sort_head;
    use tablepro_core::value::{JsonText, SqlDecimal, SqlTime, Temporal, ValueRef};

    use super::*;

    fn never() -> bool {
        false
    }

    fn store(width: usize) -> ResultStore {
        let columns: Vec<ResultColumn> = (0..width)
            .map(|index| ResultColumn::new(format!("c{index}"), ColumnType::untyped_text("")))
            .collect();
        ResultStore::new(columns.into())
    }

    fn typed(kind: ColumnKind) -> ColumnType {
        ColumnType {
            name: "t".to_owned(),
            kind,
            catalog: None,
            dynamic_storage: false,
            read_form: ReadForm::Native,
        }
    }

    fn rows(range: std::ops::Range<i64>) -> Vec<Vec<Value>> {
        range
            .map(|row| vec![Value::Int(row), Value::Text(format!("row {row}"))])
            .collect()
    }

    fn batch(range: std::ops::Range<i64>) -> ResultBatch {
        ResultBatch::with_rows(2, rows(range))
    }

    fn order(store: &ResultStore, column: usize, ascending: bool) -> Option<Vec<u64>> {
        store.row_order(column, ascending, &never).unwrap()
    }

    fn lens(store: &ResultStore) -> Vec<usize> {
        store.read().chunks.iter().map(|chunk| chunk.len()).collect()
    }

    #[test]
    fn rows_across_chunk_boundaries_read_back_in_order() {
        let store = store(2);
        let total = 65_536 * 2 + 10;

        let mut count = 0;
        for start in (0..total).step_by(7_000) {
            count = store.append(batch(start..(start + 7_000).min(total)));
        }

        assert_eq!(count, total as u64);
        assert_eq!(
            store.read().chunks.len(),
            19,
            "each batch of 7,000 rows is a chunk of its own"
        );
        for row in [0, 6_999, 7_000, 65_535, 65_536, total as u64 - 1] {
            assert_eq!(store.full_text(row, 0), Some(Some(row.to_string())));
            assert_eq!(store.full_text(row, 1), Some(Some(format!("row {row}"))));
        }
        assert_eq!(store.full_text(total as u64, 0), None);
    }

    #[test]
    fn small_batches_join_the_chunk_before_until_it_holds_4_096_rows() {
        let store = store(2);

        for start in (0..6_000).step_by(300) {
            store.append(batch(start..start + 300));
        }

        assert_eq!(lens(&store), [4_200, 1_800]);
        assert_eq!(store.read().chunks[1].start, 4_200);
        assert_eq!(store.full_text(4_199, 1), Some(Some("row 4199".to_owned())));
        assert_eq!(store.full_text(4_200, 0), Some(Some("4200".to_owned())));
        assert_eq!(
            store.append(ResultBatch::new(2)),
            6_000,
            "an empty batch changes nothing"
        );
        assert_eq!(lens(&store), [4_200, 1_800]);
    }

    #[test]
    fn a_batch_never_joins_a_chunk_a_sort_holds_or_one_of_other_columns() {
        let store = store(2);
        store.append(batch(0..10));
        let held = store.read().chunks.clone();

        store.append(batch(10..20));
        drop(held);
        store.append(batch(20..30));
        store.resolve_columns(store.columns().iter().cloned().collect());
        store.append(batch(30..40));

        assert_eq!(lens(&store), [10, 20, 10]);
        assert_eq!(store.full_text(39, 1), Some(Some("row 39".to_owned())));
    }

    #[test]
    fn a_wide_batch_starts_a_chunk_of_its_own() {
        let store = store(1);

        store.append_rows(vec![vec![Value::Text("a".repeat(3 << 20))]]);
        store.append_rows(vec![vec![Value::Text("b".repeat(2 << 20))]]);
        store.append_rows(vec![vec![Value::Text("c".to_owned())]]);

        assert_eq!(lens(&store), [1, 2]);
        assert_eq!(store.cell_len(1, 0), Some(2 << 20));
    }

    #[test]
    fn a_missing_value_reads_as_null_and_a_binary_value_in_full() {
        let store = store(2);

        store.append_rows(vec![vec![Value::Bytes(vec![0xca, 0xfe])]]);

        assert_eq!(store.full_text(0, 0), Some(Some("0xcafe".to_owned())));
        assert_eq!(store.full_text(0, 1), Some(None));
    }

    #[test]
    fn a_column_orders_the_rows_held_by_value() {
        let store = store(2);
        store.append_rows(vec![
            vec![Value::Int(10), Value::Text("file10".to_owned())],
            vec![Value::Null, Value::Text("file2".to_owned())],
            vec![Value::Float64(2.5), Value::Null],
            vec![Value::Int(-1), Value::Text("File1".to_owned())],
        ]);

        assert_eq!(order(&store, 0, true), Some(vec![1, 3, 2, 0]));
        assert_eq!(order(&store, 1, true), Some(vec![2, 3, 1, 0]));
        assert_eq!(order(&store, 1, false), Some(vec![0, 1, 3, 2]));
        assert_eq!(order(&store, 2, true), None);
    }

    #[test]
    fn long_texts_sort_by_the_head_the_core_orders_by() {
        let store = store(1);
        let wide = "😀".repeat(4_095);
        let tail = "z".repeat(100_000);
        store.append_rows(vec![
            vec![Value::Text(format!("{wide}b{tail}"))],
            vec![Value::Text(format!("{wide}a{tail}"))],
            vec![Value::Text("short".to_owned())],
        ]);

        assert_eq!(order(&store, 0, true), Some(vec![2, 1, 0]));
        assert_eq!(
            sort_head(&format!("{wide}b{tail}")),
            format!("{wide}b"),
            "the head ends on a whole character"
        );
        assert_eq!(sort_head(&"é".repeat(9_000)), "é".repeat(4_096));
        assert_eq!(sort_head(&"中".repeat(6_000)), "中".repeat(4_096));
    }

    #[test]
    fn typed_integer_and_decimal_columns_sort_numerically() {
        let integer = typed(ColumnKind::Integer(IntegerKind {
            width: IntegerWidth::W64,
            signed: true,
        }));
        let numeric = typed(ColumnKind::Decimal {
            precision: None,
            scale: None,
        });
        let columns: Arc<[ResultColumn]> =
            vec![ResultColumn::new("i", integer), ResultColumn::new("n", numeric)].into();
        let store = ResultStore::new(columns);
        let mut batch = ResultBatch::new(2);
        for (int, decimal) in [(-5, "-5"), (-10, "-10"), (2, "1.5"), (1, "1.25")] {
            batch.push(0, ValueRef::Int(int));
            batch.push(1, ValueRef::Decimal(decimal));
            batch.end_row();
        }
        store.append(batch);

        assert_eq!(order(&store, 0, true), Some(vec![1, 0, 3, 2]));
        assert_eq!(order(&store, 1, true), Some(vec![1, 0, 3, 2]));
        assert_eq!(order(&store, 1, false), Some(vec![2, 3, 0, 1]));
        assert_eq!(store.full_text(3, 1), Some(Some("1.25".to_owned())));
    }

    #[test]
    fn a_time_finer_than_a_microsecond_sorts_after_midnight_and_crosses_as_its_microseconds() {
        let column = typed(ColumnKind::Time {
            fractional_digits: None,
            with_offset: false,
            range: TimeRange::TimeOfDay,
        });
        let store = ResultStore::new(vec![ResultColumn::new("at", column)].into());
        store.append_rows(vec![
            vec![Value::Time(SqlTime::new(false, 10, 0, 0, 1).unwrap())],
            vec![Value::Time(SqlTime::from_micros(32_400_000_000).unwrap())],
            vec![Value::Time(SqlTime::from_micros(0).unwrap())],
        ]);

        let state = store.read();
        let mut scratch = Vec::new();
        let first = state.cell(0, 0, &mut scratch).unwrap();
        assert_eq!(
            (first.raw, first.bytes),
            (36_000_000_000, b"10:00:00.000000001".as_slice())
        );
        drop(state);
        assert_eq!(order(&store, 0, true), Some(vec![2, 1, 0]));
    }

    #[test]
    fn a_cancelled_sort_stops_between_chunks() {
        let store = store(2);
        for start in (0..15_000).step_by(5_000) {
            store.append(batch(start..start + 5_000));
        }
        let looks = AtomicUsize::new(0);
        let second = || looks.fetch_add(1, Ordering::Relaxed) >= 1;

        assert_eq!(store.row_order(0, true, &|| true), Err(Cancelled));
        assert_eq!(store.row_order(0, true, &second), Err(Cancelled));
        assert_eq!(looks.load(Ordering::Relaxed), 2, "it stopped at the second chunk");
    }

    // Kinds that SQLite mixes in one column, many alike, so the merge of chunks decides the order of every tie.
    fn mixed(row: i64) -> Value {
        match row % 9 {
            0 => Value::Null,
            1 => Value::Int(row * 7_919 % 101 - 50),
            2 => Value::Float64((row % 13) as f64 / 4.0 - 1.0),
            3 => Value::Text(format!("v{}", row % 37)),
            4 => Value::Bytes(vec![(row % 5) as u8]),
            5 => Value::Decimal(SqlDecimal::from_scaled_i128(i128::from(row % 17) - 8, 1)),
            6 => Value::Json(JsonText::parse(format!("{{\"n\":{}}}", row % 11)).unwrap()),
            7 => Value::Bool(row % 2 == 0),
            _ => Value::Timestamp(Temporal::Finite(
                DateTime::from_timestamp(row % 23 * 3_600, 0).unwrap().naive_utc(),
            )),
        }
    }

    #[test]
    fn held_rows_sort_across_chunks_as_the_core_orders_their_values() {
        use tablepro_core::value::order::row_order;

        let values: Vec<Value> = (0..15_000).map(mixed).collect();
        let columns: Arc<[ResultColumn]> = vec![
            ResultColumn::new("any", ColumnType::untyped_text("")),
            ResultColumn::new("typed", typed(ColumnKind::Variant)),
        ]
        .into();
        let store = ResultStore::new(columns);
        for chunk in values.chunks(5_000) {
            store.append(ResultBatch::with_rows(
                2,
                chunk.iter().map(|value| vec![value.clone(), value.clone()]).collect(),
            ));
        }

        assert_eq!(store.read().chunks.len(), 3);
        for (column, as_text) in [(0, true), (1, false)] {
            for ascending in [true, false] {
                let expected: Vec<u64> = row_order(&values, as_text, ascending)
                    .into_iter()
                    .map(|row| row as u64)
                    .collect();
                assert_eq!(order(&store, column, ascending), Some(expected), "{column} {ascending}");
            }
        }
    }

    #[test]
    fn a_finished_set_reads_back_every_row() {
        let store = store(2);
        store.append_rows(rows(0..3));

        store.finish();

        assert!(store.is_finished());
        assert_eq!(store.full_text(2, 1), Some(Some("row 2".to_owned())));
    }

    #[test]
    fn columns_resolved_before_any_row_replace_the_set_s_columns() {
        let store = store(1);
        let resolved: Arc<[ResultColumn]> = vec![
            ResultColumn::new("a", ColumnType::untyped_text("")),
            ResultColumn::new("b", ColumnType::untyped_text("")),
        ]
        .into();

        store.resolve_columns(resolved);
        store.append_rows(rows(0..1));

        assert_eq!(store.columns().len(), 2);
        assert_eq!(store.full_text(0, 1), Some(Some("row 0".to_owned())));
    }

    // Each row: an integer (8 bytes), 11 characters of text (4 + 11), a timestamp in whole microseconds (8) and a
    // decimal of 7 characters (4 + 7), five times over: 10.5 bytes a cell, where the store used to keep 17 a cell
    // before the text.
    #[test]
    fn a_mixed_set_is_held_in_the_bytes_its_lanes_take() {
        let rows = 4_096_usize;
        let store = store(20);
        let mut batch = ResultBatch::new(20);
        for row in 0..rows {
            let text = format!("name {row:06}");
            let decimal = SqlDecimal::from_scaled_i128(100_000 + row as i128, 2).to_string();
            let stamp = DateTime::from_timestamp(1_700_000_000 + row as i64, 0)
                .unwrap()
                .naive_utc();
            for column in 0..20 {
                match column % 4 {
                    0 => batch.push(column, ValueRef::Int(row as i64)),
                    1 => batch.push(column, ValueRef::Text(&text)),
                    2 => batch.push(column, ValueRef::Timestamp(Temporal::Finite(stamp))),
                    _ => batch.push(column, ValueRef::Decimal(&decimal)),
                }
            }
            batch.end_row();
        }

        store.append(batch);

        let cells = rows as u64 * 20;
        assert_eq!(
            store.held_bytes(),
            cells * 21 / 2,
            "{} bytes a cell",
            store.held_bytes() as f64 / cells as f64
        );
        assert_eq!(store.full_text(4_095, 3), Some(Some("1040.95".to_owned())));
    }

    #[test]
    fn a_spilled_set_frees_its_heap_and_reads_back_every_row() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(2);
        store.append(batch(0..5_000));
        store.append(batch(5_000..10_000));
        store.finish();
        let before = store.held_bytes();

        assert!(store.spill(dir.path()).unwrap(), "a finished set spills");
        assert!(store.is_spilled());
        assert_eq!(store.held_bytes(), 0, "a spilled set holds nothing on the heap");
        assert_eq!(store.row_count(), 10_000, "the row count survives the spill");
        assert!(store.is_finished(), "the finished flag survives the spill");

        // Reading a cell pulls the rows back from the file; no statement runs.
        assert_eq!(store.full_text(0, 1), Some(Some("row 0".to_owned())));
        assert_eq!(store.full_text(9_999, 1), Some(Some("row 9999".to_owned())));
        assert!(!store.is_spilled(), "a read unspills the set");
        assert_eq!(
            store.held_bytes(),
            before,
            "the heap cost returns once the rows are read back"
        );
    }

    #[test]
    fn a_read_marks_itself_before_waiting_for_the_store_lock() {
        let store = Arc::new(store(2));
        store.append(batch(0..10));
        store.finish();
        let held = store.write();
        let reader = {
            let store = Arc::clone(&store);
            std::thread::spawn(move || store.full_text(0, 1))
        };

        let mut marked = false;
        for _ in 0..1_000_000 {
            if store.read_waiters.load(Ordering::Acquire) > 0 {
                marked = true;
                break;
            }
            std::thread::yield_now();
        }
        drop(held);

        assert!(marked, "the read marks itself before it waits for the lock");
        assert_eq!(reader.join().unwrap(), Some(Some("row 0".to_owned())));
        assert_eq!(
            store.read_waiters.load(Ordering::Acquire),
            0,
            "the mark clears once the read has the lock"
        );
    }

    #[test]
    fn budget_reads_neither_wait_for_a_spill_nor_stop_it() {
        let store = Arc::new(store(2));
        store.append(batch(0..10));
        store.finish();
        let bytes = store.held_bytes();
        let held = store.write();
        let (sent, received) = std::sync::mpsc::channel();
        let reader = {
            let store = Arc::clone(&store);
            std::thread::spawn(move || {
                let _ = sent.send((store.is_finished(), store.is_spilled(), store.held_bytes()));
            })
        };

        let read = received.recv_timeout(std::time::Duration::from_secs(10));
        drop(held);
        reader.join().unwrap();

        assert_eq!(
            read,
            Ok((true, false, bytes)),
            "the budget's reads return while a spill holds the lock"
        );
        assert_eq!(
            store.read_waiters.load(Ordering::Acquire),
            0,
            "they mark no waiting read"
        );
    }

    #[test]
    fn budget_reads_wait_for_a_read_back_and_count_the_rebuilt_rows() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(store(2));
        store.append(batch(0..100));
        store.finish();
        assert!(store.spill(dir.path()).unwrap());
        let mut held = store.write();
        store.set_reading_back(true);
        let (sent, received) = std::sync::mpsc::channel();
        let reader = {
            let store = Arc::clone(&store);
            std::thread::spawn(move || {
                let _ = sent.send((store.is_spilled(), store.held_bytes()));
            })
        };

        let early = received.recv_timeout(std::time::Duration::from_millis(100));
        store.read_back(&mut held);
        let rebuilt = held.held_bytes();
        drop(held);
        let read = received.recv_timeout(std::time::Duration::from_secs(10));
        reader.join().unwrap();

        assert!(early.is_err(), "the budget waits while the rows are read back");
        assert_eq!(
            read,
            Ok((false, rebuilt)),
            "and then counts the chunks the read back built"
        );
        assert_eq!(store.read_waiters.load(Ordering::Acquire), 0);
    }

    #[test]
    fn held_bytes_follow_a_spill_and_the_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(2);
        store.append(batch(0..100));
        assert!(store.held_bytes() > 0, "a set still filling is summed");
        store.finish();
        let resident = store.held_bytes();

        assert!(store.spill(dir.path()).unwrap());
        assert!(store.is_spilled());
        assert_eq!(store.held_bytes(), 0);

        assert_eq!(store.full_text(99, 1), Some(Some("row 99".to_owned())));
        assert!(!store.is_spilled());
        assert_eq!(store.held_bytes(), resident);
    }

    #[test]
    fn a_read_that_waits_during_a_spill_leaves_no_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(2);
        store.append(batch(0..100));
        store.finish();

        let mut checks = 0;
        let spilled = store
            .spill_until(dir.path(), || {
                checks += 1;
                checks == 5
            })
            .unwrap();

        assert!(!spilled, "the read stopped the spill");
        assert!(!store.is_spilled());
        assert_eq!(store.full_text(99, 1), Some(Some("row 99".to_owned())));
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            0,
            "the partial file was removed"
        );
    }

    #[test]
    fn an_unfinished_set_does_not_spill_and_a_spill_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(2);
        store.append(batch(0..10));
        assert!(!store.spill(dir.path()).unwrap(), "a set still filling stays resident");
        store.finish();
        assert!(store.spill(dir.path()).unwrap());
        assert!(
            !store.spill(dir.path()).unwrap(),
            "an already spilled set does not spill again"
        );
    }

    #[test]
    fn a_spilled_mixed_set_reads_back_identical() {
        let dir = tempfile::tempdir().unwrap();
        let columns: Arc<[ResultColumn]> = vec![
            ResultColumn::new("any", ColumnType::untyped_text("")),
            ResultColumn::new("typed", typed(ColumnKind::Variant)),
        ]
        .into();
        let store = ResultStore::new(columns);
        let values: Vec<Value> = (0..12_000).map(mixed).collect();
        for chunk in values.chunks(4_000) {
            store.append(ResultBatch::with_rows(
                2,
                chunk.iter().map(|value| vec![value.clone(), value.clone()]).collect(),
            ));
        }
        store.finish();
        let before: Vec<_> = (0..store.row_count())
            .map(|row| (store.full_text(row, 0), store.full_text(row, 1)))
            .collect();

        assert!(store.spill(dir.path()).unwrap());
        assert!(store.is_spilled());
        let after: Vec<_> = (0..store.row_count())
            .map(|row| (store.full_text(row, 0), store.full_text(row, 1)))
            .collect();

        assert_eq!(after, before, "every cell reads back as it did before the spill");
    }

    #[test]
    fn a_set_holding_an_opaque_value_stays_resident() {
        let dir = tempfile::tempdir().unwrap();
        let store = store(1);
        store.append_rows(vec![vec![Value::Array(vec![Value::Int(1)])]]);
        store.finish();

        assert!(
            !store.spill(dir.path()).unwrap(),
            "a value no typed lane keeps is not spilled"
        );
        assert!(!store.is_spilled());
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            0,
            "the file for the refused value was removed"
        );
    }
}
