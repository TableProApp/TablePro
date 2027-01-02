//
//  SQLExportScriptTextTests.swift
//  FormatPluginTests
//
//  A dump is a script for the engine's own client. Written with a bare `;` after every
//  definition, an Oracle dump buffered every statement after the first procedure in SQL*Plus and
//  a MySQL dump broke its routine at the first `;` inside the body.
//

import Foundation
import TableProPluginKit
import Testing

struct SQLExportScriptTextTests {
    /// The script text is what the app's `SQLScriptText` writes for each definition today, which
    /// `SQLScriptTextTests` and `ExportDataSourceAdapterScriptTextTests` pin on the app side.
    private final class DefinitionDataSource: PluginExportDataSource, @unchecked Sendable {
        let databaseTypeId: String
        let tableDDL: String
        let routineDDL: String
        private let scriptTexts: [String: String]

        init(databaseTypeId: String, tableDDL: String, routineDDL: String, scriptTexts: [String: String]) {
            self.databaseTypeId = databaseTypeId
            self.tableDDL = tableDDL
            self.routineDDL = routineDDL
            self.scriptTexts = scriptTexts
        }

        func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
            AsyncThrowingStream { $0.finish() }
        }

        func fetchTableDDL(table: String, databaseName: String) async throws -> String { tableDDL }

        func fetchObjectDDL(_ object: PluginExportTable) async throws -> String {
            object.kind == .routine ? routineDDL : tableDDL
        }

        func scriptText(for ddl: String) -> String {
            scriptTexts[ddl] ?? (ddl.hasSuffix(";") ? ddl : ddl + ";")
        }

        func execute(query: String) async throws -> PluginQueryResult {
            PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
        }

        func quoteIdentifier(_ identifier: String) -> String {
            "\"\(identifier.replacingOccurrences(of: "\"", with: "\"\""))\""
        }

        func escapeStringLiteral(_ value: String) -> String {
            value.replacingOccurrences(of: "'", with: "''")
        }

        func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? { nil }
    }

    private func object(_ name: String, kind: PluginExportObjectKind) -> PluginExportTable {
        PluginExportTable(
            name: name,
            databaseName: "",
            tableType: kind.rawValue,
            optionValues: [true, false, false],
            schema: nil,
            kind: kind)
    }

    private func dump(_ source: DefinitionDataSource) async throws -> String {
        try await SQLExportHarness.shared.dump(
            tables: [object("T", kind: .table), object("P", kind: .routine)],
            dataSource: source
        ).text
    }

    @Test("An Oracle dump ends a unit on a / line and splits a table from its index")
    func oracleDump() async throws {
        let procedure = "CREATE OR REPLACE PROCEDURE P IS\nBEGIN\n  NULL;\nEND;"
        let table = "CREATE TABLE \"T\" (\n  \"A\" NUMBER\n);\n\nCREATE INDEX \"I\" ON \"T\" (\"A\");"
        let dump = try await dump(DefinitionDataSource(
            databaseTypeId: "Oracle",
            tableDDL: table,
            routineDDL: procedure,
            scriptTexts: [
                procedure: "\(procedure)\n/",
                table: "CREATE TABLE \"T\" (\n  \"A\" NUMBER\n);\nCREATE INDEX \"I\" ON \"T\" (\"A\");",
            ]
        ))

        #expect(dump.contains("\(procedure)\n/\n"))
        #expect(dump.contains("CREATE TABLE \"T\" (\n  \"A\" NUMBER\n);\nCREATE INDEX \"I\" ON \"T\" (\"A\");"))
    }

    @Test("A MySQL dump puts a routine body in a DELIMITER block")
    func mysqlDump() async throws {
        let routine = "CREATE PROCEDURE `P`()\nBEGIN\n  SELECT 1;\n  SELECT 2;\nEND"
        let table = "CREATE TABLE `T` (`a` int)"
        let dump = try await dump(DefinitionDataSource(
            databaseTypeId: "MySQL",
            tableDDL: table,
            routineDDL: routine,
            scriptTexts: [
                routine: "DELIMITER //\n\(routine) //\nDELIMITER ;",
                table: "\(table);",
            ]
        ))

        #expect(dump.contains("DELIMITER //\n\(routine) //\nDELIMITER ;"))
        #expect(dump.contains("CREATE TABLE `T` (`a` int);"))
    }

    @Test("What the login couldn't read stands under the table, and the export says so when it ends")
    func partlyReadTable() async throws {
        let table = "CREATE TABLE [T] (\n    [a] INT NULL\n);"
        let warning = "-- Warning: the login can't read all of dbo.T, so this is left out: default of column a."
        let output = try await SQLExportHarness.shared.dump(
            tables: [object("T", kind: .table)],
            dataSource: DefinitionDataSource(
                databaseTypeId: "SQL Server",
                tableDDL: "\(table)\n\(warning)",
                routineDDL: "",
                scriptTexts: [table: "\(table)\nGO"]
            )
        )

        #expect(output.text.contains("\(table)\nGO"))
        #expect(output.text.contains("\n\(warning)\n"))
        #expect(output.result.warnings.contains { $0.contains("can't read all of T") })
    }

    @Test("A text that only looks like a warning inside the statement stays in it")
    func warningTextInsideTheStatement() {
        let table = "CREATE TABLE [T] ([a] INT DEFAULT ('\n-- Warning: x\n'));"

        #expect(SQLExportPlugin.splittingWarnings(from: table).statement == table)
        #expect(SQLExportPlugin.splittingWarnings(from: table).warnings.isEmpty)
    }
}
