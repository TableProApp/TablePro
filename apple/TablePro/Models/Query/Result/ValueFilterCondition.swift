//
//  ValueFilterCondition.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// Filter by Value on a table writes one condition into the filter bar, which the server runs over
// the whole table. Only picks a condition matches exactly are offered, by the rules a cell's Filter
// menu follows (`CellFilterMenuBuilder`).
@MainActor
enum ValueFilterCondition {
    enum Outcome: Equatable {
        // Nil removes the column's condition.
        case condition(TableFilter?)
        case refused(String)

        var refusal: String? {
            if case .refused(let reason) = self { return reason }
            return nil
        }
    }

    static let valueOperators: Set<FilterOperator> = [.equal, .inList, .isNull]

    static func outcome(
        columnName: String,
        columnType: ColumnType?,
        family: SQLTypeFamily?,
        selection: ColumnValueFilter?,
        running: TableFilter?
    ) -> Outcome {
        // Every listed value kept. The list holds only the rows the running condition left, so it stays.
        guard let selection else { return .condition(running) }
        let values = selection.selectedValues.sorted { $0.localizedStandardCompare($1) == .orderedAscending }
        // IS NULL needs no equality operator, so a JSON or CLOB column can still pick NULL alone.
        if values.isEmpty {
            guard selection.includesNull else { return .refused(String(localized: "Choose at least one value.")) }
            return .condition(TableFilter(columnName: columnName, filterOperator: .isNull))
        }
        guard let columnType, ColumnTypeSQLQuoting.hasEqualityOperator(columnType, family: family) else {
            return .refused(String(localized: "This column's values can't be compared exactly."))
        }
        guard values.allSatisfy({ value in
            !value.isEmpty && CellFilterMenuBuilder.matchesExactly(value, columnType: columnType, family: family)
        }) else {
            return .refused(String(localized: "An empty value, or one with spaces at either end, can't be matched exactly."))
        }
        if values.count == 1, !selection.includesNull {
            return .condition(TableFilter(columnName: columnName, filterOperator: .equal, value: values[0]))
        }
        guard !values.contains(where: { $0.contains(",") }) else {
            return .refused(String(localized: "A value with a comma can be matched only on its own."))
        }
        var items = values
        if selection.includesNull {
            guard FilterOperand.readsAsNullLiteral("NULL", columnType: columnType) else {
                return .refused(String(localized: "In a text column, choose NULL on its own or only values."))
            }
            items.append("NULL")
        }
        return .condition(TableFilter(columnName: columnName, filterOperator: .inList, value: items.joined(separator: ", ")))
    }

    // The picks a running condition stands for, so the popover opens on them.
    static func selection(for condition: TableFilter, columnType: ColumnType?) -> ColumnValueFilter? {
        switch condition.filterOperator {
        case .isNull:
            return ColumnValueFilter(selectedValues: [], includesNull: true)
        case .equal:
            return ColumnValueFilter(selectedValues: [condition.value], includesNull: false)
        case .inList:
            let items = FilterOperand.listItems(condition.value)
            let nulls = items.filter { FilterOperand.readsAsNullLiteral($0, columnType: columnType) }
            return ColumnValueFilter(
                selectedValues: Set(items).subtracting(nulls),
                includesNull: !nulls.isEmpty
            )
        default:
            return nil
        }
    }
}

internal extension TabFilterState {
    // The running condition Filter by Value wrote for a column: an equality, list or null test.
    @MainActor
    func valueCondition(onColumn name: String) -> TableFilter? {
        applied?.filters.last { row in
            !row.isRawSQL && !row.matchesAnyColumn && row.columnName == name
                && ValueFilterCondition.valueOperators.contains(row.filterOperator)
        }
    }

    // The column's value condition replaced, the way a cell's Filter menu adds one; nil removes it.
    @MainActor
    func settingValueCondition(_ condition: TableFilter?, onColumn name: String) -> TabFilterState {
        var next = self
        if let existing = valueCondition(onColumn: name) {
            next = next.removingFilter(existing.id)
            next.isVisible = isVisible
        }
        guard let condition else { return next }
        return Self.cellFilterState(next, adding: condition)
    }
}
