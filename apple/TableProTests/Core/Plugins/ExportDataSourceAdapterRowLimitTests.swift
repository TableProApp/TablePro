import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class StreamRecordingDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var queries: [String] = []
    private let windows: Bool

    init(windows: Bool = false) {
        self.windows = windows
    }

    var streamedQueries: [String] {
        lock.withLock { queries }
    }

    func windowedStatement(_ statement: String, columns: [String], limit: Int, offset: Int) -> String? {
        windows ? WindowingDriverStub.window(statement, columns: columns, limit: limit, offset: offset) : nil
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        lock.withLock { queries.append(query) }
        return AsyncThrowingStream { $0.finish() }
    }

    func quoteIdentifier(_ name: String) -> String { "\"\(name)\"" }
}

// No stream of its own, so its rows reach the export through PluginKit's default, the way SAP HANA's do.
private final class CuttingQueryDriver: PluginDriverStub, @unchecked Sendable {
    private let rowCount: Int
    private let isCut: Bool

    init(rowCount: Int, isCut: Bool) {
        self.rowCount = rowCount
        self.isCut = isCut
    }

    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(
            columns: ["id"],
            columnTypeNames: ["INTEGER"],
            rows: (0..<rowCount).map { [.text(String($0))] },
            rowsAffected: 0,
            executionTime: 0,
            isTruncated: isCut
        )
    }

    func quoteIdentifier(_ name: String) -> String { "\"\(name)\"" }
}

// A SAP HANA export over 5,000,000 rows wrote the first 5,000,000 and reported success: the default
// stream dropped the result's cut, so nothing named the file as partial.
@MainActor
struct ExportDriverRowCutTests {
    private let orders = PluginExportTable(name: "orders", databaseName: "SALES", tableType: "table", schema: "SALES", kind: .table)

    private func exportAdapter(_ driver: CuttingQueryDriver, type: DatabaseType) -> ExportDataSourceAdapter {
        ExportDataSourceAdapter(
            driver: PluginDriverAdapter(connection: TestFixtures.makeConnection(type: type), pluginDriver: driver),
            databaseType: type
        )
    }

    private func rowCount(_ stream: AsyncThrowingStream<PluginStreamElement, Error>) async throws -> Int {
        var count = 0
        for try await element in stream {
            if case .rows(let rows) = element { count += rows.count }
        }
        return count
    }

    @Test("A table export the driver cut at its row limit is named as partial")
    func cutTableExportIsReported() async throws {
        let adapter = exportAdapter(CuttingQueryDriver(rowCount: 3, isCut: true), type: .sapHana)

        let exported = try await rowCount(adapter.streamRows(for: orders))

        #expect(exported == 3)
        #expect(adapter.cappedTableWarnings.count == 1)
        #expect(adapter.cappedTableWarnings.first?.contains("orders") == true)
        #expect(adapter.cappedTableWarnings.first?.contains("3") == true)
    }

    @Test("A table export the driver read whole carries no warning")
    func wholeTableExportIsNotReported() async throws {
        let adapter = exportAdapter(CuttingQueryDriver(rowCount: 3, isCut: false), type: .sapHana)

        let exported = try await rowCount(adapter.streamRows(for: orders))

        #expect(exported == 3)
        #expect(adapter.cappedTableWarnings.isEmpty)
    }

    @Test("A table export that reaches the engine's own ceiling is still named as partial")
    func engineCeilingIsStillReported() async throws {
        let adapter = exportAdapter(CuttingQueryDriver(rowCount: 10_000, isCut: false), type: .cloudflareR2SQL)

        _ = try await rowCount(adapter.streamRows(for: orders))

        #expect(adapter.cappedTableWarnings.count == 1)
    }

    @Test("A query export the driver cut is named as partial at the limit it declared")
    func cutQueryExportIsReported() async throws {
        let driver = PluginDriverAdapter(
            connection: TestFixtures.makeConnection(type: .sapHana),
            pluginDriver: CuttingQueryDriver(rowCount: 3, isCut: true)
        )
        let source = StreamingQueryExportDataSource(query: "SELECT id FROM orders", driver: driver, databaseType: .sapHana)

        let exported = try await rowCount(source.streamRows(table: "result", databaseName: ""))

        #expect(exported == 3)
        #expect(source.driverRowCut == 3)
        #expect(ExportService.leadingRowsCapWarning(exportedRows: 3, pagination: .offset, driverCut: source.driverRowCut) != nil)
        #expect(ExportService.leadingRowsCapWarning(exportedRows: 3, pagination: .offset, driverCut: nil) == nil)
    }
}

struct ExportDataSourceAdapterRowLimitTests {
    private func streamedQuery(
        type: DatabaseType,
        table: String,
        schema: String,
        scope: PluginExportRowScope,
        windows: Bool = false
    ) async throws -> String? {
        let recorder = StreamRecordingDriver(windows: windows)
        let driver = PluginDriverAdapter(
            connection: TestFixtures.makeConnection(type: type), pluginDriver: recorder
        )
        let adapter = ExportDataSourceAdapter(driver: driver, databaseType: type)
        let rows = adapter.streamRows(for: PluginExportTable(
            name: table, databaseName: schema, tableType: "table", schema: schema, kind: .table,
            rowScope: scope
        ))
        for try await _ in rows {}
        return recorder.streamedQueries.last
    }

    @Test("A scoped SQL Server export limits its rows with TOP")
    func sqlServerScopedExport() async throws {
        let query = try await streamedQuery(
            type: .mssql, table: "orders", schema: "dbo",
            scope: PluginExportRowScope(filter: "total > 10", rowLimit: 10)
        )
        #expect(query == "SELECT TOP 10 * FROM \"dbo\".\"orders\" WHERE total > 10")
    }

    @Test("A scoped Oracle export of one column limits its rows with FETCH FIRST and sorts nothing")
    func oracleScopedExport() async throws {
        let query = try await streamedQuery(
            type: .oracle, table: "ORDERS", schema: "HR",
            scope: PluginExportRowScope(rowLimit: 10, columns: ["DOCUMENT"])
        )
        #expect(query == "SELECT \"DOCUMENT\" FROM \"HR\".\"ORDERS\" FETCH FIRST 10 ROWS ONLY")
    }

    @Test("A scoped export takes the window of a driver that knows its server's release")
    func driverWindowsTheScopedExport() async throws {
        let query = try await streamedQuery(
            type: .oracle, table: "ORDERS", schema: "HR",
            scope: PluginExportRowScope(filter: "TOTAL > 10", rowLimit: 10, columns: ["DOCUMENT"]), windows: true
        )
        #expect(query == WindowingDriverStub.window("SELECT \"DOCUMENT\" FROM \"HR\".\"ORDERS\" WHERE TOTAL > 10", limit: 10))
    }

    @Test("A repeated export column is aliased only in the driver's window")
    func repeatedColumnIsAliasedInTheWindow() async throws {
        let scope = PluginExportRowScope(rowLimit: 10, columns: ["ID", "ID"])
        #expect(
            try await streamedQuery(type: .oracle, table: "ORDERS", schema: "HR", scope: scope, windows: true)
                == WindowingDriverStub.window("SELECT \"ID\", \"ID\" AS \"tablepro_1\" FROM \"HR\".\"ORDERS\"", limit: 10)
        )
        #expect(
            try await streamedQuery(type: .oracle, table: "ORDERS", schema: "HR", scope: scope)
                == "SELECT \"ID\", \"ID\" FROM \"HR\".\"ORDERS\" FETCH FIRST 10 ROWS ONLY"
        )
    }

    @Test("The export header names a repeated column as chosen, not by the window's alias")
    func headerKeepsTheChosenNames() async throws {
        let upstream = AsyncThrowingStream<PluginExportStreamElement, Error> { continuation in
            var header = PluginStreamHeader(columns: ["ID", "tablepro_1"], columnTypeNames: ["NUMBER", "NUMBER"])
            header.rowLimit = 10
            continuation.yield(.header(header))
            continuation.yield(.rows([[.text("1"), .text("1")]], documents: nil))
            continuation.finish()
        }
        var headers: [PluginStreamHeader] = []
        var rows = 0
        for try await element in ExportHeaderNaming.naming(["ID", "ID"], in: upstream) {
            if case .header(let header) = element { headers.append(header) }
            if case .rows(let batch, _) = element { rows += batch.count }
        }
        #expect(headers.map(\.columns) == [["ID", "ID"]])
        #expect(headers.first?.columnTypeNames == ["NUMBER", "NUMBER"])
        #expect(headers.first?.rowLimit == 10)
        #expect(rows == 1)
    }

    @Test("The items a format adds keep their aliases behind the chosen names")
    func headerKeepsAddedItems() async throws {
        let upstream = AsyncThrowingStream<PluginExportStreamElement, Error> { continuation in
            continuation.yield(.header(PluginStreamHeader(columns: ["id", "tablepro_1", "added"], columnTypeNames: [])))
            continuation.finish()
        }
        var columns: [String] = []
        for try await element in ExportHeaderNaming.naming(["id", "ID"], adding: 1, in: upstream) {
            if case .header(let header) = element { columns = header.columns }
        }
        #expect(columns == ["id", "ID", "added"])
    }

    @Test("A scoped MySQL export keeps LIMIT")
    func mysqlScopedExport() async throws {
        let query = try await streamedQuery(
            type: .mysql, table: "orders", schema: "shop",
            scope: PluginExportRowScope(filter: "total > 10", rowLimit: 10)
        )
        #expect(query == "SELECT * FROM \"shop\".\"orders\" WHERE total > 10 LIMIT 10")
    }
}
