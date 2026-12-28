//
//  TableTransferKeyOrderTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

private struct KeyRefusal: LocalizedError {
    var errorDescription: String? { "Cannot add or update a child row" }
}

// Logs what reaches the destination by table, and holds the keys the transfer orders by.
private final class KeyedDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var log: [String] = []
    private var isInTransaction: Bool
    private var brokenRowCounts: [Int]
    private let keys: [String: [String]]
    private let relaxes: Bool
    private let refusesInsertsInto: String?
    private let hasNullableKeys: Bool
    private let unreadableKeysOf: String?

    init(
        keys: [String: [String]] = [:],
        hasNullableKeys: Bool = false,
        unreadableKeysOf: String? = nil,
        relaxes: Bool = false,
        // What each count of a key's broken rows answers, in turn. The last one repeats.
        brokenRowCounts: [Int] = [0],
        refusesInsertsInto: String? = nil,
        inUserTransaction: Bool = false,
        supportsTransactions: Bool = true
    ) {
        self.supportsTransactions = supportsTransactions
        self.keys = keys
        self.hasNullableKeys = hasNullableKeys
        self.unreadableKeysOf = unreadableKeysOf
        self.relaxes = relaxes
        self.brokenRowCounts = brokenRowCounts
        self.refusesInsertsInto = refusesInsertsInto
        isInTransaction = inUserTransaction
    }

    var events: [String] { lock.withLock { log } }
    let supportsTransactions: Bool

    private func record(_ event: String, isInTransaction isOpen: Bool? = nil) {
        lock.withLock {
            log.append(event)
            if let isOpen { isInTransaction = isOpen }
        }
    }

    func quoteIdentifier(_ name: String) -> String { "`\(name)`" }

    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] {
        if table == unreadableKeysOf { throw DatabaseError.queryFailed("no access") }
        return (keys[table] ?? []).map {
            PluginForeignKeyInfo(
                name: "fk_\(table)_\($0)", column: "\($0)_id", referencedTable: $0, referencedColumn: "id",
                referencedDatabase: nil, referencedSchema: "shop"
            )
        }
    }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        [PluginColumnInfo(name: "id", dataType: "int", isNullable: false, isPrimaryKey: true)]
            + (keys[table] ?? []).map { PluginColumnInfo(name: "\($0)_id", dataType: "int", isNullable: hasNullableKeys) }
    }

    func fetchAllForeignKeys(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        var found: [String: [PluginForeignKeyInfo]] = [:]
        for table in keys.keys { found[table] = try await fetchForeignKeys(table: table, schema: schema) }
        return found
    }

    func sessionTransactionState() async -> PluginSessionTransactionState {
        lock.withLock { isInTransaction } ? .inTransaction : .idle
    }

    func beginTransaction() async throws { record("begin", isInTransaction: true) }
    func commitTransaction() async throws { record("commit", isInTransaction: false) }
    func rollbackTransaction() async throws { record("rollback", isInTransaction: false) }

    func openSessionScope(for purpose: PluginSessionPurpose) async throws -> PluginSessionScope? {
        guard purpose == .relaxedForeignKeys, relaxes else { return nil }
        record("relax")
        return PluginSessionScope(purpose: purpose, saved: [], applied: [])
    }

    func closeSessionScope(_ scope: PluginSessionScope) async throws { record("check again") }

    func defaultExportQuery(table: String, schema: String?) -> String? { "SELECT * FROM \(table)" }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        AsyncThrowingStream { continuation in
            continuation.yield(.header(PluginStreamHeader(columns: ["id"], columnTypeNames: ["INT"])))
            continuation.yield(.rows([[.text("1")]]))
            continuation.finish()
        }
    }

    func execute(query: String) async throws -> PluginQueryResult {
        guard !query.hasPrefix("SELECT @@") else { return .empty }
        guard query.hasPrefix("SELECT COUNT(*)") else {
            record(Self.event(of: query))
            return .empty
        }
        let broken = lock.withLock { brokenRowCounts.count > 1 ? brokenRowCounts.removeFirst() : brokenRowCounts[0] }
        record("count")
        return PluginQueryResult(
            columns: ["n"], columnTypeNames: ["BIGINT"], rows: [[.text(String(broken))]], rowsAffected: 0, executionTime: 0
        )
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        record(Self.event(of: query))
        if let refusesInsertsInto, query.contains("`\(refusesInsertsInto)`") { throw KeyRefusal() }
        return .empty
    }

    // "INSERT INTO `Album` …" reads as "insert Album".
    private static func event(of query: String) -> String {
        let verb = query.prefix { $0 != " " }.lowercased()
        let quoted = query.split(separator: "`", omittingEmptySubsequences: false)
        return quoted.count > 1 ? "\(verb) \(quoted[1])" : query
    }
}

@MainActor
struct TableTransferKeyOrderTests {
    private func transfer(
        _ tables: [String],
        into destination: KeyedDriver,
        deleteExistingRows: Bool = false,
        wrapInTransaction: Bool = true
    ) async throws -> TableTransferService {
        func adapter(_ driver: KeyedDriver) -> PluginDriverAdapter {
            PluginDriverAdapter(connection: DatabaseConnection(name: "Test", type: .mysql), pluginDriver: driver)
        }
        let service = TableTransferService()
        try await service.transfer(
            request: TableTransferService.Request(
                objects: tables.map { ExportObjectItem(name: $0, kind: .table, isSelected: true) },
                sourceType: .mysql,
                destinationType: .mysql,
                sourceColumns: Dictionary(uniqueKeysWithValues: tables.map { (CatalogName($0), ["id"]) }),
                deleteExistingRows: deleteExistingRows,
                wrapInTransaction: wrapInTransaction
            ),
            sourceDriver: adapter(KeyedDriver()),
            destinationDriver: adapter(destination),
            destinationDatabase: "shop"
        )
        return service
    }

    @Test("A parent listed after its child is written first, each table in its own transaction")
    func parentsAreWrittenFirst() async throws {
        let destination = KeyedDriver(keys: ["Album": ["Artist"]])
        let service = try await transfer(["Album", "Artist"], into: destination)

        #expect(destination.events == ["begin", "insert Artist", "commit", "begin", "insert Album", "commit"])
        #expect(service.state.transferredRows == 2)
        #expect(service.state.linkedTables == .none)
    }

    @Test("Children are emptied before their parents, in the transaction that fills them again")
    func childrenAreEmptiedFirst() async throws {
        let destination = KeyedDriver(keys: ["Album": ["Artist"]])
        _ = try await transfer(["Album", "Artist", "Genre"], into: destination, deleteExistingRows: true)

        #expect(destination.events == [
            "begin", "delete Album", "delete Artist", "insert Artist", "insert Album", "commit",
            "begin", "delete Genre", "insert Genre", "commit",
        ])
    }

    @Test("Without transactions, children are still emptied before their parents")
    func childrenAreEmptiedFirstWithoutTransactions() async throws {
        let destination = KeyedDriver(keys: ["Album": ["Artist"]])
        _ = try await transfer(
            ["Album", "Artist"], into: destination, deleteExistingRows: true, wrapInTransaction: false)

        #expect(destination.events == ["delete Album", "delete Artist", "insert Artist", "insert Album"])
    }

    @Test("The Stop question knows whether a rollback brings the emptied linked tables back")
    func linkedTablesFollowTheTransaction() async throws {
        let keys = ["Album": ["Artist"]]
        func linkedTables(_ destination: KeyedDriver, wrap: Bool = true) async throws -> TransferLinkedTables {
            try await transfer(
                ["Album", "Artist"], into: destination, deleteExistingRows: true, wrapInTransaction: wrap
            ).state.linkedTables
        }

        #expect(try await linkedTables(KeyedDriver(keys: keys)) == .takenBackTogether)
        #expect(try await linkedTables(KeyedDriver(keys: keys), wrap: false) == .emptiedFirst)
        #expect(try await linkedTables(KeyedDriver(keys: keys, supportsTransactions: false)) == .emptiedFirst)
        #expect(try await linkedTables(KeyedDriver(keys: keys, inUserTransaction: true)) == .emptiedFirst)
    }

    @Test("A linked table that fails takes back the tables emptied with it")
    func failureTakesBackLinkedTables() async throws {
        let destination = KeyedDriver(keys: ["Album": ["Artist"]], refusesInsertsInto: "Album")
        await #expect(throws: TableTransferError.self) {
            try await transfer(["Album", "Artist"], into: destination, deleteExistingRows: true)
        }

        #expect(destination.events.last == "rollback")
        #expect(!destination.events.contains("commit"))
    }

    @Test("Tables that point at each other are written with the checks off, and counted before the commit")
    func circleIsRelaxedAndCounted() async throws {
        let destination = KeyedDriver(keys: ["labels": ["staff"], "staff": ["labels"]], relaxes: true)
        _ = try await transfer(["labels", "staff"], into: destination)

        #expect(destination.events == [
            "begin", "relax", "count", "count", "insert labels", "insert staff",
            "count", "count", "check again", "commit",
        ])
    }

    @Test("A table whose keys cannot be read keeps the checks on for the tables written with it")
    func unreadableKeysKeepTheChecks() async throws {
        let destination = KeyedDriver(
            keys: ["Employee": ["Employee", "Department"]], unreadableKeysOf: "Department", relaxes: true)
        _ = try await transfer(["Employee", "Department"], into: destination, deleteExistingRows: true)

        #expect(!destination.events.contains("relax"))
        #expect(destination.events.last == "commit")
    }

    @Test("A table that points at itself is emptied key first, in the transaction that fills it again")
    func selfReferenceIsClearedFirst() async throws {
        let destination = KeyedDriver(keys: ["Employee": ["Employee"]], hasNullableKeys: true, relaxes: true)
        _ = try await transfer(["Employee"], into: destination, deleteExistingRows: true)

        #expect(destination.events == [
            "begin", "update Employee", "delete Employee", "relax", "count", "insert Employee", "count", "check again", "commit",
        ])
    }

    @Test("Tables that point at each other are emptied after one key between them is cleared")
    func circleIsClearedFirst() async throws {
        let destination = KeyedDriver(keys: ["labels": ["staff"], "staff": ["labels"]], hasNullableKeys: true)
        _ = try await transfer(["labels", "staff"], into: destination, deleteExistingRows: true)

        #expect(destination.events == [
            "begin", "update labels", "delete staff", "delete labels", "insert labels", "insert staff", "commit",
        ])
    }

    @Test("No key is cleared where nothing could put it back", arguments: [true, false])
    func nothingIsClearedWithoutARollback(joinsUserTransaction: Bool) async throws {
        let destination = KeyedDriver(
            keys: ["Employee": ["Employee"]], hasNullableKeys: true, inUserTransaction: joinsUserTransaction)
        _ = try await transfer(
            ["Employee"], into: destination, deleteExistingRows: true, wrapInTransaction: joinsUserTransaction)

        #expect(destination.events == ["delete Employee", "insert Employee"])
    }

    @Test("Rows a key would have refused are taken back")
    func brokenRowsAreTakenBack() async throws {
        let destination = KeyedDriver(keys: ["Employee": ["Employee"]], relaxes: true, brokenRowCounts: [0, 3])
        do {
            _ = try await transfer(["Employee"], into: destination)
            Issue.record("Rows that break a key were kept")
        } catch TableTransferError.transferFailed(let message) {
            #expect(message == "Rows in Employee break the foreign key fk_Employee_Employee.")
        }

        #expect(destination.events.suffix(2) == ["check again", "rollback"])
    }

    @Test("Rows that already break a key keep the destination's checks on")
    func rowsBrokenBeforeKeepTheChecks() async throws {
        let destination = KeyedDriver(keys: ["Employee": ["Employee"]], relaxes: true, brokenRowCounts: [1])
        _ = try await transfer(["Employee"], into: destination)

        #expect(destination.events == ["begin", "relax", "count", "check again", "insert Employee", "commit"])
    }

    @Test("The checks stay on where nothing could take the rows back", arguments: [true, false])
    func checksStayOnWithoutARollback(joinsUserTransaction: Bool) async throws {
        let destination = KeyedDriver(
            keys: ["Employee": ["Employee"]], relaxes: true, inUserTransaction: joinsUserTransaction)
        _ = try await transfer(["Employee"], into: destination, wrapInTransaction: joinsUserTransaction)

        #expect(destination.events == ["insert Employee"])
    }
}
