//
//  ConnectionStorageDuckDBFileAccessTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing
import TableProSyncTransport

@MainActor
struct ConnectionStorageDuckDBFileAccessTests {
    private let pool = EphemeralDefaultsPool()
    private let fileURL: URL

    init() {
        fileURL = FileManager.default.temporaryDirectory
            .appendingPathComponent("tablepro-tests")
            .appendingPathComponent("connections_\(UUID().uuidString)", isDirectory: true)
            .appendingPathComponent("connections.json")
        try? FileManager.default.createDirectory(at: fileURL.deletingLastPathComponent(), withIntermediateDirectories: true)
    }

    private func storage() throws -> ConnectionStorage {
        ConnectionStorage(fileURL: fileURL, userDefaults: try pool.make().defaults, syncJournal: SyncJournalRecorder().journal)
    }

    @Test("A DuckDB connection saved before the setting keeps file access, and one added after starts without")
    func savedConnectionsKeepFileAccessOnce() throws {
        let saved = DatabaseConnection(name: "Sales", type: .duckdb)
        let earlier = try storage()
        earlier.addConnection(saved)

        let upgraded = try storage()
        let kept = upgraded.loadConnections().first { $0.id == saved.id }
        let added = DatabaseConnection(name: "Downloaded", type: .duckdb)
        upgraded.addConnection(added)
        let fresh = upgraded.loadConnections().first { $0.id == added.id }

        #expect(kept?.additionalFields["duckdbAllowFileAccess"] == "true")
        #expect(fresh?.additionalFields["duckdbAllowFileAccess"] == nil)
    }

    @Test("A connection that already says what it allows is left as it is")
    func choiceIsKept() {
        var connection = DatabaseConnection(name: "Sales", type: .duckdb)
        connection.additionalFields["duckdbAllowFileAccess"] = "false"

        #expect(ConnectionStorage.keepingDuckDBFileAccess(connection) == connection)
        #expect(ConnectionStorage.keepingDuckDBFileAccess(DatabaseConnection(name: "Pg", type: .postgresql)).additionalFields.isEmpty)
    }
}
