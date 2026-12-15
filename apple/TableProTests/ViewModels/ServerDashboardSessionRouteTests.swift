//
//  ServerDashboardSessionRouteTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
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
    private func makeServerScopedFixture() -> Fixture {
        let connection = TestFixtures.makeConnection(database: "", type: .mysql)
        let driver = MockDatabaseDriver(connection: connection)
        driver.sessionTransactionStateToReturn = .inTransaction
        var session = ConnectionSession(connection: connection, driver: driver)
        session.status = .connected
        DatabaseManager.shared.injectSession(session, for: connection.id)
        let viewModel = ServerDashboardViewModel(connectionId: connection.id, databaseType: .mysql, services: .live)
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
        #expect(viewModel.actionError != nil)
    }

    @Test("A PostgreSQL session that ended before Terminate reached it is reported, not counted as stopped")
    func terminateReportsASessionThatHadEnded() async throws {
        let connection = TestFixtures.makeConnection(database: "", type: .postgresql)
        let driver = MockDatabaseDriver(connection: connection)
        var session = ConnectionSession(connection: connection, driver: driver)
        session.status = .connected
        DatabaseManager.shared.injectSession(session, for: connection.id)
        defer { DatabaseManager.shared.removeSession(for: connection.id) }
        let viewModel = ServerDashboardViewModel(connectionId: connection.id, databaseType: .postgresql, services: .live)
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
        #expect(viewModel.actionError?.contains("42") == true)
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
