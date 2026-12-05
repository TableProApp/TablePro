// A sink one driver fills, a cell at a time of one row, writing each straight into the core's batch builder: the bytes
// of a text or binary cell go once from the engine's buffer into the column lane, with no `String` per cell (core ADR
// 0063, the #4523 column-batch sink). `end_row` and `end_batch` return a directive, so the row cap and a Stop end the
// read at batch granularity. One thread fills a sink; the store it flushes to is synchronised, as `HostResultBuilder`
// has it. csbindgen writes the C# side from this file; the Swift side reads the hand-written header `batch_sink.h`.

use std::slice;
use std::str;
use std::sync::Arc;

use chrono::{DateTime, TimeDelta};
use tablepro_core::value::{Temporal, ValueRef};
use tablepro_core::{ResultBatch, Value};

use crate::results::ResultStore;

/// Keep reading.
pub const TP_SINK_CONTINUE: u32 = 0;
/// Stop: the row cap is reached. The driver ends the read and finishes the set.
pub const TP_SINK_STOP: u32 = 1;

/// A sink over one building store, opened by `HostResultBuilder::open_batch_sink`. One thread fills it.
pub struct TpBatchSink {
    store: Arc<ResultStore>,
    batch: ResultBatch,
    // Rows ended through this sink, against `row_cap`.
    rows: u64,
    // The most rows the read may hold, or 0 for no cap.
    row_cap: u64,
}

impl TpBatchSink {
    pub(crate) fn new(store: Arc<ResultStore>, width: usize, row_cap: u64) -> Self {
        Self {
            store,
            batch: ResultBatch::new(width),
            rows: 0,
            row_cap,
        }
    }

    fn push(&mut self, column: u32, value: ValueRef<'_>) {
        if let Ok(column) = usize::try_from(column) {
            self.batch.push(column, value);
        }
    }

    fn push_value(&mut self, column: u32, value: Value) {
        if let Ok(column) = usize::try_from(column) {
            self.batch.push_value(column, value);
        }
    }

    // The bytes a text append names, or the empty slice for a zero-length cell: a null pointer is never read.
    unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
        match len {
            0 => &[],
            // SAFETY: the caller passes a pointer to `len` readable bytes that outlive this call.
            _ => unsafe { slice::from_raw_parts(ptr, len) },
        }
    }

    // A text cell from the engine's buffer. Valid UTF-8 borrows into the lane; anything else decodes once, lossily, as
    // `String(decoding:as:UTF8.self)` does on the Swift side, so a column shows the same text either way.
    unsafe fn append_text(&mut self, column: u32, ptr: *const u8, len: usize) {
        let bytes = unsafe { Self::bytes(ptr, len) };
        match str::from_utf8(bytes) {
            Ok(text) => self.push(column, ValueRef::Text(text)),
            Err(_) => self.push_value(column, Value::Text(String::from_utf8_lossy(bytes).into_owned())),
        }
    }

    unsafe fn append_decimal(&mut self, column: u32, ptr: *const u8, len: usize) {
        let bytes = unsafe { Self::bytes(ptr, len) };
        match str::from_utf8(bytes) {
            Ok(text) => self.push(column, ValueRef::Decimal(text)),
            Err(_) => self.push_value(column, Value::Text(String::from_utf8_lossy(bytes).into_owned())),
        }
    }

    unsafe fn append_wide_int(&mut self, column: u32, ptr: *const u8, len: usize) {
        let bytes = unsafe { Self::bytes(ptr, len) };
        match str::from_utf8(bytes) {
            Ok(text) => self.push(column, ValueRef::WideInt(text)),
            Err(_) => self.push_value(column, Value::Text(String::from_utf8_lossy(bytes).into_owned())),
        }
    }

    unsafe fn append_bytes(&mut self, column: u32, ptr: *const u8, len: usize) {
        let bytes = unsafe { Self::bytes(ptr, len) };
        self.push(column, ValueRef::Bytes(bytes));
    }

    fn end_row(&mut self) -> u32 {
        let full = self.batch.end_row();
        self.rows = self.rows.saturating_add(1);
        if full {
            self.flush();
        }
        self.directive()
    }

    // Flushes the rows `end_row` committed. Cells pushed since the last `end_row` are not a row: the driver ends every
    // row, as the `[[PluginCellValue]]` path has a cell array per row.
    fn end_batch(&mut self) -> u32 {
        self.flush();
        self.directive()
    }

    fn flush(&mut self) {
        let batch = self.batch.take();
        if !batch.is_empty() {
            self.store.append(batch);
        }
    }

    fn directive(&self) -> u32 {
        match self.row_cap != 0 && self.rows >= self.row_cap {
            true => TP_SINK_STOP,
            false => TP_SINK_CONTINUE,
        }
    }
}

// As `host_result::temporal_from_raw`: the i64 limits are infinity, and a value chrono cannot place orders past every
// finite one on the side its sign points to.
fn temporal_from_raw<T>(raw: i64, finite: impl FnOnce(i64) -> Option<T>) -> Temporal<T> {
    match raw {
        i64::MAX => Temporal::Infinity,
        i64::MIN => Temporal::NegInfinity,
        raw => finite(raw).map_or(
            if raw < 0 {
                Temporal::NegInfinity
            } else {
                Temporal::Infinity
            },
            Temporal::Finite,
        ),
    }
}

fn date(days: i64) -> Value {
    Value::Date(temporal_from_raw(days, |days| {
        DateTime::UNIX_EPOCH
            .date_naive()
            .checked_add_signed(TimeDelta::try_days(days)?)
    }))
}

fn timestamp(micros: i64) -> Value {
    Value::Timestamp(temporal_from_raw(micros, |micros| {
        Some(DateTime::from_timestamp_micros(micros)?.naive_utc())
    }))
}

// A live sink, or `None` for a null handle.
unsafe fn sink_mut<'a>(sink: *mut TpBatchSink) -> Option<&'a mut TpBatchSink> {
    // SAFETY: the caller passes null or a sink `open_batch_sink` returned that no other thread uses.
    unsafe { sink.as_mut() }
}

/// # Safety
/// `sink` is null or a sink `HostResultBuilder::open_batch_sink` returned, used by one thread at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_append_null(sink: *mut TpBatchSink, column: u32) {
    if let Some(sink) = unsafe { sink_mut(sink) } {
        sink.push(column, ValueRef::Null);
    }
}

/// # Safety
/// `sink` as above; `ptr` points to `len` readable bytes that outlive the call, or `len` is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_append_text(
    sink: *mut TpBatchSink,
    column: u32,
    ptr: *const u8,
    len: usize,
) {
    if let Some(sink) = unsafe { sink_mut(sink) } {
        unsafe { sink.append_text(column, ptr, len) };
    }
}

/// # Safety
/// `sink` as above; `ptr` points to `len` readable bytes that outlive the call, or `len` is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_append_bytes(
    sink: *mut TpBatchSink,
    column: u32,
    ptr: *const u8,
    len: usize,
) {
    if let Some(sink) = unsafe { sink_mut(sink) } {
        unsafe { sink.append_bytes(column, ptr, len) };
    }
}

/// # Safety
/// `sink` as above; `ptr` points to `len` readable bytes that outlive the call, or `len` is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_append_decimal(
    sink: *mut TpBatchSink,
    column: u32,
    ptr: *const u8,
    len: usize,
) {
    if let Some(sink) = unsafe { sink_mut(sink) } {
        unsafe { sink.append_decimal(column, ptr, len) };
    }
}

/// # Safety
/// `sink` as above; `ptr` points to `len` readable bytes that outlive the call, or `len` is 0.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_append_wide_int(
    sink: *mut TpBatchSink,
    column: u32,
    ptr: *const u8,
    len: usize,
) {
    if let Some(sink) = unsafe { sink_mut(sink) } {
        unsafe { sink.append_wide_int(column, ptr, len) };
    }
}

/// # Safety
/// `sink` is null or a sink `open_batch_sink` returned, used by one thread at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_append_bool(sink: *mut TpBatchSink, column: u32, value: u8) {
    if let Some(sink) = unsafe { sink_mut(sink) } {
        sink.push(column, ValueRef::Bool(value != 0));
    }
}

/// # Safety
/// `sink` is null or a sink `open_batch_sink` returned, used by one thread at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_append_i64(sink: *mut TpBatchSink, column: u32, value: i64) {
    if let Some(sink) = unsafe { sink_mut(sink) } {
        sink.push(column, ValueRef::Int(value));
    }
}

/// # Safety
/// `sink` is null or a sink `open_batch_sink` returned, used by one thread at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_append_i32(sink: *mut TpBatchSink, column: u32, value: i32) {
    if let Some(sink) = unsafe { sink_mut(sink) } {
        sink.push(column, ValueRef::Int32(value));
    }
}

/// # Safety
/// `sink` is null or a sink `open_batch_sink` returned, used by one thread at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_append_u64(sink: *mut TpBatchSink, column: u32, value: u64) {
    if let Some(sink) = unsafe { sink_mut(sink) } {
        sink.push(column, ValueRef::UInt(value));
    }
}

/// # Safety
/// `sink` is null or a sink `open_batch_sink` returned, used by one thread at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_append_f64(sink: *mut TpBatchSink, column: u32, value: f64) {
    if let Some(sink) = unsafe { sink_mut(sink) } {
        sink.push(column, ValueRef::Float64(value));
    }
}

/// Days from 1970-01-01, or the i64 limits for infinity.
///
/// # Safety
/// `sink` is null or a sink `open_batch_sink` returned, used by one thread at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_append_date(sink: *mut TpBatchSink, column: u32, days: i64) {
    if let Some(sink) = unsafe { sink_mut(sink) } {
        sink.push_value(column, date(days));
    }
}

/// Microseconds from 1970-01-01 00:00 read as UTC, or the i64 limits for infinity.
///
/// # Safety
/// `sink` is null or a sink `open_batch_sink` returned, used by one thread at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_append_timestamp(sink: *mut TpBatchSink, column: u32, micros: i64) {
    if let Some(sink) = unsafe { sink_mut(sink) } {
        sink.push_value(column, timestamp(micros));
    }
}

/// Ends the row being filled and returns whether to keep reading: a column left without a cell reads as null, a second
/// cell in one row is dropped. 0 (`TP_SINK_CONTINUE`) to keep reading, 1 (`TP_SINK_STOP`) once the row cap is reached.
///
/// # Safety
/// `sink` is null or a sink `open_batch_sink` returned, used by one thread at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_end_row(sink: *mut TpBatchSink) -> u32 {
    match unsafe { sink_mut(sink) } {
        Some(sink) => sink.end_row(),
        None => TP_SINK_STOP,
    }
}

/// Flushes the rows held into the store and returns whether to keep reading. Call after the last `end_row` of a read
/// batch; the store shows the rows to its readers at once.
///
/// # Safety
/// `sink` is null or a sink `open_batch_sink` returned, used by one thread at a time.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_end_batch(sink: *mut TpBatchSink) -> u32 {
    match unsafe { sink_mut(sink) } {
        Some(sink) => sink.end_batch(),
        None => TP_SINK_STOP,
    }
}

/// Frees a sink `open_batch_sink` returned, once. Any row not yet flushed is dropped; the host calls `end_batch` then
/// `HostResultBuilder::finish` before this.
///
/// # Safety
/// `sink` is null or a sink `open_batch_sink` returned, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_batch_sink_free(sink: *mut TpBatchSink) {
    if !sink.is_null() {
        // SAFETY: the sink came from Box::into_raw in open_batch_sink and is freed once.
        drop(unsafe { Box::from_raw(sink) });
    }
}

#[cfg(test)]
mod tests {
    use std::ptr;

    use super::*;
    use crate::host_result::{HostColumn, HostResultBuilder};
    use crate::results::ValueKind;

    fn column(name: &str, kind: ValueKind) -> HostColumn {
        HostColumn {
            name: name.to_owned(),
            type_name: "t".to_owned(),
            value_kind: kind,
        }
    }

    fn open(builder: &HostResultBuilder, row_cap: u64) -> *mut TpBatchSink {
        ptr::with_exposed_provenance_mut(builder.open_batch_sink(row_cap) as usize)
    }

    // Reads every cell of a finished set back as text, a row per inner vec.
    fn cells(builder: &HostResultBuilder, columns: u32) -> Vec<Vec<Option<String>>> {
        let set = builder.set();
        (0..set.row_count())
            .map(|row| (0..columns).map(|column| set.cell_text(row, column).unwrap()).collect())
            .collect()
    }

    #[test]
    fn a_sink_fills_the_store_with_text_bytes_a_short_row_and_empty_text() {
        let builder = HostResultBuilder::new(0, vec![column("a", ValueKind::Other), column("b", ValueKind::Other)]);
        let sink = open(&builder, 0);
        unsafe {
            tablepro_batch_sink_append_text(sink, 0, "first".as_ptr(), 5);
            tablepro_batch_sink_append_bytes(sink, 1, [0xca, 0xfe].as_ptr(), 2);
            assert_eq!(tablepro_batch_sink_end_row(sink), TP_SINK_CONTINUE);

            // Column 1 left without a cell reads as null.
            tablepro_batch_sink_append_text(sink, 0, "second".as_ptr(), 6);
            assert_eq!(tablepro_batch_sink_end_row(sink), TP_SINK_CONTINUE);

            // An empty text cell writes from a null pointer when the length is zero; an explicit null reads as null.
            tablepro_batch_sink_append_text(sink, 0, ptr::null(), 0);
            tablepro_batch_sink_append_null(sink, 1);
            assert_eq!(tablepro_batch_sink_end_row(sink), TP_SINK_CONTINUE);

            assert_eq!(tablepro_batch_sink_end_batch(sink), TP_SINK_CONTINUE);
            tablepro_batch_sink_free(sink);
        }
        builder.finish(Some(3), false);

        assert_eq!(
            cells(&builder, 2),
            vec![
                vec![Some("first".to_owned()), Some("0xcafe".to_owned())],
                vec![Some("second".to_owned()), None],
                vec![Some(String::new()), None],
            ]
        );
    }

    // The behaviour-identity the adoption rests on: the same cells through the sink and through the row-append path read
    // back the same, so a driver that moves to appendText/appendBytes changes nothing shown.
    #[test]
    fn the_sink_reads_back_like_the_row_append_path() {
        let columns = || vec![column("id", ValueKind::Other), column("note", ValueKind::Other)];

        let appended = HostResultBuilder::new(0, columns());
        appended.append(vec![
            vec![
                crate::host_result::HostCell::Text { text: "1".to_owned() },
                crate::host_result::HostCell::Text {
                    text: "first".to_owned(),
                },
            ],
            vec![
                crate::host_result::HostCell::Text { text: "2".to_owned() },
                crate::host_result::HostCell::Null,
            ],
            vec![
                crate::host_result::HostCell::Text { text: "3".to_owned() },
                crate::host_result::HostCell::Bytes {
                    bytes: vec![0xca, 0xfe],
                },
            ],
        ]);
        appended.finish(Some(3), false);

        let sinked = HostResultBuilder::new(0, columns());
        let sink = open(&sinked, 0);
        unsafe {
            tablepro_batch_sink_append_text(sink, 0, "1".as_ptr(), 1);
            tablepro_batch_sink_append_text(sink, 1, "first".as_ptr(), 5);
            tablepro_batch_sink_end_row(sink);
            tablepro_batch_sink_append_text(sink, 0, "2".as_ptr(), 1);
            tablepro_batch_sink_append_null(sink, 1);
            tablepro_batch_sink_end_row(sink);
            tablepro_batch_sink_append_text(sink, 0, "3".as_ptr(), 1);
            tablepro_batch_sink_append_bytes(sink, 1, [0xca, 0xfe].as_ptr(), 2);
            tablepro_batch_sink_end_row(sink);
            tablepro_batch_sink_end_batch(sink);
            tablepro_batch_sink_free(sink);
        }
        sinked.finish(Some(3), false);

        assert_eq!(cells(&appended, 2), cells(&sinked, 2));
    }

    #[test]
    fn a_typed_integer_column_orders_by_value() {
        let builder = HostResultBuilder::new(0, vec![column("n", ValueKind::Integer)]);
        let sink = open(&builder, 0);
        unsafe {
            for value in [3_i64, -5, -10, 100] {
                tablepro_batch_sink_append_i64(sink, 0, value);
                tablepro_batch_sink_end_row(sink);
            }
            tablepro_batch_sink_end_batch(sink);
            tablepro_batch_sink_free(sink);
        }
        builder.finish(Some(4), false);
        assert_eq!(
            cells(&builder, 1),
            vec![
                vec![Some("3".to_owned())],
                vec![Some("-5".to_owned())],
                vec![Some("-10".to_owned())],
                vec![Some("100".to_owned())],
            ]
        );
    }

    #[test]
    fn the_row_cap_stops_the_read() {
        let builder = HostResultBuilder::new(0, vec![column("n", ValueKind::Other)]);
        let sink = open(&builder, 2);
        unsafe {
            tablepro_batch_sink_append_text(sink, 0, "a".as_ptr(), 1);
            assert_eq!(tablepro_batch_sink_end_row(sink), TP_SINK_CONTINUE);
            tablepro_batch_sink_append_text(sink, 0, "b".as_ptr(), 1);
            assert_eq!(tablepro_batch_sink_end_row(sink), TP_SINK_STOP);
            assert_eq!(tablepro_batch_sink_end_batch(sink), TP_SINK_STOP);
            tablepro_batch_sink_free(sink);
        }
        builder.finish(Some(2), true);
        assert_eq!(builder.set().row_count(), 2);
    }

    #[test]
    fn end_batch_flushes_each_batch_and_a_null_handle_stops() {
        assert_eq!(unsafe { tablepro_batch_sink_end_row(ptr::null_mut()) }, TP_SINK_STOP);
        assert_eq!(unsafe { tablepro_batch_sink_end_batch(ptr::null_mut()) }, TP_SINK_STOP);

        let builder = HostResultBuilder::new(0, vec![column("n", ValueKind::Other)]);
        let sink = open(&builder, 0);
        unsafe {
            for batch in 0..3 {
                for row in 0..4 {
                    let text = (batch * 4 + row).to_string();
                    tablepro_batch_sink_append_text(sink, 0, text.as_ptr(), text.len());
                    tablepro_batch_sink_end_row(sink);
                }
                tablepro_batch_sink_end_batch(sink);
            }
            tablepro_batch_sink_free(sink);
        }
        builder.finish(Some(12), false);
        let set = builder.set();
        assert_eq!(set.row_count(), 12);
        assert_eq!(set.cell_text(11, 0).unwrap().as_deref(), Some("11"));
    }
}
