//
//  UnloadedValueWriteTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
@testable import TablePro
import Testing

@MainActor
struct UnloadedValueWriteTests {
    private static let columns = ["id", "name", "data"]

    private static func page() -> TableRows {
        TableRows.from(
            queryRows: [["1", "a", .null]],
            columns: columns,
            columnTypes: [.integer(rawType: "INT"), .text(rawType: "VARCHAR"), .blob(rawType: "LONGBLOB")],
            unloadedCells: [0: [2: 5_242_880]]
        )
    }

    private static func manager() -> DataChangeManager {
        let manager = DataChangeManager()
        manager.configureForTable(
            tableName: "files",
            columns: columns,
            primaryKeyColumns: ["id"],
            databaseType: .mysql,
            generatedColumns: []
        )
        return manager
    }

    @Test("An edit beside an unloaded value writes only the edited column, found by key")
    func editBesideUnloadedValue() throws {
        let row = Self.page().materializedRow(at: 0)!
        let manager = Self.manager()
        manager.recordCellChange(
            rowID: row.id,
            columnIndex: 1,
            columnName: "name",
            oldValue: "a",
            newValue: "b",
            originalRow: Array(row.values)
        )

        let statements = try manager.generateSQL()
        #expect(statements.count == 1)
        #expect(statements[0].sql == "UPDATE `files` SET `name` = ? WHERE `id` = ?")
        #expect(statements[0].parameters.compactMap { $0 as? String } == ["b", "1"])
    }

    @Test("A deleted row whose value was never loaded cannot be rewound")
    func deletedUnloadedRowIsNotReversible() throws {
        let row = Self.page().materializedRow(at: 0)!
        let manager = Self.manager()
        manager.recordRowDeletion(rowID: row.id, originalRow: Array(row.values))

        let build = try manager.buildRowWrites(
            database: "d", schema: nil, containsTableOperation: false, rowsWithUnloadedValues: [row.id]
        )
        #expect(build.operations.first?.refusal == .valueTooLarge)

        let loaded = try manager.buildRowWrites(database: "d", schema: nil, containsTableOperation: false)
        #expect(loaded.operations.first?.refusal == nil)
    }

    @Test("A value loaded after its row was deleted completes the deletion's pre-image")
    func valueLoadedAfterDeleteCompletesPreImage() throws {
        let row = Self.page().materializedRow(at: 0)!
        let manager = Self.manager()
        manager.recordRowDeletion(rowID: row.id, originalRow: Array(row.values))
        manager.adoptLoadedValues([row.id: [2: .bytes(Data([5]))]])

        let build = try manager.buildRowWrites(database: "d", schema: nil, containsTableOperation: false)
        #expect(build.operations.first?.preImage?[2] == .bytes(Data([5])))
        #expect(build.operations.first?.refusal == nil)
    }

    private static func cutTextPage() -> TableRows {
        TableRows.from(
            queryRows: [["1", "a", "lorem ipsum"]],
            columns: columns,
            columnTypes: [.integer(rawType: "INT"), .text(rawType: "VARCHAR"), .text(rawType: "LONGTEXT")],
            unloadedCells: [0: [2: 5_242_880]]
        )
    }

    @Test("An edit beside a cut text writes only the edited column, and the text's load completes the pre-image")
    func editBesideCutText() throws {
        let row = Self.cutTextPage().materializedRow(at: 0)!
        let manager = Self.manager()
        manager.recordCellChange(
            rowID: row.id,
            columnIndex: 1,
            columnName: "name",
            oldValue: "a",
            newValue: "b",
            originalRow: Array(row.values)
        )

        let statements = try manager.generateSQL()
        #expect(statements.map(\.sql) == ["UPDATE `files` SET `name` = ? WHERE `id` = ?"])

        let full = PluginCellValue.text("lorem ipsum dolor sit amet")
        manager.adoptLoadedValues([row.id: [2: full]])
        let build = try manager.buildRowWrites(database: "d", schema: nil, containsTableOperation: false)
        #expect(build.operations.first?.preImage?[2] == full)
    }

    @Test("A cut text's first characters never stand in for it in a deletion's pre-image")
    func cutTextLoadedAfterDelete() throws {
        let row = Self.cutTextPage().materializedRow(at: 0)!
        let manager = Self.manager()
        manager.recordRowDeletion(rowID: row.id, originalRow: Array(row.values))
        #expect(row.values[2] == .null)
        let full = PluginCellValue.text("lorem ipsum dolor sit amet")
        manager.adoptLoadedValues([row.id: [2: full]])

        let build = try manager.buildRowWrites(database: "d", schema: nil, containsTableOperation: false)
        #expect(build.operations.first?.preImage?[2] == full)
    }

    @Test("A value loaded while a deletion was undone completes the image its redo records")
    func redoAfterLoadKeepsLoadedValue() throws {
        let row = Self.page().materializedRow(at: 0)!
        let manager = Self.manager()
        let undoManager = UndoManager()
        undoManager.groupsByEvent = false
        manager.undoManagerProvider = { undoManager }

        manager.recordRowDeletion(rowID: row.id, originalRow: Array(row.values))
        undoManager.undo()
        manager.adoptLoadedValues([row.id: [2: .bytes(Data([5]))]])
        undoManager.redo()

        let build = try manager.buildRowWrites(database: "d", schema: nil, containsTableOperation: false)
        #expect(build.operations.first?.preImage?[2] == .bytes(Data([5])))
    }
}
