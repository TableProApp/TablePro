//
//  StructureMenuBarCopyTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

// Writes a column's SQL as MySQL does, or writes none, as SQLite and SQL Server do.
private final class ColumnDefinitionStubDriver: PluginDriverStub, @unchecked Sendable {
    private let writesSQL: Bool

    init(writesSQL: Bool) {
        self.writesSQL = writesSQL
    }

    func generateColumnDefinitionSQL(column: PluginColumnDefinition) -> String? {
        writesSQL ? "`\(column.name)` \(column.dataType)" : nil
    }
}

// Edit > Copy Special over a Structure list: the row menu's copies, for the rows selected.
extension GlobalStateSuites {
    @Suite(.recordingClipboard)
    @MainActor
    struct StructureMenuBarCopyTests {
        private let suite: EphemeralDefaults

        init() throws {
            suite = try EphemeralDefaults()
        }

        private func makeEditor() -> StructureDefinitionEditor {
            let manager = StructureChangeManager()
            manager.loadSchema(
                tableName: "orders",
                columns: [
                    ColumnInfo(name: "id", dataType: "INT", isNullable: false, isPrimaryKey: true),
                    ColumnInfo(name: "total", dataType: "INT", isNullable: true, isPrimaryKey: false)
                ],
                indexes: [],
                foreignKeys: [],
                primaryKey: ["id"]
            )
            let editor = StructureDefinitionEditor(
                manager: manager,
                context: .existingTable(
                    connection: TestFixtures.makeConnection(type: .mysql),
                    databaseName: "shop",
                    schemaName: nil,
                    tableName: "orders",
                    objectKind: .table,
                    isSessionBound: false
                ),
                defaults: suite.defaults
            )
            editor.refresh()
            return editor
        }

        private func rowIDs(in adapter: StructureSectionAdapter) -> [RowID] {
            StructureGridEdits.entityIDs(in: adapter.section, manager: adapter.manager).map { adapter.rowID(forEntity: $0) }
        }

        private func isEnabled(_ action: Selector, in controller: DataGridViewController) -> Bool {
            controller.validateMenuItem(NSMenuItem(title: "", action: action, keyEquivalent: ""))
        }

        @Test("Copy Name, Copy as JSON and Copy as CSV with Headers copy the selected definitions")
        func copiesTheSelection() throws {
            let clipboard = try #require(RecordingClipboard.current)
            let editor = makeEditor()
            let adapter = editor.adapter(for: .columns)
            let controller = DataGridViewController(model: adapter.model)
            adapter.model.selectRows(rowIDs(in: adapter))

            #expect(isEnabled(#selector(DefinitionCopyCommandResponding.copyDefinitionNames(_:)), in: controller))
            controller.copyDefinitionNames(nil)
            #expect(clipboard.text == "id\ntotal")

            #expect(isEnabled(#selector(GridRowCopyCommandResponding.copyRowsAsJson(_:)), in: controller))
            controller.copyRowsAsJson(nil)
            #expect(clipboard.text?.hasPrefix("[") == true)
            #expect(clipboard.text?.contains("total") == true)

            #expect(isEnabled(#selector(GridCopyCommandResponding.copyRowsAsCsvWithHeaders(_:)), in: controller))
            controller.copyRowsAsCsvWithHeaders(nil)
            #expect(clipboard.text?.components(separatedBy: "\n").count == 3)
            withExtendedLifetime(editor) {}
        }

        @Test("With no row selected every definition copy is dimmed, and the data-only formats always are")
        func dimsWithNothingToCopy() {
            let editor = makeEditor()
            let adapter = editor.adapter(for: .columns)
            let controller = DataGridViewController(model: adapter.model)
            adapter.model.clearSelection()

            #expect(!isEnabled(#selector(DefinitionCopyCommandResponding.copyDefinitionNames(_:)), in: controller))
            #expect(!isEnabled(#selector(GridRowCopyCommandResponding.copyRowsAsJson(_:)), in: controller))

            adapter.model.selectRows(rowIDs(in: adapter))
            #expect(!isEnabled(#selector(GridCopyCommandResponding.copyRowsAsMarkdown(_:)), in: controller))
            #expect(!isEnabled(#selector(GridRowCopyCommandResponding.copyRowsWithHeaders(_:)), in: controller))
            withExtendedLifetime(editor) {}
        }

        private func connect(_ adapter: StructureSectionAdapter, writesSQL: Bool) {
            let connection = adapter.context.connection
            let driver = PluginDriverAdapter(
                connection: connection, pluginDriver: ColumnDefinitionStubDriver(writesSQL: writesSQL)
            )
            DatabaseManager.shared.injectSession(
                ConnectionSession(connection: connection, driver: driver), for: connection.id
            )
        }

        private func rowMenuTitles(_ adapter: StructureSectionAdapter) throws -> (menu: [String], copySpecial: [String]) {
            let rows = rowIDs(in: adapter)
            let items = adapter.gridRowMenuItems(for: rows, clickedRow: rows[0])
            let copySpecial = try #require(items.first { $0.title == String(localized: "Copy Special") }?.submenu)
            return (items.map { $0.title }, copySpecial.items.map { $0.title })
        }

        @Test("Copy Definition copies the SQL the driver writes, one definition to a line")
        func definitionsFromTheDriver() throws {
            let clipboard = try #require(RecordingClipboard.current)
            let editor = makeEditor()
            let adapter = editor.adapter(for: .columns)
            connect(adapter, writesSQL: true)
            defer { DatabaseManager.shared.removeSession(for: adapter.context.connection.id) }
            let controller = DataGridViewController(model: adapter.model)
            adapter.model.selectRows(rowIDs(in: adapter))

            #expect(isEnabled(#selector(DefinitionCopyCommandResponding.copyDefinitionStatements(_:)), in: controller))
            controller.copyDefinitionStatements(nil)
            #expect(clipboard.text == "`id` INT\n`total` INT")

            let titles = try rowMenuTitles(adapter)
            #expect(titles.menu.contains(String(localized: "Copy Definition")))
            #expect(titles.copySpecial.contains("SQL"))
            withExtendedLifetime(editor) {}
        }

        // It used to be offered on SQLite and SQL Server, and copied nothing.
        @Test("Copy Definition is dimmed in the menu bar and left out of the row menu where the driver writes no SQL")
        func noDefinitionSQL() throws {
            let editor = makeEditor()
            let adapter = editor.adapter(for: .columns)
            let controller = DataGridViewController(model: adapter.model)
            adapter.model.selectRows(rowIDs(in: adapter))
            let copyDefinition = #selector(DefinitionCopyCommandResponding.copyDefinitionStatements(_:))
            #expect(!isEnabled(copyDefinition, in: controller), "no connection")

            connect(adapter, writesSQL: false)
            defer { DatabaseManager.shared.removeSession(for: adapter.context.connection.id) }
            #expect(!isEnabled(copyDefinition, in: controller))

            let titles = try rowMenuTitles(adapter)
            #expect(titles.menu.contains(String(localized: "Copy Name")))
            #expect(!titles.menu.contains(String(localized: "Copy Definition")))
            #expect(!titles.copySpecial.contains("SQL"))
            withExtendedLifetime(editor) {}
        }

        @Test("A row pending deletion is copied only along with one that stays")
        func deletedRowsAloneCopyNothing() throws {
            let editor = makeEditor()
            let adapter = editor.adapter(for: .columns)
            let ids = rowIDs(in: adapter)
            adapter.gridDeleteRows([ids[1]])
            try #require(adapter.manager.deleteInsertState(for: 1, tab: .columns).isDeleted)

            #expect(!adapter.gridCanCopyDefinitions([ids[1]], as: .names))
            #expect(adapter.gridCanCopyDefinitions(ids, as: .names))
        }
    }
}
