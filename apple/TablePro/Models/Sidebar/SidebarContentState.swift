import Foundation

// `.idle` is a connection whose schema has never loaded, which must never read as a database with no objects.
// A loaded database with objects of any kind is a list, so one without tables keeps its routines and triggers.
internal enum SidebarContentState: Equatable {
    // A local database answers in about 110 ms, so the column stays blank rather than flashing a spinner.
    case preparing
    case loading
    case failed(String)
    // The engine lists objects only inside a database, so an empty list would read as an empty database.
    case noDatabaseSelected
    case empty
    case filteredEmpty
    case list

    // A loaded catalog waiting for its turn still reads as in flight.
    internal static func presentedState(_ state: SchemaState, showsLoaded: Bool) -> SchemaState {
        if case .loaded = state, !showsLoaded { return .loading }
        return state
    }

    // The schema tree draws its own empty and no-match rows, so only the load is resolved for it.
    internal static func resolveDeferringEmptyStates(
        state: SchemaState,
        hasOutlastedGrace: Bool = true
    ) -> SidebarContentState {
        resolve(
            state: state,
            hasActiveFilter: false,
            hasAnyMatch: true,
            hasOutlastedGrace: hasOutlastedGrace
        )
    }

    internal static func resolve(
        state: SchemaState,
        hasActiveFilter: Bool,
        hasAnyMatch: Bool,
        hasOutlastedGrace: Bool = true,
        needsDatabaseSelection: Bool = false,
        awaitsSearchListing: Bool = false,
        holdsNoObjects: Bool = false
    ) -> SidebarContentState {
        switch state {
        case .idle, .loading:
            return hasOutlastedGrace ? .loading : .preparing
        case .failed(let message):
            return .failed(message)
        case .loaded:
            if needsDatabaseSelection {
                return .noDatabaseSelected
            }
            if hasActiveFilter, !hasAnyMatch {
                // The other schemas' tables are still on their way, so no match yet is not a miss.
                guard !awaitsSearchListing else { return hasOutlastedGrace ? .loading : .preparing }
                return .filteredEmpty
            }
            if !hasActiveFilter, holdsNoObjects {
                return .empty
            }
            return .list
        }
    }
}
