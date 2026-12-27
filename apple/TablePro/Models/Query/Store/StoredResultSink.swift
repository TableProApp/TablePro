import Foundation
import TableProFFI
import TableProPluginKit

// The host's column-batch sink (#4523): a driver fills it a cell at a time of one row, and each cell's bytes go once
// from the engine's buffer into the core store's column lane, with no `[[PluginCellValue]]` in between. `begin` opens the
// store once the driver reports its columns; the filled `stored` is sealed by the caller (`QueryExecutor`), which reads
// the result's run from the driver's `PluginSinkedResult`. One task fills a sink, as the protocol requires.
final class StoredResultSink: PluginColumnBatchSink, @unchecked Sendable {
    private let rowCap: UInt64
    // nil until `begin`; the store the sink fills, handed to the caller to seal.
    private(set) var stored: StoredResult?
    private var sink: ResultBatchSink?

    // `rowCap` is the most rows the read may hold, or 0 for no cap.
    init(rowCap: Int?) {
        self.rowCap = rowCap.map { UInt64(max(0, $0)) } ?? 0
    }

    func begin(columns: [String], columnTypeNames: [String], columnKinds: [PluginColumnValueKind]?) {
        let stored = StoredResult.building(
            columns: columns,
            columnTypeNames: columnTypeNames,
            columnKinds: columnKinds?.map(Self.valueKind(_:))
        )
        self.stored = stored
        self.sink = stored.openSink(rowCap: rowCap)
    }

    func appendNull(column: Int) { sink?.appendNull(column: UInt32(column)) }
    func appendText(column: Int, _ bytes: UnsafeRawBufferPointer) { sink?.appendText(column: UInt32(column), bytes) }
    func appendBytes(column: Int, _ bytes: UnsafeRawBufferPointer) { sink?.appendBytes(column: UInt32(column), bytes) }
    func appendDecimal(column: Int, _ bytes: UnsafeRawBufferPointer) { sink?.appendDecimal(column: UInt32(column), bytes) }
    func appendWideInt(column: Int, _ bytes: UnsafeRawBufferPointer) { sink?.appendWideInt(column: UInt32(column), bytes) }
    func appendBool(column: Int, _ value: Bool) { sink?.appendBool(column: UInt32(column), value) }
    func appendInt(column: Int, _ value: Int64) { sink?.appendInt(column: UInt32(column), value) }
    func appendInt32(column: Int, _ value: Int32) { sink?.appendInt32(column: UInt32(column), value) }
    func appendUInt(column: Int, _ value: UInt64) { sink?.appendUInt(column: UInt32(column), value) }
    func appendDouble(column: Int, _ value: Double) { sink?.appendDouble(column: UInt32(column), value) }
    func appendDate(column: Int, days: Int64) { sink?.appendDate(column: UInt32(column), days: days) }
    func appendTimestamp(column: Int, micros: Int64) { sink?.appendTimestamp(column: UInt32(column), micros: micros) }

    @discardableResult func endRow() -> Bool { sink?.endRow() ?? false }
    @discardableResult func endBatch() -> Bool { sink?.endBatch() ?? false }

    private static func valueKind(_ kind: PluginColumnValueKind) -> ValueKind {
        switch kind {
        case .serverText: .other
        case .bool: .bool
        case .integer: .integer
        case .unsignedInteger: .unsignedInteger
        case .wideInteger: .wideInteger
        case .float: .float
        case .decimal: .decimal
        case .bytes: .bytes
        case .date: .date
        case .timestamp: .timestamp
        @unknown default: .other
        }
    }
}

extension StoredResultSink: EngineResultAdopting {
    func adopt(_ set: TableProFFI.ResultSet) {
        stored = StoredResult(set: set)
    }
}
