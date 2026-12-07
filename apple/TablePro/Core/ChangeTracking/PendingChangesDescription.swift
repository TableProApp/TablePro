//
//  PendingChangesDescription.swift
//  TablePro
//

import Foundation

// What a Save would write beyond the grid's rows: objects the sidebar staged to truncate or drop.
struct StagedObjectNames: Equatable {
    var truncated: [String] = []
    var dropped: [String] = []

    var count: Int { truncated.count + dropped.count }
    var isEmpty: Bool { count == 0 }
}

enum PendingChangesDescription {
    static let maximumNamedObjects = 3

    // Nil leaves the bar to its own count, which says everything while only rows changed.
    static func message(
        rows: PendingChangeSummary,
        objects: StagedObjectNames,
        locale: Locale = .current
    ) -> String? {
        guard !objects.isEmpty else { return nil }
        let total = rows.total + objects.count
        let count = String(AttributedString(
            localized: "^[\(total) change](inflect: true)",
            locale: locale
        ).characters)
        var parts: [String] = []
        if rows.added > 0 { parts.append(String(format: String(localized: "%lld added"), rows.added)) }
        if rows.edited > 0 { parts.append(String(format: String(localized: "%lld edited"), rows.edited)) }
        if rows.deleted > 0 { parts.append(String(format: String(localized: "%lld deleted"), rows.deleted)) }
        let named = objects.truncated.sorted().map { String(format: String(localized: "truncate %@"), $0) }
            + objects.dropped.sorted().map { String(format: String(localized: "drop %@"), $0) }
        parts += named.prefix(maximumNamedObjects)
        if named.count > maximumNamedObjects {
            parts.append(String(format: String(localized: "%lld more"), Int64(named.count - maximumNamedObjects)))
        }
        return String(
            format: String(
                localized: "%1$@: %2$@",
                comment: "A change count and its breakdown, as in 3 changes: 2 edited, 1 deleted"
            ),
            count,
            parts.formatted(.list(type: .and, width: .narrow).locale(locale))
        )
    }
}
