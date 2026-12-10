//
//  ActivityLogFilter.swift
//  TablePro
//

import Foundation

struct ActivityLogFilter: Equatable {
    var token: ActivityTokenFilter?
    var client: String?
    var category: AuditCategory?
    var range: ActivityTimeRange = Self.defaultRange

    static let defaultRange: ActivityTimeRange = .last7Days
    static let `default` = ActivityLogFilter()

    var isDefault: Bool {
        self == .default
    }
}

// What the log shows when no row is left, judged from the query, not from the rows alone.
enum ActivityLogEmptyState: Equatable {
    case none
    case noSearchResults(String)
    // Nothing was ever logged.
    case noActivityYet
    // The default range hides older entries, so the pane offers them rather than claiming there are none.
    case nothingRecent(ActivityTimeRange)
    case noMatches

    static func resolve(
        visibleCount: Int,
        searchText: String,
        filter: ActivityLogFilter,
        loggedCount: Int
    ) -> ActivityLogEmptyState {
        guard visibleCount == 0 else { return .none }
        let search = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        if !search.isEmpty { return .noSearchResults(search) }
        if loggedCount == 0 { return .noActivityYet }
        if filter.isDefault { return .nothingRecent(filter.range) }
        return .noMatches
    }
}
