// The column-batch sink ABI of core/crates/ffi/src/batch_sink.rs, for the Swift TableProFFIC module. UniFFI generates
// the rest of that module; these raw extern "C" functions are not UniFFI, so they are declared here by hand and kept in
// step with batch_sink.rs by the behavior test there. build-core.sh copies this into the generated include directory
// and adds it to the module map. Windows links its drivers at compile time and fills the store its own way, so this
// ABI is macOS only and csbindgen does not read it.
#pragma once

#include <stddef.h>
#include <stdint.h>

// end_row / end_batch return one of these: keep reading, or stop because the row cap is reached.
#define TP_SINK_CONTINUE 0u
#define TP_SINK_STOP 1u

// A sink over one building store, opened by HostResultBuilder.openBatchSink(rowCap:). One thread fills it: a cell at a
// time of one row, then end_row, then end_batch after the last row of a read batch. Freed once with
// tablepro_batch_sink_free.
typedef struct TpBatchSink TpBatchSink;

// A SQL NULL in the current row's next column.
void tablepro_batch_sink_append_null(TpBatchSink *sink, uint32_t column);

// A text cell from ptr[0..len], UTF-8; the bytes are copied once into the column lane. A null pointer is read only when
// len is 0. Invalid UTF-8 is decoded lossily, as String(decoding:as:UTF8.self) does.
void tablepro_batch_sink_append_text(TpBatchSink *sink, uint32_t column, const uint8_t *ptr, size_t len);

// A binary cell from ptr[0..len], copied once into the column lane.
void tablepro_batch_sink_append_bytes(TpBatchSink *sink, uint32_t column, const uint8_t *ptr, size_t len);

// A decimal from its exact text ptr[0..len]; sorts by value, shows the text. Text that does not parse stays text.
void tablepro_batch_sink_append_decimal(TpBatchSink *sink, uint32_t column, const uint8_t *ptr, size_t len);

// A wide (over 64-bit) integer from its exact text ptr[0..len]; sorts by value, shows the text. Text that does not
// parse stays text.
void tablepro_batch_sink_append_wide_int(TpBatchSink *sink, uint32_t column, const uint8_t *ptr, size_t len);

void tablepro_batch_sink_append_bool(TpBatchSink *sink, uint32_t column, uint8_t value);
void tablepro_batch_sink_append_i64(TpBatchSink *sink, uint32_t column, int64_t value);
void tablepro_batch_sink_append_i32(TpBatchSink *sink, uint32_t column, int32_t value);
void tablepro_batch_sink_append_u64(TpBatchSink *sink, uint32_t column, uint64_t value);
void tablepro_batch_sink_append_f64(TpBatchSink *sink, uint32_t column, double value);

// Days from 1970-01-01, or the int64 limits for infinity.
void tablepro_batch_sink_append_date(TpBatchSink *sink, uint32_t column, int64_t days);

// Microseconds from 1970-01-01 00:00 read as UTC, or the int64 limits for infinity.
void tablepro_batch_sink_append_timestamp(TpBatchSink *sink, uint32_t column, int64_t micros);

// Ends the row being filled and returns whether to keep reading (TP_SINK_CONTINUE / TP_SINK_STOP). A column left
// without a cell this row reads as null; a second cell in one row is dropped.
uint32_t tablepro_batch_sink_end_row(TpBatchSink *sink);

// Flushes the rows held into the store, shown to its readers at once, and returns whether to keep reading. Call after
// the last end_row of a read batch.
uint32_t tablepro_batch_sink_end_batch(TpBatchSink *sink);

// Frees a sink openBatchSink returned, once. Any row not yet flushed is dropped.
void tablepro_batch_sink_free(TpBatchSink *sink);
