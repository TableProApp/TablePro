import TableProFFIC

// Writes a result's cells straight into the core's columnar store, a cell at a time of one row, off the main actor
// (core ADR 0063, the #4523 column-batch sink). A text or binary cell's bytes go once from the engine's buffer into the
// column lane, with no Swift String per cell. One task owns a sink: not Sendable, never shared. Open it over a building
// HostResultBuilder, fill it, then seal the result through the builder's finish.
public final class ResultBatchSink {
    private let handle: OpaquePointer

    // 0 = keep reading, 1 = stop (the row cap is reached), as batch_sink.h names them.
    private static let continueReading: UInt32 = 0

    // Opens a sink over the builder's store. `rowCap` is the most rows the read may hold, or 0 for no cap.
    public init?(_ builder: HostResultBuilder, rowCap: UInt64) {
        guard let handle = OpaquePointer(bitPattern: UInt(builder.openBatchSink(rowCap: rowCap))) else { return nil }
        self.handle = handle
    }

    deinit {
        tablepro_batch_sink_free(handle)
    }

    public func appendNull(column: UInt32) {
        tablepro_batch_sink_append_null(handle, column)
    }

    // The text's UTF-8 bytes, copied once into the column lane. Pass the engine buffer directly; no String is built.
    public func appendText(column: UInt32, _ bytes: UnsafeRawBufferPointer) {
        tablepro_batch_sink_append_text(handle, column, bytes.baseAddress?.assumingMemoryBound(to: UInt8.self), bytes.count)
    }

    public func appendBytes(column: UInt32, _ bytes: UnsafeRawBufferPointer) {
        tablepro_batch_sink_append_bytes(handle, column, bytes.baseAddress?.assumingMemoryBound(to: UInt8.self), bytes.count)
    }

    // Exact decimal text; sorts by value, shows the text. Text that does not parse stays text.
    public func appendDecimal(column: UInt32, _ bytes: UnsafeRawBufferPointer) {
        tablepro_batch_sink_append_decimal(handle, column, bytes.baseAddress?.assumingMemoryBound(to: UInt8.self), bytes.count)
    }

    // Exact text of an integer wider than 64 bits; sorts by value, shows the text. Text that does not parse stays text.
    public func appendWideInt(column: UInt32, _ bytes: UnsafeRawBufferPointer) {
        tablepro_batch_sink_append_wide_int(handle, column, bytes.baseAddress?.assumingMemoryBound(to: UInt8.self), bytes.count)
    }

    public func appendBool(column: UInt32, _ value: Bool) {
        tablepro_batch_sink_append_bool(handle, column, value ? 1 : 0)
    }

    public func appendInt(column: UInt32, _ value: Int64) {
        tablepro_batch_sink_append_i64(handle, column, value)
    }

    public func appendInt32(column: UInt32, _ value: Int32) {
        tablepro_batch_sink_append_i32(handle, column, value)
    }

    public func appendUInt(column: UInt32, _ value: UInt64) {
        tablepro_batch_sink_append_u64(handle, column, value)
    }

    public func appendDouble(column: UInt32, _ value: Double) {
        tablepro_batch_sink_append_f64(handle, column, value)
    }

    // Days from 1970-01-01, or Int64.max / Int64.min for +/- infinity.
    public func appendDate(column: UInt32, days: Int64) {
        tablepro_batch_sink_append_date(handle, column, days)
    }

    // Microseconds from 1970-01-01 00:00 read as UTC, or Int64.max / Int64.min for +/- infinity.
    public func appendTimestamp(column: UInt32, micros: Int64) {
        tablepro_batch_sink_append_timestamp(handle, column, micros)
    }

    // Ends the row being filled; true to keep reading, false once the row cap is reached. A column left without a cell
    // this row reads as null.
    @discardableResult
    public func endRow() -> Bool {
        tablepro_batch_sink_end_row(handle) == Self.continueReading
    }

    // Flushes the rows held into the store, shown to readers at once; true to keep reading, false at the row cap.
    @discardableResult
    public func endBatch() -> Bool {
        tablepro_batch_sink_end_batch(handle) == Self.continueReading
    }
}
