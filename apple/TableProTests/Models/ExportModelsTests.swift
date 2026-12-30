//
//  ExportModelsTests.swift
//  TableProTests
//
//  Created on 2026-02-17.
//

import Foundation
import TableProPluginKit
import Testing
@testable import TablePro

struct ExportModelsTests {

    @MainActor @Test("Export configuration default format is csv")
    func exportConfigurationDefaultFormat() {
        let config = ExportConfiguration()
        #expect(config.formatId == "csv")
    }

    @MainActor @Test("Export configuration default file name")
    func exportConfigurationDefaultFileName() {
        let config = ExportConfiguration()
        #expect(config.fileName == "export")
    }

    @Test("Export database item selected count with no tables")
    func exportDatabaseItemNoTables() {
        let item = ExportDatabaseItem(name: "testdb", objects: [])
        #expect(item.selectedCount == 0)
        #expect(item.allSelected == false)
        #expect(item.noneSelected == true)
    }

    @Test("Export database item selected count with all selected")
    func exportDatabaseItemAllSelected() {
        let tables = [
            ExportObjectItem(name: "users", kind: .table, isSelected: true),
            ExportObjectItem(name: "posts", kind: .table, isSelected: true),
        ]
        let item = ExportDatabaseItem(name: "testdb", objects: tables)
        #expect(item.selectedCount == 2)
        #expect(item.allSelected == true)
        #expect(item.noneSelected == false)
    }

    @Test("Export database item selected count with partial selection")
    func exportDatabaseItemPartialSelection() {
        let tables = [
            ExportObjectItem(name: "users", kind: .table, isSelected: true),
            ExportObjectItem(name: "posts", kind: .table, isSelected: false),
        ]
        let item = ExportDatabaseItem(name: "testdb", objects: tables)
        #expect(item.selectedCount == 1)
        #expect(item.allSelected == false)
        #expect(item.noneSelected == false)
    }

    @Test("Export database item selected count with none selected")
    func exportDatabaseItemNoneSelected() {
        let tables = [
            ExportObjectItem(name: "users", kind: .table, isSelected: false),
            ExportObjectItem(name: "posts", kind: .table, isSelected: false),
        ]
        let item = ExportDatabaseItem(name: "testdb", objects: tables)
        #expect(item.selectedCount == 0)
        #expect(item.allSelected == false)
        #expect(item.noneSelected == true)
    }

    @Test("Export database item selected tables")
    func exportDatabaseItemSelectedTables() {
        let tables = [
            ExportObjectItem(name: "users", kind: .table, isSelected: true),
            ExportObjectItem(name: "posts", kind: .table, isSelected: false),
            ExportObjectItem(name: "comments", kind: .table, isSelected: true),
        ]
        let item = ExportDatabaseItem(name: "testdb", objects: tables)
        let selectedObjects = item.selectedObjects
        #expect(selectedObjects.count == 2)
        #expect(selectedObjects.map(\.name) == ["users", "comments"])
    }

    @Test("Export table item qualified name without database name")
    func exportTableItemQualifiedNameWithoutDatabase() {
        let table = ExportObjectItem(name: "users", kind: .table, isSelected: true)
        #expect(table.qualifiedName == "users")
    }

    @Test("Export table item qualified name with database name")
    func exportTableItemQualifiedNameWithDatabase() {
        let table = ExportObjectItem(name: "users", databaseName: "mydb", kind: .table, isSelected: true)
        #expect(table.qualifiedName == "mydb.users")
    }

    @Test("Export table item option values default to empty")
    func exportTableItemOptionValuesDefault() {
        let table = ExportObjectItem(name: "users", kind: .table)
        #expect(table.optionValues.isEmpty)
    }

    @Test("Export table item with option values")
    func exportTableItemWithOptionValues() {
        let table = ExportObjectItem(name: "users", kind: .table, isSelected: true, optionValues: [true, false, true])
        #expect(table.optionValues == [true, false, true])
    }

    @Test("Normalizing a preselected table with empty option values applies plugin defaults")
    func normalizedMaterializesDefaultsForPreselectedTable() {
        let table = ExportObjectItem(name: "users", kind: .table, isSelected: true)
        let normalized = table.normalized(forOptionColumnCount: 3, defaultOptionValues: [true, true, true])
        #expect(normalized.optionValues == [true, true, true])
        #expect(normalized.isSelected)
    }

    @Test("Normalizing preserves a partial option selection")
    func normalizedPreservesPartialSelection() {
        let table = ExportObjectItem(name: "users", kind: .table, isSelected: true, optionValues: [true, false, true])
        let normalized = table.normalized(forOptionColumnCount: 3, defaultOptionValues: [true, true, true])
        #expect(normalized.optionValues == [true, false, true])
    }

    @Test("Normalizing a selected table with all-false option values re-applies defaults")
    func normalizedRepairsAllFalseSelection() {
        let table = ExportObjectItem(name: "users", kind: .table, isSelected: true, optionValues: [false, false, false])
        let normalized = table.normalized(forOptionColumnCount: 3, defaultOptionValues: [true, true, true])
        #expect(normalized.optionValues == [true, true, true])
    }

    @Test("Normalizing an unselected table with all-false option values leaves them alone")
    func normalizedLeavesUnselectedAllFalseAlone() {
        let table = ExportObjectItem(name: "users", kind: .table, isSelected: false, optionValues: [false, false, false])
        let normalized = table.normalized(forOptionColumnCount: 3, defaultOptionValues: [true, true, true])
        #expect(normalized.optionValues == [false, false, false])
    }

    @Test("Normalizing an unselected table with empty option values still fixes the shape")
    func normalizedFixesShapeForUnselectedTable() {
        let table = ExportObjectItem(name: "users", kind: .table, isSelected: false)
        let normalized = table.normalized(forOptionColumnCount: 3, defaultOptionValues: [true, true, true])
        #expect(normalized.optionValues.count == 3)
    }

    @Test("Normalizing with zero option columns leaves option values untouched")
    func normalizedNoOpForFormatsWithoutOptionColumns() {
        let table = ExportObjectItem(name: "users", kind: .table, isSelected: true)
        let normalized = table.normalized(forOptionColumnCount: 0, defaultOptionValues: [])
        #expect(normalized.optionValues.isEmpty)
    }

    @Test("Normalizing falls back to all-true when plugin defaults have the wrong length")
    func normalizedFallsBackWhenDefaultsMismatched() {
        let table = ExportObjectItem(name: "users", kind: .table, isSelected: true)
        let normalized = table.normalized(forOptionColumnCount: 3, defaultOptionValues: [true])
        #expect(normalized.optionValues == [true, true, true])
    }

    @Test("Normalizing database items materializes every preselected table and preserves identity")
    func normalizingDatabaseItemsMatchesPreselectionFlow() {
        let tables = [
            ExportObjectItem(name: "users", kind: .table, isSelected: true),
            ExportObjectItem(name: "posts", kind: .table, isSelected: true),
            ExportObjectItem(name: "logs", kind: .table, isSelected: false),
        ]
        let original = [ExportDatabaseItem(name: "app_db", objects: tables)]
        let normalized = original.normalizingOptionValues(optionColumnCount: 3, defaultOptionValues: [true, true, true])
        #expect(normalized[0].id == original[0].id)
        #expect(normalized[0].objects[0].id == original[0].objects[0].id)
        let preselected = normalized[0].objects.filter(\.isSelected)
        #expect(preselected.count == 2)
        #expect(preselected.allSatisfy { $0.optionValues.contains(true) })
    }

    @Test("Resetting option values overwrites every table regardless of prior content")
    func resettingOptionValuesOverwritesAll() {
        let tables = [
            ExportObjectItem(name: "users", kind: .table, isSelected: true, optionValues: [true, false, true]),
            ExportObjectItem(name: "posts", kind: .table, isSelected: false, optionValues: [false, false, false]),
        ]
        let original = [ExportDatabaseItem(name: "app_db", objects: tables)]
        let reset = original.resettingOptionValues(to: [true, true, true])
        #expect(reset[0].objects.allSatisfy { $0.optionValues == [true, true, true] })
    }

    @Test("A query result scope keeps its partial notice and streaming notice separate")
    func partialResultIsAnnounced() {
        let connection = TestFixtures.makeConnection()
        let partialScope = QueryResultExportScope(
            id: QueryResultExportScopeID.loaded,
            title: "Loaded rows (100)",
            rowCount: 100,
            notice: "The result has more rows than are loaded. Only the loaded ones are exported.",
            noticeSeverity: .warning,
            source: .rows(tableRows: TableRows(), selectedRowIDs: nil, fillUnloaded: nil)
        )
        let fullScope = QueryResultExportScope(
            id: QueryResultExportScopeID.loaded,
            title: "All rows (100)",
            rowCount: 100,
            source: .rows(tableRows: TableRows(), selectedRowIDs: nil, fillUnloaded: nil)
        )
        let streamingScope = QueryResultExportScope(
            id: QueryResultExportScopeID.all,
            title: "All rows",
            rowCount: nil,
            notice: "Re-runs the query on the server to stream every row.",
            noticeSeverity: .info,
            source: .streamingQuery(query: "SELECT 1")
        )
        let request = QueryResultExportRequest(
            connection: connection,
            title: "orders",
            suggestedFileName: "orders",
            scopes: [partialScope, streamingScope]
        )
        let mode = ExportMode.queryResult(request)
        #expect(mode.connection?.id == connection.id)
        #expect(mode.suggestedFileName == "orders")
        #expect(!mode.listsDatabaseObjects)
        #expect(request.scope(withId: QueryResultExportScopeID.loaded)?.notice != nil)
        #expect(request.scope(withId: QueryResultExportScopeID.all)?.source.isStreaming == true)
        #expect(fullScope.notice == nil)
    }

    @MainActor @Test("Export configuration derives effective SQL table name from custom name or file name")
    func effectiveTableNameFallsBackToFileName() {
        var config = ExportConfiguration()
        config.formatId = "sql"
        config.fileName = "active_users"
        #expect(config.effectiveTableName == "active_users")
        config.tableName = "   "
        #expect(config.effectiveTableName == "active_users")
        config.tableName = " users_snapshot "
        #expect(config.effectiveTableName == "users_snapshot")

        config.formatId = "json"
        #expect(config.effectiveTableName == "active_users")
        config.formatId = "csv"
        #expect(config.effectiveTableName == "active_users")
    }

    @Test("TransferDialogStorage keeps table export and results export format preferences separate")
    func separateExportFormatPreferences() {
        let suiteName = "com.TablePro.tests.TransferDialogStorage.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }
        let storage = TransferDialogStorage(userDefaults: defaults)

        storage.saveLastExportFormatId("sql", forResults: false)
        #expect(storage.loadLastExportFormatId(forResults: false) == "sql")
        #expect(storage.loadLastExportFormatId(forResults: true) == nil)

        storage.saveLastExportFormatId("csv", forResults: true)
        #expect(storage.loadLastExportFormatId(forResults: false) == "sql")
        #expect(storage.loadLastExportFormatId(forResults: true) == "csv")
    }
}
