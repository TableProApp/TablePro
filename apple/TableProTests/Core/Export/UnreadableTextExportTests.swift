import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

// Two of its values hold U+FFFD, the text SQL Server sends for a byte its code page cannot convert.
private final class UnreadableTextDriver: PluginDriverStub, @unchecked Sendable {
    static let rows: [PluginRow] = [
        [.text("1"), .text("a\u{FFFD}b")],
        [.text("2"), .text("plain")],
        [.text("3"), .text("\u{FFFD}")]
    ]

    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(
            columns: ["id", "note"],
            columnTypeNames: ["int", "varchar"],
            rows: Self.rows,
            rowsAffected: 0,
            executionTime: 0
        )
    }

    func quoteIdentifier(_ name: String) -> String { "[\(name)]" }
}

private final class DrainingFormat: ExportFormatPlugin, @unchecked Sendable {
    static let pluginName = "Draining"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Reads every row of every table and writes nothing"
    static let formatId = "draining"
    static let formatDisplayName = "Draining"
    static let defaultFileExtension = "txt"
    static let iconName = "doc"

    private(set) var written: [PluginRow] = []

    required init() {}

    func export(
        tables: [PluginExportTable],
        dataSource: any PluginExportDataSource,
        destination: URL,
        progress: PluginExportProgress
    ) async throws -> ExportFormatResult {
        for table in tables {
            for try await element in dataSource.streamRows(for: table) {
                if case .rows(let rows) = element { written += rows }
            }
        }
        try Data().write(to: destination)
        return ExportFormatResult()
    }
}

@MainActor
struct UnreadableTextExportTests {
    private let orders = PluginExportTable(name: "orders", databaseName: "dbo", tableType: "table", schema: "dbo", kind: .table)

    private func driver(_ type: DatabaseType) -> PluginDriverAdapter {
        PluginDriverAdapter(connection: TestFixtures.makeConnection(type: type), pluginDriver: UnreadableTextDriver())
    }

    private func drain(_ stream: AsyncThrowingStream<PluginStreamElement, Error>) async throws -> [PluginRow] {
        var rows: [PluginRow] = []
        for try await element in stream {
            if case .rows(let chunk) = element { rows += chunk }
        }
        return rows
    }

    @Test("A SQL Server table export writes U+FFFD as read and names the table with the count")
    func tableExportCountsUnreadableValues() async throws {
        let adapter = ExportDataSourceAdapter(driver: driver(.mssql), databaseType: .mssql)

        let rows = try await drain(adapter.streamRows(for: orders))

        #expect(rows == UnreadableTextDriver.rows)
        #expect(adapter.unreadableTextWarnings == [UnreadableTextTally.warning(count: 2, table: "dbo.orders")])
    }

    @Test("Tables of one name in two schemas are counted and named apart, whichever way their rows are asked for")
    func sameNameInTwoSchemasStaysApart() async throws {
        let adapter = ExportDataSourceAdapter(driver: driver(.mssql), databaseType: .mssql)
        let sales = PluginExportTable(name: "orders", databaseName: "sales", tableType: "table", schema: "sales", kind: .table)

        _ = try await drain(adapter.streamRows(for: sales))
        _ = try await drain(adapter.streamRows(table: "orders", databaseName: "archive"))

        #expect(adapter.unreadableTextWarnings == [
            UnreadableTextTally.warning(count: 2, table: "sales.orders"),
            UnreadableTextTally.warning(count: 2, table: "archive.orders")
        ])
    }

    @Test("A schema and name that join to the same dotted text are counted and named apart")
    func dottedPartsStayApart() async throws {
        let adapter = ExportDataSourceAdapter(driver: driver(.mssql), databaseType: .mssql)
        let first = PluginExportTable(name: "c", databaseName: "db", tableType: "table", schema: "a.b", kind: .table)
        let second = PluginExportTable(name: "b.c", databaseName: "db", tableType: "table", schema: "a", kind: .table)

        _ = try await drain(adapter.streamRows(for: first))
        _ = try await drain(adapter.streamRows(for: second))

        #expect(adapter.unreadableTextWarnings == [
            UnreadableTextTally.warning(count: 2, table: "\"a.b\".c"),
            UnreadableTextTally.warning(count: 2, table: "a.\"b.c\"")
        ])
    }

    @Test("Two schemas whose names differ only in Unicode form are counted apart")
    func unicodeSpellingsStayApart() async throws {
        let adapter = ExportDataSourceAdapter(driver: driver(.mssql), databaseType: .mssql)
        let composed = PluginExportTable(name: "t", databaseName: "db", tableType: "table", schema: "caf\u{E9}", kind: .table)
        let decomposed = PluginExportTable(name: "t", databaseName: "db", tableType: "table", schema: "cafe\u{301}", kind: .table)

        _ = try await drain(adapter.streamRows(for: composed))
        _ = try await drain(adapter.streamRows(for: decomposed))

        let warnings = adapter.unreadableTextWarnings
        #expect(warnings.count == 2)
        #expect(warnings.last.map { $0.utf8.elementsEqual(UnreadableTextTally.warning(count: 2, table: "cafe\u{301}.t").utf8) } == true)
    }

    @Test("U+FFFD from an engine that reads every byte is real text, so nothing is reported")
    func otherEngineReportsNothing() async throws {
        let adapter = ExportDataSourceAdapter(driver: driver(.postgresql), databaseType: .postgresql)

        _ = try await drain(adapter.streamRows(for: orders))

        #expect(adapter.unreadableTextWarnings.isEmpty)
    }

    @Test("A value the export masks away is not counted, and a mask on another column changes nothing")
    func maskedValuesAreNotCounted() async throws {
        let masked = ExportDataSourceAdapter(
            driver: driver(.mssql), databaseType: .mssql,
            maskingPolicy: MaskingPolicy(rules: [MaskingRule(pattern: "note")])
        )
        let other = ExportDataSourceAdapter(
            driver: driver(.mssql), databaseType: .mssql,
            maskingPolicy: MaskingPolicy(rules: [MaskingRule(pattern: "id")])
        )

        _ = try await drain(masked.streamRows(for: orders))
        _ = try await drain(other.streamRows(for: orders))

        #expect(masked.unreadableTextWarnings.isEmpty)
        #expect(other.unreadableTextWarnings == [UnreadableTextTally.warning(count: 2, table: "dbo.orders")])
    }

    @Test("A column the format leaves out of its file is not counted, and one it writes still is")
    func unwrittenColumnsAreNotCounted() async throws {
        let leftOut = ExportDataSourceAdapter(driver: driver(.mssql), databaseType: .mssql)
        let other = ExportDataSourceAdapter(driver: driver(.mssql), databaseType: .mssql)
        var withoutNote = orders
        withoutNote.unwrittenColumns = ["note"]
        var withoutId = orders
        withoutId.unwrittenColumns = ["id"]

        let rows = try await drain(leftOut.streamRows(for: withoutNote))
        _ = try await drain(other.streamRows(for: withoutId))

        #expect(rows == UnreadableTextDriver.rows)
        #expect(leftOut.unreadableTextWarnings.isEmpty)
        #expect(other.unreadableTextWarnings == [UnreadableTextTally.warning(count: 2, table: "dbo.orders")])
    }

    @Test("File > Export of a SQL Server table reports the count beside the format's own warnings")
    func exportServiceReportsTheCount() async throws {
        let format = DrainingFormat()
        let service = ExportService(driver: driver(.mssql), databaseType: .mssql) { $0 == DrainingFormat.formatId ? format : nil }
        service.executionGate = AlwaysAllowGate()
        var config = ExportConfiguration()
        config.formatId = DrainingFormat.formatId
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString).txt")
        defer { try? FileManager.default.removeItem(at: url) }

        try await service.export(
            objects: [ExportObjectItem(name: "orders", databaseName: "dbo", kind: .table)], config: config, to: url
        )

        #expect(format.written == UnreadableTextDriver.rows)
        #expect(service.state.warnings == [UnreadableTextTally.warning(count: 2, table: "dbo.orders")])
    }

    @Test("A query export run again counts the whole result, with no table to name")
    func streamingQueryCountsTheResult() async throws {
        let source = StreamingQueryExportDataSource(
            query: "SELECT id, note FROM orders", driver: driver(.mssql), databaseType: .mssql
        )

        _ = try await drain(source.streamRows(table: "result", databaseName: ""))

        #expect(source.unreadableTextWarnings == [UnreadableTextTally.warning(count: 2)])
    }

    @Test("Rows the grid holds count the same way, and only on SQL Server")
    func heldRowsCountTheResult() async throws {
        let tableRows = TableRows.from(
            queryRows: UnreadableTextDriver.rows,
            columns: ["id", "note"],
            columnTypes: [.integer(rawType: "int"), .text(rawType: "varchar")]
        )
        let mssql = QueryResultExportDataSource(tableRows: tableRows, databaseType: .mssql, driver: nil)
        let postgres = QueryResultExportDataSource(tableRows: tableRows, databaseType: .postgresql, driver: nil)

        let rows = try await drain(mssql.streamRows(table: "result", databaseName: ""))
        _ = try await drain(postgres.streamRows(table: "result", databaseName: ""))

        #expect(rows == UnreadableTextDriver.rows)
        #expect(mssql.unreadableTextWarnings == [UnreadableTextTally.warning(count: 2)])
        #expect(postgres.unreadableTextWarnings.isEmpty)
    }

    @Test("One value reads in the singular")
    func oneValueIsSingular() {
        #expect(UnreadableTextTally.warning(count: 1, table: "orders").hasPrefix("orders: 1 value holds"))
        #expect(UnreadableTextTally.warning(count: 1).hasPrefix("1 value holds"))
        #expect(UnreadableTextTally.warning(count: 3).hasPrefix("3 values hold"))
    }
}
