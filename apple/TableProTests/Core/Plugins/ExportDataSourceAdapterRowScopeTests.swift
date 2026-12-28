import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class RowScopeRecordingDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var statements: [String] = []
    var excludesDescendants = false
    var columns: [PluginColumnInfo] = []
    var failsColumnReads = false
    private var columnReadCount = 0

    var columnReads: Int { lock.withLock { columnReadCount } }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        lock.withLock { columnReadCount += 1 }
        if failsColumnReads { throw CocoaError(.featureUnsupported) }
        return columns
    }

    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        lock.withLock { columnReadCount += 1 }
        return ["users": columns]
    }

    func rowSource(of qualifiedName: String, excludingDescendants descendants: [String]?) -> PluginRowSource? {
        guard excludesDescendants else { return nil }
        guard let descendants else { return PluginRowSource(from: "ONLY \(qualifiedName)") }
        return PluginRowSource(from: qualifiedName, condition: "tableoid NOT IN (\(descendants.joined(separator: ", ")))")
    }

    var sentStatements: [String] {
        lock.withLock { statements }
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        lock.withLock { statements.append(query) }
        return AsyncThrowingStream { $0.finish() }
    }

    func execute(query: String) async throws -> PluginQueryResult {
        lock.withLock { statements.append(query) }
        return .empty
    }
}

struct ExportDataSourceAdapterRowScopeTests {
    private let firstRowOnly = PluginExportTable(
        name: "users",
        databaseName: "",
        tableType: "table",
        schema: nil,
        kind: .table,
        rowScope: PluginExportRowScope(rowLimit: 1)
    )

    private func adapter(
        for type: DatabaseType,
        over recorder: RowScopeRecordingDriver
    ) -> ExportDataSourceAdapter {
        let driver = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: type), pluginDriver: recorder)
        return ExportDataSourceAdapter(driver: driver, databaseType: type)
    }

    @Test("A row scope on an engine without SQL fails the export and sends the driver nothing")
    func engineWithoutSQLRefusesTheScope() async {
        let recorder = RowScopeRecordingDriver()
        let stream = adapter(for: .mongodb, over: recorder).streamRows(for: firstRowOnly)
        await #expect(throws: PluginExportError.self) {
            for try await _ in stream {}
        }
        #expect(recorder.sentStatements.isEmpty)
    }

    @Test("A parent read without its descendants takes the driver's source and condition, its row scope kept")
    func descendantsLeftOutThroughTheDriverSource() async throws {
        let recorder = RowScopeRecordingDriver()
        recorder.excludesDescendants = true
        let whole = PluginExportTable(name: "users", databaseName: "", tableType: "table", schema: nil, kind: .table)
        let leaf = PluginExportTable(name: "leaf", databaseName: "", tableType: "table", schema: nil, kind: .table)
        let scoped = PluginExportTable(
            name: "users", databaseName: "", tableType: "table", schema: nil, kind: .table,
            rowScope: PluginExportRowScope(filter: "id > 3", rowLimit: 1)
        )
        let source = adapter(for: .postgresql, over: recorder)
        for try await _ in source.streamRows(for: whole, excludingDescendants: nil) {}
        for try await _ in source.streamRows(for: scoped, excludingDescendants: [leaf]) {}

        let sent = recorder.sentStatements
        #expect(sent.count == 2)
        #expect(sent.first?.hasPrefix("SELECT * FROM ONLY ") == true)
        #expect(sent.last?.contains("WHERE (tableoid NOT IN (") == true)
        #expect(sent.last?.contains(") AND (id > 3)") == true)
        #expect(sent.last?.hasSuffix("LIMIT 1") == true)
    }

    @Test("Without a source from the driver a parent's rows are read as every table's are")
    func noSourceReadsTheTable() async throws {
        let recorder = RowScopeRecordingDriver()
        let stream = adapter(for: .postgresql, over: recorder).streamRows(for: firstRowOnly, excludingDescendants: nil)
        for try await _ in stream {}
        #expect(recorder.sentStatements.count == 1)
        #expect(recorder.sentStatements.first?.contains("ONLY") == false)
    }

    @Test("What a format adds is read after the object's own columns, whole or narrowed, and nothing is added unasked")
    func addedSelectItemsFollowTheColumns() async throws {
        let recorder = RowScopeRecordingDriver()
        let source = adapter(for: .mssql, over: recorder)
        var whole = PluginExportTable(name: "users", databaseName: "", tableType: "table", schema: nil, kind: .table)
        for try await _ in source.streamRows(for: whole) {}
        whole.addedSelectItems = ["1 AS a", "2 AS b"]
        for try await _ in source.streamRows(for: whole) {}
        var narrowed = PluginExportTable(
            name: "users", databaseName: "", tableType: "table", schema: nil, kind: .table,
            rowScope: PluginExportRowScope(filter: "id > 3", columns: ["id"])
        )
        narrowed.addedSelectItems = ["1 AS a"]
        for try await _ in source.streamRows(for: narrowed) {}

        let sent = recorder.sentStatements
        #expect(sent.count == 3)
        #expect(sent.first?.hasPrefix("SELECT * FROM ") == true)
        #expect(sent.dropFirst().first?.hasPrefix("SELECT *, 1 AS a, 2 AS b FROM ") == true)
        #expect(sent.last?.contains(", 1 AS a FROM ") == true)
    }

    @Test("A row scope on a SQL engine is sent as one limited statement")
    func sqlEngineAppliesTheScope() async throws {
        let recorder = RowScopeRecordingDriver()
        let stream = adapter(for: .postgresql, over: recorder).streamRows(for: firstRowOnly)
        for try await _ in stream {}
        #expect(recorder.sentStatements.count == 1)
        #expect(recorder.sentStatements.first?.hasSuffix("LIMIT 1") == true)
    }

    private let wholeUsers = PluginExportTable(name: "users", databaseName: "", tableType: "table", schema: nil, kind: .table)

    private func recorderWithInvisibleKey() -> RowScopeRecordingDriver {
        var key = PluginColumnInfo(name: "my_row_id", dataType: "BIGINT", isNullable: false, isPrimaryKey: true)
        key.isInvisible = true
        let recorder = RowScopeRecordingDriver()
        recorder.columns = [key, PluginColumnInfo(name: "name", dataType: "TEXT")]
        return recorder
    }

    @Test("A MySQL export names every column of a table with an invisible one, whole or narrowed", arguments: [
        DatabaseType.mysql, .mariadb,
    ])
    func invisibleColumnsAreExported(type: DatabaseType) async throws {
        let recorder = recorderWithInvisibleKey()
        let source = adapter(for: type, over: recorder)
        for try await _ in source.streamRows(for: wholeUsers) {}
        for try await _ in source.streamRows(table: "users", databaseName: "") {}
        for try await _ in source.streamRows(for: firstRowOnly) {}

        let sent = recorder.sentStatements
        #expect(sent.count == 3)
        #expect(sent.allSatisfy { !$0.contains("*") && $0.contains("my_row_id") && $0.contains("name") })
        #expect(sent.last?.hasSuffix("LIMIT 1") == true)
        #expect(recorder.columnReads == 1)
    }

    @Test("A MySQL table with no invisible column is still exported with `*`")
    func visibleColumnsKeepTheStar() async throws {
        let recorder = RowScopeRecordingDriver()
        recorder.columns = [PluginColumnInfo(name: "id", dataType: "INT")]
        for try await _ in adapter(for: .mysql, over: recorder).streamRows(for: wholeUsers) {}
        #expect(recorder.sentStatements.first?.hasPrefix("SELECT * FROM ") == true)
    }

    @Test("After a bulk column read, only a table with an invisible column is read again for its rows")
    func bulkColumnReadIsReused() async throws {
        let plain = RowScopeRecordingDriver()
        plain.columns = [PluginColumnInfo(name: "id", dataType: "INT")]
        let plainSource = adapter(for: .mysql, over: plain)
        _ = try await plainSource.fetchAllColumns(databaseName: "")
        for try await _ in plainSource.streamRows(for: wholeUsers) {}
        #expect(plain.columnReads == 1)
        #expect(plain.sentStatements.first?.hasPrefix("SELECT * FROM ") == true)

        let hiding = recorderWithInvisibleKey()
        let source = adapter(for: .mysql, over: hiding)
        _ = try await source.fetchAllColumns(databaseName: "")
        for try await _ in source.streamRows(for: wholeUsers) {}
        #expect(hiding.columnReads == 2)
        #expect(hiding.sentStatements.first?.contains("my_row_id") == true)
    }

    @Test("A temporary table in front of one with an invisible column is exported with its own columns")
    func temporaryTableKeepsItsColumns() async throws {
        let recorder = recorderWithInvisibleKey()
        let source = adapter(for: .mysql, over: recorder)
        _ = try await source.fetchAllColumns(databaseName: "")
        recorder.columns = [
            PluginColumnInfo(name: "name", dataType: "TEXT"), PluginColumnInfo(name: "payload", dataType: "TEXT"),
        ]
        for try await _ in source.streamRows(for: wholeUsers) {}
        #expect(recorder.sentStatements.first?.hasPrefix("SELECT * FROM ") == true)
    }

    @Test("A MySQL table whose columns cannot be read fails its export instead of losing a column")
    func failedColumnReadFailsTheExport() async {
        let recorder = recorderWithInvisibleKey()
        recorder.failsColumnReads = true
        let stream = adapter(for: .mysql, over: recorder).streamRows(for: wholeUsers)
        await #expect(throws: (any Error).self) {
            for try await _ in stream {}
        }
        #expect(recorder.sentStatements.isEmpty)
    }

    @Test("An export on any other engine reads no columns for its rows")
    func otherEnginesReadNoColumns() async throws {
        let recorder = recorderWithInvisibleKey()
        for try await _ in adapter(for: .postgresql, over: recorder).streamRows(for: wholeUsers) {}
        #expect(recorder.columnReads == 0)
        #expect(recorder.sentStatements.first?.hasPrefix("SELECT * FROM ") == true)
    }
}
