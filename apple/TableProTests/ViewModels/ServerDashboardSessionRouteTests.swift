//
//  ServerDashboardSessionRouteTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import TableProUIModels
import Testing

@MainActor
struct ServerDashboardSessionRouteTests {
    private struct Fixture {
        let connection: DatabaseConnection
        let driver: MockDatabaseDriver
        let viewModel: ServerDashboardViewModel
    }

    // No database chosen, so the metadata route is the session itself, where a plain read would otherwise
    // move an open transaction's confirmation.
    private func makeServerScopedFixture(gate: any ExecutionGate = AlwaysAllowGate()) -> Fixture {
        let connection = TestFixtures.makeConnection(database: "", type: .mysql)
        let driver = MockDatabaseDriver(connection: connection)
        driver.sessionTransactionStateToReturn = .inTransaction
        var session = ConnectionSession(connection: connection, driver: driver)
        session.status = .connected
        DatabaseManager.shared.injectSession(session, for: connection.id)
        let viewModel = ServerDashboardViewModel(
            connectionId: connection.id, databaseType: .mysql, services: .live, gate: gate
        )
        viewModel.refreshInterval = .off
        return Fixture(connection: connection, driver: driver, viewModel: viewModel)
    }

    @Test("A refresh read on the session leaves an open transaction's confirmation current")
    func refreshKeepsAnOpenConfirmation() async throws {
        let fixture = makeServerScopedFixture()
        defer { DatabaseManager.shared.removeSession(for: fixture.connection.id) }
        let manager = DatabaseManager.shared
        let scope = try #require(manager.browseScope(for: fixture.connection.id))
        #expect(manager.metadataRoute(for: scope) == .sessionDriver)

        fixture.viewModel.startAutoRefresh()
        await fixture.viewModel.refreshNow()
        #expect(!fixture.driver.executedQueries.isEmpty)
        let hold = try #require(manager.sessionTransactions.holds(for: fixture.connection.id).first)
        let revision = manager.sessionTransactions.turnRevision(for: fixture.connection.id)

        await fixture.viewModel.refreshNow()

        #expect(manager.sessionTransactions.turnRevision(for: fixture.connection.id) == revision)
        #expect(manager.sessionTransactions.isCurrent(hold))
        fixture.viewModel.stopAutoRefresh()
    }

    private struct PooledFixture {
        let connection: DatabaseConnection
        let sessionDriver: MockDatabaseDriver
    }

    private func makePooledSession() throws -> PooledFixture {
        let connection = TestFixtures.makeConnection(database: "shop", type: .mysql)
        let sessionDriver = MockDatabaseDriver(connection: connection)
        var session = ConnectionSession(connection: connection, driver: sessionDriver)
        session.status = .connected
        session.browseDatabase = "shop"
        DatabaseManager.shared.injectSession(session, for: connection.id)
        let scope = try #require(DatabaseManager.shared.browseScope(for: connection.id))
        #expect(DatabaseManager.shared.metadataRoute(for: scope).isPooled)
        return PooledFixture(connection: connection, sessionDriver: sessionDriver)
    }

    // Holds the session's turn for the body, the way a running query tab does, so the session reads as busy.
    private func withBusySession(_ connectionId: UUID, _ body: () async throws -> Void) async throws {
        let manager = DatabaseManager.shared
        let acquired = AsyncGate()
        let release = AsyncGate()
        let holder = Task { @MainActor in
            try await manager.sessionDriverGate.withExclusiveAccess(manager.browsedGateKey(for: connectionId)) {
                await acquired.open()
                await release.wait()
            }
        }
        await acquired.wait()
        let outcome: Result<Void, Error>
        do {
            try await body()
            outcome = .success(())
        } catch {
            outcome = .failure(error)
        }
        await release.open()
        try await holder.value
        try outcome.get()
    }

    @Test("Cancel on an idle pooled session runs on the session itself and opens no new connection")
    func idlePooledCancelUsesTheSession() async throws {
        let fixture = try makePooledSession()
        defer { DatabaseManager.shared.removeSession(for: fixture.connection.id) }

        var openedDedicated = false
        let viewModel = ServerDashboardViewModel(
            connectionId: fixture.connection.id,
            databaseType: .mysql,
            services: .live,
            gate: AlwaysAllowGate(),
            openDedicatedDriver: { _ in openedDedicated = true; return MockDatabaseDriver(connection: fixture.connection) }
        )

        viewModel.confirmCancelQuery(DashboardSession(
            id: "42", user: "app", database: "shop", state: "executing", durationSeconds: 3, duration: "3s",
            query: "SELECT SLEEP(3)"
        ))
        await viewModel.executeCancelQuery()

        #expect(fixture.sessionDriver.executedQueries.contains("KILL QUERY 42"))
        #expect(!openedDedicated)
        #expect(viewModel.actionError == nil)
    }

    @Test("Cancel on a busy pooled session runs on a connection no other work shares, not the session")
    func busyPooledCancelUsesADedicatedConnection() async throws {
        let fixture = try makePooledSession()
        defer { DatabaseManager.shared.removeSession(for: fixture.connection.id) }

        let dedicated = MockDatabaseDriver(connection: fixture.connection)
        let viewModel = ServerDashboardViewModel(
            connectionId: fixture.connection.id,
            databaseType: .mysql,
            services: .live,
            gate: AlwaysAllowGate(),
            openDedicatedDriver: { _ in dedicated }
        )

        try await withBusySession(fixture.connection.id) {
            viewModel.confirmCancelQuery(DashboardSession(
                id: "42", user: "app", database: "shop", state: "executing", durationSeconds: 3, duration: "3s",
                query: "SELECT SLEEP(3)"
            ))
            await viewModel.executeCancelQuery()
        }

        #expect(dedicated.executedQueries.contains("KILL QUERY 42"))
        #expect(!fixture.sessionDriver.executedQueries.contains("KILL QUERY 42"))
        #expect(dedicated.disconnectCallCount == 1)
        #expect(viewModel.actionError == nil)
    }

    @Test("A busy pooled session reports failure when no connection of its own can be opened, rather than queue behind the tab")
    func busyPooledActionReportsFailureWithoutADedicatedConnection() async throws {
        struct NoSpareConnection: Error {}
        let fixture = try makePooledSession()
        defer { DatabaseManager.shared.removeSession(for: fixture.connection.id) }

        let viewModel = ServerDashboardViewModel(
            connectionId: fixture.connection.id,
            databaseType: .mysql,
            services: .live,
            gate: AlwaysAllowGate(),
            openDedicatedDriver: { _ in throw NoSpareConnection() }
        )

        try await withBusySession(fixture.connection.id) {
            viewModel.confirmKillSession(DashboardSession(
                id: "42", user: "app", database: "shop", state: "executing", durationSeconds: 3, duration: "3s",
                query: "SELECT SLEEP(3)"
            ))
            await viewModel.executeKillSession()
        }

        #expect(!fixture.sessionDriver.executedQueries.contains("KILL 42"))
        #expect(viewModel.actionError?.title == String(localized: "Couldn't Terminate the Session"))
    }

    private static let runningSession = DashboardSession(
        id: "42", user: "app", database: "shop", state: "executing", durationSeconds: 3, duration: "3s",
        query: "SELECT SLEEP(3)"
    )

    @Test("At Read-Only Terminate and Stop Query send nothing and say why, and both are unavailable")
    func readOnlyStopsSessionActions() async throws {
        // Read-Only refuses before the gate would ask anything.
        let fixture = makeServerScopedFixture(gate: ExecutionGateProvider.shared)
        let manager = DatabaseManager.shared
        defer { manager.removeSession(for: fixture.connection.id) }
        let viewModel = fixture.viewModel
        #expect(viewModel.canKill(Self.runningSession))
        #expect(viewModel.canCancel(Self.runningSession))

        // The level changes under an open dashboard, as the toolbar's Safe Mode list changes it.
        var session = try #require(manager.session(for: fixture.connection.id))
        session.connection.preferredSafeModeLevel = .readOnly
        manager.setSession(session, for: fixture.connection.id)

        #expect(viewModel.isReadOnly)
        #expect(!viewModel.canKill(Self.runningSession))
        #expect(!viewModel.canCancel(Self.runningSession))

        viewModel.confirmKillSession(Self.runningSession)
        await viewModel.executeKillSession()
        #expect(viewModel.actionError?.message == DefaultExecutionGate.readOnlyWriteRefusal)
        viewModel.actionError = nil
        viewModel.confirmCancelQuery(Self.runningSession)
        await viewModel.executeCancelQuery()
        #expect(viewModel.actionError?.message == DefaultExecutionGate.readOnlyWriteRefusal)
        #expect(!fixture.driver.executedQueries.contains { $0.hasPrefix("KILL") })
    }

    @Test("The gate gets the statement as a write the person already confirmed, once per action")
    func sessionActionsAskTheGateOnce() async throws {
        let connection = TestFixtures.makeConnection(database: "", type: .mysql)
        let driver = MockDatabaseDriver(connection: connection)
        var session = ConnectionSession(connection: connection, driver: driver)
        session.status = .connected
        DatabaseManager.shared.injectSession(session, for: connection.id)
        defer { DatabaseManager.shared.removeSession(for: connection.id) }
        let gate = RequestRecordingGate(allows: true)
        let viewModel = ServerDashboardViewModel(
            connectionId: connection.id, databaseType: .mysql, services: .live, gate: gate
        )

        viewModel.confirmKillSession(Self.runningSession)
        await viewModel.executeKillSession()

        let requests = await gate.requests
        #expect(requests.map(\.sql) == ["KILL 42"])
        #expect(requests.first?.kind.declaresWrite == true)
        #expect(requests.first?.capabilities.contains(.confirmationPreCleared) == true)
        #expect(requests.first?.capabilities.contains(.preCleared) == false)
        #expect(driver.executedQueries.contains("KILL 42"))
    }

    @Test("Stop Query stops nothing once the session runs another query than the one confirmed")
    func cancelLeavesAnotherQueryAlone() async throws {
        let fixture = makeServerScopedFixture()
        defer { DatabaseManager.shared.removeSession(for: fixture.connection.id) }
        let viewModel = fixture.viewModel
        viewModel.board.sessions = [Self.runningSession]
        viewModel.confirmCancelQuery(Self.runningSession)
        viewModel.board.sessions = [DashboardSession(
            id: "42", user: "app", database: "shop", state: "executing", durationSeconds: 0, duration: "0s",
            query: "UPDATE orders SET total = 0 WHERE id = 7"
        )]

        await viewModel.executeCancelQuery()

        #expect(!fixture.driver.executedQueries.contains("KILL QUERY 42"))
        #expect(viewModel.actionError?.message.contains("42") == true)
        #expect(viewModel.actionError?.title == String(localized: "Couldn't Stop the Query"))
    }

    @Test("A PostgreSQL session that ended before Terminate reached it is reported, not counted as stopped")
    func terminateReportsASessionThatHadEnded() async throws {
        let connection = TestFixtures.makeConnection(database: "", type: .postgresql)
        let driver = MockDatabaseDriver(connection: connection)
        var session = ConnectionSession(connection: connection, driver: driver)
        session.status = .connected
        DatabaseManager.shared.injectSession(session, for: connection.id)
        defer { DatabaseManager.shared.removeSession(for: connection.id) }
        let viewModel = ServerDashboardViewModel(connectionId: connection.id, databaseType: .postgresql, services: .live, gate: AlwaysAllowGate())
        driver.executeResultToReturn = QueryResult(
            columns: ["pg_terminate_backend"],
            columnTypes: [],
            rows: [[.text("f")]],
            rowsAffected: 0,
            executionTime: 0,
            error: nil
        )

        viewModel.confirmKillSession(DashboardSession(
            id: "42", user: "app", database: "shop", state: "active", durationSeconds: 3, duration: "3s",
            query: "SELECT pg_sleep(3)"
        ))
        await viewModel.executeKillSession()

        #expect(driver.executedQueries.first == "SELECT pg_catalog.pg_terminate_backend(42)")
        #expect(viewModel.actionError?.message.contains("42") == true)
    }

    @Test("Cancel on a server-scoped connection runs while a tab's statement holds the session's turn")
    func serverScopedCancelDoesNotWaitForTheSessionTurn() async throws {
        let fixture = makeServerScopedFixture()
        defer { DatabaseManager.shared.removeSession(for: fixture.connection.id) }
        let manager = DatabaseManager.shared

        let acquired = AsyncGate()
        let release = AsyncGate()
        let tab = Task { @MainActor in
            try await manager.sessionDriverGate.withExclusiveAccess(manager.browsedGateKey(for: fixture.connection.id)) {
                await acquired.open()
                await release.wait()
            }
        }
        await acquired.wait()

        fixture.viewModel.confirmCancelQuery(DashboardSession(
            id: "42", user: "app", database: "", state: "executing", durationSeconds: 3, duration: "3s",
            query: "SELECT SLEEP(3)"
        ))
        let cancel = Task { await fixture.viewModel.executeCancelQuery() }
        try await waitUntil { fixture.driver.executedQueries.contains("KILL QUERY 42") }

        await release.open()
        try await tab.value
        await cancel.value
        #expect(fixture.viewModel.actionError == nil)
    }
}
