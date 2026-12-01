//
//  DashboardTileSessionTurnTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import Testing

@MainActor
struct DashboardTileSessionTurnTests {
    private static let saved = ServerDashboardFixture.saved

    // A tab moves the shared driver to its own schema in its turn and leaves it there.
    @Test("A tile waits for the session's turn and runs in the schema the gate was asked about")
    func tileRunsInItsTurnPinnedToTheCheckedSchema() async throws {
        let fixture = try ServerDashboardFixture(checked: "hr")
        defer { DatabaseManager.shared.removeSession(for: fixture.connection.id) }
        let driver = fixture.driver

        let acquired = AsyncGate()
        let release = AsyncGate()
        let tab = Task { @MainActor in
            try await DatabaseManager.shared.sessionDriverGate.withExclusiveAccess(
                DatabaseManager.shared.browsedGateKey(for: fixture.connection.id)
            ) {
                driver.currentSchema = "sales"
                await acquired.open()
                await release.wait()
            }
        }
        await acquired.wait()

        let refresh = Task { await fixture.viewModel.tileBoard.refresh(force: true) }
        try await waitUntil { DatabaseManager.shared.sessionDriverGate.waiterCount(for: fixture.connection.id) >= 1 }
        #expect(driver.executedQueries.isEmpty)

        await release.open()
        try await tab.value
        await refresh.value

        #expect(driver.executedQueries.contains(Self.saved.query))
        #expect(driver.currentSchema == "hr")
    }

    @Test("Cancelling a tile's run cancels its statement on the server")
    func cancelledTileStopsOnTheServer() async throws {
        let fixture = try ServerDashboardFixture(checked: "hr")
        defer { DatabaseManager.shared.removeSession(for: fixture.connection.id) }
        let driver = fixture.driver
        let held = AsyncGate()
        driver.executeGate = held

        let refresh = Task { await fixture.viewModel.tileBoard.refresh(force: true) }
        try await waitUntil { driver.executedQueries.contains(Self.saved.query) }
        refresh.cancel()
        try await waitUntil { driver.cancelQueryCallCount >= 1 }

        await held.open()
        await refresh.value
    }
}
