//
//  DataTabEmptyStateTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct DataTabEmptyStateTests {
    private let fixtures = CoordinatorFixtures()

    private static let noRows = TableRows.from(
        queryRows: [[PluginCellValue]](),
        columns: ["id", "status"],
        columnTypes: [.integer(rawType: "INT"), .text(rawType: "TEXT")]
    )

    private func tableTab(_ change: (inout QueryTab) -> Void = { _ in }) -> QueryTab {
        var tab = QueryTab(title: "orders", query: "SELECT * FROM orders", tabType: .table, tableName: "orders")
        tab.execution.lastExecutedAt = Date()
        tab.display.resultsViewMode = .data
        change(&tab)
        return tab
    }

    private static func filtered(visible: Bool) -> TabFilterState {
        var state = TabFilterState(isVisible: visible)
        state.filters = [TableFilter(columnName: "status", filterOperator: .equal, value: "refunded")]
        return state.applyingCheckedRows()
    }

    @Test("A loaded table with no rows says No Rows and names the table")
    func loadedEmptyTableSaysNoRows() throws {
        let fixture = fixtures.make()
        let tab = fixture.addTab(tableTab(), rows: Self.noRows)

        let state = try #require(fixture.coordinator.gridEmptyState(for: tab))
        #expect(state.kind == .noRows)
        #expect(state.subject == "orders")
        #expect(state.offersImport == fixture.coordinator.canImportData)
    }

    @Test("A filter that left no rows says No Matching Rows, with Edit Filter only while the bar is hidden")
    func filteredToNothingSaysNoMatchingRows() throws {
        let fixture = fixtures.make()
        let hidden = fixture.addTab(tableTab { $0.filterState = Self.filtered(visible: false) }, rows: Self.noRows)
        let shown = fixture.addTab(tableTab { $0.filterState = Self.filtered(visible: true) }, rows: Self.noRows)

        let hiddenState = try #require(fixture.coordinator.gridEmptyState(for: hidden))
        let shownState = try #require(fixture.coordinator.gridEmptyState(for: shown))
        #expect(hiddenState.kind == .noMatchingRows)
        #expect(hiddenState.offersEditFilter)
        #expect(!shownState.offersEditFilter)
    }

    @Test("Nothing before the first load, after a failed one even once dismissed, on a later page, or on a query tab")
    func noStateWhereTheTableMayHaveRows() {
        let fixture = fixtures.make()
        let unloaded = fixture.addTab(tableTab { $0.execution.lastExecutedAt = nil }, rows: Self.noRows)
        let failed = fixture.addTab(tableTab { $0.execution.errorMessage = "no such table: orders" }, rows: Self.noRows)
        let laterPage = fixture.addTab(tableTab { $0.pagination.currentOffset = 1_000 }, rows: Self.noRows)
        let structure = fixture.addTab(tableTab { $0.display.resultsViewMode = .structure }, rows: Self.noRows)
        var queryTab = QueryTab(title: "Query 1", query: "SELECT 1 WHERE 0", tabType: .query)
        queryTab.execution.lastExecutedAt = Date()
        let query = fixture.addTab(queryTab, rows: Self.noRows)

        let dismissedFailure = fixture.addTab(tableTab(), rows: TableRows())

        for tab in [unloaded, failed, laterPage, structure, query, dismissedFailure] {
            #expect(fixture.coordinator.gridEmptyState(for: tab) == nil, "\(tab.title)")
        }
    }

    @Test("Applying the tab's presentation hands its model the state")
    func presentationCarriesTheState() throws {
        let fixture = fixtures.make()
        let tab = fixture.addTab(tableTab(), rows: Self.noRows)
        let model = fixture.coordinator.gridModel(forTab: tab.id)
        model.emptyState = nil

        fixture.coordinator.applyGridPresentation(fixture.coordinator.gridPresentation(for: tab))

        #expect(model.emptyState?.kind == .noRows)
    }
}
