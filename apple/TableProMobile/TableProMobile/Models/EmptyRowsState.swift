import Foundation

// Why a table shows no rows. A filter or a search hides rows that are still there, so neither may read as an empty
// table.
nonisolated enum EmptyRowsState: Equatable, Sendable {
    case emptyTable
    case noSearchMatch(String)
    case noFilterMatch
    // Both narrow the rows, and either can be the one that hides them, so both can be cleared.
    case noFilterOrSearchMatch(String)

    static func resolve(searchText: String, hasActiveFilters: Bool) -> EmptyRowsState {
        switch (searchText.isEmpty, hasActiveFilters) {
        case (true, false): .emptyTable
        case (false, false): .noSearchMatch(searchText)
        case (true, true): .noFilterMatch
        case (false, true): .noFilterOrSearchMatch(searchText)
        }
    }
}
