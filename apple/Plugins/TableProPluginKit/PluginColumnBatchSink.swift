import Foundation

// The kind the host types a column as, so the core store sorts and filters it by value and shows that kind. `.serverText`
// (the default) keeps a column untyped: it holds whatever `appendText`/`appendBytes` writes and reads back verbatim, as
// a driver's cells did before the sink. A typed kind matches the typed append the driver uses for that column.
public enum PluginColumnValueKind: Sendable {
    case serverText
    case bool
    case integer
    case unsignedInteger
    case wideInteger
    case float
    case decimal
    case bytes
    case date
    case timestamp
}

// A sink a driver fills a cell at a time of one row, writing each straight into the core's columnar store (core ADR
// 0063, #4523). A text or binary cell's bytes go once from the engine's buffer into the column lane, with no Swift
// String per cell. The host provides the sink; a driver that fills it declares ``PluginDatabaseDriver/providesColumnBatchSink``.
//
// The order a driver calls it: `begin` once with the result's columns, then for each row its cells (a column left
// without a cell reads as null) and `endRow`, then `endBatch` after the last row of a read batch. `endRow` and
// `endBatch` return false once the row cap is reached; the driver then ends the read. One task fills a sink.
public protocol PluginColumnBatchSink: AnyObject, Sendable {
    // The result's shape, before any cell. `columnKinds` is one kind per column, or nil for every column `.serverText`.
    func begin(columns: [String], columnTypeNames: [String], columnKinds: [PluginColumnValueKind]?)

    func appendNull(column: Int)
    // The text's UTF-8 bytes, copied once into the column lane. Pass the engine buffer; no String is built.
    func appendText(column: Int, _ bytes: UnsafeRawBufferPointer)
    func appendBytes(column: Int, _ bytes: UnsafeRawBufferPointer)
    // Exact decimal / wide-integer text: sorts by value, shows the text. Text that does not parse stays text.
    func appendDecimal(column: Int, _ bytes: UnsafeRawBufferPointer)
    func appendWideInt(column: Int, _ bytes: UnsafeRawBufferPointer)
    func appendBool(column: Int, _ value: Bool)
    func appendInt(column: Int, _ value: Int64)
    func appendInt32(column: Int, _ value: Int32)
    func appendUInt(column: Int, _ value: UInt64)
    func appendDouble(column: Int, _ value: Double)
    // Days from 1970-01-01, or Int64.max / Int64.min for +/- infinity.
    func appendDate(column: Int, days: Int64)
    // Microseconds from 1970-01-01 00:00 read as UTC, or Int64.max / Int64.min for +/- infinity.
    func appendTimestamp(column: Int, micros: Int64)

    @discardableResult func endRow() -> Bool
    @discardableResult func endBatch() -> Bool
}

public extension PluginColumnBatchSink {
    // A text cell the driver already holds as a String (a charset decode, a rewritten value). Prefer the raw-buffer
    // `appendText` where the engine's bytes are already the shown text, so no String is built.
    func appendText(column: Int, utf8 string: String) {
        var string = string
        string.withUTF8 { appendText(column: column, UnsafeRawBufferPointer($0)) }
    }

    func appendText(column: Int, bytes data: Data) {
        data.withUnsafeBytes { appendText(column: column, $0) }
    }

    func appendBytes(column: Int, _ data: Data) {
        data.withUnsafeBytes { appendBytes(column: column, $0) }
    }

    // Writes one frozen `PluginCellValue` into the current row's column. The default sink path uses this to replay a
    // `[[PluginCellValue]]` result, so every value shows exactly as it did before the sink.
    func append(cell: PluginCellValue, column: Int) {
        switch cell {
        case .null: appendNull(column: column)
        case .text(let text): appendText(column: column, utf8: text)
        case .bytes(let data): appendBytes(column: column, data)
        }
    }

    // Replays a whole `PluginQueryResult` through the sink: the columns stay untyped (`.serverText`), so sort, filter
    // and display are exactly the frozen path's. This backs the default of the sink requirement and the host's fallback.
    func append(result: PluginQueryResult) {
        begin(columns: result.columns, columnTypeNames: result.columnTypeNames, columnKinds: nil)
        for row in result.rows {
            for (column, cell) in row.enumerated() {
                append(cell: cell, column: column)
            }
            if !endRow() { break }
        }
        _ = endBatch()
    }
}
