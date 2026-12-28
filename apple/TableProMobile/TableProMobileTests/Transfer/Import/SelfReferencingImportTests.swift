import Foundation
import TableProDatabase
import TableProModels
import TableProMySQLCore
import TableProPluginKit
import Testing

@testable import TableProMobile

private struct RefusedDelete: Error {}

// Holds a table whose rows point at one another, and logs what the import does to it.
private final class SelfReferencingDriver: DatabaseDriver, SelfReferenceReplacing, MobileTransferEngine, @unchecked Sendable {
    private let lock = NSLock()
    private var log: [String] = []
    private var isInTransaction: Bool
    private var brokenRowCounts: [Int]
    private let refusesDelete: Bool
    private var clearedHook: (@Sendable () -> Void)?

    // `brokenRowCounts` is what each count answers, in turn. The last one repeats.
    init(brokenRowCounts: [Int] = [0], refusesDelete: Bool = false, inUserTransaction: Bool = false) {
        self.brokenRowCounts = brokenRowCounts
        self.refusesDelete = refusesDelete
        isInTransaction = inUserTransaction
    }

    var events: [String] { lock.withLock { log } }

    func whenCleared(_ hook: @escaping @Sendable () -> Void) {
        lock.withLock { clearedHook = hook }
    }

    private func record(_ event: String, isInTransaction isOpen: Bool? = nil) {
        lock.withLock {
            log.append(event)
            if let isOpen { isInTransaction = isOpen }
        }
    }

    private static func result(_ rows: [[String?]] = []) -> QueryResult {
        QueryResult(columns: [], rows: rows, rowsAffected: 0, executionTime: 0)
    }

    func execute(query: String) async throws -> QueryResult {
        if query.hasPrefix("SELECT COUNT(*)") {
            record("count")
            let broken = lock.withLock { brokenRowCounts.count > 1 ? brokenRowCounts.removeFirst() : brokenRowCounts[0] }
            return Self.result([[String(broken)]])
        }
        record(query)
        if query.hasPrefix("UPDATE"), let hook = lock.withLock({ clearedHook }) { hook() }
        if refusesDelete, query.hasPrefix("DELETE") { throw RefusedDelete() }
        return Self.result()
    }

    func executeParameterized(query: String, parameters: [PluginCellValue], typeNames: [String?]?) async throws
        -> QueryResult {
        record("insert")
        return Self.result()
    }

    func selfReference(of table: String, database: String?) async throws -> SelfReferencingTable? {
        SelfReferencingTable(
            clearableColumns: ["boss_id"],
            keyChecks: [SelfReferencingTable.KeyCheck(constraint: "fk_boss", sql: "SELECT COUNT(*) FROM staff")]
        )
    }

    func relaxForeignKeys() async throws -> PluginSessionScope? {
        record("relax")
        return PluginSessionScope(purpose: .relaxedForeignKeys, saved: [], applied: [])
    }

    func restoreForeignKeys(_ scope: PluginSessionScope) async throws { record("check again") }

    func makeExportCatalog(context: MobileTransferContext) async throws -> any MobileExportCatalog {
        throw MobileTransferRefusal(reason: "not in these tests")
    }

    func makeWriteDialect(context: MobileTransferContext) async throws -> any MobileWriteDialect { Self.dialect }

    static let dialect = MySQLWriteDialect(
        databaseTypeId: "MySQL", isMariaDB: false, spelling: MySQLLiteralSpelling(noBackslashEscapes: false), database: "shop"
    )

    func connect() async throws {}
    func disconnect() async throws {}
    func ping() async throws -> Bool { true }
    func cancelCurrentQuery() async throws {}
    func fetchTables(schema: String?) async throws -> [TableInfo] { [] }
    func fetchColumns(table: String, schema: String?) async throws -> [ColumnInfo] {
        [
            ColumnInfo(name: "id", typeName: "int", isPrimaryKey: true, isNullable: false, ordinalPosition: 1),
            ColumnInfo(name: "boss_id", typeName: "int", ordinalPosition: 2)
        ]
    }
    func fetchIndexes(table: String, schema: String?) async throws -> [IndexInfo] { [] }
    func fetchForeignKeys(table: String, schema: String?) async throws -> [ForeignKeyInfo] { [] }
    func fetchDatabases() async throws -> [String] { [] }
    func switchDatabase(to name: String) async throws {}
    var supportsSchemas: Bool { false }
    func switchSchema(to name: String) async throws {}
    func fetchSchemas() async throws -> [String] { [] }
    var currentSchema: String? { nil }
    var supportsTransactions: Bool { true }
    func beginTransaction() async throws { record("begin", isInTransaction: true) }
    func commitTransaction() async throws { record("commit", isInTransaction: false) }
    func rollbackTransaction() async throws { record("rollback", isInTransaction: false) }
    func sessionTransactionState() async -> DriverTransactionState {
        lock.withLock { isInTransaction } ? .explicitTransaction : .idle
    }
    var serverVersion: String? { nil }
}

// Replaces the table with one row, then runs `afterRow` before it asks for more.
private final class OneRowImport: ImportFormatPlugin, @unchecked Sendable {
    static let pluginName = "One Row"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "One row"
    static let formatId = "one-row"
    static let formatDisplayName = "One Row"
    static let acceptedFileExtensions = ["one"]
    static let iconName = "tablecells"
    static let requiresTargetTable = true

    private let lock = NSLock()
    private var afterRow: (@Sendable () -> Void)?

    required init() {}

    func onceWritten(_ hook: @escaping @Sendable () -> Void) {
        lock.withLock { afterRow = hook }
    }

    var rowImportConfiguration: RowImportRunner.Configuration? {
        RowImportRunner.Configuration(errorHandling: .stopAndRollback, wrapInTransaction: true, deleteExistingRows: true)
    }

    func performImport(
        source: any PluginImportSource, sink: any PluginImportDataSink, progress: PluginImportProgress
    ) async throws -> PluginImportResult {
        guard let rowImportConfiguration else { throw PluginImportError.cancelled }
        var batches: [[RowImportRunner.Entry]] = [[(line: 1, row: SelfReferencingImportTests.row)]]
        let outcome = try await RowImportRunner.run(
            configuration: rowImportConfiguration, sink: sink, progress: progress
        ) {
            guard batches.isEmpty else { return batches.removeFirst() }
            let hook = self.lock.withLock { () -> (@Sendable () -> Void)? in
                defer { self.afterRow = nil }
                return self.afterRow
            }
            guard let hook else { return nil }
            hook()
            return []
        }
        return PluginImportResult(executedStatements: outcome.inserted, executionTime: 0)
    }
}

struct SelfReferencingImportTests {
    static let row: [String: PluginCellValue] = ["id": .text("1"), "boss_id": .text("2")]

    private static let clear = "UPDATE `shop`.`staff` SET `boss_id` = NULL WHERE `boss_id` IS NOT NULL"
    private static let delete = "DELETE FROM `shop`.`staff`"

    private func sink(on driver: SelfReferencingDriver, rollsBackOnFailure: Bool = true) -> MobileImportDataSink {
        MobileImportDataSink(
            driver: driver,
            databaseType: .mysql,
            rowTarget: MobileImportDataSink.RowTarget(
                table: "staff",
                schema: nil,
                columnMapping: ["id": "id", "boss_id": "boss_id"],
                sourceFields: ["id", "boss_id"],
                rowWriting: .insert,
                binaryText: nil,
                database: "shop"
            ),
            dialect: SelfReferencingDriver.dialect,
            rollsBackOnFailure: rollsBackOnFailure
        )
    }

    @Test("The key is cleared before the delete, and the rows are counted before the commit")
    func replacesTheRows() async throws {
        let driver = SelfReferencingDriver()
        let sink = sink(on: driver)

        try await sink.beginTransaction()
        try await sink.deleteAllRowsFromTargetTable()
        try await sink.insertRows([Self.row])
        try await sink.commitTransaction()
        await sink.finish(commit: true)

        #expect(driver.events == [
            "begin", Self.clear, Self.delete, "count", "relax", "insert", "count", "check again", "commit"
        ])
        #expect(await sink.transactionEnding() == .committed)
    }

    @Test("A row that points at nothing takes every row back, and the checks go back on")
    func brokenRowRollsBack() async throws {
        let driver = SelfReferencingDriver(brokenRowCounts: [0, 1])
        let sink = sink(on: driver)

        try await sink.beginTransaction()
        try await sink.deleteAllRowsFromTargetTable()
        try await sink.insertRows([Self.row])
        await #expect(throws: BrokenForeignKeyError(table: "staff", constraint: "fk_boss")) {
            try await sink.commitTransaction()
        }
        await sink.finish(commit: false)

        #expect(driver.events.suffix(3) == ["count", "rollback", "check again"])
        #expect(await sink.transactionEnding() == .rolledBack)
    }

    @Test("An import that keeps what it wrote before a failure fills the table with the checks on")
    func stopAndCommitKeepsTheChecks() async throws {
        let driver = SelfReferencingDriver()
        let sink = sink(on: driver, rollsBackOnFailure: false)

        try await sink.beginTransaction()
        try await sink.deleteAllRowsFromTargetTable()
        try await sink.insertRows([Self.row])
        try await sink.commitTransaction()

        #expect(driver.events == ["begin", Self.clear, Self.delete, "insert", "commit"])
    }

    @Test("No key is cleared outside a transaction the import can roll back", arguments: [true, false])
    func clearsNothingItCannotTakeBack(inUserTransaction: Bool) async throws {
        let driver = SelfReferencingDriver(inUserTransaction: inUserTransaction)
        let sink = sink(on: driver)

        if inUserTransaction { try await sink.beginTransaction() }
        try await sink.deleteAllRowsFromTargetTable()

        #expect(driver.events == [Self.delete])
    }

    @Test("A refused delete never commits the cleared key, even when the import keeps what ran")
    func refusedDeleteRollsBack() async throws {
        let driver = SelfReferencingDriver(refusesDelete: true)
        let sink = sink(on: driver, rollsBackOnFailure: false)

        try await sink.beginTransaction()
        await #expect(throws: RefusedDelete.self) { try await sink.deleteAllRowsFromTargetTable() }
        try await sink.commitTransaction()

        #expect(driver.events == ["begin", Self.clear, Self.delete, "rollback"])
    }

    @Test("Stopping between the clear and the delete puts the keys back, even when asked to keep the rows")
    func stopAfterTheClearRollsBack() async throws {
        let driver = SelfReferencingDriver()
        let sink = sink(on: driver)
        driver.whenCleared { [weak sink] in sink?.stop(.commit) }

        try await sink.beginTransaction()
        await #expect(throws: PluginImportCancellationError.self) { try await sink.deleteAllRowsFromTargetTable() }
        await sink.finish(commit: true)

        #expect(driver.events == ["begin", Self.clear, "rollback"])
    }

    @Test("Stopping to keep the rows says why they were not kept when one points at a row not yet written")
    func stopThatCannotKeepTheRowsSaysWhy() async throws {
        let driver = SelfReferencingDriver(brokenRowCounts: [0, 1])
        let folder = try TransferTestFolders.make("self-reference")
        let url = folder.appendingPathComponent("staff.one")
        try Data("1".utf8).write(to: url)
        let plugin = OneRowImport()
        let run = ImportRun(
            request: ImportRequest(
                formatId: "csv",
                file: StagedImportFile(url: url, folder: folder, originalName: "staff.one"),
                connectionId: UUID(),
                connectionName: "Local",
                databaseType: .mysql,
                database: "shop",
                safeModeLevel: .off,
                target: RowImportTarget(
                    table: "staff", schema: nil, columnMapping: ["id": "id", "boss_id": "boss_id"],
                    sourceFields: ["id", "boss_id"]
                )
            ),
            plugin: plugin,
            host: await FakeSessionHost(driver: driver)
        )
        plugin.onceWritten { [weak run] in run?.stop(.commit) }

        let outcome = try await run.run { _ in }

        #expect(outcome.ending == .failed(BrokenForeignKeyError(table: "staff", constraint: "fk_boss").localizedDescription))
        #expect(outcome.transaction == .rolledBack)
        #expect(driver.events.contains("relax"))
        #expect(!driver.events.contains("commit"))
        #expect(driver.events.last == "check again")
    }
}
