//
//  TabFilterState+Editing.swift
//  TablePro
//

import Foundation
import SwiftUI
import TableProUIModels

internal extension TabFilterState {
    enum FilterMoveDirection {
        case up
        case down
    }

    struct FilterMove: Equatable {
        let source: IndexSet
        let destination: Int
    }

    // A condition row always names a column: the clause has a mode of its own.
    static func newFilter(
        settings: FilterSettings,
        columns: [String],
        primaryKeyColumn: String?,
        textColumns: Set<String> = []
    ) -> TableFilter {
        let columnName = settings.defaultColumn.columnName(columns: columns, primaryKeyColumn: primaryKeyColumn)
        return TableFilter(
            columnName: columnName,
            filterOperator: settings.defaultOperator.filterOperator(isTextColumn: textColumns.contains(columnName))
        )
    }

    // A row still on the operator its old column started with takes the one the new column starts with, so
    // picking a text column after the key column gives contains, not an exact match.
    static func followingColumnChange(
        from old: TableFilter,
        to new: TableFilter,
        settings: FilterSettings,
        textColumns: Set<String>
    ) -> TableFilter {
        guard old.columnName != new.columnName, !new.isRawSQL, !new.matchesAnyColumn,
              new.filterOperator == old.filterOperator else { return new }
        let operatorBefore = settings.defaultOperator.filterOperator(isTextColumn: textColumns.contains(old.columnName))
        guard old.isRawSQL || old.matchesAnyColumn || old.filterOperator == operatorBefore,
              old.isCaseSensitive == old.filterOperator.defaultIsCaseSensitive else { return new }
        let operatorAfter = settings.defaultOperator.filterOperator(isTextColumn: textColumns.contains(new.columnName))
        return new.selectingOperator(operatorAfter)
    }

    // The mode an empty bar opens in: Default Column set to the clause opens it on the clause.
    static func openingMode(settings: FilterSettings, modes: FilterBarModes) -> FilterBarMode {
        modes.resolving(settings.defaultColumn == .rawSQL ? .raw : .conditions)
    }

    // An empty bar opens on the mode Default Column names, unless the user just picked one, and Conditions starts with a
    // row to type in.
    mutating func prepareForEditing(
        settings: FilterSettings,
        modes: FilterBarModes,
        columns: [String],
        primaryKeyColumn: String?,
        textColumns: Set<String> = [],
        keepingMode: Bool
    ) {
        if !keepingMode, filters.isEmpty, applied == nil, revertPoint == nil {
            mode = Self.openingMode(settings: settings, modes: modes)
        } else {
            resolveMode(modes)
        }
        guard mode == .conditions, conditionRows.isEmpty, !columns.isEmpty else { return }
        addFilter(settings: settings, columns: columns, primaryKeyColumn: primaryKeyColumn, textColumns: textColumns)
    }

    // A row's add button puts the new row right under it, as NSRuleEditor does; without one it goes last.
    @discardableResult
    mutating func addFilter(
        settings: FilterSettings,
        columns: [String],
        primaryKeyColumn: String?,
        textColumns: Set<String> = [],
        after anchorID: UUID? = nil
    ) -> UUID {
        let filter = Self.newFilter(
            settings: settings,
            columns: columns,
            primaryKeyColumn: primaryKeyColumn,
            textColumns: textColumns
        )
        if let anchorID, let index = filters.firstIndex(where: { $0.id == anchorID }) {
            filters.insert(filter, at: index + 1)
        } else {
            appendCondition(filter)
        }
        return filter.id
    }

    mutating func addFilter(forColumn columnName: String, settings: FilterSettings, isTextColumn: Bool) {
        appendCondition(TableFilter(
            columnName: columnName,
            filterOperator: settings.defaultOperator.filterOperator(isTextColumn: isTextColumn)
        ))
        mode = .conditions
        isVisible = true
    }

    // Before the clause, so the clause stays last and moving a condition never trades places with it.
    private mutating func appendCondition(_ filter: TableFilter) {
        filters.insert(filter, at: filters.firstIndex(where: \.isRawSQL) ?? filters.endIndex)
    }

    static func crossColumnSearchFilters(term: String, columns: [String]) -> [TableFilter] {
        columns.map { column in
            TableFilter(columnName: column, filterOperator: .contains, value: term)
        }
    }

    // The search becomes the panel's rows, so a page turn reruns it and the reader can see and edit it.
    func searchingAllRows(term: String, columns: [String]) -> TabFilterState {
        var next = self
        next.filters = Self.crossColumnSearchFilters(term: term, columns: columns)
        next.filterLogicMode = .or
        next.mode = .conditions
        next.applied = .checkedRows(of: next.filters, logicMode: .or)
        next.isVisible = true
        return next
    }

    mutating func setReferenceFilters(_ reference: [TableFilter]) {
        filters = reference
        filterLogicMode = .and
        mode = .conditions
        applied = .checkedRows(of: filters, logicMode: .and)
        isVisible = true
    }

    @discardableResult
    mutating func duplicateFilter(_ filter: TableFilter) -> UUID {
        let copy = filter.duplicated()
        if let index = filters.firstIndex(where: { $0.id == filter.id }) {
            filters.insert(copy, at: index + 1)
        } else {
            filters.append(copy)
        }
        return copy.id
    }

    mutating func updateFilter(_ filter: TableFilter) {
        guard let index = filters.firstIndex(where: { $0.id == filter.id }) else { return }
        filters[index] = filter
    }

    func applyingCheckedRows() -> TabFilterState {
        var next = self
        next.applied = checkedApplication
        return next
    }

    func applyingAlone(_ filterID: UUID) -> TabFilterState? {
        guard let row = filters.first(where: { $0.id == filterID }),
              let alone = AppliedFilters.alone(row, logicMode: filterLogicMode) else { return nil }
        var next = self
        next.applied = alone
        return next
    }

    func applyingCurrentMode() -> TabFilterState {
        var next = self
        next.applied = applicationInCurrentMode
        return next
    }

    func turningOff() -> TabFilterState {
        var next = self
        next.applied = nil
        return next
    }

    // Removing a row stops only that row: the rest keep running as they ran, unapplied edits stay drafts.
    // The bar closes with its last condition.
    func removingFilter(_ filterID: UUID) -> TabFilterState {
        var next = self
        next.filters.removeAll { $0.id == filterID }
        next.applied = applied?.removing(filterID)
        if next.conditionRows.isEmpty {
            next.isVisible = false
        }
        return next
    }

    mutating func clearFilters() {
        filters = []
        applied = nil
        mode = .conditions
        revertPoint = nil
    }

    func filtersOnAnyColumn(in names: Set<String>) -> Bool {
        (filters + (applied?.filters ?? [])).contains { !$0.isRawSQL && names.contains($0.columnName) }
    }

    // The draft and what runs both follow a renamed column, or a rerun would look for the old name.
    mutating func renameFilterColumn(from oldName: String, to newName: String) {
        remapColumns { $0 == oldName ? newName : $0 }
    }

    mutating func removeFilters(onColumns names: Set<String>) {
        remapColumns { names.contains($0) ? nil : $0 }
    }

    // One pass, so two columns that trade names move together instead of landing on the same one.
    // A nil name removes the row.
    mutating func remapColumns(_ newName: (String) -> String?) {
        filters = Self.remapping(filters, newName)
        applied = applied?.mapFilters { Self.remapping($0, newName) }
        if let snapshot = revertPoint?.filters {
            revertPoint?.filters = Self.remapping(snapshot, newName)
        }
    }

    private static func remapping(_ rows: [TableFilter], _ newName: (String) -> String?) -> [TableFilter] {
        rows.compactMap { row in
            guard !row.isRawSQL, !row.matchesAnyColumn else { return row }
            guard let name = newName(row.columnName) else { return nil }
            var moved = row
            moved.columnName = name
            return moved
        }
    }

    mutating func setAllFiltersEnabled(_ isEnabled: Bool) {
        for index in filters.indices where !filters[index].isRawSQL {
            filters[index].isEnabled = isEnabled
        }
    }

    // A row this bar cannot run stays out: a clause where the engine takes none, a search over every
    // column outside a data file.
    mutating func loadPreset(_ preset: FilterPreset, modes: FilterBarModes, offersAnyColumn: Bool) {
        let offersRaw = modes.available.contains(.raw)
        filters = preset.filters.filter { row in
            (offersRaw || !row.isRawSQL) && (offersAnyColumn || !row.matchesAnyColumn)
        }
        if let logicMode = preset.logicMode {
            filterLogicMode = logicMode
        }
        mergeClauses()
        mode = modes.resolving(Self.mode(ranBy: nil, draft: filters) ?? mode)
    }

    static func filterMove(
        in filters: [TableFilter],
        moving draggedID: UUID,
        onto targetID: UUID
    ) -> FilterMove? {
        guard draggedID != targetID,
              let from = filters.firstIndex(where: { $0.id == draggedID }),
              let target = filters.firstIndex(where: { $0.id == targetID }) else { return nil }
        return FilterMove(source: IndexSet(integer: from), destination: from < target ? target + 1 : target)
    }

    static func filterMove(
        in filters: [TableFilter],
        moving filterID: UUID,
        direction: FilterMoveDirection
    ) -> FilterMove? {
        guard let from = filters.firstIndex(where: { $0.id == filterID }) else { return nil }
        switch direction {
        case .up:
            guard from > 0 else { return nil }
            return FilterMove(source: IndexSet(integer: from), destination: from - 1)
        case .down:
            guard from < filters.count - 1 else { return nil }
            return FilterMove(source: IndexSet(integer: from), destination: from + 2)
        }
    }

    mutating func moveFilter(_ draggedID: UUID, onto targetID: UUID) {
        guard let move = Self.filterMove(in: filters, moving: draggedID, onto: targetID) else { return }
        filters.move(fromOffsets: move.source, toOffset: move.destination)
    }

    mutating func moveFilter(_ filterID: UUID, direction: FilterMoveDirection) {
        guard let move = Self.filterMove(in: filters, moving: filterID, direction: direction) else { return }
        filters.move(fromOffsets: move.source, toOffset: move.destination)
    }

    func canMoveFilter(_ filterID: UUID, direction: FilterMoveDirection) -> Bool {
        Self.filterMove(in: filters, moving: filterID, direction: direction) != nil
    }

    // Adding a condition the rows were already fetched with would change nothing but the page.
    static func isRunning(_ filter: TableFilter, in state: TabFilterState) -> Bool {
        guard let applied = state.applied,
              applied.filters.contains(where: { $0.hasSameCondition(as: filter) }) else { return false }
        return applied.logicMode == .and || applied.filters.count == 1
    }

    // What the grid showed, narrowed by `filter` too. A row stays checked only when it is running, so
    // the checked rows are exactly what runs, which is also what the saved state restores. Under
    // Match any, a condition can join one running row or none; with two or more it runs alone.
    // A condition never joins the clause: the bar shows one or the other, so the clause stops.
    static func cellFilterState(_ state: TabFilterState, adding filter: TableFilter) -> TabFilterState {
        let applied = state.applied?.filters.contains(where: \.isRawSQL) == true ? nil : state.applied
        let runningIDs = Set(applied?.filters.map(\.id) ?? []).intersection(state.filters.map(\.id))
        let keepsRunningRows = applied.map { $0.logicMode == .and || $0.filters.count <= 1 } ?? true
        let keptIDs = keepsRunningRows ? runningIDs : []
        let existingID = state.filters.first { $0.hasSameCondition(as: filter) }?.id

        var next = state
        next.filters = state.filters.map { row in
            var row = row
            row.isEnabled = keptIDs.contains(row.id) || row.id == existingID
            return row
        }
        if existingID == nil {
            var added = filter
            added.isEnabled = true
            next.appendCondition(added)
        }
        if keepsRunningRows {
            next.filterLogicMode = .and
        }
        next.mode = .conditions
        next.applied = .checkedRows(of: next.conditionRows, logicMode: next.filterLogicMode)
        next.isVisible = true
        return next
    }
}
