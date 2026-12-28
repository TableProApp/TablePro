//
//  LinkedTableImportTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import Testing

private struct Refusal: LocalizedError {
    let errorDescription: String?
}

// Logs what reaches the server as "delete Album", and answers the counts and catalog reads an import checks first.
private final class LinkedDriver: PluginDriverStub, @unchecked Sendable {
    struct Key {
        let child: String
        let parent: String
        var column = "id"
        var onDelete = "NO ACTION"
        var database = "shop"
        var referencedColumn = "id"
    }

    let insertHold = AsyncGate()
    var holdsInsertInto: String?
    var keys: [Key] = []
    var databases = ["shop"]
    var refusesRestore = false
    // A table absent here holds no row.
    var rowCounts: [String: Int] = [:]
    // What each count of a key's broken rows answers, in turn. The last one repeats.
    var brokenRowCounts = [0]
    var nullableColumns: Set<String> = []
    var partitions: [String: [String]] = [:]
    var enforcesKeys = true
    var relaxes = true
    var refusesDeleteOf: String?
    var refusesKeyReads = false
    var booleanColumns: Set<String> = []
    var endsTransactionOnKeyRead = false
    var endsTransactionOnMetadataRead = false
    var endsTransactionOnColumnRead = false
    var supportsTransactions = true
    private let lock = NSLock()
    private var log: [String] = []
    private var state = PluginSessionTransactionState.idle

    init(inUserTransaction: Bool = false) {
        if inUserTransaction { state = .inTransaction }
    }

    var events: [String] { lock.withLock { log } }
    var writes: [String] { events.filter { $0.hasPrefix("delete") || $0.hasPrefix("insert") || $0.hasPrefix("update") } }

    private func record(_ event: String, state newState: PluginSessionTransactionState? = nil) {
        lock.withLock {
            log.append(event)
            if let newState { state = newState }
        }
    }

    func quoteIdentifier(_ name: String) -> String { "`\(name)`" }

    func execute(query: String) async throws -> PluginQueryResult {
        if query.hasPrefix("SELECT @@") || query.hasPrefix("PRAGMA") { return Self.answer(enforcesKeys ? 1 : 0) }
        let quoted = query.split(separator: "`", omittingEmptySubsequences: false).map(String.init)
        let table = quoted.count > 4 && quoted[2] == "." ? "\(quoted[1]).\(quoted[3])" : quoted[safe: 1] ?? ""
        guard query.hasPrefix("SELECT COUNT(*)") else {
            let verb = query.prefix { $0 != " " }.lowercased()
            record("\(verb) \(table)")
            if verb == "delete", table == refusesDeleteOf { throw Refusal(errorDescription: "Cannot delete a parent row") }
            if verb == "insert", table == holdsInsertInto { await insertHold.wait() }
            return .empty
        }
        guard query.contains("NOT EXISTS") else {
            record("count \(table)")
            return Self.answer(rowCounts[table] ?? 0)
        }
        record("check \(table)")
        return Self.answer(lock.withLock { brokenRowCounts.count > 1 ? brokenRowCounts.removeFirst() : brokenRowCounts[0] })
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        try await execute(query: query)
    }

    private static func answer(_ value: Int) -> PluginQueryResult {
        PluginQueryResult(
            columns: ["n"], columnTypeNames: ["BIGINT"], rows: [[.text(String(value))]], rowsAffected: 0, executionTime: 0
        )
    }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        if endsTransactionOnColumnRead { lock.withLock { state = .idle } }
        let names = Set(["id"] + keys.filter { $0.child == table }.map(\.column)).sorted()
        return names.map {
            PluginColumnInfo(
                name: $0, dataType: booleanColumns.contains("\(table).\($0)") ? "BOOLEAN" : "INT",
                isNullable: nullableColumns.contains("\(table).\($0)")
            )
        }
    }

    private func info(_ key: Key) -> PluginForeignKeyInfo {
        PluginForeignKeyInfo(
            name: "fk_\(key.child)_\(key.parent)", column: key.column, referencedTable: key.parent,
            referencedColumn: key.referencedColumn, referencedDatabase: nil, referencedSchema: "shop", onDelete: key.onDelete
        )
    }

    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] {
        if refusesKeyReads { throw Refusal(errorDescription: "No access to the catalog") }
        return keys.filter { $0.child == table && $0.database == "shop" }.map(info)
    }

    func fetchAllForeignKeys(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        if endsTransactionOnKeyRead {
            lock.withLock { state = .idle }
            throw Refusal(errorDescription: "Deadlock found")
        }
        if refusesKeyReads { throw Refusal(errorDescription: "No access to the catalog") }
        return Dictionary(grouping: keys.filter { $0.database == schema ?? "shop" }, by: \.child).mapValues { $0.map(info) }
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        if endsTransactionOnMetadataRead { lock.withLock { state = .idle } }
        return PluginTableMetadata(tableName: table, engine: "InnoDB")
    }

    func fetchPartitions(table: String, schema: String?) async throws -> [PluginTableInfo] {
        (partitions[table] ?? []).map { PluginTableInfo(name: $0) }
    }

    func fetchDatabases() async throws -> [String] { databases }
    func switchDatabase(to database: String) async throws {}
    func sessionTransactionState() async -> PluginSessionTransactionState { lock.withLock { state } }
    func beginTransaction() async throws { record("begin", state: .inTransaction) }
    func commitTransaction() async throws { record("commit", state: .idle) }
    func rollbackTransaction() async throws { record("rollback", state: .idle) }

    func openSessionScope(for purpose: PluginSessionPurpose) async throws -> PluginSessionScope? {
        guard purpose == .relaxedForeignKeys, relaxes else { return nil }
        record("checks off")
        return PluginSessionScope(purpose: purpose, saved: [], applied: [])
    }

    func closeSessionScope(_ scope: PluginSessionScope) async throws {
        record("checks on")
        if refusesRestore { throw Refusal(errorDescription: "Lost connection") }
    }
}

// Every line of the file is one row, "1" or "id=1,boss=2". "unparsable" is a file whose rows the format skips, one by one.
private final class LinesPlugin: ImportFormatPlugin {
    static let pluginName = "Linked Lines"
    static let pluginVersion = "1.0"
    static let pluginDescription = "One row per line"
    static let formatId = "tablepro-tests-linked-lines"
    static let formatDisplayName = "Lines"
    static let acceptedFileExtensions = ["lines"]
    static let iconName = "doc"
    static let requiresTargetTable = true

    private let configuration: RowImportRunner.Configuration
    private let onRead: @MainActor @Sendable () -> Void

    required init() {
        configuration = .init(errorHandling: .stopAndRollback, wrapInTransaction: true, deleteExistingRows: false)
        onRead = {}
    }

    init(_ configuration: RowImportRunner.Configuration, onRead: @escaping @MainActor @Sendable () -> Void) {
        self.configuration = configuration
        self.onRead = onRead
    }

    var rowImportConfiguration: RowImportRunner.Configuration? { configuration }

    func performImport(
        source: any PluginImportSource,
        sink: any PluginImportDataSink,
        progress: PluginImportProgress
    ) async throws -> PluginImportResult {
        let lines = try String(contentsOf: source.fileURL(), encoding: .utf8).split(separator: "\n").map(String.init)
        await onRead()
        guard lines != ["unparsable"] else {
            return PluginImportResult(
                executedStatements: 0, executionTime: 0, skippedStatements: 1,
                errors: [.init(statement: "row 1", line: 1, errorMessage: "Not a row")]
            )
        }
        var delivered = false
        let outcome = try await RowImportRunner.run(configuration: configuration, sink: sink, progress: progress) {
            guard !delivered else { return nil }
            delivered = true
            return lines.enumerated().map { index, line in (line: index + 1, row: Self.row(line)) }
        }
        return PluginImportResult(
            executedStatements: outcome.inserted, executionTime: 0, skippedStatements: outcome.skipped, errors: outcome.errors
        )
    }

    private static func row(_ line: String) -> [String: PluginCellValue] {
        var row: [String: PluginCellValue] = [:]
        for field in line.split(separator: ",") {
            let parts = field.split(separator: "=").map(String.init)
            if parts.count == 2 { row[parts[0]] = .text(parts[1]) } else { row["id"] = .text(String(field)) }
        }
        return row
    }
}

@MainActor
private final class LinkedFixture {
    let driver: LinkedDriver
    let service: ImportService
    private var connection: DatabaseConnection
    private let policy: RowImportBatchPolicy
    private let folder = FileManager.default.temporaryDirectory.appendingPathComponent("linked-import-\(UUID().uuidString)")
    private var formats: [String] = []
    private static let fields = ["id", "boss", "office", "manager", "band"]

    init(_ driver: LinkedDriver, policy: RowImportBatchPolicy, type: DatabaseType = .mysql,
         commitMode: ConnectionCommitMode = .automatic) throws {
        self.driver = driver
        self.policy = policy
        connection = TestFixtures.makeConnection(database: "shop", type: type)
        connection.commitMode = commitMode
        var session = ConnectionSession(
            connection: connection, driver: PluginDriverAdapter(connection: connection, pluginDriver: driver)
        )
        session.browseDatabase = "shop"
        session.status = .connected
        DatabaseManager.shared.injectSession(session, for: connection.id)
        service = ImportService(connection: connection, gate: AlwaysAllowGate())
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }

    private var scope: DatabaseScope { DatabaseScope(connectionId: connection.id, database: "shop", schema: nil) }

    private func item(
        _ table: String, contents: Data?, deletes: Bool, onRead: @escaping @MainActor @Sendable () -> Void
    ) throws -> RowImportRunItem {
        let format = "\(LinesPlugin.formatId)-\(UUID().uuidString)"
        formats.append(format)
        PluginManager.shared.importPlugins[format] = LinesPlugin(
            .init(
                errorHandling: policy.errorHandling, wrapInTransaction: policy.wrapInTransaction, deleteExistingRows: deletes
            ),
            onRead: onRead
        )
        let url = url(of: table)
        try (contents ?? Data("1".utf8)).write(to: url)
        return RowImportRunItem(
            url: url, sourceName: url.lastPathComponent, formatId: format, targetTable: table,
            columnMapping: Dictionary(uniqueKeysWithValues: Self.fields.map { ($0, $0) }), sourceFields: Set(Self.fields)
        )
    }

    private func url(of table: String) -> URL { folder.appendingPathComponent("\(table).lines") }

    func replaceFile(of table: String, with contents: String) {
        try? Data(contents.utf8).write(to: url(of: table))
    }

    func importFiles(
        _ tables: [String],
        keeping kept: Set<String> = [],
        contents: [String: Data] = [:],
        onRead: @escaping @MainActor @Sendable () -> Void = {}
    ) async throws -> RowImportBatchReport {
        try await service.importFiles(
            tables.map { try item($0, contents: contents[$0], deletes: !kept.contains($0), onRead: onRead) },
            scope: scope,
            policy: policy
        )
    }

    func importFile(into table: String) async throws {
        let item = try item(table, contents: nil, deletes: true, onRead: {})
        _ = try await service.importFile(
            from: item.url, formatId: item.formatId, encoding: .utf8, scope: scope, targetTable: table,
            columnMapping: item.columnMapping, sourceFields: item.sourceFields
        )
    }

    func cleanup() {
        DatabaseManager.shared.removeSession(for: connection.id)
        formats.forEach { PluginManager.shared.importPlugins[$0] = nil }
        try? FileManager.default.removeItem(at: folder)
    }
}

private let rollBack = RowImportBatchPolicy(errorHandling: .stopAndRollback, wrapInTransaction: true)
private let commitPart = RowImportBatchPolicy(errorHandling: .stopAndCommit, wrapInTransaction: true)
private let skip = RowImportBatchPolicy(errorHandling: .skipAndContinue, wrapInTransaction: true)

private func employees(inUserTransaction: Bool = false) -> LinkedDriver {
    let driver = LinkedDriver(inUserTransaction: inUserTransaction)
    driver.keys = [.init(child: "Employee", parent: "Employee", column: "boss")]
    driver.nullableColumns = ["Employee.boss"]
    return driver
}

private func albums() -> LinkedDriver {
    let driver = LinkedDriver()
    driver.keys = [.init(child: "Album", parent: "Artist")]
    return driver
}

private func offices() -> LinkedDriver {
    let driver = LinkedDriver()
    driver.keys = [
        .init(child: "Employee", parent: "Office", column: "office"),
        .init(child: "Office", parent: "Employee", column: "manager"),
    ]
    driver.nullableColumns = ["Office.manager"]
    return driver
}

// Tables no order fits, in the import's own transaction.
@MainActor
@Suite(.timeLimit(.minutes(1)))
struct CircularImportTests {
    enum CatalogRead: CaseIterable { case keys, metadata, columns }

    private static let employeeImport = [
        "begin", "update Employee", "delete Employee", "checks off", "check Employee", "insert Employee",
        "check Employee", "checks on", "commit",
    ]

    @Test("A table that points at itself is emptied key first and filled with the checks off", arguments: [true, false])
    func selfReferencingTable(asOneFile: Bool) async throws {
        let fixture = try LinkedFixture(employees(), policy: rollBack)
        defer { fixture.cleanup() }
        if asOneFile {
            try await fixture.importFile(into: "Employee")
        } else {
            _ = try await fixture.importFiles(["Employee"])
        }

        #expect(fixture.driver.events == Self.employeeImport)
    }

    @Test("Two tables in a circle lose the one key that can be NULL, and are counted before the commit")
    func circleOfTwo() async throws {
        let fixture = try LinkedFixture(offices(), policy: rollBack)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(["Employee", "Office"])

        #expect(report.transaction == .committed)
        #expect(fixture.driver.events == [
            "begin", "update Office", "delete Employee", "delete Office",
            "checks off", "check Employee", "check Office", "insert Employee", "insert Office",
            "check Employee", "check Office", "checks on", "commit",
        ])
    }

    @Test("Rows that break a key are rolled back, and the report names the key")
    func brokenRowsAreRolledBack() async throws {
        let driver = employees()
        driver.brokenRowCounts = [0, 3]
        let fixture = try LinkedFixture(driver, policy: rollBack)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(["Employee"])

        #expect(report.transaction == .rolledBack)
        let failure = report.failure as? BrokenForeignKeyError
        #expect(failure == BrokenForeignKeyError(table: "Employee", constraint: "fk_Employee_Employee"))
        #expect(driver.events.suffix(2) == ["rollback", "checks on"])
        #expect(!driver.events.contains("commit"))
    }

    @Test("One file whose rows break a key is rolled back too")
    func oneBrokenFileIsRolledBack() async throws {
        let driver = employees()
        driver.brokenRowCounts = [0, 3]
        let fixture = try LinkedFixture(driver, policy: rollBack)
        defer { fixture.cleanup() }

        await #expect(throws: BrokenForeignKeyError.self) { try await fixture.importFile(into: "Employee") }
        #expect(fixture.service.state.transactionOutcome == .rolledBack)
        #expect(!driver.events.contains("commit"))
    }

    @Test("A Stop answered with Commit counts the rows first", arguments: [0, 3])
    func stopThenCommitCountsFirst(broken: Int) async throws {
        let driver = employees()
        driver.brokenRowCounts = [0, broken]
        driver.holdsInsertInto = "Employee"
        let fixture = try LinkedFixture(driver, policy: rollBack)
        defer { fixture.cleanup() }
        let service = fixture.service

        let running = Task { try await fixture.importFiles(["Employee"]) }
        await driver.insertHold.arrived(1)
        service.requestStop()
        await driver.insertHold.open()
        try await waitUntil { service.stopQuestion != nil }
        let question = try #require(service.stopQuestion)
        #expect(question.ledger.canChooseCommit)
        service.answerStop(.commit, generation: question.generation)
        let report = try await running.value

        #expect(report.transaction == (broken == 0 ? .committed : .rolledBack))
        #expect(driver.events.contains("commit") == (broken == 0))
        #expect(driver.events.filter { $0 == "check Employee" }.count == 2)
    }

    @Test("Stop and Commit clears the key but keeps the checks on", arguments: [true, false])
    func stopAndCommitKeepsTheChecks(asOneFile: Bool) async throws {
        let fixture = try LinkedFixture(employees(), policy: commitPart)
        defer { fixture.cleanup() }
        if asOneFile {
            try await fixture.importFile(into: "Employee")
        } else {
            _ = try await fixture.importFiles(["Employee"])
        }

        #expect(fixture.driver.events == ["begin", "update Employee", "delete Employee", "insert Employee", "commit"])
    }

    @Test("Nothing is cleared in the user's own transaction")
    func userTransactionKeepsItsKeys() async throws {
        let fixture = try LinkedFixture(employees(inUserTransaction: true), policy: rollBack)
        defer { fixture.cleanup() }
        _ = try await fixture.importFiles(["Employee"])

        #expect(fixture.driver.events == ["delete Employee", "insert Employee"])
    }

    @Test("A session that holds no keys is left to delete and insert")
    func unenforcedKeysNeedNothing() async throws {
        let driver = employees()
        driver.enforcesKeys = false
        let fixture = try LinkedFixture(driver, policy: commitPart)
        defer { fixture.cleanup() }
        _ = try await fixture.importFiles(["Employee"])

        #expect(driver.events == ["begin", "delete Employee", "insert Employee", "commit"])
    }

    @Test("A key another table points at is never cleared, since its ON UPDATE would change that table")
    func keysPointedAtAreNotCleared() async throws {
        let driver = employees()
        driver.keys.append(.init(child: "Audit", parent: "Employee", column: "manager", referencedColumn: "boss"))
        let fixture = try LinkedFixture(driver, policy: rollBack)
        defer { fixture.cleanup() }
        _ = try await fixture.importFiles(["Employee"])

        #expect(!driver.events.contains("update Employee"))
        #expect(driver.events.contains("delete Employee"))
    }

    @Test("A catalog read that ends the transaction stops the import before the delete", arguments: CatalogRead.allCases)
    func catalogReadThatEndsTheTransaction(read: CatalogRead) async throws {
        let driver = employees()
        driver.endsTransactionOnKeyRead = read == .keys
        driver.endsTransactionOnMetadataRead = read == .metadata
        driver.endsTransactionOnColumnRead = read == .columns
        let fixture = try LinkedFixture(driver, policy: rollBack)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(["Employee"])

        #expect(report.ending == .failed(file: 0))
        #expect(driver.writes.isEmpty)
    }

    @Test("A column read that ends the transaction as a file starts writes no row")
    func columnReadThatEndsTheTransactionOfAFile() async throws {
        let driver = employees()
        driver.enforcesKeys = false
        driver.endsTransactionOnColumnRead = true
        let fixture = try LinkedFixture(driver, policy: rollBack)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(["Employee"], keeping: ["Employee"])

        #expect(report.ending == .failed(file: 0))
        #expect(driver.writes.isEmpty)
    }

    @Test("Checks that cannot be turned back on take the import with them", arguments: [[0], [3]])
    func failedRestoreIsRolledBack(brokenRowCounts: [Int]) async throws {
        let driver = employees()
        driver.brokenRowCounts = brokenRowCounts
        driver.refusesRestore = true
        let fixture = try LinkedFixture(driver, policy: rollBack)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(["Employee"])

        #expect(report.transaction == .rolledBack)
        #expect(!driver.events.contains("commit"))
    }

    @Test("A cleared table the server will not empty is rolled back even under Stop and Commit")
    func refusedDeleteAfterClearing() async throws {
        let driver = employees()
        driver.refusesDeleteOf = "Employee"
        let fixture = try LinkedFixture(driver, policy: commitPart)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(["Employee"])

        #expect(report.transaction == .rolledBack)
        #expect(driver.events == ["begin", "update Employee", "delete Employee", "rollback"])
    }
}

// Nothing brings a row back here, so each refusal has to come before the first delete.
@MainActor
@Suite(.timeLimit(.minutes(1)))
struct UnwrappedLinkedImportTests {
    private static let everyWrite = ["delete Album", "delete Artist", "insert Artist", "insert Album"]

    private func refusal(
        _ driver: LinkedDriver,
        tables: [String] = ["Album", "Artist"],
        keeping kept: Set<String> = [],
        contents: [String: Data] = [:],
        policy: RowImportBatchPolicy = skip
    ) async throws -> ImportEmptyingRefusal? {
        let fixture = try LinkedFixture(driver, policy: policy)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(tables, keeping: kept, contents: contents)
        #expect(driver.writes.isEmpty)
        guard case .failed = report.ending else { return nil }
        #expect(TransferResults.batchImportSummary(report) == report.failure?.localizedDescription)
        return report.failure as? ImportEmptyingRefusal
    }

    private func writes(
        _ driver: LinkedDriver, tables: [String] = ["Album", "Artist"], type: DatabaseType = .mysql
    ) async throws -> [String] {
        let fixture = try LinkedFixture(driver, policy: skip, type: type)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(tables)
        #expect(report.ending == .completed)
        return driver.writes
    }

    @Test("Children are emptied first and parents filled first", arguments: [
        skip, RowImportBatchPolicy(errorHandling: .stopAndRollback, wrapInTransaction: false),
    ])
    func childrenAreEmptiedFirst(policy: RowImportBatchPolicy) async throws {
        let fixture = try LinkedFixture(albums(), policy: policy)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(["Album", "Artist"])

        #expect(report.ending == .completed)
        #expect(report.tablesLeftEmpty.isEmpty)
        #expect(fixture.driver.events == Self.everyWrite)
    }

    @Test("Cloudflare D1, which has no transactions, goes the same way")
    func cloudflareD1() async throws {
        let driver = albums()
        driver.supportsTransactions = false
        let fixture = try LinkedFixture(driver, policy: rollBack, type: .cloudflareD1)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(["Album", "Artist"])

        #expect(report.ending == .completed)
        #expect(driver.events == Self.everyWrite)
    }

    @Test("Cloudflare D1 refuses before the delete too")
    func cloudflareD1Refuses() async throws {
        let driver = albums()
        driver.supportsTransactions = false
        driver.keys.append(.init(child: "Track", parent: "Album"))
        driver.rowCounts = ["Track": 2]
        let fixture = try LinkedFixture(driver, policy: rollBack, type: .cloudflareD1)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(["Album", "Artist"])

        let refusal = report.failure as? ImportEmptyingRefusal
        #expect(refusal == .pointedAt(table: "Album", by: "Track"))
        #expect(driver.writes.isEmpty)
    }

    @Test("A file that cannot be read stops the run while every table still has its rows", arguments: [
        Data([0xFF]), Data("unparsable".utf8),
    ])
    func unreadableFile(contents: Data) async throws {
        let refusal = try await refusal(albums(), contents: ["Album": contents])
        guard case .unreadableFile(let name, let reason) = refusal else {
            Issue.record("Expected the file to be refused, got \(String(describing: refusal))")
            return
        }
        #expect(name == "Album.lines")
        #expect(!reason.isEmpty)
    }

    @Test("A table outside the import that points at an emptied one stops the run", arguments: ["NO ACTION", "CASCADE", "SET NULL"])
    func tableOutsideWithRows(onDelete: String) async throws {
        let driver = albums()
        driver.keys.append(.init(child: "Track", parent: "Album", onDelete: onDelete))
        driver.rowCounts = ["Track": 1]

        #expect(try await refusal(driver) == .pointedAt(table: "Album", by: "Track"))
    }

    @Test("So does one in another database")
    func tableInAnotherDatabase() async throws {
        let driver = albums()
        driver.databases = ["shop", "crm", "mysql"]
        driver.keys.append(.init(child: "invoices", parent: "Artist", database: "crm"))
        driver.rowCounts = ["crm.invoices": 1]

        #expect(try await refusal(driver) == .pointedAt(table: "Artist", by: "crm.invoices"))
    }

    @Test("So does a table of the import that keeps its rows")
    func tableOfTheImportThatKeepsItsRows() async throws {
        let driver = albums()
        driver.rowCounts = ["Album": 1]

        #expect(try await refusal(driver, keeping: ["Album"]) == .pointedAt(table: "Artist", by: "Album"))
    }

    @Test("A table outside with no row that points in does not")
    func tableOutsideWithoutRows() async throws {
        let driver = albums()
        driver.keys.append(.init(child: "Track", parent: "Album"))

        #expect(try await writes(driver) == Self.everyWrite)
    }

    @Test("A partition is emptied with its table, so its rows stop nothing")
    func partitionOfAnEmptiedTable() async throws {
        let driver = albums()
        driver.keys.append(.init(child: "Album_2025", parent: "Artist"))
        driver.partitions = ["Album": ["Album_2025"]]
        driver.rowCounts = ["Album_2025": 5]

        #expect(try await writes(driver) == Self.everyWrite)
    }

    @Test("A key only a partition has stops the run, since its table is not emptied ahead of the parent for it")
    func keyOnlyAPartitionHas() async throws {
        let driver = albums()
        driver.keys.append(.init(child: "Orders_2025", parent: "Artist"))
        driver.partitions = ["Orders": ["Orders_2025"]]
        driver.rowCounts = ["Orders_2025": 5]

        #expect(try await refusal(driver, tables: ["Album", "Artist", "Orders"])
            == .pointedAt(table: "Artist", by: "Orders_2025"))
    }

    @Test("Rows that point at each other stop the run, and an unused key does not")
    func circle() async throws {
        let held = offices()
        held.rowCounts = ["Employee": 4, "Office": 2]
        #expect(try await refusal(held, tables: ["Employee", "Office"]) == .circle(tables: ["Employee", "Office"]))

        let unused = offices()
        unused.rowCounts = ["Employee": 4]
        #expect(try await writes(unused, tables: ["Employee", "Office"]) == [
            "delete Employee", "delete Office", "insert Employee", "insert Office",
        ])
    }

    @Test("New rows that point ahead of themselves stop the run, and rows in order do not")
    func newRowsOutOfOrder() async throws {
        let inOrder = Data("id=1\nid=2,boss=1\nid=3,boss=3".utf8)
        let ahead = Data("id=1,boss=2\nid=2".utf8)
        func staff() -> LinkedDriver {
            let driver = employees()
            driver.keys.append(.init(child: "Customer", parent: "Employee"))
            return driver
        }
        #expect(try await refusal(staff(), tables: ["Customer", "Employee"], contents: ["Employee": ahead])
            == .circle(tables: ["Employee"]))

        let fixture = try LinkedFixture(staff(), policy: skip)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(["Customer", "Employee"], contents: ["Employee": inOrder])
        #expect(report.ending == .completed)
        #expect(fixture.driver.writes.prefix(3) == ["delete Customer", "delete Employee", "insert Employee"])
    }

    @Test("A row is matched to the one it points at by the value the database gets")
    func newRowsAreComparedAsWritten() async throws {
        let driver = employees()
        driver.keys.append(.init(child: "Customer", parent: "Employee"))
        driver.booleanColumns = ["Employee.id", "Employee.boss"]
        let fixture = try LinkedFixture(driver, policy: skip, type: .sqlite)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(
            ["Customer", "Employee"], contents: ["Employee": Data("id=0,boss=true\nid=1".utf8)])

        let refusal = report.failure as? ImportEmptyingRefusal
        #expect(refusal == .circle(tables: ["Employee"]))
        #expect(driver.writes.isEmpty)
    }

    @Test("New rows of a circle that need a table filled later stop the run", arguments: [
        ("5", "5"), ("0b7c9a4ee0f84c0a9d6a2f1b3c4d5e6f", "0B7C9A4E-E0F8-4C0A-9D6A-2F1B3C4D5E6F"),
    ])
    func newRowsOfACircle(reference: String, id: String) async throws {
        let contents = ["Employee": Data("id=1,office=\(reference)".utf8), "Office": Data(id.utf8)]
        #expect(try await refusal(offices(), tables: ["Employee", "Office"], contents: contents)
            == .circle(tables: ["Employee"]))
    }

    @Test("A table that points at itself is checked before the linked ones are emptied")
    func selfReferenceNextToLinkedTables() async throws {
        let driver = albums()
        driver.keys.append(.init(child: "Employee", parent: "Employee", column: "boss"))
        driver.rowCounts = ["Employee": 2]

        #expect(try await refusal(driver, tables: ["Employee", "Album", "Artist"]) == .circle(tables: ["Employee"]))
    }

    @Test("SET NULL on a column that takes no NULL holds a circle, and on one that does opens it")
    func setNullOnARequiredColumn() async throws {
        func driver(nullable: Bool) -> LinkedDriver {
            let driver = offices()
            driver.keys[1].onDelete = "SET NULL"
            driver.nullableColumns = nullable ? ["Office.manager"] : []
            driver.rowCounts = ["Employee": 1, "Office": 1]
            return driver
        }
        #expect(try await refusal(driver(nullable: false), tables: ["Employee", "Office"])
            == .circle(tables: ["Employee", "Office"]))
        #expect(try await writes(driver(nullable: true), tables: ["Employee", "Office"]).prefix(2)
            == ["delete Employee", "delete Office"])
    }

    @Test("A row only the app refuses is found before the delete")
    func rowTheAppRefuses() async throws {
        let refusal = try await refusal(
            albums(), contents: ["Album": Data("unmapped=1".utf8)],
            policy: RowImportBatchPolicy(errorHandling: .stopAndRollback, wrapInTransaction: false)
        )
        guard case .unreadableFile(let name, _) = refusal else {
            Issue.record("Expected the file to be refused, got \(String(describing: refusal))")
            return
        }
        #expect(name == "Album.lines")
    }

    @Test("A schema whose name differs only by case is another schema")
    func schemaInAnotherCase() {
        let namespaces = ForeignKeyNamespaces(own: "shop", listed: ["shop", "Shop", "crm"])
        #expect(namespaces.others == ["Shop", "crm"])
        #expect(namespaces.isOwn("shop"))
        #expect(!namespaces.isOwn("Shop"))

        let folded = ForeignKeyNamespaces(own: "Shop", listed: ["shop", "crm"])
        #expect(folded.others == ["crm"])
        #expect(folded.isOwn("shop"))
    }

    @Test("A row that points at another row of its table stops a run on MySQL")
    func selfReferenceOfALinkedTable() async throws {
        let driver = albums()
        driver.keys.append(.init(child: "Artist", parent: "Artist", column: "band"))
        driver.nullableColumns = ["Artist.band"]
        driver.rowCounts = ["Artist": 1]

        #expect(try await refusal(driver) == .circle(tables: ["Artist"]))
    }

    @Test("A file that changes after it was checked stops the run")
    func fileReplacedDuringTheCheck() async throws {
        let fixture = try LinkedFixture(albums(), policy: skip)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(["Album", "Artist"], onRead: {
            fixture.replaceFile(of: "Artist", with: "another row")
        })

        guard case .unreadableFile(let name, _) = report.failure as? ImportEmptyingRefusal else {
            Issue.record("Expected the changed file to be refused, got \(String(describing: report.failure))")
            return
        }
        #expect(name == "Artist.lines")
        #expect(fixture.driver.writes.isEmpty)
    }

    @Test("Manual Commit refuses a run that would commit row by row, before the first delete")
    func manualCommit() async throws {
        let fixture = try LinkedFixture(albums(), policy: skip, type: .sqlite, commitMode: .manual)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(["Album", "Artist"])

        #expect(report.failure is ManualCommitUnwrappedImportRefusal)
        #expect(fixture.driver.writes.isEmpty)
    }

    @Test("A key column is found by its exact name first")
    func columnsThatDifferByCase() {
        let boss = ForeignKeyInfo(name: "fk", column: "boss", referencedTable: "Employee", referencedColumn: "id")
        let fill = ImportFillCheck(
            order: RowImportFileOrder(
                tables: ["Employee"], emptying: [0],
                order: ForeignKeyWriteOrder(tables: ["Employee"], foreignKeys: ["Employee": [boss]], namespace: nil)
            ),
            databaseType: .postgresql
        )
        #expect(fill.brokenTables.isEmpty)
        fill.record([(["Boss", "boss", "id"], [.null, "2", "1"])], into: 0)
        fill.record([(["id"], ["2"])], into: 0)

        #expect(fill.brokenTables == [0])
    }

    @Test("Two Unicode spellings of a key are two rows")
    func unicodeSpellings() {
        let boss = ForeignKeyInfo(name: "fk", column: "boss", referencedTable: "Employee", referencedColumn: "id")
        let fill = ImportFillCheck(
            order: RowImportFileOrder(
                tables: ["Employee"], emptying: [0],
                order: ForeignKeyWriteOrder(tables: ["Employee"], foreignKeys: ["Employee": [boss]], namespace: nil)
            ),
            databaseType: .sqlite
        )
        fill.record([(["id", "boss"], ["\u{E9}", "e\u{301}"])], into: 0)
        fill.record([(["id"], ["e\u{301}"])], into: 0)

        #expect(fill.brokenTables == [0])
    }

    @Test("Where the engine checks a whole INSERT, rows in it can point ahead", arguments: [
        (DatabaseType.mysql, true, true), (.sqlite, true, false), (.sqlite, false, true),
    ] as [(DatabaseType, Bool, Bool)])
    func rowsOfOneInsert(type: DatabaseType, isOneInsert: Bool, isRefused: Bool) {
        let boss = ForeignKeyInfo(name: "fk", column: "boss", referencedTable: "Employee", referencedColumn: "id")
        let fill = ImportFillCheck(
            order: RowImportFileOrder(
                tables: ["Employee"], emptying: [0],
                order: ForeignKeyWriteOrder(tables: ["Employee"], foreignKeys: ["Employee": [boss]], namespace: nil)
            ),
            databaseType: type
        )
        let rows: [ImportFillCheck.Row] = [(["id", "boss"], ["1", "2"]), (["id"], ["2"])]
        if isOneInsert { fill.record(rows, into: 0) } else { rows.forEach { fill.record([$0], into: 0) } }

        #expect(fill.brokenTables == (isRefused ? [0] : []))
    }

    @Test("Keys that cannot be read stop the run, even when only one table is emptied", arguments: [[], ["Album"]] as [Set<String>])
    func unreadableKeys(kept: Set<String>) async throws {
        let driver = albums()
        driver.refusesKeyReads = true

        #expect(try await refusal(driver, keeping: kept) == .unreadableKeys(reason: "No access to the catalog"))
    }

    @Test("Where the session holds no keys, each file empties its own table")
    func unenforcedKeys() async throws {
        let driver = albums()
        driver.enforcesKeys = false

        #expect(try await writes(driver) == ["delete Artist", "insert Artist", "delete Album", "insert Album"])
    }

    @Test("A delete the server refuses after all stops the run and names the tables left empty")
    func refusedDelete() async throws {
        let driver = albums()
        driver.refusesDeleteOf = "Artist"
        let fixture = try LinkedFixture(driver, policy: skip)
        defer { fixture.cleanup() }
        let report = try await fixture.importFiles(["Album", "Artist"])

        #expect(driver.writes == ["delete Album", "delete Artist"])
        #expect(report.ending == .failed(file: 0))
        #expect(report.tablesLeftEmpty == ["Album"])
        #expect(TransferResults.batchImportSummary(report).contains("These tables were emptied and got no new rows: Album."))
    }

    @Test("A Stop while the files are read deletes nothing")
    func stopDuringTheCheck() async throws {
        let fixture = try LinkedFixture(albums(), policy: skip)
        defer { fixture.cleanup() }
        let service = fixture.service
        let report = try await fixture.importFiles(["Album", "Artist"], onRead: { service.cancelImport() })

        #expect(report.ending == .stopped(file: 0))
        #expect(fixture.driver.writes.isEmpty)
    }
}
