//
//  TabPendingChangesObservationTests.swift
//  TableProTests
//

import Combine
import Foundation
@testable import TablePro
import TableProTestSupport
import Testing

@MainActor
struct TabPendingChangesObservationTests {
    private func makeCreateTableTab() -> (MainContentCoordinator, QueryTab) {
        let coordinator = SessionStateFactory.create(connection: TestFixtures.makeConnection(), payload: nil).coordinator
        coordinator.tabManager.addTab(initialQuery: "", databaseName: "db_a")
        let index = coordinator.tabManager.selectedTabIndex ?? 0
        coordinator.tabManager.tabs[index].tabType = .createTable
        return (coordinator, coordinator.tabManager.tabs[index])
    }

    // The toolbar's pending flag waits for a draft it can create; the tab's dot must not.
    @Test("A Create Table draft that holds work before it can be created dots its tab")
    func draftWorkReachesTheStrip() async throws {
        let (coordinator, tab) = makeCreateTableTab()
        defer { coordinator.teardown() }
        let observation = TabPendingChangesObservation(owner: coordinator)
        var changes = 0
        let sink = observation.objectWillChange.sink { changes += 1 }
        defer { sink.cancel() }

        let draft = CreateTableDraft(connection: TestFixtures.makeConnection(), scope: nil)
        coordinator.createTableDrafts[tab.id] = draft
        draft.tableName = "invoices"
        coordinator.refreshUnsavedIndicator()
        try await waitUntil { changes > 0 }

        #expect(!draft.isReadyToCreate)
        #expect(!coordinator.toolbarState.hasPendingChanges)
        #expect(changes == 1)
        #expect(observation.hasPendingChanges(tab))

        // A refresh that changes nothing stays quiet: only the clearing one behind it reaches the strip.
        coordinator.refreshUnsavedIndicator()
        draft.tableName = ""
        coordinator.refreshUnsavedIndicator()
        try await waitUntil { changes > 1 }
        #expect(changes == 2)
        #expect(!observation.hasPendingChanges(tab))
    }
}
