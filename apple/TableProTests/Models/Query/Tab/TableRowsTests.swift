//
//  TableRowsTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct TableRowsConstructionTests {
    @Test("Default initializer produces an empty table")
    func emptyByDefault() {
        let table = TableRows()
        #expect(table.rows.isEmpty)
        #expect(table.columns.isEmpty)
        #expect(table.columnTypes.isEmpty)
    }

    @Test("Factory with empty rows preserves columns and metadata")
    func factoryWithEmptyRows() {
        let table = TableRows.from(
            queryRows: [],
            columns: ["a"],
            columnTypes: [.text(rawType: nil)]
        )
        #expect(table.rows.isEmpty)
        #expect(table.columns == ["a"])
        #expect(table.columnTypes.count == 1)
    }

    @Test("Factory assigns ascending existing IDs to fresh rows")
    func factoryAssignsExistingIDs() {
        let table = TableRows.from(
            queryRows: [["1"], ["2"]],
            columns: ["id"],
            columnTypes: [.text(rawType: nil)]
        )
        #expect(table.count == 2)
        #expect(table.rows[0].id == .existing(0))
        #expect(table.rows[1].id == .existing(1))
        #expect(table.materializedRow(at: 0)?.values == ["1"])
        #expect(table.materializedRow(at: 1)?.values == ["2"])
    }

    @Test("Factory pads short rows and truncates long rows to columns.count")
    func factoryNormalizesRowWidth() {
        let table = TableRows.from(
            queryRows: [["a"], ["b", "c", "extra"]],
            columns: ["c1", "c2"],
            columnTypes: [.text(rawType: nil), .text(rawType: nil)]
        )
        #expect(table.count == 2)
        #expect(table.materializedRow(at: 0)?.values == ["a", nil])
        #expect(table.materializedRow(at: 1)?.values == ["b", "c"])
    }
}

struct TableRowsReadTests {
    @Test("value(at:column:) returns the cell at a valid coordinate")
    func valueAtValidCoordinate() {
        let table = TableRows.from(
            queryRows: [["a", "b"]],
            columns: ["c1", "c2"],
            columnTypes: [.text(rawType: nil), .text(rawType: nil)]
        )
        #expect(table.value(at: 0, column: 0) == "a")
        #expect(table.value(at: 0, column: 1) == "b")
    }

    @Test("value(at:column:) returns nil for out-of-bounds row")
    func valueAtOutOfBoundsRow() {
        let table = TableRows.from(
            queryRows: [["a"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        #expect(table.value(at: 99, column: 0) == nil)
    }
}

struct TableRowsIDLookupTests {
    @Test("index(of:) returns the storage index for an existing RowID")
    func indexOfExistingRowID() {
        let table = TableRows.from(
            queryRows: [["a"], ["b"], ["c"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        #expect(table.index(of: .existing(0)) == 0)
        #expect(table.index(of: .existing(1)) == 1)
        #expect(table.index(of: .existing(2)) == 2)
    }

    @Test("index(of:) returns nil for an unknown RowID")
    func indexOfUnknownRowID() {
        let table = TableRows.from(
            queryRows: [["a"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        #expect(table.index(of: .existing(99)) == nil)
        #expect(table.index(of: .inserted(UUID())) == nil)
    }

    @Test("index(of:) tracks inserted rows by their UUID after appendInsertedRow")
    func indexOfInsertedRow() {
        var table = TableRows.from(
            queryRows: [["a"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        _ = table.appendInsertedRow(values: ["new"])
        let insertedID = table.rows[1].id
        #expect(table.index(of: insertedID) == 1)
    }

    @Test("index(of:) reflects shifted positions after insertInsertedRow at the head")
    func indexOfShiftsAfterHeadInsert() {
        var table = TableRows.from(
            queryRows: [["a"], ["b"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        let originalID = table.rows[0].id
        _ = table.insertInsertedRow(at: 0, values: ["z"])
        #expect(table.index(of: originalID) == 1)
    }

    @Test("index(of:) reflects shifted positions after remove")
    func indexOfShiftsAfterRemove() {
        var table = TableRows.from(
            queryRows: [["a"], ["b"], ["c"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        _ = table.remove(at: IndexSet(integer: 0))
        #expect(table.index(of: .existing(0)) == nil)
        #expect(table.index(of: .existing(1)) == 0)
        #expect(table.index(of: .existing(2)) == 1)
    }

    @Test("row(withID:) returns the matching Row for an existing ID")
    func rowWithIDReturnsMatch() {
        let table = TableRows.from(
            queryRows: [["a"], ["b"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        let row = table.row(withID: .existing(1))
        #expect(row?.values == ["b"])
        #expect(row?.id == .existing(1))
    }

    @Test("row(withID:) returns nil for an unknown ID")
    func rowWithIDReturnsNilForUnknown() {
        let table = TableRows.from(
            queryRows: [["a"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        #expect(table.row(withID: .existing(99)) == nil)
    }

    @Test("row(withID:) reads back an inserted row by its UUID")
    func rowWithIDReturnsInsertedRow() {
        var table = TableRows.from(
            queryRows: [],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        _ = table.appendInsertedRow(values: ["v"])
        let insertedID = table.rows[0].id
        #expect(table.row(withID: insertedID)?.values == ["v"])
    }
}

struct TableRowsEditTests {
    private static func makeTable() -> TableRows {
        TableRows.from(
            queryRows: [["a", "b"], ["c", "d"]],
            columns: ["c1", "c2"],
            columnTypes: [.text(rawType: nil), .text(rawType: nil)]
        )
    }

    @Test("edit returns cellChanged with the position and updates the cell")
    func editReturnsCellChanged() {
        var table = Self.makeTable()
        let delta = table.edit(row: 0, column: 0, value: "x")
        #expect(delta == .cellChanged(row: 0, column: 0))
        #expect(table.value(at: 0, column: 0) == "x")
    }

    @Test("edit with the same value returns Delta.none")
    func editSameValueIsNoOp() {
        var table = Self.makeTable()
        let delta = table.edit(row: 0, column: 0, value: "a")
        #expect(delta == .none)
        #expect(table.value(at: 0, column: 0) == "a")
    }

    @Test("edit with out-of-bounds row returns Delta.none and leaves rows untouched")
    func editOutOfBoundsRow() {
        var table = Self.makeTable()
        let delta = table.edit(row: 99, column: 0, value: "x")
        #expect(delta == .none)
        #expect(table.value(at: 0, column: 0) == "a")
    }

    @Test("editMany returns cellsChanged with one position per actual change")
    func editManyMultipleChanges() {
        var table = Self.makeTable()
        let delta = table.editMany([
            (row: 0, column: 0, value: "x"),
            (row: 0, column: 1, value: "y"),
            (row: 1, column: 0, value: "z")
        ])
        let expected: Set<CellPosition> = [
            CellPosition(row: 0, column: 0),
            CellPosition(row: 0, column: 1),
            CellPosition(row: 1, column: 0)
        ]
        #expect(delta == .cellsChanged(expected))
        #expect(table.value(at: 0, column: 0) == "x")
        #expect(table.value(at: 0, column: 1) == "y")
        #expect(table.value(at: 1, column: 0) == "z")
    }

    @Test("editMany returns Delta.none when all edits are no-ops")
    func editManyNoOpReturnsNone() {
        var table = Self.makeTable()
        let delta = table.editMany([
            (row: 0, column: 0, value: "a"),
            (row: 1, column: 1, value: "d")
        ])
        #expect(delta == .none)
    }

    @Test("editMany skips no-op edits and reports only actual changes")
    func editManyMixesValidAndNoOp() {
        var table = Self.makeTable()
        let delta = table.editMany([
            (row: 0, column: 0, value: "a"),
            (row: 0, column: 1, value: "y"),
            (row: 99, column: 0, value: "ignored"),
            (row: 0, column: 99, value: "ignored")
        ])
        let expected: Set<CellPosition> = [CellPosition(row: 0, column: 1)]
        #expect(delta == .cellsChanged(expected))
        #expect(table.value(at: 0, column: 1) == "y")
    }
}

struct TableRowsInsertTests {
    @Test("appendInsertedRow on an empty table returns rowsInserted at index 0")
    func appendInsertedRowOnEmpty() {
        var table = TableRows.from(
            queryRows: [],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        let delta = table.appendInsertedRow(values: ["x"])
        #expect(delta == .rowsInserted(IndexSet(integer: 0)))
        #expect(table.count == 1)
    }

    @Test("appendInsertedRow assigns RowID.inserted to the new row")
    func appendInsertedRowGetsInsertedID() {
        var table = TableRows.from(
            queryRows: [],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        _ = table.appendInsertedRow(values: ["x"])
        #expect(table.rows[0].id.isInserted)
    }

    @Test("Two appendInsertedRow calls produce different RowID UUIDs")
    func appendInsertedRowProducesDistinctUUIDs() {
        var table = TableRows.from(
            queryRows: [],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        _ = table.appendInsertedRow(values: ["x"])
        _ = table.appendInsertedRow(values: ["y"])
        #expect(table.rows[0].id != table.rows[1].id)
    }

    @Test("appendInsertedRow pads short values and truncates long values to columns.count")
    func appendInsertedRowPadsAndTruncates() {
        var table = TableRows.from(
            queryRows: [],
            columns: ["c1", "c2", "c3"],
            columnTypes: [.text(rawType: nil), .text(rawType: nil), .text(rawType: nil)]
        )
        _ = table.appendInsertedRow(values: ["only-one"])
        _ = table.appendInsertedRow(values: ["a", "b", "c", "d"])
        #expect(table.materializedRow(at: 0)?.values == ["only-one", nil, nil])
        #expect(table.materializedRow(at: 1)?.values == ["a", "b", "c"])
    }

    @Test("insertInsertedRow at the head shifts existing rows down")
    func insertInsertedRowAtHead() {
        var table = TableRows.from(
            queryRows: [["a"], ["b"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        let delta = table.insertInsertedRow(at: 0, values: ["z"])
        #expect(delta == .rowsInserted(IndexSet(integer: 0)))
        #expect(table.count == 3)
        #expect(table.materializedRow(at: 0)?.values == ["z"])
        #expect(table.rows[0].id.isInserted)
        #expect(table.materializedRow(at: 1)?.values == ["a"])
        #expect(table.materializedRow(at: 2)?.values == ["b"])
    }

    @Test("insertInsertedRow in the middle preserves surrounding rows")
    func insertInsertedRowInMiddle() {
        var table = TableRows.from(
            queryRows: [["a"], ["b"], ["c"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        let delta = table.insertInsertedRow(at: 1, values: ["z"])
        #expect(delta == .rowsInserted(IndexSet(integer: 1)))
        #expect(table.count == 4)
        #expect(table.materializedRow(at: 0)?.values == ["a"])
        #expect(table.materializedRow(at: 1)?.values == ["z"])
        #expect(table.rows[1].id.isInserted)
        #expect(table.materializedRow(at: 2)?.values == ["b"])
        #expect(table.materializedRow(at: 3)?.values == ["c"])
    }

    @Test("insertInsertedRow at the tail (index == count) appends")
    func insertInsertedRowAtTail() {
        var table = TableRows.from(
            queryRows: [["a"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        let delta = table.insertInsertedRow(at: table.count, values: ["z"])
        #expect(delta == .rowsInserted(IndexSet(integer: 1)))
        #expect(table.count == 2)
        #expect(table.materializedRow(at: 1)?.values == ["z"])
        #expect(table.rows[1].id.isInserted)
    }

    @Test("insertInsertedRow pads short values and truncates long values")
    func insertInsertedRowPadsAndTruncates() {
        var table = TableRows.from(
            queryRows: [],
            columns: ["c1", "c2", "c3"],
            columnTypes: [.text(rawType: nil), .text(rawType: nil), .text(rawType: nil)]
        )
        _ = table.insertInsertedRow(at: 0, values: ["only-one"])
        _ = table.insertInsertedRow(at: 1, values: ["a", "b", "c", "d"])
        #expect(table.materializedRow(at: 0)?.values == ["only-one", nil, nil])
        #expect(table.materializedRow(at: 1)?.values == ["a", "b", "c"])
    }

    @Test("insertInsertedRow at a negative index or past the end returns Delta.none and does not mutate", arguments: [
        -1, 2,
    ])
    func insertInsertedRowOutOfRangeIsNoOp(_ index: Int) {
        var table = TableRows.from(
            queryRows: [["a"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        let delta = table.insertInsertedRow(at: index, values: ["z"])
        #expect(delta == .none)
        #expect(table.count == 1)
        #expect(table.materializedRow(at: 0)?.values == ["a"])
    }

    @Test("Two insertInsertedRow calls produce different RowID UUIDs")
    func insertInsertedRowProducesDistinctUUIDs() {
        var table = TableRows.from(
            queryRows: [],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        _ = table.insertInsertedRow(at: 0, values: ["x"])
        _ = table.insertInsertedRow(at: 0, values: ["y"])
        #expect(table.rows[0].id != table.rows[1].id)
    }
}

struct TableRowsAppendPageTests {
    @Test("appendPage on empty table returns rowsInserted with the appended range")
    func appendPageOnEmpty() {
        var table = TableRows.from(
            queryRows: [],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        let delta = table.appendPage([["a"], ["b"]], startingAt: 0)
        #expect(delta == .rowsInserted(IndexSet(integersIn: 0...1)))
        #expect(table.rows[0].id == .existing(0))
        #expect(table.rows[1].id == .existing(1))
    }

    @Test("appendPage on a populated table appends at the end with the supplied offset")
    func appendPageOntoExisting() {
        var table = TableRows.from(
            queryRows: [["a"], ["b"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        let delta = table.appendPage([["c"]], startingAt: 5)
        #expect(delta == .rowsInserted(IndexSet(integer: 2)))
        #expect(table.rows[2].id == .existing(5))
    }

    @Test("appendPage with empty input returns Delta.none and does not mutate")
    func appendPageEmptyInputIsNoOp() {
        var table = TableRows.from(
            queryRows: [["a"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        let delta = table.appendPage([], startingAt: 1)
        #expect(delta == .none)
        #expect(table.count == 1)
    }
}

struct TableRowsRemoveTests {
    private static func makeTable() -> TableRows {
        TableRows.from(
            queryRows: [["a"], ["b"], ["c"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
    }

    @Test("remove(rowIDs:) removes matching rows and returns rowsRemoved IndexSet")
    func removeByIDs() {
        var table = Self.makeTable()
        let delta = table.remove(rowIDs: [.existing(0), .existing(2)])
        #expect(delta == .rowsRemoved(IndexSet([0, 2])))
        #expect(table.count == 1)
        #expect(table.materializedRow(at: 0)?.values == ["b"])
    }

    @Test("remove(at:) removes in descending order without index drift")
    func removeAtIndicesNoDrift() {
        var table = Self.makeTable()
        let delta = table.remove(at: IndexSet([0, 2]))
        #expect(delta == .rowsRemoved(IndexSet([0, 2])))
        #expect(table.count == 1)
        #expect(table.materializedRow(at: 0)?.values == ["b"])
    }

    @Test("remove(rowIDs:) can target inserted rows by their UUID")
    func removeInsertedRowByID() {
        var table = TableRows.from(
            queryRows: [["a"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        _ = table.appendInsertedRow(values: ["new"])
        let insertedID = table.rows[1].id
        let delta = table.remove(rowIDs: [insertedID])
        #expect(delta == .rowsRemoved(IndexSet(integer: 1)))
        #expect(table.count == 1)
        #expect(table.materializedRow(at: 0)?.values == ["a"])
    }

    @Test("remove(at:) silently drops out-of-bounds indices")
    func removeAtSilentlyDropsOutOfBounds() {
        var table = Self.makeTable()
        let delta = table.remove(at: IndexSet([1, 99]))
        #expect(delta == .rowsRemoved(IndexSet(integer: 1)))
        #expect(table.count == 2)
    }

    @Test("remove with no matching IDs returns Delta.none")
    func removeWithNoMatchesIsNoOp() {
        var table = Self.makeTable()
        let delta = table.remove(rowIDs: [.existing(99)])
        #expect(delta == .none)
        #expect(table.count == 3)
    }
}

struct TableRowsReplaceTests {
    @Test("replace returns fullReplace and rebuilds rows with existing IDs")
    func replaceReturnsFullReplace() {
        var table = TableRows.from(
            queryRows: [["a"], ["b"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        let delta = table.replace(rows: [["x"]], offset: 0)
        #expect(delta == .fullReplace)
        #expect(table.count == 1)
        #expect(table.rows[0].id == .existing(0))
        #expect(table.materializedRow(at: 0)?.values == ["x"])
    }

    @Test("replace with non-zero offset assigns existing IDs starting from offset")
    func replaceWithNonZeroOffsetAssignsExistingIDs() {
        var table = TableRows.from(
            queryRows: [["a"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)]
        )
        let delta = table.replace(rows: [["x"], ["y"]], offset: 5)
        #expect(delta == .fullReplace)
        #expect(table.count == 2)
        #expect(table.rows[0].id == .existing(5))
        #expect(table.rows[1].id == .existing(6))
        #expect(table.materializedRow(at: 0)?.values == ["x"])
        #expect(table.materializedRow(at: 1)?.values == ["y"])
    }
}

struct TableRowsMetadataTests {
    private static func makeTable() -> TableRows {
        TableRows.from(
            queryRows: [["a"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)],
            columnDefaults: ["c1": "d"],
            columnNullable: ["c1": true]
        )
    }

    @Test("updateDisplayMetadata reports columnsReplaced when a column type changes")
    func updateDisplayMetadataDetectsChange() {
        var table = Self.makeTable()
        let delta = table.updateDisplayMetadata(columnTypes: [.integer(rawType: "INT")])
        #expect(delta == .columnsReplaced)
        #expect(table.columnTypes == [.integer(rawType: "INT")])
    }

    @Test("updateDisplayMetadata returns Delta.none when all arguments are nil")
    func updateDisplayMetadataAllNilIsNoOp() {
        var table = Self.makeTable()
        let delta = table.updateDisplayMetadata()
        #expect(delta == .none)
    }

    @Test("updateDisplayMetadata returns Delta.none when supplied values match current state")
    func updateDisplayMetadataEqualValuesIsNoOp() {
        var table = Self.makeTable()
        let delta = table.updateDisplayMetadata(
            columnTypes: [.text(rawType: nil)],
            columnDefaults: ["c1": "d"],
            columnNullable: ["c1": true]
        )
        #expect(delta == .none)
    }

    @Test("updateDisplayMetadata stores columnComments and reports columnMetadataChanged")
    func updateDisplayMetadataStoresComments() {
        var table = Self.makeTable()
        let delta = table.updateDisplayMetadata(columnComments: ["c1": "Primary key"])
        #expect(delta == .columnMetadataChanged)
        #expect(table.columnComments == ["c1": "Primary key"])
    }

    @Test("updateDisplayMetadata returns Delta.none when columnComments are unchanged")
    func updateDisplayMetadataUnchangedCommentsIsNoOp() {
        var table = Self.makeTable()
        _ = table.updateDisplayMetadata(columnComments: ["c1": "Primary key"])
        let delta = table.updateDisplayMetadata(columnComments: ["c1": "Primary key"])
        #expect(delta == .none)
    }

    @Test("Factory preserves columnComments")
    func factoryPreservesComments() {
        let table = TableRows.from(
            queryRows: [["a"]],
            columns: ["c1"],
            columnTypes: [.text(rawType: nil)],
            columnComments: ["c1": "A note"]
        )
        #expect(table.columnComments == ["c1": "A note"])
    }
}

struct TableRowsMetadataPreservationTests {
    private static func makeTable() -> TableRows {
        TableRows.from(
            queryRows: [["a", "b"], ["c", "d"]],
            columns: ["c1", "c2"],
            columnTypes: [.text(rawType: "TEXT"), .integer(rawType: "INT")],
            columnDefaults: ["c1": "default-1"],
            columnForeignKeys: ["c2": ForeignKeyInfo(name: "fk", column: "c2", referencedTable: "t", referencedColumn: "id")],
            columnEnumValues: ["c1": ["a", "b"]],
            columnNullable: ["c2": false]
        )
    }

    private static func assertMetadataPreserved(_ table: TableRows) {
        #expect(table.columnTypes == [.text(rawType: "TEXT"), .integer(rawType: "INT")])
        #expect(table.columnDefaults["c1"] == "default-1")
        #expect(table.columnForeignKeys["c2"]?.referencedTable == "t")
        #expect(table.columnEnumValues["c1"] == ["a", "b"])
        #expect(table.columnNullable["c2"] == false)
    }

    @Test("edit preserves all column metadata")
    func editPreservesMetadata() {
        var table = Self.makeTable()
        _ = table.edit(row: 0, column: 0, value: "x")
        Self.assertMetadataPreserved(table)
    }

    @Test("appendInsertedRow preserves all column metadata")
    func appendInsertedRowPreservesMetadata() {
        var table = Self.makeTable()
        _ = table.appendInsertedRow(values: ["x", "y"])
        Self.assertMetadataPreserved(table)
    }

    @Test("remove preserves all column metadata")
    func removePreservesMetadata() {
        var table = Self.makeTable()
        _ = table.remove(at: IndexSet(integer: 0))
        Self.assertMetadataPreserved(table)
    }

    @Test("replace preserves all column metadata")
    func replacePreservesMetadata() {
        var table = Self.makeTable()
        _ = table.replace(rows: [["x", "y"]], offset: 0)
        Self.assertMetadataPreserved(table)
    }
}

struct TableRowsForeignKeysFetchedTests {
    @Test("Defaults to false on init and factory")
    func defaultsToFalse() {
        #expect(TableRows().foreignKeysFetched == false)
        #expect(TestFixtures.makeTableRows().foreignKeysFetched == false)
    }

    @Test("Applying a foreign key dictionary marks foreign keys as fetched")
    func applyingForeignKeysMarksFetched() {
        var table = TestFixtures.makeTableRows()
        _ = table.updateDisplayMetadata(columnForeignKeys: ["user_id": TestFixtures.makeForeignKeyInfo()])
        #expect(table.foreignKeysFetched)
        #expect(table.columnForeignKeys.count == 1)
    }

    @Test("Applying an empty dictionary still marks fetched for tables without foreign keys")
    func emptyDictionaryMarksFetched() {
        var table = TestFixtures.makeTableRows()
        _ = table.updateDisplayMetadata(columnForeignKeys: [:])
        #expect(table.foreignKeysFetched)
        #expect(table.columnForeignKeys.isEmpty)
    }

    @Test("Updating other metadata leaves the flag untouched")
    func otherMetadataLeavesFlag() {
        var table = TestFixtures.makeTableRows()
        _ = table.updateDisplayMetadata(columnDefaults: ["id": nil])
        #expect(table.foreignKeysFetched == false)
    }

    @Test("Factory preserves an explicit fetched flag")
    func factoryPreservesFlag() {
        let table = TableRows.from(
            queryRows: [],
            columns: ["id"],
            columnTypes: [],
            foreignKeysFetched: true
        )
        #expect(table.foreignKeysFetched)
    }
}

struct TableRowsServerAssignedValueTests {
    private func table(
        columnDefaults: [String: String?] = [:],
        columnIdentity: [String: IdentityKind] = [:]
    ) -> TableRows {
        TableRows.from(
            queryRows: [],
            columns: ["id", "name"],
            columnTypes: [],
            columnDefaults: columnDefaults,
            columnIdentity: columnIdentity
        )
    }

    @Test("A column with a default expression is server-assigned")
    func defaultExpression() {
        #expect(table(columnDefaults: ["id": "nextval('t_id_seq'::regclass)"]).serverAssignsValue(forColumn: "id"))
    }

    /// Measured on PostgreSQL 17: an identity column reports `column_default` as null and
    /// `atthasdef` as false, so the default alone answers "no" and the new row carries NULL.
    @Test("An identity column is server-assigned even with no default", arguments: [
        IdentityKind.always, IdentityKind.byDefault
    ])
    func identityWithoutDefault(kind: IdentityKind) {
        #expect(table(columnIdentity: ["id": kind]).serverAssignsValue(forColumn: "id"))
    }

    /// PostgreSQL optimises `DEFAULT NULL` away, so the catalog reports it exactly like a column
    /// that was never given a default, and the app cannot tell the two apart.
    @Test("A column whose recorded default is null is not server-assigned")
    func explicitNullDefault() {
        #expect(!table(columnDefaults: ["id": nil]).serverAssignsValue(forColumn: "id"))
    }

    @Test("An unknown column is not server-assigned")
    func unknownColumn() {
        #expect(!table().serverAssignsValue(forColumn: "missing"))
    }
}

struct TableRowsGeneratedColumnsTests {
    /// `DataChangeManager.configureForTable` clears its own set on every execution, and only a
    /// schema fetch refills it. A rerun answered from cache runs no schema fetch, so the rows have
    /// to carry the set for the change manager to be restored from.
    @Test("The factory carries the non-writable set")
    func factoryCarriesGeneratedColumns() {
        let table = TableRows.from(
            queryRows: [],
            columns: ["id", "name"],
            columnTypes: [],
            generatedColumns: ["id"]
        )
        #expect(table.generatedColumns == ["id"])
    }

    @Test("Updating the non-writable set reports a change")
    func updateReportsChange() {
        var table = TableRows.from(queryRows: [], columns: ["id"], columnTypes: [])
        #expect(table.updateDisplayMetadata(generatedColumns: ["id"]) == .columnMetadataChanged)
        #expect(table.generatedColumns == ["id"])
        #expect(table.updateDisplayMetadata(generatedColumns: ["id"]) == .none)
    }
}

struct TableRowsColumnTypeNamesTests {
    @Test("Each column is named with the type it was read as")
    func namesEachColumnsType() {
        let table = TableRows.from(
            queryRows: [],
            columns: ["ID", "NAME", "CREATED"],
            columnTypes: [.decimal(rawType: "number"), .text(rawType: "nvarchar2"), .timestamp(rawType: "date")]
        )
        #expect(table.columnTypeNames == ["ID": "number", "NAME": "nvarchar2", "CREATED": "date"])
    }

    @Test("A column with no type, or past the end of the types, is left out")
    func leavesOutAnUntypedColumn() {
        let table = TableRows.from(
            queryRows: [],
            columns: ["a", "b", "c"],
            columnTypes: [.text(rawType: nil), .integer(rawType: "INT")]
        )
        #expect(table.columnTypeNames == ["b": "INT"])
    }

    @Test("A repeated name keeps the first column's type")
    func repeatedNameKeepsTheFirst() {
        let table = TableRows.from(
            queryRows: [],
            columns: ["id", "id"],
            columnTypes: [.integer(rawType: "INT"), .text(rawType: "VARCHAR")]
        )
        #expect(table.columnTypeNames == ["id": "INT"])
    }
}

struct TableRowsFilterPickerTests {
    @Test("Only an ENUM column offers its values as a filter pop-up; a SET value can hold several")
    func setColumnsAreLeftToTheTextField() {
        let table = TableRows(
            columns: ["status", "perms", "name"],
            columnTypes: [
                .enumType(rawType: "ENUM", values: ["open", "closed"]),
                .set(rawType: "SET", values: ["read", "write"]),
                .text(rawType: nil),
            ],
            columnEnumValues: ["status": ["open", "closed"], "perms": ["read", "write"]]
        )
        #expect(table.filterPickerValues == ["status": ["open", "closed"]])
    }
}

struct TableRowsRequiredColumnTests {
    private func rows(
        types: [String: String] = [:],
        nullable: [String: Bool],
        defaults: [String: String?] = [:],
        identity: [String: IdentityKind] = [:],
        generated: Set<String> = [],
        authoritative: Bool = true
    ) -> TableRows {
        TableRows.from(
            queryRows: [],
            columns: ["id", "email", "country", "created", "total", "slug"],
            columnTypes: Array(repeating: .text(rawType: nil), count: 6),
            columnDefaults: defaults,
            columnNullable: nullable,
            columnIdentity: identity,
            columnDeclaredTypes: types,
            generatedColumns: generated,
            hasAuthoritativeSchema: authoritative
        )
    }

    @Test("A NOT NULL column the server fills nothing into is required of a new row")
    func notNullWithoutDefaultIsRequired() {
        let table = rows(
            nullable: ["id": false, "email": false, "country": true, "created": false, "total": false, "slug": false],
            defaults: ["created": "CURRENT_TIMESTAMP", "total": "NULL"],
            identity: ["id": .always],
            generated: ["slug"]
        )

        #expect(table.requiredColumnIndexes(primaryKeyColumns: ["id"], family: .postgres) == [1, 4])
    }

    @Test("SQLite gives an INTEGER key its rowid, so the key is not required")
    func sqliteRowidKeyIsNotRequired() {
        let table = rows(
            types: ["id": "INTEGER", "email": "NVARCHAR(60)"],
            nullable: ["id": false, "email": false]
        )

        #expect(table.requiredColumnIndexes(primaryKeyColumns: ["id"], family: .sqlite) == [1])
        #expect(table.requiredColumnIndexes(primaryKeyColumns: ["id"], family: .postgres) == [0, 1])
    }

    @Test("Without the table's own schema nothing is marked")
    func resultMetadataAloneMarksNothing() {
        let table = rows(nullable: ["email": false], authoritative: false)

        #expect(table.requiredColumnIndexes(primaryKeyColumns: [], family: .postgres).isEmpty)
    }

    @Test("Text columns are the ones typed as text")
    func textColumnNames() {
        let names = TableRows.textColumnNames(
            columns: ["id", "name", "price"],
            types: [.integer(rawType: "INT"), .text(rawType: "TEXT"), .decimal(rawType: "REAL")]
        )

        #expect(names == ["name"])
    }

    @Test("A key's other columns are read from its own row, and one that is masked or not in the result has no value")
    func foreignKeySiblingValues() throws {
        let keys = ForeignKeyConstraintSpan.byColumn(["tenant_id", "region", "customer_id"].map {
            ForeignKeyInfo(name: "fk", column: $0, referencedTable: "customers", referencedColumn: $0)
        })
        var table = TableRows.from(
            queryRows: [[.text("3"), .text("7")], [.text("4"), .text("8")]],
            columns: ["tenant_id", "customer_id"],
            columnTypes: [.integer(rawType: "INT"), .integer(rawType: "BIGINT")],
            columnForeignKeys: keys
        )

        let row = try #require(table.row(withID: .existing(1)))
        let reference = try #require(table.foreignKeyReference(ofColumn: "customer_id", in: row))
        #expect(reference.columnTypeName == "BIGINT")
        #expect(reference.siblings.map(\.column) == ["tenant_id", "region"])
        #expect(reference.siblings.map(\.value) == [PluginCellValue.text("4"), PluginCellValue?.none])

        _ = table.addMasks(ColumnMasks(styles: [0: .null]))
        let maskedRow = try #require(table.row(withID: .existing(1)))
        let masked = try #require(table.foreignKeyReference(ofColumn: "customer_id", in: maskedRow))
        #expect(masked.siblings.map(\.value) == [PluginCellValue?.none, PluginCellValue?.none])
    }
}
