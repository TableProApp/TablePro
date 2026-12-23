//
//  FilterCommitRefusalTests.swift
//  TableProTests
//

import Foundation
import TableProUIModels
import Testing

@testable import TablePro

@MainActor
struct FilterCommitRefusalTests {
    @Test("A filter the engine cannot build leaves the page, the query and the running filters as they were")
    func refusedFilterKeepsThePage() throws {
        let tabManager = QueryTabManager()
        let coordinator = MainContentCoordinator(
            connection: TestFixtures.makeConnection(type: .etcd),
            tabManager: tabManager,
            toolbarState: ConnectionToolbarState()
        )
        var tab = QueryTab(title: "(root)", query: "page three", tabType: .table, tableName: "(root)")
        tab.pagination.totalRowCount = 10_000
        tab.pagination.goToPage(3)
        tab.filterState.filters = [TestFixtures.makeTableFilter(column: "Value", op: .contains, value: "on")]
        tabManager.tabs.append(tab)
        tabManager.selectedTabId = tab.id
        let pageThree = tab.pagination
        try #require(pageThree.currentPage == 3)

        coordinator.filterCoordinator.applyCheckedFilters()

        let refused = try #require(tabManager.tabs.first)
        #expect(refused.execution.errorMessage == String(localized: "This database cannot filter rows with these conditions."))
        #expect(refused.pagination.currentPage == pageThree.currentPage)
        #expect(refused.pagination.currentOffset == pageThree.currentOffset)
        #expect(refused.content.query == "page three")
        #expect(refused.filterState.applied == nil)
        #expect(refused.filterState.filters.count == 1)
    }

    @Test("A SQL clause the boundary check refuses is reported with its reason and never runs")
    func refusedRawConditionNamesTheReason() throws {
        let tabManager = QueryTabManager()
        let coordinator = MainContentCoordinator(
            connection: TestFixtures.makeConnection(type: .mysql),
            tabManager: tabManager,
            toolbarState: ConnectionToolbarState()
        )
        var tab = QueryTab(title: "users", query: "unfiltered", tabType: .table, tableName: "users")
        tab.filterState.filters = [TableFilter.rawCondition("status = 'a' -- temp")]
        tab.filterState.mode = .raw
        tabManager.tabs.append(tab)
        tabManager.selectedTabId = tab.id

        coordinator.filterCoordinator.applyCheckedFilters()

        let refused = try #require(tabManager.tabs.first)
        #expect(
            refused.execution.errorMessage
                == String(localized: "A raw SQL filter must be one condition: no comment, no second statement, and every quote and parenthesis closed.")
        )
        #expect(refused.content.query == "unfiltered")
        #expect(refused.filterState.applied == nil)
        #expect(refused.filterState.filters.count == 1)
    }

    // The menu does not offer it here, but a saved filter, a link and an older version's tab can still carry one.
    @Test("A regex on an engine without one says so and never runs as contains")
    func refusedRegexNamesTheReason() throws {
        let tabManager = QueryTabManager()
        let coordinator = MainContentCoordinator(
            connection: TestFixtures.makeConnection(type: .sqlite),
            tabManager: tabManager,
            toolbarState: ConnectionToolbarState()
        )
        defer { coordinator.teardown() }
        var tab = QueryTab(title: "users", query: "unfiltered", tabType: .table, tableName: "users")
        tab.filterState.filters = [TestFixtures.makeTableFilter(column: "name", op: .regex, value: "^a.c$")]
        tabManager.tabs.append(tab)
        tabManager.selectedTabId = tab.id

        coordinator.filterCoordinator.applyCheckedFilters()

        let refused = try #require(tabManager.tabs.first)
        let message = try #require(refused.execution.errorMessage)
        #expect(message.contains("SQLite"))
        #expect(message.contains("(regex)"))
        #expect(refused.content.query == "unfiltered")
        #expect(refused.filterState.applied == nil)
        #expect(coordinator.filterCoordinator.generateFilterPreviewSQL(databaseType: .sqlite) == "-- \(message)")
    }

    @Test("A refused SQL clause keeps the conditions that were running")
    func refusedApplyKeepsWhatRan() throws {
        let tabManager = QueryTabManager()
        let coordinator = MainContentCoordinator(
            connection: TestFixtures.makeConnection(type: .mysql),
            tabManager: tabManager,
            toolbarState: ConnectionToolbarState()
        )
        defer { coordinator.teardown() }
        let running = TestFixtures.makeTableFilter(column: "status", op: .equal, value: "paid")
        var tab = QueryTab(title: "users", query: "filtered by status", tabType: .table, tableName: "users")
        tab.filterState.filters = [running, TableFilter.rawCondition("status = 'a' -- temp")]
        tab.filterState.applied = .checkedRows(of: [running], logicMode: .and)
        tab.filterState.mode = .raw
        tabManager.tabs.append(tab)
        tabManager.selectedTabId = tab.id

        coordinator.filterCoordinator.applyCheckedFilters()

        let refused = try #require(tabManager.tabs.first)
        #expect(refused.execution.errorMessage != nil)
        #expect(refused.content.query == "filtered by status")
        #expect(refused.filterState.applied == tab.filterState.applied)
        #expect(refused.filterState.filters == tab.filterState.filters)
    }
}
