import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class RowScopeRecordingDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var statements: [String] = []
    var excludesDescendants = false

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
}
