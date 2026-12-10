//
//  LostConnectionErrorTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

@MainActor
struct LostConnectionErrorTests {
    @Test("A failure while the session is gone is marked as the outage, and a reconnect clears it")
    func outageErrorClearsOnReconnect() throws {
        let fixture = CoordinatorFixture()
        let tab = fixture.addTab(QueryTab(title: "Query 1", query: "SELECT 1", tabType: .query))
        #expect(fixture.coordinator.connectionIsLost)

        fixture.coordinator.queryExecutionCoordinator.presentTabFailure(
            "Not connected to database",
            announcing: "Not connected to database",
            onTab: tab.id
        )
        let failed = try #require(fixture.tabManager.tabs.first { $0.id == tab.id })
        #expect(failed.shownError?.message == "Not connected to database")

        fixture.coordinator.clearLostConnectionErrors()

        let cleared = try #require(fixture.tabManager.tabs.first { $0.id == tab.id })
        #expect(cleared.shownError == nil)
    }

    @Test("A failure that replaced the outage's error stays after the reconnect")
    func laterFailureStays() {
        var state = TabExecutionState()
        state.failBecauseConnectionIsLost("Not connected to database")
        state.errorMessage = "no such table: prodcts"

        state.clearLostConnectionError()

        #expect(state.errorMessage == "no such table: prodcts")
        #expect(state.lostConnectionError == nil)
    }

    @Test("An ordinary failure is left alone")
    func ordinaryFailureStays() {
        var state = TabExecutionState()
        state.errorMessage = "syntax error at or near \"SELEC\""

        state.clearLostConnectionError()

        #expect(state.errorMessage == "syntax error at or near \"SELEC\"")
    }
}
