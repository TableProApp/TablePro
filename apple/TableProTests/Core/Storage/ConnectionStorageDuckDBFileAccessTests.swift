//
//  ConnectionStorageDuckDBFileAccessTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProConnectionLibrary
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

    @Test("A DuckDB connection or a ledger saved without the setting bound to its file loads with it off")
    func unsetIsOff() throws {
        let sales = DatabaseConnection(
            name: "Sales", type: .duckdb, additionalFields: ["duckdbFilePath": "/data/sales.duckdb"]
        )
        let books = DatabaseConnection(
            name: "Books", database: "/books/a.beancount", type: .beancount,
            additionalFields: ["beancountRunLedgerPlugins": "true"]
        )
        let earlier = try storage()
        earlier.addConnection(sales)
        earlier.addConnection(books)

        let loaded = try storage().loadConnections()
        let duckDB = try #require(loaded.first { $0.id == sales.id })
        let ledger = try #require(loaded.first { $0.id == books.id })

        #expect(!FileBoundGrant.duckDBFileAccess.isGranted(in: duckDB.additionalFields, for: "/data/sales.duckdb"))
        #expect(!FileBoundGrant.beancountLedgerPlugins.isGranted(in: ledger.additionalFields, for: "/books/a.beancount"))
    }
}
