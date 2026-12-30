import Foundation
import TableProDatabase
import TableProModels
import TableProPluginKit
import TableProSQLGrammar
import TableProTestSupport
import Testing

@testable import TableProMobile

@MainActor
final class FakeSessionHost: TransferSessionHost {
    let driver: any DatabaseDriver
    private(set) var trackedRuns = 0
    private(set) var sessionChecks = 0
    private(set) var changedKinds: [SQLCatalogObjectKinds] = []
    private(set) var sessionEffects: [SessionLocalStatements.Effect] = []
    private(set) var placementFollows: [[Bool]] = []

    init(driver: any DatabaseDriver) {
        self.driver = driver
    }

    var transferDatabase: String?
    var transferSafeModeLevel: SafeModeLevel = .off
    // The level the import is admitted under, which a test can make stricter than the one it was confirmed under.
    var admittedLevel: SafeModeLevel = .off
    var refusesImport: (any Error)?

    // As `ConnectionCoordinator.trackImport` does: refused before anything runs, else a value the test calls failed
    // sends the session to its check.
    func trackImport<T: Sendable>(
        failed: @Sendable (T) -> Bool,
        _ work: @Sendable (ImportAdmission) async throws -> T
    ) async throws -> T {
        if let refusesImport { throw refusesImport }
        trackedRuns += 1
        let value = try await work(ImportAdmission(driver: driver, safeModeLevel: admittedLevel))
        if failed(value) { sessionChecks += 1 }
        return value
    }

    func trackTransfer<T: Sendable>(_ work: @Sendable () async throws -> T) async throws -> T {
        try await work()
    }

    func noteTransferChangedCatalog(_ kinds: SQLCatalogObjectKinds) {
        changedKinds.append(kinds)
    }

    func noteTransferSessionEffect(_ effect: SessionLocalStatements.Effect, on driver: any DatabaseDriver) {
        sessionEffects.append(effect)
    }

    func followTransferPlacement(movesDatabase: Bool, movesSchema: Bool) async {
        placementFollows.append([movesDatabase, movesSchema])
    }

    private(set) var abandonedSessions = 0

    func abandonTransferSession() async {
        abandonedSessions += 1
    }

    private(set) var catalogHolds = 0
    private(set) var catalogReleases = 0

    func holdTransferCatalogConnections() async {
        catalogHolds += 1
    }

    func releaseTransferCatalogConnections() {
        catalogReleases += 1
    }
}

struct ImportRunTests {
    private let directory: URL

    init() throws {
        directory = try TransferTestFolders.make("import-run")
    }

    private func database() async throws -> SQLiteBackedDriver {
        let driver = SQLiteBackedDriver(source: .file(directory.appendingPathComponent("run.db")), openMode: .createNew)
        try await driver.connect()
        return driver
    }

    private func staged(_ name: String, _ text: String) throws -> StagedImportFile {
        let folder = try TransferFiles.makeImportFolder(in: directory)
        let url = folder.appendingPathComponent(name)
        try Data(text.utf8).write(to: url)
        return StagedImportFile(url: url, folder: folder, originalName: name)
    }

    private func request(
        _ file: StagedImportFile, formatId: String, target: RowImportTarget? = nil, connectionId: UUID = UUID(),
        database: String? = nil
    ) -> ImportRequest {
        ImportRequest(
            formatId: formatId, file: file, connectionId: connectionId, connectionName: "Local", databaseType: .sqlite,
            database: database, safeModeLevel: .off, target: target
        )
    }

    @Test("A SQL file runs on the session inside the host's tracking and tells it the catalog moved")
    func sqlFileRunsTracked() async throws {
        let driver = try await database()
        let host = await FakeSessionHost(driver: driver)
        let file = try staged("seed.sql", "CREATE TABLE t (a INTEGER);\nINSERT INTO t VALUES (1);\nINSERT INTO t VALUES (2);\n")
        let run = ImportRun(request: request(file, formatId: "sql"), plugin: MobileImportFormats.sql, host: host)

        let outcome = try await run.run { _ in }

        #expect(outcome.ending == .completed)
        #expect(outcome.executedStatements == 3)
        #expect(try await driver.execute(query: "SELECT count(*) FROM t").rows.first?.first == "2")
        #expect(await host.trackedRuns == 1)
        #expect(await host.changedKinds == [.everything])
    }

    @Test("A failing statement rolls back the import's own transaction and reports it as failed")
    func failedSQLFileRollsBack() async throws {
        let driver = try await database()
        _ = try await driver.execute(query: "CREATE TABLE t (a INTEGER)")
        let host = await FakeSessionHost(driver: driver)
        let file = try staged("bad.sql", "INSERT INTO t VALUES (1);\nINSERT INTO missing VALUES (2);\n")
        let run = ImportRun(request: request(file, formatId: "sql"), plugin: MobileImportFormats.sql, host: host)

        let outcome = try await run.run { _ in }

        guard case .failed = outcome.ending else {
            Issue.record("expected a failed import, got \(outcome.ending)")
            return
        }
        #expect(outcome.transaction == .rolledBack)
        #expect(try await driver.execute(query: "SELECT count(*) FROM t").rows.first?.first == "0")
    }

    @Test("A failed import still returns its outcome, and the host checks the session it ran on")
    func failedImportReachesTheSessionCheck() async throws {
        let driver = try await database()
        _ = try await driver.execute(query: "CREATE TABLE t (a INTEGER)")
        let host = await FakeSessionHost(driver: driver)
        let file = try staged("bad.sql", "INSERT INTO t VALUES (1);\nINSERT INTO missing VALUES (2);\n")
        let run = ImportRun(request: request(file, formatId: "sql"), plugin: MobileImportFormats.sql, host: host)

        let outcome = try await run.run { _ in }

        guard case .failed = outcome.ending else {
            Issue.record("expected a failed import, got \(outcome.ending)")
            return
        }
        #expect(await host.sessionChecks == 1)
    }

    @Test("A completed import leaves the session alone")
    func completedImportSkipsTheSessionCheck() async throws {
        let driver = try await database()
        let host = await FakeSessionHost(driver: driver)
        let file = try staged("seed.sql", "CREATE TABLE t (a INTEGER);\nINSERT INTO t VALUES (1);\n")
        let run = ImportRun(request: request(file, formatId: "sql"), plugin: MobileImportFormats.sql, host: host)

        let outcome = try await run.run { _ in }

        #expect(outcome.ending == .completed)
        #expect(await host.sessionChecks == 0)
    }

    @Test("Which endings send the session to its check", arguments: [
        (DataImportOutcome.Ending.failed("gone"), ImportTransactionEnding.rolledBack, true),
        (.completed, .committed, false),
        (.completed, .endedByServer, true),
        (.stopped, .rolledBack, false),
        (.stopped, .endedByServer, true),
        (.expired, .endedByServer, false)
    ])
    func endingsThatCheckTheSession(
        _ ending: DataImportOutcome.Ending, _ transaction: ImportTransactionEnding, _ checks: Bool
    ) {
        let outcome = DataImportOutcome(
            ending: ending, transaction: transaction, tally: nil, executedStatements: 0, skippedStatements: 0,
            errors: [], createdTable: false, catalogChanges: []
        )
        #expect(outcome.mayHaveLostSession == checks)
    }

    @Test("Read-Only refuses the run before it reaches the session")
    func readOnlyRefusesBeforeWriting() async throws {
        let driver = try await database()
        let host = await FakeSessionHost(driver: driver)
        let file = try staged("seed.sql", "CREATE TABLE t (a INTEGER);\n")
        let refused = ImportRequest(
            formatId: "sql", file: file, connectionId: UUID(), connectionName: "Local", databaseType: .sqlite,
            database: nil, safeModeLevel: .readOnly, target: nil
        )
        let run = ImportRun(request: refused, plugin: MobileImportFormats.sql, host: host)

        await #expect(throws: MobileTransferRefusal.self) {
            _ = try await run.run { _ in }
        }
        #expect(await host.trackedRuns == 0)
    }

    @Test("A stop before the run starts writes nothing")
    func stopBeforeStartWritesNothing() async throws {
        let driver = try await database()
        let host = await FakeSessionHost(driver: driver)
        let file = try staged("seed.sql", "CREATE TABLE t (a INTEGER);\n")
        let run = ImportRun(request: request(file, formatId: "sql"), plugin: MobileImportFormats.sql, host: host)
        run.stop(.rollBack)

        await #expect(throws: CancellationError.self) {
            _ = try await run.run { _ in }
        }
        #expect(try await driver.fetchTables(schema: nil).isEmpty)
    }

    // Goes through the SQLite engine's own write dialect, so it also covers the engine lane's conformance.
    @Test("CSV rows land in a new table the run makes first, and a retry clears and reuses it")
    func csvIntoNewTable() async throws {
        let driver = try await database()
        let host = await FakeSessionHost(driver: driver)
        let planner = ImportTablePlanner()
        let definition = PluginCreateTableDefinition(
            tableName: "people",
            columns: [
                PluginColumnDefinition(name: "id", dataType: "INTEGER", isNullable: false, isPrimaryKey: true),
                PluginColumnDefinition(name: "name", dataType: "TEXT")
            ],
            primaryKeyColumns: ["id"]
        )
        let target = RowImportTarget(
            table: "people", schema: nil, columnMapping: ["id": "id", "name": "name"], sourceFields: ["id", "name"],
            newTable: definition
        )

        let connectionId = UUID()
        for _ in 0..<2 {
            let file = try staged("people.csv", "id,name\n1,Ada\n2,Bo\n")
            let run = ImportRun(
                request: request(file, formatId: "csv", target: target, connectionId: connectionId),
                plugin: MobileImportFormats.csv,
                host: host, planner: planner
            )
            let outcome = try await run.run { _ in }
            #expect(outcome.ending == .completed)
            #expect(outcome.tally?.inserted == 2)
        }

        #expect(try await driver.execute(query: "SELECT count(*) FROM people").rows.first?.first == "2")
        #expect(await host.changedKinds == [.tables])
    }

    @Test("A retry into the table an earlier import made empties it inside its own transaction, so a failing retry keeps the rows")
    func failedRetryKeepsTheFirstRunsRows() async throws {
        let driver = try await database()
        let host = await FakeSessionHost(driver: driver)
        let planner = ImportTablePlanner()
        let definition = PluginCreateTableDefinition(
            tableName: "people",
            columns: [
                PluginColumnDefinition(name: "id", dataType: "INTEGER", isNullable: false, isPrimaryKey: true),
                PluginColumnDefinition(name: "name", dataType: "TEXT")
            ],
            primaryKeyColumns: ["id"]
        )
        let target = RowImportTarget(
            table: "people", schema: nil, columnMapping: ["id": "id", "name": "name"], sourceFields: ["id", "name"],
            newTable: definition
        )
        let connectionId = UUID()
        func importing(_ text: String) async throws -> DataImportOutcome {
            let run = ImportRun(
                request: request(try staged("people.csv", text), formatId: "csv", target: target, connectionId: connectionId),
                plugin: MobileImportFormats.csv,
                host: host, planner: planner
            )
            return try await run.run { _ in }
        }

        #expect(try await importing("id,name\n1,Ada\n2,Bo\n").ending == .completed)
        let retry = try await importing("id,name\n3,Cy\n3,Dup\n")

        guard case .failed = retry.ending else {
            Issue.record("expected the retry to fail, got \(retry.ending)")
            return
        }
        #expect(retry.transaction == .rolledBack)
        let names = try await driver.execute(query: "SELECT name FROM people ORDER BY id").rows.compactMap { $0.first ?? nil }
        #expect(names == ["Ada", "Bo"])
    }

    @Test("Another sheet's import into the same new table is no retry: it is refused on the name and leaves the rows")
    func anotherSheetNeverClearsTheTable() async throws {
        let driver = try await database()
        let host = await FakeSessionHost(driver: driver)
        let definition = PluginCreateTableDefinition(
            tableName: "people",
            columns: [
                PluginColumnDefinition(name: "id", dataType: "INTEGER", isNullable: false, isPrimaryKey: true),
                PluginColumnDefinition(name: "name", dataType: "TEXT")
            ],
            primaryKeyColumns: ["id"]
        )
        let target = RowImportTarget(
            table: "people", schema: nil, columnMapping: ["id": "id", "name": "name"], sourceFields: ["id", "name"],
            newTable: definition
        )
        let connectionId = UUID()
        func importing(_ text: String) async throws -> DataImportOutcome {
            let run = ImportRun(
                request: request(try staged("people.csv", text), formatId: "csv", target: target, connectionId: connectionId),
                plugin: MobileImportFormats.csv,
                host: host, planner: ImportTablePlanner()
            )
            return try await run.run { _ in }
        }

        #expect(try await importing("id,name\n1,Ada\n2,Bo\n").ending == .completed)
        await #expect(throws: MobileTransferRefusal.self) {
            _ = try await importing("id,name\n3,Cy\n")
        }
        let names = try await driver.execute(query: "SELECT name FROM people ORDER BY id").rows.compactMap { $0.first ?? nil }
        #expect(names == ["Ada", "Bo"])
    }

    @Test("A SQL file that drops, alters or restores a database holds the catalog connections until the run ends",
          arguments: [true, false])
    func databaseChangesHoldTheCatalog(changesDatabases: Bool) async throws {
        let driver = try await database()
        let host = await FakeSessionHost(driver: driver)
        let text = changesDatabases ? "CREATE TABLE t (a INTEGER);\nDROP DATABASE other;\n" : "CREATE TABLE t (a INTEGER);\n"
        let run = ImportRun(request: request(try staged("run.sql", text), formatId: "sql"), plugin: MobileImportFormats.sql, host: host)

        _ = try await run.run { _ in }

        #expect(await host.catalogHolds == (changesDatabases ? 1 : 0))
        #expect(await host.catalogReleases == (changesDatabases ? 1 : 0))
    }

    @Test("A SQL file opened on one database is refused after the session moved to another, before any statement runs")
    func sqlFileRefusedAfterTheSessionMoved() async throws {
        let driver = try await database()
        let host = await FakeSessionHost(driver: driver)
        await MainActor.run { host.transferDatabase = "other" }
        let file = try staged("run.sql", "CREATE TABLE t (a INTEGER);\n")
        let run = ImportRun(
            request: request(file, formatId: "sql", database: "shop"), plugin: MobileImportFormats.sql, host: host
        )

        await #expect(throws: MobileTransferRefusal.self) {
            _ = try await run.run { _ in }
        }
        #expect(try await driver.fetchTables(schema: nil).isEmpty)
    }

    @Test("An import the session cannot take now is refused with why, before it writes anything", arguments: [
        SessionAdmissionCase.otherWork, .anotherImport
    ])
    func refusedAdmissionWritesNothing(_ refusal: SessionAdmissionCase) async throws {
        let driver = try await database()
        _ = try await driver.execute(query: "CREATE TABLE t (a INTEGER)")
        let host = await FakeSessionHost(driver: driver)
        await MainActor.run { host.refusesImport = refusal.error }
        let file = try staged("seed.sql", "INSERT INTO t VALUES (1);\n")
        let run = ImportRun(request: request(file, formatId: "sql"), plugin: MobileImportFormats.sql, host: host)

        await #expect(throws: MobileTransferRefusal(reason: refusal.error.localizedDescription)) {
            _ = try await run.run { _ in }
        }
        #expect(try await driver.execute(query: "SELECT count(*) FROM t").rows.first?.first == "0")
    }

    @Test("Safe Mode read again at admission refuses an import another window made stricter since it was confirmed",
          arguments: [SafeModeLevel.readOnly, .confirmWrites])
    func stricterSafeModeAtAdmissionRefuses(_ live: SafeModeLevel) async throws {
        let driver = try await database()
        _ = try await driver.execute(query: "CREATE TABLE t (a INTEGER)")
        let host = await FakeSessionHost(driver: driver)
        await MainActor.run { host.admittedLevel = live }
        let file = try staged("seed.sql", "INSERT INTO t VALUES (1);\n")
        let run = ImportRun(request: request(file, formatId: "sql"), plugin: MobileImportFormats.sql, host: host)

        await #expect(throws: MobileTransferRefusal.self) {
            _ = try await run.run { _ in }
        }
        #expect(try await driver.execute(query: "SELECT count(*) FROM t").rows.first?.first == "0")
    }

    @Test("An import confirmed without proof is refused once the level asks for proof", arguments: [
        SafeModeLevel.confirmWritesWithProof, .confirmAllWithProof
    ])
    func proofLevelAtAdmissionRefuses(_ live: SafeModeLevel) async throws {
        let driver = try await database()
        _ = try await driver.execute(query: "CREATE TABLE t (a INTEGER)")
        let host = await FakeSessionHost(driver: driver)
        await MainActor.run { host.admittedLevel = live }
        let file = try staged("seed.sql", "INSERT INTO t VALUES (1);\n")
        let confirmed = request(file, formatId: "sql").confirmed(under: .confirmWrites)
        let run = ImportRun(request: confirmed, plugin: MobileImportFormats.sql, host: host)

        await #expect(throws: MobileTransferRefusal.self) {
            _ = try await run.run { _ in }
        }
        #expect(try await driver.execute(query: "SELECT count(*) FROM t").rows.first?.first == "0")
    }

    @Test("An import confirmed under a proof level runs at that level")
    func proofLevelConfirmedRuns() async throws {
        let driver = try await database()
        _ = try await driver.execute(query: "CREATE TABLE t (a INTEGER)")
        let host = await FakeSessionHost(driver: driver)
        await MainActor.run { host.admittedLevel = .confirmAllWithProof }
        let file = try staged("seed.sql", "INSERT INTO t VALUES (1);\n")
        let confirmed = request(file, formatId: "sql").confirmed(under: .confirmAllWithProof)
        let run = ImportRun(request: confirmed, plugin: MobileImportFormats.sql, host: host)

        let outcome = try await run.run { _ in }

        #expect(outcome.ending == .completed)
        #expect(try await driver.execute(query: "SELECT count(*) FROM t").rows.first?.first == "1")
    }

    @Test("A SQL file's temporary table is recorded on the session and the window follows where the file left it")
    func sqlFileSessionEffectsReachTheWindow() async throws {
        let driver = try await database()
        let host = await FakeSessionHost(driver: driver)
        let file = try staged("temp.sql", "CREATE TEMP TABLE scratch (a INTEGER);\nINSERT INTO scratch VALUES (1);\n")
        let run = ImportRun(request: request(file, formatId: "sql"), plugin: MobileImportFormats.sql, host: host)

        let outcome = try await run.run { _ in }

        #expect(outcome.ending == .completed)
        #expect(await host.sessionEffects.map(\.temporaryTables) == [["scratch"]])
        #expect(await host.placementFollows.count == 1)
    }

    @Test("A SQL file that fails on its USE still has the window follow the session's database")
    func failedSQLFileStillFollowsTheSession() async throws {
        let driver = try await database()
        let host = await FakeSessionHost(driver: driver)
        let file = try staged("use.sql", "USE other_db;\n")
        let run = ImportRun(request: request(file, formatId: "sql"), plugin: MobileImportFormats.sql, host: host)

        let outcome = try await run.run { _ in }

        guard case .failed = outcome.ending else {
            Issue.record("expected a failed import, got \(outcome.ending)")
            return
        }
        #expect(await host.sessionEffects.first?.usesDatabase == true)
        #expect(await host.placementFollows.first == [true, true])
    }

    @Test("A row import leaves the session's placement to the window")
    func rowImportDoesNotFollowTheSession() async throws {
        let driver = try await database()
        _ = try await driver.execute(query: "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT)")
        let host = await FakeSessionHost(driver: driver)
        let target = RowImportTarget(
            table: "people", schema: nil, columnMapping: ["id": "id", "name": "name"], sourceFields: ["id", "name"]
        )
        let file = try staged("people.csv", "id,name\n1,Ada\n")
        let run = ImportRun(request: request(file, formatId: "csv", target: target), plugin: MobileImportFormats.csv, host: host)

        _ = try await run.run { _ in }

        #expect(await host.sessionEffects.isEmpty)
        #expect(await host.placementFollows.isEmpty)
    }

    @Test("A row import whose session moved to another database since the sheet opened is refused before it writes")
    func movedSessionRefusesTheImport() async throws {
        let driver = try await database()
        _ = try await driver.execute(query: "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT)")
        let host = await FakeSessionHost(driver: driver)
        await MainActor.run { host.transferDatabase = "archive" }
        let target = RowImportTarget(
            table: "people", schema: nil, columnMapping: ["id": "id", "name": "name"], sourceFields: ["id", "name"]
        )
        let file = try staged("people.csv", "id,name\n1,Ada\n")
        let moved = ImportRequest(
            formatId: "csv", file: file, connectionId: UUID(), connectionName: "Local", databaseType: .sqlite,
            database: "main", safeModeLevel: .off, target: target
        )
        let run = ImportRun(request: moved, plugin: MobileImportFormats.csv, host: host)

        await #expect(throws: MobileTransferRefusal(reason: ImportRun.sessionMovedMessage)) {
            _ = try await run.run { _ in }
        }
        #expect(try await driver.execute(query: "SELECT count(*) FROM people").rows.first?.first == "0")
    }

    @Test("A row import on the session's own database goes ahead")
    func sameDatabaseImports() async throws {
        let driver = try await database()
        _ = try await driver.execute(query: "CREATE TABLE people (id INTEGER PRIMARY KEY, name TEXT)")
        let host = await FakeSessionHost(driver: driver)
        await MainActor.run { host.transferDatabase = "main" }
        let target = RowImportTarget(
            table: "people", schema: nil, columnMapping: ["id": "id", "name": "name"], sourceFields: ["id", "name"]
        )
        let file = try staged("people.csv", "id,name\n1,Ada\n")
        let request = ImportRequest(
            formatId: "csv", file: file, connectionId: UUID(), connectionName: "Local", databaseType: .sqlite,
            database: "main", safeModeLevel: .off, target: target
        )

        let outcome = try await ImportRun(request: request, plugin: MobileImportFormats.csv, host: host).run { _ in }

        #expect(outcome.ending == .completed)
    }

    @Test("A SQL file that rolls back the import's transaction and then inserts keeps that row and says so")
    func sqlFileRollbackThenInsertIsReported() async throws {
        let driver = try await database()
        _ = try await driver.execute(query: "CREATE TABLE t (a INTEGER)")
        let host = await FakeSessionHost(driver: driver)
        let file = try staged("rollback.sql", "INSERT INTO t VALUES (1);\nROLLBACK;\nINSERT INTO t VALUES (2);\n")
        let run = ImportRun(request: request(file, formatId: "sql"), plugin: MobileImportFormats.sql, host: host)

        let outcome = try await run.run { _ in }

        #expect(outcome.ending == .completed)
        #expect(outcome.transaction == .committed)
        #expect(try await driver.execute(query: "SELECT group_concat(a) FROM t").rows.first?.first == "2")
    }

    // MARK: - What a failed import offers

    @MainActor
    private func controller(for source: URL, driver: any DatabaseDriver) -> ImportRunController {
        ImportRunController(
            sourceURL: source,
            plugin: MobileImportFormats.sql,
            context: ImportTargetContext(
                connectionId: UUID(), connectionName: "Local", databaseType: .sqlite, database: nil, schema: nil,
                catalogDatabase: "", safeModeLevel: .off, serverVersion: nil
            ),
            host: FakeSessionHost(driver: driver),
            connectionManager: ConnectionManager(driverFactory: IOSDriverFactory(), secureStore: EphemeralSecureStore())
        )
    }

    @MainActor
    @Test("A file that cannot be read offers another file, and there are no options to go back to")
    func unreadableFileOffersAnother() async throws {
        let runner = controller(for: directory.appendingPathComponent("gone.sql"), driver: try await database())

        #expect(await runner.stageIfNeeded() == false)
        #expect(runner.recovery == .chooseAnotherFile)

        runner.reconfigure()
        #expect(!runner.isConfiguring)
    }

    @MainActor
    @Test("A failed import goes back to its options with the file it had")
    func failedImportGoesBackToItsOptions() async throws {
        let source = directory.appendingPathComponent("seed.sql")
        try Data("CREATE TABLE t (a INTEGER);\n".utf8).write(to: source)
        let runner = controller(for: source, driver: try await database())
        defer { runner.close() }
        #expect(await runner.stageIfNeeded())
        let file = try #require(runner.file)
        #expect(runner.recovery == nil)

        // Refused before anything runs, so the run throws and the sheet shows Import Failed.
        runner.requestImport(ImportRequest(
            formatId: "sql", file: file, connectionId: UUID(), connectionName: "Local", databaseType: .mongodb,
            database: nil, safeModeLevel: .off, target: nil
        ))
        await ObservedCondition.wait { !runner.isRunning }
        #expect(runner.recovery == .changeOptions)

        runner.reconfigure()
        #expect(runner.isConfiguring)
        #expect(runner.file == file)
        #expect(FileManager.default.fileExists(atPath: file.url.path))
    }

    @MainActor
    @Test("An import that ended early offers its options again, and a complete one does not", arguments: [
        (DataImportOutcome.Ending.completed, ImportRunController.Recovery?.none),
        (.stopped, .changeOptions),
        (.expired, .changeOptions),
        (.failed("no such table: missing"), .changeOptions)
    ])
    func endedImportRecovery(ending: DataImportOutcome.Ending, expected: ImportRunController.Recovery?) {
        let outcome = DataImportOutcome(
            ending: ending, transaction: .none, tally: nil, executedStatements: 1, skippedStatements: 0, errors: [],
            createdTable: false, catalogChanges: []
        )
        let phase = ImportRunController.Phase.finished(ImportFinishedSummary(outcome))

        #expect(ImportRunController.recovery(after: phase, hasFile: true) == expected)
    }
}

nonisolated enum SessionAdmissionCase: Sendable, CaseIterable {
    case otherWork
    case anotherImport

    var error: any Error {
        switch self {
        case .otherWork: SessionBusyForImport()
        case .anotherImport: SessionHeldByImport()
        }
    }
}
