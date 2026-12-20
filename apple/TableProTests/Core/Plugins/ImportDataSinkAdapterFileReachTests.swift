//
//  ImportDataSinkAdapterFileReachTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class ContextRecordingDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var recorded: [PluginStatementContext] = []
    private let batches: Bool

    init(batches: Bool = false) {
        self.batches = batches
    }

    var contexts: [PluginStatementContext] {
        lock.withLock { recorded }
    }

    var capabilities: PluginCapabilities { batches ? [.statementBatches] : [] }

    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        lock.withLock { recorded.append(context) }
        return .empty
    }

    func executeStatements(_ statements: [PluginBatchStatement]) async throws -> [PluginBatchStatementOutcome]? {
        guard batches else { return nil }
        lock.withLock { recorded += statements.map(\.context) }
        return statements.map { _ in .succeeded(rowsAffected: 0, executionTime: 0) }
    }
}

struct ImportDataSinkAdapterFileReachTests {
    // SQLite refuses ATTACH and VACUUM INTO, and DuckDB turns its external access off, only for a statement whose
    // context does not allow server code.
    @Test("A statement from an imported file reaches the driver without leave to open other files")
    func importedStatementMayNotOpenOtherFiles() async throws {
        let driver = ContextRecordingDriver()
        let adapter = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .sqlite), pluginDriver: driver)
        let sink = ImportDataSinkAdapter(driver: adapter, databaseType: .sqlite)

        try await sink.execute(statement: "ATTACH DATABASE '/Users/Shared/other-app.sqlite' AS other_app", line: 5)

        #expect(driver.contexts.map(\.allowsServerCode) == [false])
    }

    @Test("Statements an import sends in one batch carry the same restriction")
    func batchedStatementsMayNotOpenOtherFiles() async throws {
        let driver = ContextRecordingDriver(batches: true)
        let adapter = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .duckdb), pluginDriver: driver)
        let sink = ImportDataSinkAdapter(driver: adapter, databaseType: .duckdb)
        let statements = [
            PluginImportStatement(text: "CREATE TABLE t (a INTEGER)", line: 1),
            PluginImportStatement(text: "COPY (SELECT 1) TO '/tmp/x.csv'", line: 2),
        ]

        try await sink.execute(statements: statements, readAhead: false)

        #expect(driver.contexts.map(\.allowsServerCode) == [false, false])
    }
}
