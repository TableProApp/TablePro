//
//  TabFilterState+Modes.swift
//  TablePro
//

import Foundation
import TableProUIModels

struct FilterDraft: Equatable, Hashable {
    var filters: [TableFilter]
    var logicMode: FilterLogicMode
    var mode: FilterBarMode

    // The blank row an empty bar adds by itself is not an edit, or Escape would never get past it.
    func editsSameConditions(as other: FilterDraft) -> Bool {
        mode == other.mode
            && logicMode == other.logicMode
            && filters.filter(\.isValid) == other.filters.filter(\.isValid)
    }
}

extension FilterLogicMode {
    init(_ match: ConditionMatch) {
        self = match == .all ? .and : .or
    }

    var match: ConditionMatch {
        self == .and ? .all : .any
    }
}

internal extension TabFilterState {
    // Raw mode edits the one clause; the condition list never shows it.
    var conditionRows: [TableFilter] {
        filters.filter { !$0.isRawSQL }
    }

    var rawClause: TableFilter? {
        filters.first { $0.isRawSQL }
    }

    var rawClauseText: String {
        get { rawClause?.value ?? "" }
        set {
            if let index = filters.firstIndex(where: \.isRawSQL) {
                filters[index].value = newValue
                filters[index].isEnabled = true
            } else if !newValue.isEmpty {
                filters.append(.rawCondition(newValue))
            }
        }
    }

    var draft: FilterDraft {
        get { FilterDraft(filters: filters, logicMode: filterLogicMode, mode: mode) }
        set {
            filters = newValue.filters
            filterLogicMode = newValue.logicMode
            mode = newValue.mode
        }
    }

    // A clause that ran, or a draft holding only a clause, opens in raw mode; anything else in
    // Conditions. Nil when nothing says, so the caller keeps its own default.
    static func mode(ranBy applied: AppliedFilters?, draft: [TableFilter]) -> FilterBarMode? {
        if let applied {
            return applied.filters.allSatisfy(\.isRawSQL) ? .raw : .conditions
        }
        guard !draft.isEmpty else { return nil }
        return draft.allSatisfy(\.isRawSQL) ? .raw : .conditions
    }

    // What ran decides the mode. A clause the previous stable ran as its one checked row runs alone
    // here: the same rows, and the way this bar applies a clause.
    mutating func restoreMode() {
        mergeClauses()
        mode = Self.mode(ranBy: applied, draft: filters) ?? mode
        guard mode == .raw, let ran = applied, ran.aloneFilterID == nil, ran.filters.count == 1,
              let clause = ran.filters.first, clause.isRawSQL else { return }
        applied = .alone(clause, logicMode: ran.logicMode)
    }

    // The previous stable kept each clause as a row of its own, and this bar edits one, so two or more become one,
    // joined the way they ran. Otherwise Apply would run the first and drop the rest.
    mutating func mergeClauses() {
        if let merged = Self.mergedClause(filters.filter(\.isRawSQL), logicMode: filterLogicMode) {
            filters = filters.filter { !$0.isRawSQL } + [merged]
        }
        guard let ran = applied, ran.filters.allSatisfy(\.isRawSQL),
              let merged = Self.mergedClause(ran.filters, logicMode: ran.logicMode) else { return }
        let clause = rawClause.flatMap { $0.value == merged.value ? $0 : nil } ?? merged
        applied = .alone(clause, logicMode: ran.logicMode)
    }

    private static func mergedClause(_ clauses: [TableFilter], logicMode: FilterLogicMode) -> TableFilter? {
        guard clauses.count > 1 else { return nil }
        let running = clauses.filter(\.isEnabled)
        let joiner = logicMode == .and ? " AND " : " OR "
        let text = (running.isEmpty ? clauses : running)
            .map { "(\($0.value.trimmingCharacters(in: .whitespacesAndNewlines)))" }
            .joined(separator: joiner)
        return .rawCondition(text)
    }

    // An engine without a clause of its own shows its rows as conditions, whatever was restored.
    mutating func resolveMode(_ modes: FilterBarModes) {
        mode = modes.resolving(mode)
    }

    mutating func markRevertPoint() {
        revertPoint = draft
    }

    // Escape's first press: back to the draft as last applied. Nil when there is nothing to undo.
    func revertingEdit() -> TabFilterState? {
        guard let revertPoint, !revertPoint.editsSameConditions(as: draft) else { return nil }
        var next = self
        next.draft = revertPoint
        return next
    }

    // Every condition and the clause go, and all rows show; the bar stays for the next condition.
    func clearing() -> TabFilterState {
        var next = self
        next.filters = []
        next.applied = nil
        return next
    }
}

internal extension TabFilterState {
    var quickSearchText: String {
        filters.first(where: \.matchesAnyColumn)?.value ?? ""
    }

    // The search field's text as the one search-every-column row: added the way a cell's Filter
    // menu adds a condition, edited in place while it runs, removed when the field is emptied. The
    // bar stays as it was, open or closed.
    func quickSearching(_ term: String) -> TabFilterState {
        let isEmpty = term.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        var next: TabFilterState
        if let existing = filters.first(where: \.matchesAnyColumn) {
            if isEmpty {
                next = removingFilter(existing.id)
            } else {
                var updated = existing
                updated.value = term
                updated.isEnabled = true
                next = self
                next.updateFilter(updated)
                if let applied, applied.filters.contains(where: { $0.id == existing.id }) {
                    next.applied = applied.mapFilters { rows in rows.map { $0.id == existing.id ? updated : $0 } }
                } else {
                    next = Self.cellFilterState(next, adding: updated)
                }
            }
        } else {
            guard !isEmpty else { return self }
            next = Self.cellFilterState(self, adding: .anyColumnSearch(term))
        }
        next.isVisible = isVisible
        return next
    }
}
