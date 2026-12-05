import Foundation
import TableProPluginKit
import Testing

// The sink's default replay (#4523): `append(result:)` backs the `PluginDatabaseDriver` sink default and the host
// fallback, so a plugin built before the sink keeps showing byte-identical values. Replays a frozen result into a
// recording sink and checks every cell, column and type comes back unchanged, with columns left untyped.
struct SinkDefaultReplayTests {
    final class RecordingSink: PluginColumnBatchSink, @unchecked Sendable {
        private(set) var columns: [String] = []
        private(set) var columnTypeNames: [String] = []
        private(set) var columnKinds: [PluginColumnValueKind]?
        private(set) var rows: [[PluginCellValue]] = []
        private var current: [Int: PluginCellValue] = [:]
        private var columnCount = 0

        func begin(columns: [String], columnTypeNames: [String], columnKinds: [PluginColumnValueKind]?) {
            self.columns = columns
            self.columnTypeNames = columnTypeNames
            self.columnKinds = columnKinds
            self.columnCount = columns.count
        }

        func appendNull(column: Int) { current[column] = .null }
        func appendText(column: Int, _ bytes: UnsafeRawBufferPointer) {
            // swiftlint:disable:next optional_data_string_conversion
            current[column] = .text(String(decoding: bytes, as: UTF8.self))
        }
        func appendBytes(column: Int, _ bytes: UnsafeRawBufferPointer) {
            var data = Data(capacity: bytes.count)
            data.append(contentsOf: bytes)
            current[column] = .bytes(data)
        }
        func appendDecimal(column: Int, _ bytes: UnsafeRawBufferPointer) { appendText(column: column, bytes) }
        func appendWideInt(column: Int, _ bytes: UnsafeRawBufferPointer) { appendText(column: column, bytes) }
        func appendBool(column: Int, _ value: Bool) { current[column] = .text(value ? "true" : "false") }
        func appendInt(column: Int, _ value: Int64) { current[column] = .text(String(value)) }
        func appendInt32(column: Int, _ value: Int32) { current[column] = .text(String(value)) }
        func appendUInt(column: Int, _ value: UInt64) { current[column] = .text(String(value)) }
        func appendDouble(column: Int, _ value: Double) { current[column] = .text(String(value)) }
        func appendDate(column: Int, days: Int64) { current[column] = .text(String(days)) }
        func appendTimestamp(column: Int, micros: Int64) { current[column] = .text(String(micros)) }

        func endRow() -> Bool {
            rows.append((0..<columnCount).map { current[$0] ?? .null })
            current.removeAll(keepingCapacity: true)
            return true
        }
        func endBatch() -> Bool { true }
    }

    @Test func theDefaultReplayReproducesEveryCell() {
        let result = PluginQueryResult(
            columns: ["id", "note", "blob"],
            columnTypeNames: ["int", "text", "bytea"],
            rows: [
                [.text("1"), .text("first"), .bytes(Data([0xca, 0xfe]))],
                [.text("2"), .null, .bytes(Data())],
                [.text("3"), .text(""), .null]
            ],
            rowsAffected: 0,
            timing: PluginQueryTiming(total: 0)
        )

        let sink = RecordingSink()
        sink.append(result: result)

        #expect(sink.columns == result.columns)
        #expect(sink.columnTypeNames == result.columnTypeNames)
        #expect(sink.columnKinds == nil)
        #expect(sink.rows == result.rows)
    }
}
