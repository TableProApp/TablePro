// The JSON results view and the grid's Copy as JSON share one serializer and part company on one
// thing: pending deletions. Copy as JSON passes none, so it keeps every selected row.

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct ResultJsonSerializerTests {
    private func makeTableRows() -> TableRows {
        let rows: ContiguousArray<Row> = [
            Row(id: .existing(0), values: [.text("a")]),
            Row(id: .existing(1), values: [.text("b")]),
            Row(id: .existing(2), values: [.text("c")]),
        ]
        return TableRows(rows: rows, columns: ["name"], columnTypes: [.text(rawType: nil)])
    }

    private func serialize(
        displayIDs: [RowID]? = nil,
        selected: Set<Int> = [],
        deleted: Set<RowID>? = nil
    ) -> ResultJsonSerializer.Output {
        guard let deleted else {
            return ResultJsonSerializer.serialize(
                tableRows: makeTableRows(),
                displayIDs: displayIDs,
                selectedDisplayIndices: selected,
                columns: .identity
            )
        }
        return ResultJsonSerializer.serialize(
            tableRows: makeTableRows(),
            displayIDs: displayIDs,
            selectedDisplayIndices: selected,
            deletedRowIDs: deleted,
            columns: .identity
        )
    }

    @Test("omitting the deleted set serialises every row, so Copy as JSON is unchanged")
    func omittedDeletedSetKeepsEveryRow() {
        let withoutParameter = serialize(selected: [0, 1])
        let withEmptyParameter = serialize(selected: [0, 1], deleted: [])

        #expect(withoutParameter.rowCount == 2)
        #expect(withoutParameter.json == withEmptyParameter.json)
        #expect(withoutParameter.json.contains("\"b\""))
    }

    @Test("a supplied deleted row is skipped")
    func deletedRowIsSkipped() {
        let output = serialize(deleted: [.existing(1)])

        #expect(output.rowCount == 2)
        #expect(output.json.contains("\"a\""))
        #expect(!output.json.contains("\"b\""))
        #expect(output.json.contains("\"c\""))
    }

    @Test("a deletion names a row, not the position a value filter gives it")
    func deletionsNameRowsNotPositions() {
        let output = serialize(displayIDs: [.existing(2), .existing(1)], deleted: [.existing(2)])

        #expect(output.rowCount == 1)
        #expect(output.json.contains("\"b\""))
        #expect(!output.json.contains("\"c\""))
    }

    @Test("deleting every displayed row leaves an empty array")
    func deletingEverythingLeavesAnEmptyArray() {
        let output = serialize(deleted: [.existing(0), .existing(1), .existing(2)])

        #expect(output.rowCount == 0)
        #expect(output.json == "[]")
    }

    @Test("A document takes every row unless its reader sets a limit, and then counts the rows written")
    func rowLimitIsTheCallers() {
        let rows = ContiguousArray((0..<50_001).map { Row(id: .existing($0), values: [.text("r\($0)")]) })
        let tableRows = TableRows(rows: rows, columns: ["name"], columnTypes: [.text(rawType: nil)])

        let whole = ResultJsonSerializer.serialize(
            tableRows: tableRows, displayIDs: nil, selectedDisplayIndices: [], columns: .identity
        )
        #expect(whole.rowCount == 50_001)
        #expect(whole.json.contains("\"r50000\""))

        let limited = ResultJsonSerializer.serialize(
            tableRows: tableRows, displayIDs: nil, selectedDisplayIndices: [], columns: .identity, maxRows: 2
        )
        #expect(limited.rowCount == 2)
        #expect(limited.json.contains("\"r1\""))
        #expect(!limited.json.contains("\"r2\""))
    }
}
