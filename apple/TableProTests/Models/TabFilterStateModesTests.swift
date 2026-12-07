//
//  TabFilterStateModesTests.swift
//  TableProTests
//
//  The bar runs either its conditions or its clause. Neither mode is stored: the clause runs as the
//  one row applied alone, which is also how the previous stable reads it back.
//

import Foundation
import TableProPluginKit
@testable import TablePro
import TableProUIModels
import Testing

@MainActor
struct TabFilterStateModesTests {
    private let name = TableFilter(columnName: "name", filterOperator: .equal, value: "Ada")
    private let city = TableFilter(columnName: "city", filterOperator: .equal, value: "Paris")
    private let clause = TableFilter.rawCondition("id > 1")

    private func state(_ filters: [TableFilter], mode: FilterBarMode = .conditions) -> TabFilterState {
        var state = TabFilterState(isVisible: true)
        state.filters = filters
        state.mode = mode
        return state
    }

    @Test("Apply in Conditions runs the checked conditions and never the clause")
    func conditionsLeaveTheClauseOut() throws {
        let applied = try #require(state([name, clause, city]).applyingCheckedRows().applied)
        #expect(applied.filters.map(\.id) == [name.id, city.id])
        #expect(applied.aloneFilterID == nil)
    }

    @Test("Apply on the clause runs it alone, whatever the condition checkboxes say")
    func clauseRunsAlone() throws {
        var unchecked = clause
        unchecked.isEnabled = false
        let next = state([name, unchecked], mode: .raw).applyingCheckedRows()
        let applied = try #require(next.applied)
        #expect(applied.filters.map(\.id) == [clause.id])
        #expect(applied.aloneFilterID == clause.id)
        #expect(next.status == .appliedAlone)
        #expect(next.applyingCurrentMode().applied == applied)
    }

    @Test("An empty clause applies nothing")
    func emptyClauseAppliesNothing() {
        let next = state([name, .rawCondition("  ")], mode: .raw)
        #expect(next.checkedApplication == nil)
        #expect(!next.canApplyCheckedRows)
        #expect(next.status == .empty)
    }

    @Test("Switching mode without applying shows changes not applied")
    func modeSwitchIsAnEdit() {
        var next = state([name, clause]).applyingCheckedRows()
        next.mode = .raw
        #expect(next.status == .changesNotApplied)
        next.mode = .conditions
        #expect(next.status == .applied)
    }

    @Test("Typing in the clause field makes the clause, then edits it in place")
    func clauseTextMakesOneRow() {
        var next = state([name], mode: .raw)
        next.rawClauseText = ""
        #expect(next.filters == [name])

        next.rawClauseText = "id > 1"
        next.rawClauseText = "id > 2"
        #expect(next.filters.count == 2)
        #expect(next.rawClause?.value == "id > 2")
        #expect(next.conditionRows == [name])
    }

    @Test("The mode follows what ran, else a draft holding only the clause, else nothing")
    func modeFromWhatRan() throws {
        let clauseAlone = try #require(AppliedFilters.alone(clause, logicMode: .and))
        let conditions = try #require(AppliedFilters.checkedRows(of: [name], logicMode: .and))
        #expect(TabFilterState.mode(ranBy: clauseAlone, draft: [name, clause]) == .raw)
        #expect(TabFilterState.mode(ranBy: conditions, draft: [clause]) == .conditions)
        #expect(TabFilterState.mode(ranBy: nil, draft: [clause]) == .raw)
        #expect(TabFilterState.mode(ranBy: nil, draft: [name, clause]) == .conditions)
        #expect(TabFilterState.mode(ranBy: nil, draft: []) == nil)
    }

    @Test("A clause the previous stable saved as all checked rows restores on the clause")
    func previousStableClauseRestoresInClauseMode() throws {
        let saved = PersistedFilterState(filters: [clause], logicMode: .and, isApplied: true)
        let settings = FilterSettings(restoreBehavior: .restoreAndApply)
        let restored = FilterCoordinator.resolvedRestoredState(settings: settings, saved: saved, current: TabFilterState())
        #expect(restored.mode == .raw)
        #expect(restored.applied?.filters.map(\.id) == [clause.id])
        #expect(restored.aloneFilterID == clause.id)
        #expect(!restored.hasUnappliedChanges)
    }

    // Apply ran the first clause alone and dropped the rest.
    @Test("Two clauses the previous stable ran restore as one clause that runs them both")
    func previousStableClausesMerge() throws {
        var second = TableFilter.rawCondition("city = 'Paris'")
        second.isEnabled = true
        let saved = PersistedFilterState(filters: [clause, second], logicMode: .and, isApplied: true)
        let restored = FilterCoordinator.resolvedRestoredState(
            settings: FilterSettings(restoreBehavior: .restoreAndApply),
            saved: saved,
            current: TabFilterState()
        )
        #expect(restored.mode == .raw)
        #expect(restored.rawClauseText == "(id > 1) AND (city = 'Paris')")
        #expect(restored.applied?.filters.map(\.value) == ["(id > 1) AND (city = 'Paris')"])
        #expect(restored.status == .appliedAlone)
        #expect(restored.applyingCurrentMode().applied == restored.applied)
    }

    @Test("The clause saves as the one row applied alone, in the format the previous stable reads")
    func clauseSavesAsAloneRow() throws {
        let next = state([name, clause], mode: .raw).applyingCheckedRows()
        let data = try JSONEncoder().encode(next.persistedState)
        let object = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(object["isApplied"] as? Bool == true)
        let applied = try #require(object["applied"] as? [String: Any])
        #expect(applied["aloneFilterID"] as? String == clause.id.uuidString)
        let rows = try #require(applied["filters"] as? [[String: Any]])
        #expect(rows.first?["rawSQL"] as? String == "id > 1")

        let decoded = try JSONDecoder().decode(PersistedFilterState.self, from: data)
        let restored = FilterCoordinator.resolvedRestoredState(
            settings: FilterSettings(restoreBehavior: .restoreAndApply),
            saved: decoded,
            current: TabFilterState()
        )
        #expect(restored.mode == .raw)
        #expect(restored.status == .appliedAlone)
        #expect(restored.revertingEdit() == nil)
    }

    @Test("A condition row writes no any-column key, so stored filters keep their format")
    func conditionRowFormatUnchanged() throws {
        let data = try JSONEncoder().encode(name)
        let object = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(object["matchesAnyColumn"] == nil)
    }

    @Test("Escape reverts edits but not a blank row the bar added by itself")
    func revertIgnoresBlankRows() {
        var next = state([name]).applyingCheckedRows()
        next.markRevertPoint()
        next.filters.append(TableFilter(columnName: "city"))
        #expect(next.revertingEdit() == nil)

        next.filterLogicMode = .or
        #expect(next.revertingEdit()?.filterLogicMode == .and)
    }

    @Test("A cell's Filter menu under a running clause stops the clause and keeps it as a draft")
    func cellFilterLeavesTheClause() {
        let running = state([clause], mode: .raw).applyingCheckedRows()
        let next = TabFilterState.cellFilterState(running, adding: name)
        #expect(next.mode == .conditions)
        #expect(next.applied?.filters.map(\.columnName) == ["name"])
        #expect(next.rawClause?.value == "id > 1")
        #expect(next.filters.last?.isRawSQL == true)
    }

    @Test("Emptying the search field removes its row and leaves the bar as it was")
    func quickSearchKeepsVisibility() {
        var hidden = TabFilterState()
        hidden = hidden.quickSearching("paris")
        #expect(!hidden.isVisible)
        #expect(hidden.quickSearchText == "paris")
        #expect(hidden.applied?.filters.first?.matchesAnyColumn == true)

        var shown = hidden
        shown.isVisible = true
        let cleared = shown.quickSearching("   ")
        #expect(cleared.filters.isEmpty)
        #expect(cleared.applied == nil)
        #expect(cleared.isVisible)
    }
}
