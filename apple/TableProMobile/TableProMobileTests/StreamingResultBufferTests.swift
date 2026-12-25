import Foundation
import Testing
import TableProModels
@testable import TableProMobile

@MainActor
@Suite("StreamingResultBuffer")
struct StreamingResultBufferTests {

    @Test("flush appends pending rows and apply records columns")
    func flushAppends() {
        let buffer = StreamingResultBuffer(capacity: 100)
        buffer.apply(.columns([ColumnInfo(name: "id", typeName: "INT", ordinalPosition: 0)]))
        buffer.apply(.row(Row(cells: [.text("1")])))
        buffer.apply(.row(Row(cells: [.text("2")])))
        buffer.flush()

        #expect(buffer.window.shownValues.count == 2)
        #expect(buffer.window.count == 2)
        #expect(buffer.columns.count == 1)
        #expect(buffer.window.shownValues.first?.first == "1")
    }

    @Test("shrink keeps the newest rows")
    func shrinkKeepsNewest() {
        let buffer = StreamingResultBuffer(capacity: 100)
        for index in 0..<10 {
            buffer.apply(.row(Row(cells: [.text("\(index)")])))
        }
        buffer.flush()
        #expect(buffer.count == 10)

        buffer.shrink(to: 4)

        #expect(buffer.count == 4)
        #expect(buffer.window.shownValues.map { $0.first ?? nil } == ["6", "7", "8", "9"])
    }

    @Test("the grid gets a preview of a long value the row keeps whole")
    func gridTextOfKeptValueIsCapped() throws {
        let buffer = StreamingResultBuffer(capacity: 10)
        let long = String(repeating: "界", count: 5_000)
        buffer.apply(.row(Row(cells: [.text(long)])))
        buffer.flush()

        let shown = try #require(buffer.window.shownValues.first?.first ?? nil)
        #expect(shown.utf8.count <= Cell.previewByteLimit)
        #expect(long.hasPrefix(shown))
        guard case .text(let kept)? = buffer.window.rows.first?.cells.first else {
            Issue.record("the row should keep the whole value")
            return
        }
        #expect(kept == long)
    }

    @Test("Reading the same rows again keeps the old ones until the first new one is shown")
    func replacingKeepsRowsUntilNewOnesArrive() {
        let buffer = StreamingResultBuffer(capacity: 100)
        buffer.apply(.columns([ColumnInfo(name: "id", typeName: "INT", ordinalPosition: 0)]))
        buffer.apply(.row(Row(cells: [.text("1")])))
        buffer.flush()
        let clears = buffer.window.clears

        buffer.beginReplacing()
        buffer.apply(.columns([ColumnInfo(name: "key", typeName: "INT", ordinalPosition: 0)]))
        #expect(buffer.window.shownValues.map { $0.first ?? nil } == ["1"])
        #expect(buffer.columns.map(\.name) == ["id"])

        buffer.apply(.row(Row(cells: [.text("2")])))
        buffer.flush()
        #expect(buffer.window.shownValues.map { $0.first ?? nil } == ["2"])
        #expect(buffer.columns.map(\.name) == ["key"])
        #expect(buffer.window.clears == clears + 1)
    }

    @Test("Reading the same rows again and finding none leaves none on screen")
    func replacingWithNothingClears() {
        let buffer = StreamingResultBuffer(capacity: 100)
        buffer.apply(.row(Row(cells: [.text("1")])))
        buffer.flush()

        buffer.beginReplacing()
        buffer.finishReplacing()

        #expect(buffer.isEmpty)
    }

    @Test("reset clears all state")
    func resetClears() {
        let buffer = StreamingResultBuffer(capacity: 100)
        buffer.apply(.columns([ColumnInfo(name: "id", typeName: "INT", ordinalPosition: 0)]))
        buffer.apply(.row(Row(cells: [.text("1")])))
        buffer.flush()
        buffer.markTruncated(.memoryPressure)

        buffer.reset()

        #expect(buffer.isEmpty)
        #expect(buffer.columns.isEmpty)
        #expect(buffer.truncation == nil)
    }
}
