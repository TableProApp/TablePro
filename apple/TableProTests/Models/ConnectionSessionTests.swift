import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct ConnectionSessionEquivalenceTests {
    // MARK: - Helpers

    private func makeSession(
        id: UUID = UUID(),
        database: String = "testdb",
        type: DatabaseType = .mysql,
        status: ConnectionStatus = .connected
    ) -> ConnectionSession {
        let connection = DatabaseConnection(
            id: id,
            name: "Test",
            database: database,
            type: type
        )
        var session = ConnectionSession(connection: connection)
        session.status = status
        return session
    }

    // MARK: - Equality

    @Test("Returns true for identical sessions")
    func identicalSessionsAreEquivalent() {
        let id = UUID()
        let a = makeSession(id: id, database: "mydb")
        let b = makeSession(id: id, database: "mydb")
        #expect(a.isContentViewEquivalent(to: b))
    }

    @Test("Returns true when only volatile fields change")
    func trueWhenOnlyVolatileFieldsChange() {
        let id = UUID()
        var a = makeSession(id: id, database: "mydb")
        var b = makeSession(id: id, database: "mydb")

        a.lastActiveAt = Date(timeIntervalSince1970: 1_000)
        b.lastActiveAt = Date(timeIntervalSince1970: 2_000)

        a.lastError = "something"
        b.lastError = nil

        #expect(a.isContentViewEquivalent(to: b))
    }

    // MARK: - Inequality

    @Test("Returns false when database changes")
    func falseWhenDatabaseChanges() {
        let id = UUID()
        let a = makeSession(id: id, database: "db_a")
        let b = makeSession(id: id, database: "db_b")
        #expect(!a.isContentViewEquivalent(to: b))
    }

    @Test("Returns false when the database differs only in how it is spelled")
    func falseWhenDatabaseSpellingChanges() {
        let id = UUID()
        let a = makeSession(id: id, database: "/data/caf\u{E9}.duckdb", type: .duckdb)
        let b = makeSession(id: id, database: "/data/cafe\u{301}.duckdb", type: .duckdb)
        #expect(a.connection == b.connection)
        #expect(!a.isContentViewEquivalent(to: b))
    }

    @Test("Returns false when a connection field differs only in how it is spelled")
    func falseWhenFieldSpellingChanges() {
        let id = UUID()
        var a = makeSession(id: id, type: .duckdb)
        var b = makeSession(id: id, type: .duckdb)

        a.connection.additionalFields["duckdbFilePath"] = "/data/caf\u{E9}.duckdb"
        b.connection.additionalFields["duckdbFilePath"] = "/data/cafe\u{301}.duckdb"

        #expect(a.connection == b.connection)
        #expect(!a.isContentViewEquivalent(to: b))
    }

    @Test("Tables are excluded from equivalence (owned by SchemaService)")
    @MainActor
    func tablesAreExcludedFromEquivalence() async {
        let id = UUID()
        let a = makeSession(id: id)
        let b = makeSession(id: id)

        await SchemaService.shared.invalidate(connectionId: id)
        #expect(a.isContentViewEquivalent(to: b))
    }

    @Test("Returns false when status changes")
    func falseWhenStatusChanges() {
        let id = UUID()
        let a = makeSession(id: id, status: .connected)
        let b = makeSession(id: id, status: .disconnected)
        #expect(!a.isContentViewEquivalent(to: b))
    }

    @Test("Returns false when browseSchema changes")
    func falseWhenBrowseSchemaChanges() {
        let id = UUID()
        var a = makeSession(id: id)
        var b = makeSession(id: id)

        a.browseSchema = "public"
        b.browseSchema = "private"

        #expect(!a.isContentViewEquivalent(to: b))
    }

    @Test("Returns false when pendingTruncates change")
    func falseWhenPendingTruncatesChange() {
        let id = UUID()
        var a = makeSession(id: id)
        var b = makeSession(id: id)

        a.pendingTruncates = [TestFixtures.makeTableRef(name: "users")]
        b.pendingTruncates = []

        #expect(!a.isContentViewEquivalent(to: b))
    }

    @Test("Returns true when selectedTables change (ephemeral UI state)")
    func trueWhenSelectedTablesChange() {
        let id = UUID()
        var a = makeSession(id: id)
        var b = makeSession(id: id)

        a.selectedTables = [TestFixtures.makeTableRef(name: "users")]
        b.selectedTables = []

        #expect(a.isContentViewEquivalent(to: b))
    }
}

struct ConnectionSessionStateTests {
    private func makeSession(status: ConnectionStatus = .disconnected) -> ConnectionSession {
        let connection = TestFixtures.makeConnection()
        var session = ConnectionSession(connection: connection)
        session.status = status
        return session
    }

    @Test("isConnected returns true only for .connected")
    func isConnectedTrueWhenConnected() {
        var session = makeSession()
        session.status = .connected
        #expect(session.isConnected)
    }

    @Test("isConnected returns false for .disconnected")
    func isConnectedFalseWhenDisconnected() {
        let session = makeSession(status: .disconnected)
        #expect(!session.isConnected)
    }

    @Test("isConnected returns false for .connecting")
    func isConnectedFalseWhenConnecting() {
        let session = makeSession(status: .connecting)
        #expect(!session.isConnected)
    }

    @Test("isConnected returns false for .error")
    func isConnectedFalseWhenError() {
        let session = makeSession(status: .error("test error"))
        #expect(!session.isConnected)
    }

    @Test("clearCachedData clears selectedTables")
    func clearCachedDataClearsSelectedTables() {
        var session = makeSession()
        session.selectedTables = [TestFixtures.makeTableRef(name: "users")]
        session.clearCachedData()
        #expect(session.selectedTables.isEmpty)
    }

    @Test("clearCachedData clears pendingTruncates")
    func clearCachedDataClearsPendingTruncates() {
        var session = makeSession()
        session.pendingTruncates = [TestFixtures.makeTableRef(name: "users"), TestFixtures.makeTableRef(name: "orders")]
        session.clearCachedData()
        #expect(session.pendingTruncates.isEmpty)
    }

    @Test("clearCachedData clears pendingDeletes")
    func clearCachedDataClearsPendingDeletes() {
        var session = makeSession()
        session.pendingDeletes = [TestFixtures.makeTableRef(name: "users"), TestFixtures.makeTableRef(name: "orders")]
        session.clearCachedData()
        #expect(session.pendingDeletes.isEmpty)
    }

    @Test("clearCachedData clears tableOperationOptions")
    func clearCachedDataClearsTableOperationOptions() {
        var session = makeSession()
        session.tableOperationOptions = [TestFixtures.makeTableRef(name: "users"): TableOperationOptions()]
        session.clearCachedData()
        #expect(session.tableOperationOptions.isEmpty)
    }

    @Test("clearCachedData preserves connection and status")
    func clearCachedDataPreservesConnectionAndStatus() {
        let connection = TestFixtures.makeConnection(name: "Production")
        var session = ConnectionSession(connection: connection)
        session.status = .connected
        session.selectedTables = [TestFixtures.makeTableRef(name: "users")]
        session.clearCachedData()
        #expect(session.status == .connected)
        #expect(session.connection.id == connection.id)
    }

    @Test("markActive updates lastActiveAt")
    func markActiveUpdatesLastActiveAt() {
        var session = makeSession()
        session.lastActiveAt = .distantPast
        let before = Date()
        session.markActive()
        #expect(session.lastActiveAt >= before)
        #expect(session.lastActiveAt >= session.connectedAt)
    }

    @Test("id matches connection.id")
    func idMatchesConnectionId() {
        let connection = TestFixtures.makeConnection()
        let session = ConnectionSession(connection: connection)
        #expect(session.id == connection.id)
    }

    @Test("seeds safe mode from the connection's saved default")
    func seedsSafeModeFromConnection() {
        var connection = TestFixtures.makeConnection()
        connection.safeModeLevel = .readOnly
        let session = ConnectionSession(connection: connection)
        #expect(session.safeModeLevel == .readOnly)
    }

    @Test("session snapshots preserve inherited disabled and finite timeout states")
    func sessionPreservesTimeoutOverrides() {
        let overrides: [(connect: Int?, query: Int?, effectiveQuery: Int)] = [
            (nil, nil, 0),
            (12, 0, 0),
            (600, 45, 45)
        ]

        for override in overrides {
            var connection = TestFixtures.makeConnection()
            connection.connectTimeoutSeconds = override.connect
            connection.queryTimeoutSeconds = override.query

            var session = ConnectionSession(connection: connection)
            session.connection.database = "reconnected"

            #expect(session.connection.connectTimeoutSeconds == override.connect)
            #expect(session.connection.queryTimeoutSeconds == override.query)
            #expect(session.effectiveQueryTimeoutSeconds == override.effectiveQuery)
        }
    }

    @Test("clearCachedData preserves safe mode so reconnect keeps protection")
    func clearCachedDataPreservesSafeMode() {
        var connection = TestFixtures.makeConnection()
        connection.safeModeLevel = .silent
        var session = ConnectionSession(connection: connection)
        session.safeModeLevel = .readOnly
        session.clearCachedData()
        #expect(session.safeModeLevel == .readOnly)
    }
}
