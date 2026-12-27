// Triggers created, edited or dropped on the Structure view run on Save, after the table's own changes.

import Foundation
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import Testing

private final class TriggerSaveDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var log: [String] = []
    var failing: String?

    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }
    var currentSchema: String? { nil }
    var serverVersion: String? { nil }

    var executedQueries: [String] { lock.withLock { log } }

    func execute(query: String) async throws -> PluginQueryResult {
        lock.withLock { log.append(query) }
        if let failing, query.contains(failing) {
            throw NSError(domain: "TriggerSaveDriver", code: 1, userInfo: [NSLocalizedDescriptionKey: "refused"])
        }
        return PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func switchDatabase(to database: String) async throws {}

    func generateDropTriggerSQL(name: String, table: String, schema: String?) -> String? {
        "DROP TRIGGER `\(name)`"
    }
}

@Suite(.serialized)
@MainActor
struct StructureTriggerSaveTests {
    private static let original = "CREATE TRIGGER trg_a BEFORE INSERT ON users FOR EACH ROW SET NEW.x = 1"
    private static let edited = "CREATE TRIGGER trg_a BEFORE INSERT ON users FOR EACH ROW SET NEW.x = 2"
    private static let created = "CREATE TRIGGER trg_new AFTER UPDATE ON users FOR EACH ROW SET @n = 1"

    private func makeSession(
        type: DatabaseType = .mysql
    ) async throws -> (StructureEditingSession, TriggerSaveDriver, DatabaseConnection) {
        let connection = TestFixtures.makeConnection(database: "testdb", type: type)
        let sessionDriver = TriggerSaveDriver()
        var connectionSession = ConnectionSession(
            connection: connection,
            driver: PluginDriverAdapter(connection: connection, pluginDriver: sessionDriver)
        )
        connectionSession.browseDatabase = "testdb"
        connectionSession.status = .connected
        DatabaseManager.shared.injectSession(connectionSession, for: connection.id)
        let session = StructureEditingSession(
            identity: "testdb.users", connection: connection, databaseName: "testdb", schemaName: nil, tableName: "users"
        )
        session.executionGate = AlwaysAllowGate()
        let pooled = TriggerSaveDriver()
        let adapter = PluginDriverAdapter(connection: connection, pluginDriver: pooled)
        try await adapter.connect()
        MetadataConnectionPool.shared.injectEntry(adapter, scope: session.scope)
        return (session, pooled, connection)
    }

    private func tearDown(_ connection: DatabaseConnection) {
        MetadataConnectionPool.shared.closeAll(connectionId: connection.id)
        DatabaseManager.shared.removeSession(for: connection.id)
    }

    private func stageEditAndCreate(on session: StructureEditingSession) {
        var staged = StagedTriggerChanges.editing(
            nil, existing: "trg_a", originalDefinition: Self.original, sql: Self.edited, databaseType: .mysql, in: []
        )
        staged = StagedTriggerChanges.creating(Self.created, databaseType: .mysql, in: staged)
        session.changeManager.stageTriggers(staged, actionName: "Test")
    }

    @Test("Save runs a staged edit's drop and create, then a staged create, and clears them")
    func saveRunsBothStatements() async throws {
        let (session, pooled, connection) = try await makeSession()
        defer { tearDown(connection) }
        stageEditAndCreate(on: session)
        #expect(session.hasChanges)
        #expect(session.pendingChangeCount == 2)

        let outcome = await session.applyStagedChanges(coordinator: nil)

        #expect(outcome == .applied)
        #expect(pooled.executedQueries == ["DROP TRIGGER `trg_a`", Self.edited, Self.created])
        #expect(session.changeManager.stagedTriggers.isEmpty)
        #expect(!session.hasChanges)
        #expect(session.appliedVersion == 1)
    }

    @Test("Discard drops the staged triggers and runs nothing")
    func discardRestores() async throws {
        let (session, pooled, connection) = try await makeSession()
        defer { tearDown(connection) }
        stageEditAndCreate(on: session)

        session.discardChanges()

        #expect(session.changeManager.stagedTriggers.isEmpty)
        #expect(!session.hasChanges)
        #expect(await session.applyStagedChanges(coordinator: nil) == .nothingToApply)
        #expect(pooled.executedQueries.isEmpty)
    }

    @Test("A reload while triggers are staged waits, so their undo history stays")
    func reloadWaitsForStagedTriggers() async throws {
        let (session, _, connection) = try await makeSession()
        defer { tearDown(connection) }
        stageEditAndCreate(on: session)

        session.adoptFetchedBaseline()

        #expect(session.changeManager.stagedTriggers.count == 2)
        #expect(session.changeManager.canUndo)
        #expect(session.owesRefetch)
        session.changeManager.undo()
        #expect(session.changeManager.stagedTriggers.isEmpty)
    }

    // Through the runner rather than Save: Save reports the failure in an alert the unit host never answers.
    @Test("A trigger the server refuses stays staged with the ones after it; the ones before it are written")
    func failureKeepsTheRest() async throws {
        let (session, pooled, connection) = try await makeSession()
        defer { tearDown(connection) }
        var staged = StagedTriggerChanges.creating(Self.created, databaseType: .mysql, in: [])
        staged = StagedTriggerChanges.creating(
            "CREATE TRIGGER trg_bad AFTER DELETE ON users FOR EACH ROW SET @n = 2", databaseType: .mysql, in: staged
        )
        staged = StagedTriggerChanges.dropping("trg_old", entryID: nil, in: staged)
        pooled.failing = "trg_bad"

        let result = await session.applyStagedTriggers(staged)

        #expect(result.failure != nil)
        #expect(result.unapplied.map(\.name) == ["trg_bad", "trg_old"])
        #expect(pooled.executedQueries.first == Self.created)
        #expect(!pooled.executedQueries.contains { $0.contains("trg_old") })
    }

    @Test("A trigger that was saved but not disabled isn't sent again")
    func savedInPartLeavesTheStage() async throws {
        let (session, pooled, connection) = try await makeSession(type: .oracle)
        defer { tearDown(connection) }
        let create = "CREATE OR REPLACE TRIGGER trg_a BEFORE INSERT ON users FOR EACH ROW BEGIN NULL; END;"
        let staged = StagedTriggerChanges.creating(
            "\(create)\n/\nALTER TRIGGER trg_a DISABLE;", databaseType: .oracle, in: []
        )
        pooled.failing = "DISABLE"

        let result = await session.applyStagedTriggers(staged)

        #expect(result.failure?.failure.message?.contains("not disabled") == true)
        #expect(result.unapplied.isEmpty)
        #expect(pooled.executedQueries == [create, "ALTER TRIGGER trg_a DISABLE"])
    }
}
