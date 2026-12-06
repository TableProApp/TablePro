//
//  CommandActionsSelectLastTabTests.swift
//  TableProTests
//

import AppKit
import Foundation
import SwiftUI
@testable import TablePro
import Testing

// D-12: Command-9 selects the last tab, as in Safari, whatever the count; Command-1 to 8 keep their positions.
@MainActor
struct CommandActionsSelectLastTabTests {
    @MainActor
    private struct Fixture {
        let actions: MainContentCommandActions
        let coordinator: MainContentCoordinator
        let window: NSWindow

        var manager: QueryTabManager { coordinator.tabManager }
    }

    private func makeFixture(tabs: Int) -> Fixture {
        let connection = TestFixtures.makeConnection(database: "db_a")
        let state = SessionStateFactory.create(connection: connection, payload: nil)
        let coordinator = state.coordinator

        var selectedTables: Set<DatabaseTreeTableRef> = []
        var pendingTruncates: Set<DatabaseTreeTableRef> = []
        var pendingDeletes: Set<DatabaseTreeTableRef> = []
        var tableOperationOptions: [DatabaseTreeTableRef: TableOperationOptions] = [:]

        let actions = MainContentCommandActions(
            coordinator: coordinator,
            connection: connection,
            selectedTables: Binding(get: { selectedTables }, set: { selectedTables = $0 }),
            pendingTruncates: Binding(get: { pendingTruncates }, set: { pendingTruncates = $0 }),
            pendingDeletes: Binding(get: { pendingDeletes }, set: { pendingDeletes = $0 }),
            tableOperationOptions: Binding(
                get: { tableOperationOptions },
                set: { tableOperationOptions = $0 }
            ),
            trailingPaneState: TrailingPaneState()
        )

        let window = NSWindow()
        window.isReleasedWhenClosed = false
        coordinator.contentWindow = window
        actions.window = window

        for index in 0..<tabs {
            coordinator.tabManager.addTab(initialQuery: "SELECT \(index)", databaseName: "db_a")
        }
        coordinator.tabManager.selectedTabId = coordinator.tabManager.visibleTabs.first?.id
        return Fixture(actions: actions, coordinator: coordinator, window: window)
    }

    @Test("Select Last Tab picks the tenth of ten tabs, not the ninth")
    func selectsTheLastOfTen() throws {
        let fixture = makeFixture(tabs: 10)
        defer { fixture.coordinator.teardown() }
        let strip = fixture.manager.visibleTabs
        try #require(strip.count == 10)

        fixture.actions.selectLastTab()

        #expect(fixture.manager.selectedTabId == strip[9].id)
    }

    @Test("Select Last Tab picks the last of three, where Command-9 used to do nothing")
    func selectsTheLastOfThree() throws {
        let fixture = makeFixture(tabs: 3)
        defer { fixture.coordinator.teardown() }
        let strip = fixture.manager.visibleTabs
        try #require(strip.count == 3)

        fixture.actions.selectLastTab()

        #expect(fixture.manager.selectedTabId == strip[2].id)
    }

    @Test("Select Tab N still selects the Nth tab")
    func numberedSelectsItsPosition() throws {
        let fixture = makeFixture(tabs: 10)
        defer { fixture.coordinator.teardown() }
        let strip = fixture.manager.visibleTabs
        try #require(strip.count == 10)

        fixture.actions.selectTab(number: 8)

        #expect(fixture.manager.selectedTabId == strip[7].id)
    }
}
