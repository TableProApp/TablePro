//
//  ValueTypeExportTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class ContextRecordingDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var asked: [Bool] = []

    var askedForTypes: [Bool] { lock.withLock { asked } }

    func streamRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error> {
        lock.withLock { asked.append(context.addsValueTypeColumns) }
        return AsyncThrowingStream { $0.finish() }
    }
}

@MainActor
struct ValueTypeExportTests {
    private static let table = PluginExportTable(
        name: "result", databaseName: "", tableType: "query", optionValues: [], schema: nil, kind: .table
    )

    private static var readingTypes: PluginExportTable {
        var table = table
        table.readsValueTypes = true
        return table
    }

    private func read(
        _ stream: AsyncThrowingStream<PluginStreamElement, Error>
    ) async throws -> (header: PluginStreamHeader?, rows: [PluginRow]) {
        var header: PluginStreamHeader?
        var rows: [PluginRow] = []
        for try await element in stream {
            switch element {
            case .header(let read): header = read
            case .rows(let batch): rows += batch
            }
        }
        return (header, rows)
    }

    private func heldRows(valueTypes: [Int: [String?]]) -> QueryResultExportDataSource {
        QueryResultExportDataSource(
            tableRows: TableRows.from(
                queryRows: [["1", "7"], ["2", "a"]],
                columns: ["id", "v"],
                columnTypes: [.integer(rawType: "int"), .text(rawType: "sql_variant")],
                valueTypes: valueTypes
            ),
            databaseType: .mssql,
            driver: nil
        )
    }

    @Test("Held rows end with their values' types for a format that reads them, and only for one")
    func heldRowsAddTypes() async throws {
        let source = heldRows(valueTypes: [1: ["int", nil]])

        let typed = try await read(source.streamRows(for: Self.readingTypes))
        #expect(typed.header?.columns.prefix(2) == ["id", "v"])
        #expect(typed.header?.columnTypeNames == ["int", "sql_variant", "sql_variant"])
        #expect(typed.header?.valueTypeColumns == [1: 2])
        #expect(typed.rows == [["1", "7", "int"], ["2", "a", .null]])

        let plain = try await read(source.streamRows(for: Self.table))
        #expect(plain.header?.columns == ["id", "v"])
        #expect(plain.header?.valueTypeColumns == nil)
        #expect(plain.rows == [["1", "7"], ["2", "a"]])
    }

    @Test("Held rows of a table name its generated columns, which an INSERT leaves out")
    func heldRowsNameGeneratedColumns() async throws {
        let rows = TableRows.from(
            queryRows: [["1", "2"]],
            columns: ["a", "g"],
            columnTypes: [.integer(rawType: "int"), .integer(rawType: "int")],
            generatedColumns: ["g"]
        )
        let source = QueryResultExportDataSource(tableRows: rows, databaseType: .mysql, driver: nil)
        let columns = try await source.fetchColumns(table: "t", databaseName: "")
        #expect(columns.map(\.name) == ["g"])
        #expect(columns.allSatisfy { $0.isGenerated })
        #expect(try await read(source.streamRows(for: Self.table)).rows == [["1", "2"]])
        #expect(try await heldRows(valueTypes: [:]).fetchColumns(table: "t", databaseName: "").isEmpty)
    }

    @Test("Held rows with no types add nothing")
    func untypedRowsAddNothing() async throws {
        let rows = try await read(heldRows(valueTypes: [1: [nil, nil]]).streamRows(for: Self.readingTypes))
        #expect(rows.header?.columns == ["id", "v"])
        #expect(rows.header?.valueTypeColumns == nil)
    }

    @Test("A query read again asks its driver for the types when the format reads them")
    func queryAsksForTypes() async throws {
        let plugin = ContextRecordingDriver()
        let source = StreamingQueryExportDataSource(
            query: "SELECT v FROM t",
            driver: PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .mssql), pluginDriver: plugin),
            databaseType: .mssql
        )
        _ = try await read(source.streamRows(for: Self.readingTypes))
        _ = try await read(source.streamRows(for: Self.table))
        _ = try await read(source.streamRows(table: "result", databaseName: ""))
        #expect(plugin.askedForTypes == [true, false, false])
    }

    @Test("Types that do not pair one to one with the rows are dropped")
    func unpairedTypesAreDropped() {
        let rows = TableRows.from(
            queryRows: [["1"], ["2"]], columns: ["v"], columnTypes: [.text(rawType: nil)], valueTypes: [0: ["int"]]
        )
        #expect(rows.valueTypes(of: .existing(0)).isEmpty)
    }

    @Test("A page read in reverse keeps each type with its row")
    func reversedPageKeepsTypes() {
        var page = QueryFetchResult(
            columns: ["v"], columnTypes: [.text(rawType: nil)], rows: [["2"], ["1"]], executionTime: 0, rowsAffected: 0,
            statusMessage: nil, isTruncated: false, resultColumnMeta: nil
        )
        page.valueTypes = [0: ["int", "bit"]]
        #expect(page.reversingRows().valueTypes == [0: ["bit", "int"]])
    }
}
