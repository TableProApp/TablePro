import TableProFFIC

// Reads a result set one window at a time off the core's columnar store, the macOS side of the window ABI the Windows
// app reads through ResultCursor.cs (core ADR 0003, 0063). It keeps its packing buffers between fetches and hands out
// windows that point into them, so one reader owns it: not Sendable, never shared across tasks, as the window ABI
// requires. Open it over a ResultSet, read the visible rows and columns, build strings only for drawn cells.
public final class ResultCursor {
    private let handle: OpaquePointer
    private var generation: Int = 0

    // Takes the address ResultSet.openCursor() returns and frees it once, on deinit.
    public init?(_ set: ResultSet) {
        guard let handle = OpaquePointer(bitPattern: UInt(set.openCursor())) else { return nil }
        self.handle = handle
    }

    deinit {
        tablepro_cursor_free(handle)
    }

    // The rows from firstRow and the columns from firstColumn the set holds, up to the counts asked for, each cell cut
    // at maxCharacters. nil when the window's text could pass 4 GiB: ask for fewer cells or characters. Readable until
    // the next fetch. keepLineBreaks keeps each line break as one "\n", for a grid that wraps its cells.
    public func fetch(
        firstRow: UInt64,
        rowCount: UInt32,
        firstColumn: UInt32,
        columnCount: UInt32,
        maxCharacters: UInt32,
        keepLineBreaks: Bool = false
    ) -> ResultWindow? {
        let window = keepLineBreaks
            ? tablepro_cursor_fetch_lines(handle, firstRow, rowCount, firstColumn, columnCount, maxCharacters)
            : tablepro_cursor_fetch(handle, firstRow, rowCount, firstColumn, columnCount, maxCharacters)
        generation += 1
        guard let window else { return nil }
        return ResultWindow(cursor: self, window: window, generation: generation)
    }

    fileprivate func check(_ generation: Int) {
        precondition(generation == self.generation, "a later fetch or the cursor's release replaced this window")
    }
}

// One window's cells, row and column counted from the window's first. Each read checks no later fetch replaced the
// memory. Cells are column by column: cell(row, column) = column * rowCount + row.
public struct ResultWindow {
    private let cursor: ResultCursor
    private let window: UnsafePointer<TpWindow>
    private let generation: Int

    fileprivate init(cursor: ResultCursor, window: UnsafePointer<TpWindow>, generation: Int) {
        self.cursor = cursor
        self.window = window
        self.generation = generation
    }

    private var live: UnsafePointer<TpWindow> {
        cursor.check(generation)
        return window
    }

    public var firstRow: UInt64 { live.pointee.first_row }
    // The set's rows at the moment its cells were read.
    public var totalRows: UInt64 { live.pointee.total_rows }
    public var rowCount: Int { Int(live.pointee.row_count) }
    public var firstColumn: Int { Int(live.pointee.first_column) }
    public var columnCount: Int { Int(live.pointee.column_count) }
    public var isFinished: Bool { live.pointee.finished != 0 }

    public func columnKind(_ column: Int) -> ValueKind {
        precondition(column >= 0 && column < columnCount)
        return valueKindFromByte(byte: live.pointee.column_kinds[column])
    }

    // What raw(row:column:) means. A null cell has its column's kind.
    public func kind(row: Int, column: Int) -> ValueKind {
        valueKindFromByte(byte: live.pointee.cell_kinds[cell(row, column)])
    }

    public func isNull(row: Int, column: Int) -> Bool {
        bit(live.pointee.nulls, cell(row, column))
    }

    // Cut at the fetch's character cap.
    public func isTruncated(row: Int, column: Int) -> Bool {
        bit(live.pointee.truncated, cell(row, column))
    }

    // Read by the cell's kind, for locale formatting of numbers and dates.
    public func raw(row: Int, column: Int) -> Int64 {
        live.pointee.raw[cell(row, column)]
    }

    // The cell's UTF-8 bytes in the window's buffer, valid only until the next fetch and only while this window is held.
    // Private so no caller keeps the pointer past either: text(row:column:) reads it into an owned String in place. The
    // grid's zero-copy reader comes with the follow-on, as a scoped accessor that holds the cursor for the read.
    private func utf8(row: Int, column: Int) -> UnsafeBufferPointer<UInt8> {
        let window = live
        let at = cell(row, column)
        let start = window.pointee.offsets[at]
        let end = window.pointee.offsets[at + 1]
        return UnsafeBufferPointer(start: window.pointee.text.advanced(by: Int(start)), count: Int(end - start))
    }

    // The cell's text, nil for SQL NULL. Builds a String, so call it only for the cells drawn. The store holds UTF-8, so
    // a stray byte shows as U+FFFD rather than dropping the cell, as the window ABI's text contract says.
    public func text(row: Int, column: Int) -> String? {
        // swiftlint:disable:next optional_data_string_conversion
        isNull(row: row, column: column) ? nil : String(decoding: utf8(row: row, column: column), as: UTF8.self)
    }

    private func cell(_ row: Int, _ column: Int) -> Int {
        precondition(row >= 0 && row < rowCount && column >= 0 && column < columnCount)
        return column * rowCount + row
    }

    private func bit(_ bits: UnsafePointer<UInt8>, _ cell: Int) -> Bool {
        bits[cell / 8] & (1 << (cell % 8)) != 0
    }
}
