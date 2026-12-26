//
//  SQLExportVariantTypeTests.swift
//  FormatPluginTests
//

import Foundation
import os
import TableProPluginKit
import Testing

// A dump that writes a sql_variant int as N'1' restores it as nvarchar, and nothing in the file says so.
struct SQLExportVariantTypeTests {
    private final class VariantDataSource: PluginExportDataSource, @unchecked Sendable {
        let databaseTypeId: String
        private let answersAddedItems: Bool
        private let asked = OSAllocatedUnfairLock<[[String]]>(initialState: [])

        init(databaseTypeId: String = "SQL Server", answersAddedItems: Bool = true) {
            self.databaseTypeId = databaseTypeId
            self.answersAddedItems = answersAddedItems
        }

        var askedItems: [[String]] { asked.withLock { $0 } }

        func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
            rows(types: [])
        }

        func streamRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginStreamElement, Error> {
            asked.withLock { $0.append(object.addedSelectItems) }
            return rows(types: answersAddedItems ? ["int|10|0|4|", "decimal|10|2|9|", "varbinary|0|0|10|", nil] : [])
        }

        private func rows(types: [String?]) -> AsyncThrowingStream<PluginStreamElement, Error> {
            let values: [PluginCellValue] = [.text("1"), .text("12.50"), .bytes(Data([0x00, 0xFF])), .null]
            let added = !types.isEmpty
            return AsyncThrowingStream { continuation in
                continuation.yield(.header(PluginStreamHeader(
                    columns: ["id", "v"] + (added ? ["tablepro_variant_1"] : []),
                    columnTypeNames: ["int", "sql_variant"] + (added ? ["sql_variant"] : [])
                )))
                continuation.yield(.rows(values.enumerated().map { index, value in
                    [.text(String(index + 1)), value] + (added ? [types[index].map(PluginCellValue.text) ?? .null] : [])
                }))
                continuation.finish()
            }
        }

        func fetchAllColumns(databaseName: String) async throws -> [String: [PluginColumnInfo]] {
            ["t": [PluginColumnInfo(name: "id", dataType: "int"), PluginColumnInfo(name: "v", dataType: "sql_variant")]]
        }

        func fetchTableDDL(table: String, databaseName: String) async throws -> String {
            "CREATE TABLE [t] ([id] int, [v] sql_variant)"
        }

        func execute(query: String) async throws -> PluginQueryResult {
            PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
        }

        func quoteIdentifier(_ identifier: String) -> String { "[\(identifier)]" }
        func escapeStringLiteral(_ value: String) -> String { value.replacingOccurrences(of: "'", with: "''") }
        func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? { nil }
    }

    private func dump(_ source: VariantDataSource, columns: [String] = []) async throws -> String {
        let table = PluginExportTable(
            name: "t", databaseName: "", tableType: "table", optionValues: [true, true, true], schema: nil, kind: .table,
            rowScope: PluginExportRowScope(columns: columns)
        )
        return try await SQLExportHarness.shared.dump(tables: [table], dataSource: source).text
    }

    @Test("Each value is written as the base type the server gave for it")
    func writesBaseTypes() async throws {
        let source = VariantDataSource()
        let dump = try await dump(source)
        #expect(dump.contains("INSERT INTO [t] ([id], [v]) VALUES"))
        #expect(dump.contains("(1, CAST(CAST(N'1' AS INT) AS SQL_VARIANT))"))
        #expect(dump.contains("(2, CAST(CAST(N'12.50' AS DECIMAL(10,2)) AS SQL_VARIANT))"))
        #expect(dump.contains("(3, CAST(CAST(0x00FF AS VARBINARY(10)) AS SQL_VARIANT))"))
        #expect(dump.contains("(4, NULL)"))
        #expect(!dump.contains("tablepro_variant"))
        let item = try #require(source.askedItems.first?.first)
        #expect(source.askedItems.map(\.count) == [1])
        #expect(item.contains("SQL_VARIANT_PROPERTY([v], 'BaseType')"))
        #expect(item.hasSuffix(" AS [tablepro_variant_1]"))
    }

    @Test("A source that adds nothing to its rows is written without base types")
    func toleratesASourceThatAddsNothing() async throws {
        let dump = try await dump(VariantDataSource(answersAddedItems: false))
        #expect(dump.contains("(1, CAST(N'1' AS SQL_VARIANT))"))
        #expect(dump.contains("(3, CAST(0x00FF AS SQL_VARIANT))"))
    }

    @Test("Nothing is asked for a column left out of the export, or on another engine")
    func asksOnlyForWhatItWrites() async throws {
        let narrowed = VariantDataSource(answersAddedItems: false)
        _ = try await dump(narrowed, columns: ["id"])
        #expect(narrowed.askedItems == [[]])
        let postgres = VariantDataSource(databaseTypeId: "PostgreSQL", answersAddedItems: false)
        _ = try await dump(postgres)
        #expect(postgres.askedItems == [[]])
    }

    // A query's result, whose driver read each value's type: the source knows no table to ask for it.
    private final class QueryDataSource: PluginExportDataSource, @unchecked Sendable {
        let databaseTypeId = "SQL Server"

        func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
            rows(addsTypes: false)
        }

        func streamRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginStreamElement, Error> {
            rows(addsTypes: object.readsValueTypes)
        }

        private func rows(addsTypes: Bool) -> AsyncThrowingStream<PluginStreamElement, Error> {
            AsyncThrowingStream { continuation in
                var header = PluginStreamHeader(
                    columns: ["id", "v"] + (addsTypes ? ["types"] : []),
                    columnTypeNames: ["int", "sql_variant"] + (addsTypes ? ["sql_variant"] : [])
                )
                header.valueTypeColumns = addsTypes ? [1: 2] : nil
                continuation.yield(.header(header))
                let rows: [(PluginCellValue, PluginCellValue)] = [
                    (.text("1"), .text("int|0|0|4|")), (.text("a"), .null), (.null, .null),
                ]
                continuation.yield(.rows(rows.enumerated().map { index, row in
                    [.text(String(index + 1)), row.0] + (addsTypes ? [row.1] : [])
                }))
                continuation.finish()
            }
        }

        func fetchTableDDL(table: String, databaseName: String) async throws -> String { "" }

        func execute(query: String) async throws -> PluginQueryResult {
            PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
        }

        func quoteIdentifier(_ identifier: String) -> String { "[\(identifier)]" }
        func escapeStringLiteral(_ value: String) -> String { value.replacingOccurrences(of: "'", with: "''") }
        func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? { nil }
    }

    @Test("A query's result is written with the types its rows bring, and without their columns")
    func writesAQuerysTypes() async throws {
        let table = PluginExportTable(
            name: "result", databaseName: "", tableType: "query", optionValues: [false, false, true], schema: nil, kind: .table
        )
        let dump = try await SQLExportHarness.shared.dump(tables: [table], dataSource: QueryDataSource()).text
        #expect(dump.contains("INSERT INTO [result] ([id], [v]) VALUES"))
        #expect(dump.contains("(1, CAST(CAST(N'1' AS INT) AS SQL_VARIANT))"))
        #expect(dump.contains("(2, CAST(N'a' AS SQL_VARIANT))"))
        #expect(dump.contains("(3, NULL)"))
        #expect(!dump.contains("types"))
    }
}
