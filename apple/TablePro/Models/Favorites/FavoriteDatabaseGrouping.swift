//
//  FavoriteDatabaseGrouping.swift
//  TablePro
//

import Foundation
import TableProUtilities

internal enum FavoriteDatabaseGrouping {
    internal static func groups(
        entries: Set<FavoriteDatabaseEntry>,
        searchText: String,
        filter: FavoriteDatabaseEnvironmentFilter
    ) -> [FavoriteDatabaseGroup] {
        let query = SidebarNameQuery(searchText)
        let filtered = entries.filter { entry in
            guard filter.environment == nil || entry.environment == filter.environment else { return false }
            return query.tier(of: entry.database) != nil
        }

        return FavoriteDatabaseEnvironment.allCases.compactMap { environment in
            let matching = filtered
                .filter { $0.environment == environment }
                .sorted {
                    let comparison = $0.database.localizedStandardCompare($1.database)
                    if comparison != .orderedSame { return comparison == .orderedAscending }
                    return $0.id < $1.id
                }
            guard !matching.isEmpty else { return nil }
            return FavoriteDatabaseGroup(environment: environment, entries: matching)
        }
    }
}
