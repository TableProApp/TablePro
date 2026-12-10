import Foundation
import TableProFFI
import Testing

// Fills a store through the host builder and reads it back through the window cursor: the macOS result path the app
// builds on (core ADR 0063). Proves the raw window ABI reaches Swift and the cells read back as fed.
struct ResultCursorTests {
    private func builder() -> HostResultBuilder {
        HostResultBuilder(index: 0, columns: [
            HostColumn(name: "id", typeName: "int", valueKind: .other),
            HostColumn(name: "note", typeName: "text", valueKind: .other)
        ])
    }

    private func filled() -> HostResultBuilder {
        let builder = builder()
        _ = builder.append(rows: [
            [.text(text: "1"), .text(text: "first")],
            [.text(text: "2"), .null],
            [.text(text: "3"), .bytes(bytes: Data([0xca, 0xfe]))]
        ])
        builder.finish(totalRows: 3, cut: false)
        return builder
    }

    @Test func aWindowReadsBackTheCellsTheHostFed() throws {
        let set = filled().set()
        let cursor = try #require(ResultCursor(set))

        let window = try #require(cursor.fetch(firstRow: 0, rowCount: 50, firstColumn: 0, columnCount: 10, maxCharacters: 100))

        #expect(window.rowCount == 3)
        #expect(window.totalRows == 3)
        #expect(window.columnCount == 2)
        #expect(window.isFinished)
        #expect(window.columnKind(0) == .other)
        #expect(window.text(row: 0, column: 0) == "1")
        #expect(window.text(row: 0, column: 1) == "first")
        #expect(window.text(row: 1, column: 1) == nil)
        #expect(window.isNull(row: 1, column: 1))
        #expect(window.text(row: 2, column: 1) == "0xcafe")
        #expect(window.kind(row: 2, column: 1) == .bytes)
        #expect(window.raw(row: 2, column: 1) == 2)
    }

    @Test func columnsCarryTheirTypeName() {
        let columns = filled().set().columns()

        #expect(columns.map(\.name) == ["id", "note"])
        #expect(columns.map(\.typeName) == ["int", "text"])
        #expect(columns[0].valueKind == .other)
    }

    @Test func aCellCutAtTheCharacterCapReadsAsTruncated() throws {
        let builder = HostResultBuilder(index: 0, columns: [HostColumn(name: "note", typeName: "text", valueKind: .other)])
        _ = builder.append(rows: [[.text(text: "a long value")]])
        builder.finish(totalRows: 1, cut: false)
        let cursor = try #require(ResultCursor(builder.set()))

        let window = try #require(cursor.fetch(firstRow: 0, rowCount: 1, firstColumn: 0, columnCount: 1, maxCharacters: 4))

        #expect(window.text(row: 0, column: 0) == "a lo")
        #expect(window.isTruncated(row: 0, column: 0))
    }

    @Test func aSortedSetReadsThroughItsOrder() async throws {
        let builder = HostResultBuilder(index: 0, columns: [HostColumn(name: "v", typeName: "text", valueKind: .other)])
        _ = builder.append(rows: [[.text(text: "cherry")], [.text(text: "apple")], [.text(text: "banana")]])
        builder.finish(totalRows: 3, cut: false)

        let sorted = try await builder.set().sorted(column: 0, ascending: true, cancel: nil)
        let cursor = try #require(ResultCursor(sorted))
        let window = try #require(cursor.fetch(firstRow: 0, rowCount: 50, firstColumn: 0, columnCount: 1, maxCharacters: 100))

        #expect(window.rowCount == 3)
        #expect((0..<3).map { window.text(row: $0, column: 0) } == ["apple", "banana", "cherry"])
    }

    // A typed column carries its kind and its cells sort by value, so an integer column orders -3 before 10, not by
    // the digit-run text order a server-text column would use. This is the boundary the macOS plugin read path fills.
    @Test func aTypedColumnSortsByValue() async throws {
        let builder = HostResultBuilder(index: 0, columns: [HostColumn(name: "n", typeName: "int", valueKind: .integer)])
        _ = builder.append(rows: [[.int(value: 10)], [.int(value: 2)], [.int(value: -3)], [.int(value: 100)]])
        builder.finish(totalRows: 4, cut: false)

        #expect(builder.set().columns()[0].valueKind == .integer)

        let sorted = try await builder.set().sorted(column: 0, ascending: true, cancel: nil)
        let cursor = try #require(ResultCursor(sorted))
        let window = try #require(cursor.fetch(firstRow: 0, rowCount: 50, firstColumn: 0, columnCount: 1, maxCharacters: 100))

        #expect((0..<4).map { window.text(row: $0, column: 0) } == ["-3", "2", "10", "100"])
        #expect(window.columnKind(0) == .integer)
        #expect(window.kind(row: 0, column: 0) == .integer)
        #expect(window.raw(row: 0, column: 0) == -3)
    }

    // A window read into a wider column range keeps the range, so the grid can ask for a margin past the table.
    @Test func aWindowPastTheColumnsIsEmptyAndKeepsItsRange() throws {
        let cursor = try #require(ResultCursor(filled().set()))

        let window = try #require(cursor.fetch(firstRow: 10, rowCount: 50, firstColumn: 0, columnCount: 2, maxCharacters: 100))

        #expect(window.rowCount == 0)
        #expect(window.totalRows == 3)
        #expect(window.columnCount == 2)
    }
}
