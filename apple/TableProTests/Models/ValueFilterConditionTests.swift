//
//  ValueFilterConditionTests.swift
//  TableProTests
//
//  Filter by Value on a table writes one condition into the bar. Each pick becomes the condition
//  that matches exactly those rows on the server, or is refused with the reason.
//

import Foundation
import TableProPluginKit
@testable import TablePro
import Testing

@MainActor
struct ValueFilterConditionTests {
    private static let integer = ColumnType.integer(rawType: "INT")
    private static let text = ColumnType.text(rawType: "VARCHAR")

    private func outcome(_ values: Set<String>, null: Bool = false, type: ColumnType? = integer) -> ValueFilterCondition.Outcome {
        ValueFilterCondition.outcome(
            columnName: "status",
            columnType: type,
            family: nil,
            selection: ColumnValueFilter(selectedValues: values, includesNull: null),
            running: nil
        )
    }

    private func condition(_ outcome: ValueFilterCondition.Outcome) -> TableFilter? {
        guard case .condition(let filter) = outcome else { return nil }
        return filter
    }

    // The list holds only the rows the condition left, so Apply with nothing changed removed it.
    @Test("Keeping every listed value keeps the column's running condition, or adds none")
    func everyListedValueKeepsTheCondition() {
        let running = TableFilter(columnName: "status", filterOperator: .equal, value: "2")
        let kept = ValueFilterCondition.outcome(
            columnName: "status", columnType: Self.integer, family: nil, selection: nil, running: running
        )
        #expect(kept == .condition(running))
        let none = ValueFilterCondition.outcome(
            columnName: "status", columnType: Self.integer, family: nil, selection: nil, running: nil
        )
        #expect(none == .condition(nil))
    }

    @Test("NULL alone is a null test on a column with no equality operator")
    func nullAloneNeedsNoEquality() throws {
        let null = try #require(condition(outcome([], null: true, type: .json(rawType: "JSON"))))
        #expect(null.filterOperator == .isNull)
        #expect(outcome(["{}"], type: .json(rawType: "JSON")).refusal != nil)
    }

    @Test("One value is an equality, several a list, NULL alone a null test")
    func picksBecomeConditions() throws {
        let one = try #require(condition(outcome(["2"])))
        #expect(one.filterOperator == .equal)
        #expect(one.value == "2")

        let several = try #require(condition(outcome(["3", "10", "2"])))
        #expect(several.filterOperator == .inList)
        #expect(several.value == "2, 3, 10")

        let null = try #require(condition(outcome([], null: true)))
        #expect(null.filterOperator == .isNull)
    }

    @Test("Values with NULL list NULL where the column reads it as SQL NULL, and are refused on text")
    func valuesWithNull() throws {
        let numeric = try #require(condition(outcome(["1"], null: true)))
        #expect(numeric.filterOperator == .inList)
        #expect(numeric.value == "1, NULL")
        #expect(outcome(["a"], null: true, type: Self.text).refusal != nil)
    }

    @Test("A pick the condition cannot match exactly is refused with a reason")
    func inexactPicksAreRefused() {
        #expect(outcome([" a"], type: Self.text).refusal != nil)
        #expect(outcome([""], type: Self.text).refusal != nil)
        #expect(outcome(["a,b", "c"], type: Self.text).refusal != nil)
        #expect(outcome(["1"], type: nil).refusal != nil)
        #expect(outcome([]).refusal != nil)
        #expect(outcome(["a,b"], type: Self.text).refusal == nil)
    }

    @Test("A running condition opens the popover on the picks it stands for")
    func selectionRoundTrips() throws {
        for picks in [(Set(["2"]), false), (Set(["2", "3"]), true), (Set<String>(), true)] {
            let written = try #require(condition(outcome(picks.0, null: picks.1)))
            let read = ValueFilterCondition.selection(for: written, columnType: Self.integer)
            #expect(read == ColumnValueFilter(selectedValues: picks.0, includesNull: picks.1))
        }
    }

    @Test("A list with NULL builds a null test beside the list")
    func listWithNullGeneratesSQL() throws {
        let dialect = SQLDialectDescriptor(
            identifierQuote: "`", keywords: [], functions: [], dataTypes: [],
            regexSyntax: .regexp, booleanLiteralStyle: .numeric,
            likeEscapeStyle: .implicit, paginationStyle: .limit
        )
        let filter = try #require(condition(outcome(["1", "3"], null: true)))
        let generator = FilterSQLGenerator(dialect: dialect, columns: ["status"], columnTypes: [Self.integer])
        #expect(generator.generateCondition(from: filter) == "(`status` IN (1, 3) OR `status` IS NULL)")
    }

    @Test("A new pick replaces the column's value condition and leaves the other conditions running")
    func settingReplacesTheColumnCondition() throws {
        let city = TableFilter(columnName: "city", filterOperator: .equal, value: "Paris")
        let first = try #require(condition(outcome(["1"])))
        var state = TabFilterState(isVisible: true)
        state.filters = [city]
        state = state.applyingCheckedRows()

        state = state.settingValueCondition(first, onColumn: "status")
        #expect(state.valueCondition(onColumn: "status")?.value == "1")

        let second = try #require(condition(outcome(["1", "2"])))
        state = state.settingValueCondition(second, onColumn: "status")
        #expect(state.applied?.filters.map(\.columnName) == ["city", "status"])
        #expect(state.valueCondition(onColumn: "status")?.filterOperator == .inList)
        #expect(state.filters.count == 2)

        state = state.settingValueCondition(nil, onColumn: "status")
        #expect(state.applied?.filters.map(\.columnName) == ["city"])
        #expect(state.isVisible)
    }
}
