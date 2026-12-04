//
//  TableRowsStoreReadTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

// The store-backed reads rebuild what the row buffer holds, so a reader can move off the buffer one path at a time:
// value(at:) over the store and its masks, cold and after pagination or a replace. ADR 0063.
struct TableRowsStoreReadTests {
    // Compares the store-backed reads against the raw `rows` buffer, never against value(at:)/row(withID:): those now
    // read the store too, so the buffer is the only independent truth that proves equivalence.
    private func assertStoreMatchesBuffer(_ tableRows: TableRows) {
        for position in 0..<tableRows.count {
            let materialized = tableRows.materializedRow(at: position)
            #expect(materialized != nil)
            let bufferRow = tableRows.rows[position]
            for column in 0..<tableRows.columns.count {
                #expect(tableRows.storedValue(at: position, column: column) == bufferRow.values[column])
                #expect(materialized?.values[column] == bufferRow.values[column])
            }
        }
    }

    private func sample(masks: ColumnMasks = .none) -> TableRows {
        TableRows.from(
            queryRows: [
                [.text("1"), .text("alice"), .bytes(Data([0xca, 0xfe]))],
                [.text("2"), .null, .bytes(Data([0x00]))],
                [.text("3"), .text("carol"), .null]
            ],
            columns: ["id", "name", "blob"],
            columnTypes: [.text(rawType: "INTEGER"), .text(rawType: "TEXT"), .text(rawType: "BLOB")],
            masks: masks
        )
    }

    @Test func storeReadMatchesBufferUnmasked() {
        let tableRows = sample()
        #expect(tableRows.count == 3)
        assertStoreMatchesBuffer(tableRows)
        #expect(tableRows.storedValue(at: 0, column: 2) == .bytes(Data([0xca, 0xfe])))
        #expect(tableRows.storedValue(at: 1, column: 1) == .null)
        #expect(tableRows.storedValue(at: 2, column: 2) == .null)
    }

    @Test func storeReadMatchesBufferMasked() {
        let tableRows = sample(masks: ColumnMasks(styles: [1: .full]))
        assertStoreMatchesBuffer(tableRows)
    }

    @Test func storeReadMatchesAfterAppendPage() {
        var tableRows = sample()
        _ = tableRows.appendPage(
            [[.text("4"), .text("dave"), .null], [.text("5"), .text("erin"), .bytes(Data([0x01, 0x02]))]],
            startingAt: tableRows.count
        )
        #expect(tableRows.count == 5)
        assertStoreMatchesBuffer(tableRows)
        #expect(tableRows.storedValue(at: 4, column: 2) == .bytes(Data([0x01, 0x02])))
    }

    @Test func storeReadMatchesAfterReplace() {
        var tableRows = sample()
        _ = tableRows.replace(rows: [[.text("9"), .text("zoe"), .bytes(Data([0xff]))]])
        #expect(tableRows.count == 1)
        assertStoreMatchesBuffer(tableRows)
        #expect(tableRows.storedValue(at: 0, column: 1) == .text("zoe"))
    }

    @Test func storeReadMatchesAfterEdit() {
        var tableRows = sample()
        _ = tableRows.edit(row: 0, column: 1, value: .text("EDITED"))
        _ = tableRows.edit(row: 2, column: 0, value: .text("30"))
        assertStoreMatchesBuffer(tableRows)
        #expect(tableRows.storedValue(at: 0, column: 1) == .text("EDITED"))
        #expect(tableRows.storedValue(at: 2, column: 0) == .text("30"))
        // an untouched cell still reads the store
        #expect(tableRows.storedValue(at: 0, column: 0) == .text("1"))
    }

    @Test func storeReadMatchesAfterInsert() {
        var tableRows = sample()
        _ = tableRows.appendInsertedRow(values: [.text("4"), .text("dan"), .bytes(Data([0xaa]))])
        #expect(tableRows.count == 4)
        assertStoreMatchesBuffer(tableRows)
        #expect(tableRows.storedValue(at: 3, column: 1) == .text("dan"))
        #expect(tableRows.storedValue(at: 3, column: 2) == .bytes(Data([0xaa])))
    }

    @Test func storeReadMatchesAfterEditingAnInsertedRow() {
        var tableRows = sample()
        _ = tableRows.appendInsertedRow(values: [.text("4"), .text("dan"), .null])
        _ = tableRows.edit(row: 3, column: 1, value: .text("daniel"))
        assertStoreMatchesBuffer(tableRows)
        #expect(tableRows.storedValue(at: 3, column: 1) == .text("daniel"))
    }

    @Test func storeReadMatchesAfterRemove() {
        var tableRows = sample()
        _ = tableRows.remove(at: IndexSet(integer: 1))
        #expect(tableRows.count == 2)
        assertStoreMatchesBuffer(tableRows)
        #expect(tableRows.storedValue(at: 0, column: 0) == .text("1"))
        #expect(tableRows.storedValue(at: 1, column: 0) == .text("3"))
    }

    @Test func storeReadMatchesWhenMaskAddedAfterEditAndInsert() {
        var tableRows = sample()
        _ = tableRows.edit(row: 0, column: 1, value: .text("secret"))
        _ = tableRows.appendInsertedRow(values: [.text("4"), .text("dan"), .null])
        // a rule added after the edit and the insert masks the buffer; the overlay must follow it
        _ = tableRows.addMasks(ColumnMasks(styles: [1: .full]))
        assertStoreMatchesBuffer(tableRows)
        #expect(tableRows.storedValue(at: 0, column: 1) == tableRows.value(at: 0, column: 1))
        #expect(tableRows.storedValue(at: 3, column: 1) == tableRows.value(at: 3, column: 1))
    }

    @Test func coldAccessorsReadTheStoreWhenPresent() {
        let tableRows = sample()
        #expect(tableRows.store != nil)
        for position in 0..<tableRows.count {
            let bufferRow = tableRows.rows[position]
            #expect(tableRows.row(withID: bufferRow.id)?.values == bufferRow.values)
            for column in 0..<tableRows.columns.count {
                #expect(tableRows.value(at: position, column: column) == bufferRow.values[column])
            }
        }
    }

    @Test func forEachRowStreamsRowsMatchingTheBuffer() {
        let tableRows = sample(masks: ColumnMasks(styles: [1: .full]))
        var streamed: [Row] = []
        tableRows.forEachRow { _, row in streamed.append(row) }
        #expect(streamed.count == tableRows.count)
        for position in 0..<tableRows.count {
            #expect(streamed[position].id == tableRows.rows[position].id)
            #expect(streamed[position].values == tableRows.rows[position].values)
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

    @Test func storeReadMatchesAfterNoncontiguousAppendPage() {
        var tableRows = TableRows.from(
            queryRows: [[.text("a")], [.text("b")]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        _ = tableRows.appendPage([[.text("c")]], startingAt: 5)
        #expect(tableRows.count == 3)
        #expect(tableRows.rows[2].id == .existing(5))
        assertStoreMatchesBuffer(tableRows)
        #expect(tableRows.value(at: 2, column: 0) == .text("c"))
        #expect(tableRows.row(withID: .existing(5))?.values == [.text("c")])
    }

    @Test func storeReadMatchesWithNonzeroOffset() {
        var tableRows = sample()
        _ = tableRows.replace(
            rows: [[.text("50"), .text("mallory"), .null], [.text("51"), .text("niaj"), .bytes(Data([0x07]))]],
            offset: 5
        )
        #expect(tableRows.count == 2)
        assertStoreMatchesBuffer(tableRows)
        #expect(tableRows.storedValue(at: 0, column: 0) == .text("50"))
        #expect(tableRows.storedValue(at: 1, column: 2) == .bytes(Data([0x07])))
    }

    @Test func rowIDAtMatchesBufferOrder() {
        var tableRows = sample()
        _ = tableRows.appendPage([[.text("4"), .text("dave"), .null]], startingAt: 9)
        for position in 0..<tableRows.count {
            #expect(tableRows.rowID(at: position) == tableRows.rows[position].id)
        }
        #expect(tableRows.rowID(at: -1) == nil)
        #expect(tableRows.rowID(at: tableRows.count) == nil)
    }

    @Test func materializedRowsMatchTheBuffer() {
        let tableRows = sample(masks: ColumnMasks(styles: [1: .full]))
        let all = tableRows.materializedRows()
        #expect(all.count == tableRows.count)
        for position in 0..<tableRows.count {
            #expect(all[position].id == tableRows.rows[position].id)
            #expect(all[position].values == tableRows.rows[position].values)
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
