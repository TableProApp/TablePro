import Foundation
import TableProFFI
import Testing

// Fills a store through the column-batch sink (#4523) and reads it back through the window cursor: the cells a driver
// writes a column at a time arrive exactly as the row-append path's. Proves the raw sink ABI reaches Swift.
struct ResultBatchSinkTests {
    private func builder(_ kinds: [ValueKind] = [.other, .other]) -> HostResultBuilder {
        HostResultBuilder(index: 0, columns: [
            HostColumn(name: "a", typeName: "t", valueKind: kinds[0]),
            HostColumn(name: "b", typeName: "t", valueKind: kinds[1])
        ])
    }

    private func appendText(_ sink: ResultBatchSink, _ column: UInt32, _ text: String) {
        var text = text
        text.withUTF8 { sink.appendText(column: column, UnsafeRawBufferPointer($0)) }
    }

    @Test func aSinkFillsTheStoreReadBackThroughTheCursor() throws {
        let builder = builder()
        let sink = try #require(ResultBatchSink(builder, rowCap: 0))

        appendText(sink, 0, "first")
        Data([0xca, 0xfe]).withUnsafeBytes { sink.appendBytes(column: 1, $0) }
        #expect(sink.endRow())

        appendText(sink, 0, "second")
        // Column 1 left without a cell reads as null.
        #expect(sink.endRow())

        sink.appendNull(column: 0)
        appendText(sink, 1, "third")
        #expect(sink.endRow())
        #expect(sink.endBatch())
        builder.finish(totalRows: 3, cut: false)

        let cursor = try #require(ResultCursor(builder.set()))
        let window = try #require(cursor.fetch(firstRow: 0, rowCount: 50, firstColumn: 0, columnCount: 2, maxCharacters: 100))

        #expect(window.rowCount == 3)
        #expect(window.text(row: 0, column: 0) == "first")
        #expect(window.text(row: 0, column: 1) == "0xcafe")
        #expect(window.kind(row: 0, column: 1) == .bytes)
        #expect(window.text(row: 1, column: 0) == "second")
        #expect(window.isNull(row: 1, column: 1))
        #expect(window.isNull(row: 2, column: 0))
        #expect(window.text(row: 2, column: 1) == "third")
    }

    // The row cap stops the read at batch granularity: endRow returns false once the cap's rows are held.
    @Test func theRowCapStopsTheRead() throws {
        let builder = builder()
        let sink = try #require(ResultBatchSink(builder, rowCap: 2))

        appendText(sink, 0, "1")
        #expect(sink.endRow())
        appendText(sink, 0, "2")
        #expect(!sink.endRow())
        // endBatch flushes the held rows into the store; it also returns false at the cap.
        #expect(!sink.endBatch())
        builder.finish(totalRows: 2, cut: true)

        #expect(builder.set().rowCount() == 2)
    }

    // A typed column takes the driver's typed append and sorts by value, not by digit-run text order.
    @Test func aTypedIntegerColumnSortsByValue() async throws {
        let builder = builder([.integer, .other])
        let sink = try #require(ResultBatchSink(builder, rowCap: 0))
        for n: Int64 in [10, 2, -3, 100] {
            sink.appendInt(column: 0, n)
            appendText(sink, 1, "x")
            #expect(sink.endRow())
        }
        #expect(sink.endBatch())
        builder.finish(totalRows: 4, cut: false)

        let sorted = try await builder.set().sorted(column: 0, ascending: true, cancel: nil)
        let cursor = try #require(ResultCursor(sorted))
        let window = try #require(cursor.fetch(firstRow: 0, rowCount: 50, firstColumn: 0, columnCount: 1, maxCharacters: 100))
        #expect((0..<4).map { window.text(row: $0, column: 0) } == ["-3", "2", "10", "100"])
    }
}
