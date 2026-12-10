//
//  DataFileController+Query.swift
//  TablePro
//

import Foundation
import os
import TableProTabular
import TableProTabularIO

extension DataFileController {
    static let queryDebounce: Duration = .milliseconds(250)

    var allowsNullLiterals: Bool {
        guard let format = kind?.format else { return false }
        switch format {
        case .json, .jsonLines:
            return true
        case .delimited, .workbook:
            return false
        }
    }

    var hasActiveQuery: Bool {
        filterState.isFiltering || sortState.isSorting
    }

    // The toolbar's search field is the bar's search over every column, so it shows, saves and clears
    // with the other conditions.
    var searchText: String {
        filterState.quickSearchText
    }

    // Typing runs after a pause, as the field sends each keystroke.
    func setQuickSearch(_ text: String) {
        commitFilterState(filterState.quickSearching(text), runsAfterPause: true)
    }

    func scheduleQuery() {
        setDebounceTask(Task { [weak self] in
            try? await Task.sleep(for: Self.queryDebounce)
            guard !Task.isCancelled else { return }
            self?.runQuery()
        })
    }

    func applyCheckedFilters() {
        commitFilterState(filterState.applyingCheckedRows())
    }

    func applyFiltersInCurrentMode() {
        commitFilterState(filterState.applyingCurrentMode())
    }

    func applyFilterAlone(_ filterID: UUID) {
        guard let next = filterState.applyingAlone(filterID) else { return }
        commitFilterState(next)
    }

    func turnOffFilters() {
        commitFilterState(filterState.turningOff())
    }

    func removeFilter(_ filterID: UUID) {
        let next = filterState.removingFilter(filterID)
        guard next.applied != filterState.applied else {
            filterState = next
            return
        }
        commitFilterState(next)
    }

    func clearFilters() {
        commitFilterState(filterState.clearing())
    }

    // Once a running row names a column the file no longer has, the filter stops rather than run
    // without it under a panel that says it applies.
    private func dropFiltersTheFileCannotRun() {
        guard let applied = filterState.applied,
              !applied.filters.allSatisfy({ cellPredicate(for: $0) != nil }) else { return }
        filterState.applied = nil
        showMessage(String(localized: "This file cannot filter rows with these conditions."))
    }

    // A row the file cannot evaluate, a raw condition or a column the file lacks, refuses the apply,
    // or the grid would show every row under a panel that says it is filtered.
    func commitFilterState(_ next: TabFilterState, runsAfterPause: Bool = false) {
        guard (next.applied?.filters ?? []).allSatisfy({ cellPredicate(for: $0) != nil }) else {
            showMessage(String(localized: "This file cannot filter rows with these conditions."))
            return
        }
        var committed = next
        committed.markRevertPoint()
        filterState = committed
        if runsAfterPause {
            scheduleQuery()
        } else {
            runQuery()
        }
    }

    func updateSort(_ state: SortState) {
        sortReferences = state.columns.compactMap { column in
            guard columnNames.ids.indices.contains(column.columnIndex) else { return nil }
            return DataFileSortReference(column: columnNames.ids[column.columnIndex], direction: column.direction)
        }
        sortState = resolvedSortState()
        runQuery()
    }

    func runQuery() {
        setDebounceTask(nil)
        guard let table else { return }
        dropFiltersTheFileCannotRun()
        let revision = nextQueryRevision()
        let predicate = currentPredicate()
        let sortKeys = currentSortKeys()
        let shownKeys = shownRowKeys
        gridModel.clearSelection()
        pageOffset = 0
        guard !predicate.isTrivial || !sortKeys.isEmpty || shownKeys != nil else {
            setQueryTask(nil)
            setQueryRunning(false)
            setDisplayKeys(nil)
            refreshPage()
            return
        }
        let title = sortKeys.isEmpty || !predicate.isTrivial
            ? String(localized: "Filtering…")
            : String(localized: "Sorting…")
        let activityID = beginActivity(title: title, isMutation: false)
        let reporter = progressReporter(for: activityID)
        setQueryRunning(true)
        let sortShare = sortKeys.isEmpty ? 0.0 : (predicate.isTrivial ? 1.0 : 0.5)
        setQueryTask(Task { [weak self] in
            do {
                let matcher = TabularRowMatcher(predicate: predicate)
                let rows = try await TabularScanEngine.matchingRows(in: table, matcher: matcher) { fraction in
                    reporter(fraction * (1 - sortShare))
                }
                var keys = rows.map { table.key(atRow: $0) }
                if let shownKeys {
                    keys = keys.filter { shownKeys.contains($0) }
                }
                if !sortKeys.isEmpty {
                    keys = try await TabularSorter.sortedKeys(keys, in: table, by: sortKeys) { fraction in
                        reporter(1 - sortShare + fraction * sortShare)
                    }
                }
                self?.finishQuery(keys: keys, revision: revision, snapshot: table, activityID: activityID)
            } catch {
                self?.abandonQuery(revision: revision, activityID: activityID, error: error)
            }
        })
    }

    private func finishQuery(keys: [Int], revision: Int, snapshot: TabularTable, activityID: UUID) {
        endActivity(activityID)
        guard isCurrentQuery(revision), let table else { return }
        setQueryRunning(false)
        var resolved = keys
        if table.generation != snapshot.generation {
            let current = Set(table.rowOrder.keys)
            resolved = keys.filter { current.contains($0) }
            let known = Set(snapshot.rowOrder.keys)
            let added = table.rowOrder.keys.filter { !known.contains($0) }
            resolved.append(contentsOf: added)
        }
        setDisplayKeys(resolved)
        refreshPage()
    }

    private func abandonQuery(revision: Int, activityID: UUID, error: Error) {
        endActivity(activityID)
        guard isCurrentQuery(revision) else { return }
        setQueryRunning(false)
        if !error.isDataFileCancellation {
            Self.logger.error("Data file query failed: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
        }
    }

    func currentPredicate() -> TabularRowPredicate {
        var parts: [TabularRowPredicate] = []
        let applied = filterState.applied
        let filters = (applied?.filters ?? []).compactMap(cellPredicate(for:))
        if let applied, !filters.isEmpty {
            switch applied.logicMode {
            case .and:
                parts.append(.all(filters))
            case .or:
                parts.append(.any(filters))
            }
        }
        switch parts.count {
        case 0: return .always
        case 1: return parts[0]
        default: return .all(parts)
        }
    }

    func cellPredicate(for filter: TableFilter) -> TabularRowPredicate? {
        if filter.matchesAnyColumn {
            let hidden = columnLayout.hiddenColumns
            let columns = zip(columnNames.ids, columnNames.displayNames)
                .filter { !hidden.contains($0.1) }
                .map(\.0)
            let text = filter.value.trimmingCharacters(in: .whitespacesAndNewlines)
            return .search(TabularSearch(text: text, columns: columns))
        }
        guard !filter.isRawSQL, let id = columnNames.id(forName: filter.columnName) else { return nil }
        let kind = kind(of: id)
        let allowsNull = allowsNullLiterals && kind != .text
        return .cell(TabularCellPredicate(
            column: id,
            comparison: DataFileFilterMapping.comparison(for: filter.filterOperator),
            valueKind: kind.valueKind,
            operand: DataFileFilterMapping.operand(filter.value, allowsNullLiteral: allowsNull),
            secondOperand: DataFileFilterMapping.operand(filter.secondValue ?? "", allowsNullLiteral: allowsNull),
            listOperands: DataFileFilterMapping.listItems(filter.value).map {
                DataFileFilterMapping.operand($0, allowsNullLiteral: allowsNull)
            },
            isCaseSensitive: filter.filterOperator.supportsCaseSensitivity && filter.isCaseSensitive
        ))
    }

    func currentSortKeys() -> [TabularSortKey] {
        sortReferences.compactMap { reference in
            guard columnNames.index(of: reference.column) != nil else { return nil }
            return TabularSortKey(
                column: reference.column,
                ascending: reference.direction == .ascending,
                numeric: kind(of: reference.column).sortsNumerically
            )
        }
    }
}
