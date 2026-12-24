//
//  StructureMenuBarCopyTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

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

        @Test("Copy Definition needs the connection's driver, which writes the SQL")
        func definitionNeedsADriver() {
            let editor = makeEditor()
            let adapter = editor.adapter(for: .columns)
            let controller = DataGridViewController(model: adapter.model)
            adapter.model.selectRows(rowIDs(in: adapter))

            #expect(!isEnabled(#selector(DefinitionCopyCommandResponding.copyDefinitionStatements(_:)), in: controller))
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
