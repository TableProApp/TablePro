//
//  SavedFilterMenuTests.swift
//  TableProTests
//

@testable import TablePro
import TableProUIModels
import Testing

@MainActor
struct SavedFilterMenuTests {
    private func configuration(
        columns: [String] = ["id", "name"],
        offersRawClause: Bool = true,
        offersAnyColumn: Bool = false
    ) -> FilterBarConfiguration {
        FilterBarConfiguration(
            columns: columns,
            primaryKeyColumn: nil,
            modes: FilterBarModes(offersRawClause: offersRawClause, usesKeyPattern: false),
            caseMatching: .inMemory,
            offersAnyColumn: offersAnyColumn
        )
    }

    private func preset(_ filters: [TableFilter]) -> FilterPreset {
        FilterPreset(name: "Mine", filters: filters)
    }

    private func condition(_ column: String) -> TableFilter {
        TableFilter(columnName: column, value: "1")
    }

    @Test("A saved filter that fits the table is listed by its name alone")
    func fittingFilterKeepsItsName() {
        let title = configuration().savedFilterMenuTitle(for: preset([condition("id"), condition("name")]))
        #expect(title == "Mine")
    }

    @Test("The one column the table lacks is named, however many conditions use it")
    func namesTheMissingColumn() {
        let title = configuration().savedFilterMenuTitle(
            for: preset([condition("id"), condition("status"), condition("status")])
        )
        #expect(title == "Mine (no column “status”)")
    }

    @Test("Several missing columns are counted")
    func countsMissingColumns() {
        let title = configuration().savedFilterMenuTitle(for: preset([condition("status"), condition("city")]))
        #expect(title == "Mine (2 missing columns)")
    }

    @Test("A written condition is called out only where the bar can't run one")
    func writtenConditionNeedsAnEngineThatRunsIt() {
        let written = preset([.rawCondition("id > 1")])
        #expect(configuration().savedFilterMenuTitle(for: written) == "Mine")
        #expect(
            configuration(offersRawClause: false).savedFilterMenuTitle(for: written)
                == "Mine (written condition can't run here)"
        )
    }

    @Test("A search over every column is called out outside a data file")
    func anyColumnSearchNeedsADataFile() {
        let search = preset([.anyColumnSearch("paris")])
        #expect(configuration(offersAnyColumn: true).savedFilterMenuTitle(for: search) == "Mine")
        #expect(configuration().savedFilterMenuTitle(for: search) == "Mine (searches all columns, only in data files)")
    }

    @Test("No column is called missing before the table's columns are known")
    func unknownColumnsAreNotMissing() {
        #expect(configuration(columns: []).savedFilterMenuTitle(for: preset([condition("id")])) == "Mine")
    }

    @Test("A filter needs a name that isn't blank, and is saved without the spaces around it")
    func saveNeedsAName() {
        #expect(SaveFilterSheet.filterName(from: "") == nil)
        #expect(SaveFilterSheet.filterName(from: "  \n") == nil)
        #expect(SaveFilterSheet.filterName(from: " Active ") == "Active")
    }
}
