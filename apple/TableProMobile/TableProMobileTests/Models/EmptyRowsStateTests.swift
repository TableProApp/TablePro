@testable import TableProMobile
import Testing

struct EmptyRowsStateTests {
    @Test("Only a table nothing narrows says it is empty", arguments: [
        ("", false, EmptyRowsState.emptyTable),
        ("ada", false, .noSearchMatch("ada")),
        ("", true, .noFilterMatch),
        ("ada", true, .noFilterOrSearchMatch("ada"))
    ])
    func resolves(search: String, filtered: Bool, expected: EmptyRowsState) {
        #expect(EmptyRowsState.resolve(searchText: search, hasActiveFilters: filtered) == expected)
    }
}
