//
//  TableRowsStoreReadTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import Testing

private final class ReadDetectingSet: TableProFFI.ResultSet, @unchecked Sendable {
    override func cellText(row: UInt64, column: UInt32) throws -> String? {
        Issue.record("Building export scopes read a cell at row \(row), column \(column)")
        return try super.cellText(row: row, column: column)
    }
}

// The store-backed reads rebuild the values the result arrived with, so a reader can move off the row buffer one path
// at a time: value(at:) over the store and its masks, cold and after pagination, a replace, an edit or a remove. The
// buffer no longer holds the values for a store-backed result, so the input rows are the independent truth. ADR 0063.
struct TableRowsStoreReadTests {
    private let rawSample: [[PluginCellValue]] = [
        [.text("1"), .text("alice"), .bytes(Data([0xca, 0xfe]))],
        [.text("2"), .null, .bytes(Data([0x00]))],
        [.text("3"), .text("carol"), .null]
    ]

    private func sample(masks: ColumnMasks = .none) -> TableRows {
        TableRows.from(
            queryRows: rawSample,
            columns: ["id", "name", "blob"],
            columnTypes: [.text(rawType: "INTEGER"), .text(rawType: "TEXT"), .text(rawType: "BLOB")],
            masks: masks
        )
    }

    // The input with the column masks applied, which is what every read must return.
    private func masked(_ raw: [[PluginCellValue]], _ masks: ColumnMasks = .none) -> [[PluginCellValue]] {
        raw.map { row in row.enumerated().map { masks.value($0.element, column: $0.offset) } }
    }

    // Every store-backed accessor returns the expected value, and the three paths agree.
    private func assertStoreMatches(_ tableRows: TableRows, _ expected: [[PluginCellValue]]) {
        #expect(tableRows.count == expected.count)
        for position in 0..<expected.count {
            let materialized = tableRows.materializedRow(at: position)
            #expect(materialized != nil)
            for column in 0..<tableRows.columns.count {
                let want = column < expected[position].count ? expected[position][column] : .null
                #expect(tableRows.storedValue(at: position, column: column) == want)
                #expect(tableRows.value(at: position, column: column) == want)
                #expect(materialized?.values[column] == want)
            }
        }
    }

    @MainActor
    @Test("Building the selection scope checks IDs without reading the stored values")
    func selectionNeedsOnlyRowIDs() throws {
        let sample = sample()
        let set = try #require(sample.store).set
        let spy = ReadDetectingSet(unsafeFromHandle: set.uniffiCloneHandle())
        let prepared = TableRows.prepare(
            [[PluginCellValue]](), offset: 10, shape: sample.rowShape, store: StoredResult(set: spy)
        )
        let rows = TableRows.from(prepared: prepared, columnTypes: sample.columnTypes)
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .sqlite))
        let tab = QueryTab(title: "Results", query: "", tabType: .query)
        fixture.addTab(tab, rows: rows)
        let request = fixture.coordinator.makeQueryResultExportRequest(
            for: tab, connection: fixture.connection, explicitSelectedRowIDs: [.existing(11), .existing(11), .existing(0)]
        )
        #expect(request.scope(withId: QueryResultExportScopeID.selected)?.rowCount == 1)
    }

    @Test func storeReadMatchesBufferUnmasked() {
        let tableRows = sample()
        #expect(tableRows.count == 3)
        assertStoreMatches(tableRows, rawSample)
        #expect(tableRows.storedValue(at: 0, column: 2) == .bytes(Data([0xca, 0xfe])))
        #expect(tableRows.storedValue(at: 1, column: 1) == .null)
        #expect(tableRows.storedValue(at: 2, column: 2) == .null)
    }

    @Test func storeReadMatchesBufferMasked() {
        let masks = ColumnMasks(styles: [1: .full])
        let tableRows = sample(masks: masks)
        assertStoreMatches(tableRows, masked(rawSample, masks))
    }

    @Test func storeReadMatchesAfterAppendPage() {
        var tableRows = sample()
        let page: [[PluginCellValue]] = [
            [.text("4"), .text("dave"), .null],
            [.text("5"), .text("erin"), .bytes(Data([0x01, 0x02]))]
        ]
        _ = tableRows.appendPage(page, startingAt: tableRows.count)
        #expect(tableRows.count == 5)
        assertStoreMatches(tableRows, rawSample + page)
        #expect(tableRows.storedValue(at: 4, column: 2) == .bytes(Data([0x01, 0x02])))
    }

    @Test func storeReadMatchesAfterReplace() {
        var tableRows = sample()
        let replacement: [[PluginCellValue]] = [[.text("9"), .text("zoe"), .bytes(Data([0xff]))]]
        _ = tableRows.replace(rows: replacement)
        #expect(tableRows.count == 1)
        assertStoreMatches(tableRows, replacement)
        #expect(tableRows.storedValue(at: 0, column: 1) == .text("zoe"))
    }

    @Test func storeReadMatchesAfterEdit() {
        var tableRows = sample()
        _ = tableRows.edit(row: 0, column: 1, value: .text("EDITED"))
        _ = tableRows.edit(row: 2, column: 0, value: .text("30"))
        var expected = rawSample
        expected[0][1] = .text("EDITED")
        expected[2][0] = .text("30")
        assertStoreMatches(tableRows, expected)
        // an untouched cell still reads the store
        #expect(tableRows.storedValue(at: 0, column: 0) == .text("1"))
    }

    @Test func storeReadMatchesAfterInsert() {
        var tableRows = sample()
        let inserted: [PluginCellValue] = [.text("4"), .text("dan"), .bytes(Data([0xaa]))]
        _ = tableRows.appendInsertedRow(values: inserted)
        #expect(tableRows.count == 4)
        assertStoreMatches(tableRows, rawSample + [inserted])
        #expect(tableRows.storedValue(at: 3, column: 2) == .bytes(Data([0xaa])))
    }

    @Test func storeReadMatchesAfterEditingAnInsertedRow() {
        var tableRows = sample()
        _ = tableRows.appendInsertedRow(values: [.text("4"), .text("dan"), .null])
        _ = tableRows.edit(row: 3, column: 1, value: .text("daniel"))
        assertStoreMatches(tableRows, rawSample + [[.text("4"), .text("daniel"), .null]])
    }

    @Test func storeReadMatchesAfterRemove() {
        var tableRows = sample()
        _ = tableRows.remove(at: IndexSet(integer: 1))
        #expect(tableRows.count == 2)
        assertStoreMatches(tableRows, [rawSample[0], rawSample[2]])
    }

    @Test func storeReadMatchesWhenMaskAddedAfterEditAndInsert() {
        var tableRows = sample()
        _ = tableRows.edit(row: 0, column: 1, value: .text("secret"))
        _ = tableRows.appendInsertedRow(values: [.text("4"), .text("dan"), .null])
        // a rule added after the edit and the insert masks the held values; the overlay must follow it
        let masks = ColumnMasks(styles: [1: .full])
        _ = tableRows.addMasks(masks)
        let preMask: [[PluginCellValue]] = [
            [.text("1"), .text("secret"), .bytes(Data([0xca, 0xfe]))],
            [.text("2"), .null, .bytes(Data([0x00]))],
            [.text("3"), .text("carol"), .null],
            [.text("4"), .text("dan"), .null]
        ]
        assertStoreMatches(tableRows, masked(preMask, masks))
    }

    @Test func coldAccessorsReadTheStoreWhenPresent() {
        let tableRows = sample()
        #expect(tableRows.store != nil)
        for position in 0..<tableRows.count {
            guard let id = tableRows.rowID(at: position) else { Issue.record("missing id"); return }
            #expect(tableRows.row(withID: id).map { Array($0.values) } == rawSample[position])
            for column in 0..<tableRows.columns.count {
                #expect(tableRows.value(at: position, column: column) == rawSample[position][column])
            }
        }
    }

    @Test func forEachRowStreamsRowsMatchingTheStore() {
        let masks = ColumnMasks(styles: [1: .full])
        let tableRows = sample(masks: masks)
        let expected = masked(rawSample, masks)
        var streamed: [Row] = []
        tableRows.forEachRow { _, row in streamed.append(row) }
        #expect(streamed.count == tableRows.count)
        for position in 0..<tableRows.count {
            #expect(streamed[position].id == tableRows.rowID(at: position))
            #expect(Array(streamed[position].values) == expected[position])
        }
    }

    @Test func forEachRowFallsBackToBufferWithoutAStore() {
        let tableRows = TableRows(
            rows: [Row(id: .existing(0), values: [.text("a")]), Row(id: .existing(1), values: [.text("b")])],
            columns: ["x"],
            columnTypes: [.text(rawType: "TEXT")]
        )
        #expect(tableRows.store == nil)
        var streamed: [PluginCellValue] = []
        tableRows.forEachRow { _, row in streamed.append(row.values[0]) }
        #expect(streamed == [.text("a"), .text("b")])
    }

    @Test func coldAccessorsFallBackToBufferWithoutAStore() {
        let tableRows = TableRows(
            rows: [Row(id: .existing(0), values: [.text("a"), .text("b")])],
            columns: ["x", "y"],
            columnTypes: [.text(rawType: "TEXT"), .text(rawType: "TEXT")]
        )
        #expect(tableRows.store == nil)
        #expect(tableRows.value(at: 0, column: 1) == .text("b"))
        #expect(tableRows.row(withID: .existing(0))?.values == [.text("a"), .text("b")])
    }

    // Type-select on a buffer-backed grid (Structure, data files) must read value(at:): storedValue(at:) returns NULL
    // with no store, which read every cell as empty on that path.
    @Test func storedValueIsNullWithoutAStoreWhileValueReadsTheBuffer() {
        let tableRows = TableRows(
            rows: [Row(id: .existing(0), values: [.text("alpha"), .text("beta")])],
            columns: ["x", "y"],
            columnTypes: [.text(rawType: "TEXT"), .text(rawType: "TEXT")]
        )
        #expect(tableRows.store == nil)
        #expect(tableRows.value(at: 0, column: 1) == .text("beta"))
        #expect(tableRows.storedValue(at: 0, column: 1) == .null)
    }

    @Test func storeReadMatchesAfterNoncontiguousAppendPage() {
        var tableRows = TableRows.from(
            queryRows: [[.text("a")], [.text("b")]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        _ = tableRows.appendPage([[.text("c")]], startingAt: 5)
        #expect(tableRows.count == 3)
        #expect(tableRows.rowID(at: 2) == .existing(5))
        assertStoreMatches(tableRows, [[.text("a")], [.text("b")], [.text("c")]])
        #expect(tableRows.row(withID: .existing(5))?.values == [.text("c")])
    }

    @Test func storeReadMatchesWithNonzeroOffset() {
        var tableRows = sample()
        let replacement: [[PluginCellValue]] = [
            [.text("50"), .text("mallory"), .null],
            [.text("51"), .text("niaj"), .bytes(Data([0x07]))]
        ]
        _ = tableRows.replace(rows: replacement, offset: 5)
        #expect(tableRows.count == 2)
        assertStoreMatches(tableRows, replacement)
    }

    @Test func rowIDAtMatchesTheArrivalOrder() {
        var tableRows = sample()
        _ = tableRows.appendPage([[.text("4"), .text("dave"), .null]], startingAt: 9)
        let expected: [RowID] = [.existing(0), .existing(1), .existing(2), .existing(9)]
        for position in 0..<tableRows.count {
            #expect(tableRows.rowID(at: position) == expected[position])
        }
        #expect(tableRows.rowID(at: -1) == nil)
        #expect(tableRows.rowID(at: tableRows.count) == nil)
    }

    @Test func materializedRowsMatchTheStore() {
        let masks = ColumnMasks(styles: [1: .full])
        let tableRows = sample(masks: masks)
        let expected = masked(rawSample, masks)
        let all = tableRows.materializedRows()
        #expect(all.count == tableRows.count)
        for position in 0..<tableRows.count {
            #expect(all[position].id == tableRows.rowID(at: position))
            #expect(Array(all[position].values) == expected[position])
        }
    }
}

struct StoreIndexMapTests {
    @Test func contiguousRunHashesNothing() {
        var map = StoreIndexMap()
        for position in 0..<1000 { map.append(.existing(position), storeIndex: position) }
        #expect(map.hashedCount == 0)
        #expect(map[.existing(0)] == 0)
        #expect(map[.existing(999)] == 999)
        #expect(map[.existing(1000)] == nil)
        #expect(map[.inserted(UUID())] == nil)
    }

    @Test func offsetRunMapsIdToStoreIndex() {
        var map = StoreIndexMap()
        for index in 0..<3 { map.append(.existing(5 + index), storeIndex: index) }
        #expect(map.hashedCount == 0)
        #expect(map[.existing(5)] == 0)
        #expect(map[.existing(7)] == 2)
        #expect(map[.existing(4)] == nil)
    }

    @Test func noncontiguousPageStartsASecondRun() {
        var map = StoreIndexMap()
        map.append(.existing(0), storeIndex: 0)
        map.append(.existing(1), storeIndex: 1)
        map.append(.existing(5), storeIndex: 2)
        #expect(map.hashedCount == 0)
        #expect(map[.existing(1)] == 1)
        #expect(map[.existing(5)] == 2)
        #expect(map[.existing(2)] == nil)
    }

    @Test func removedIdResolvesToNil() {
        var map = StoreIndexMap()
        for position in 0..<3 { map.append(.existing(position), storeIndex: position) }
        map.removeValue(forKey: .existing(1))
        #expect(map[.existing(1)] == nil)
        #expect(map[.existing(0)] == 0)
        #expect(map[.existing(2)] == 2)
        #expect(map.hashedCount == 1)
    }

    @Test func insertedIdNeverEntersTheMap() {
        let inserted = RowID.inserted(UUID())
        var map = StoreIndexMap()
        map.append(inserted, storeIndex: 3)
        #expect(map[inserted] == nil)
        #expect(map.hashedCount == 0)
    }
}
