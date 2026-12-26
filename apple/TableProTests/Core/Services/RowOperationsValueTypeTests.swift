//
//  RowOperationsValueTypeTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

// A SQL Server sql_variant holding the integer 1 reads as text, and a copy written from the text alone is nvarchar.
extension GlobalStateSuites {
    @Suite(.recordingClipboard)
    @MainActor
    struct RowOperationsValueTypeTests {
        private static let columns = ["id", "v"]

        private let changes = DataChangeManager()
        private let manager: RowOperationsManager

        init() {
            changes.configureForTable(
                tableName: "t", columns: Self.columns, primaryKeyColumns: ["id"], databaseType: .mssql, generatedColumns: []
            )
            manager = RowOperationsManager(changeManager: changes)
        }

        private func rows(typedAs type: ColumnType = .text(rawType: "sql_variant"), masks: ColumnMasks = .none) -> TableRows {
            TableRows.from(
                queryRows: [["1", "7"], ["2", "a"], ["3", "1"]],
                columns: Self.columns,
                columnTypes: [.integer(rawType: "int"), type],
                hasAuthoritativeSchema: true,
                valueTypes: [1: ["int", nil, "bit"]],
                masks: masks
            )
        }

        private func insertedTypes() -> [[Int: String]] {
            changes.changes.filter { $0.type == .insert }.map(\.valueTypes)
        }

        @Test("A duplicated row takes the types its values had")
        func duplicateKeepsTypes() throws {
            var tableRows = rows()
            let copies = manager.duplicateRows(sourceRowIndices: [0, 1, 2], tableRows: &tableRows).rows

            #expect(copies.map { tableRows.valueTypes(of: $0.rowID) } == [[1: "int"], [:], [1: "bit"]])
            #expect(insertedTypes() == [[1: "int"], [:], [1: "bit"]])

            let again = try #require(manager.duplicateRow(sourceRowIndex: 3, tableRows: &tableRows))
            #expect(tableRows.valueTypes(of: again.rowID) == [1: "int"])
        }

        @Test("The driver gets a new row's types with the row")
        func driverGetsTypes() throws {
            var tableRows = rows()
            let copy = try #require(manager.duplicateRow(sourceRowIndex: 0, tableRows: &tableRows))
            let keyed = PluginKeyedChanges(
                changes: changes.changes, insertedRowData: changes.pending.insertedRowData, deletedRowIDs: [],
                insertedRowIDs: [copy.rowID]
            )
            #expect(keyed.changes.map(\.valueTypes) == [[1: "int"]])
        }

        @Test("A duplicate undone and redone keeps its types", arguments: [[0], [0, 2]])
        func redoKeepsTypes(sources: [Int]) {
            let undoManager = UndoManager()
            undoManager.groupsByEvent = false
            changes.undoManagerProvider = { undoManager }
            var tableRows = rows()
            changes.onUndoApplied = { _ = manager.applyUndoResult($0, tableRows: &tableRows) }
            undoManager.beginUndoGrouping()
            let copies = manager.duplicateRows(sourceRowIndices: sources, tableRows: &tableRows).rows
            undoManager.endUndoGrouping()
            let types = copies.map { tableRows.valueTypes(of: $0.rowID) }

            undoManager.undo()
            #expect(tableRows.count == 3)
            #expect(insertedTypes().isEmpty)
            undoManager.redo()

            #expect(types.allSatisfy { !$0.isEmpty })
            #expect(copies.map { tableRows.valueTypes(of: $0.rowID) } == types)
            #expect(insertedTypes() == types)
        }

        @Test("Rows copied and pasted keep their types, in the columns the copy carries")
        func pasteKeepsTypes() async throws {
            let clipboard = try #require(RecordingClipboard.current)
            var tableRows = rows()
            manager.copyRowsToClipboard([.existing(1), .existing(2)], tableRows: tableRows, visibleColumnIndices: [1, 0])
            await GridRowsCopy.drainForTesting()

            let payload = try #require(clipboard.gridRows)
            #expect(payload.valueTypes == [1: [0: "bit"]])
            let read = try #require(GridRowsPasteboardCoding.encode(payload).flatMap(GridRowsPasteboardCoding.decode))
            #expect(read == payload)

            let pasted = manager.pasteRowsFromClipboard(
                columns: Self.columns, primaryKeyColumns: ["id"], tableRows: &tableRows, clipboard: clipboard
            ).pastedRows
            #expect(pasted.map { tableRows.valueTypes(of: $0.rowID) } == [[:], [1: "bit"]])
            #expect(insertedTypes() == [[:], [1: "bit"]])
        }

        @Test("A typed value pasted into a column of another type is a plain value, in the row and in its INSERT", arguments: [
            (ColumnType.text(rawType: "sql_variant"), [1: "int"], "CAST(CAST(N'7' AS INT) AS SQL_VARIANT)"),
            (ColumnType.integer(rawType: "int"), [:], "N'7'"),
            (ColumnType.text(rawType: nil), [:], "N'7'")
        ])
        func pasteDropsTypesOfAnotherColumnType(type: ColumnType, types: [Int: String], literal: String) async throws {
            let clipboard = try #require(RecordingClipboard.current)
            manager.copyRowsToClipboard([.existing(0)], tableRows: rows(), visibleColumnIndices: [0, 1])
            await GridRowsCopy.drainForTesting()

            var destination = rows(typedAs: type)
            let pasted = try #require(manager.pasteRowsFromClipboard(
                columns: Self.columns, primaryKeyColumns: ["id"], tableRows: &destination, clipboard: clipboard
            ).pastedRows.first)
            #expect(destination.valueTypes(of: pasted.rowID) == types)
            #expect(insertedTypes() == [types])

            let converter = try SQLRowToStatementConverter(
                tableName: "t", columns: Self.columns, primaryKeyColumns: ["id"], databaseType: .mssql,
                typedLiteral: { value, type in value.asText.map { "CAST(CAST(N'\($0)' AS \(type.uppercased())) AS SQL_VARIANT)" } }
            )
            let insert = converter.generateInserts(rows: [SQLRowToStatementConverter.SourceRow(
                values: pasted.values, valueTypes: destination.valueTypes(of: pasted.rowID)
            )])
            #expect(insert.hasSuffix(", \(literal));"))
        }

        @Test("A masked column's types go nowhere: the copy holds the mask")
        func maskedColumnHasNoTypes() throws {
            var tableRows = rows(masks: ColumnMasks(styles: [1: .full]))
            #expect(tableRows.valueTypes(of: .existing(0)).isEmpty)
            _ = try #require(manager.duplicateRow(sourceRowIndex: 0, tableRows: &tableRows))
            #expect(insertedTypes() == [[:]])
        }
    }
}
