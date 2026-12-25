//
//  PendingChangesDescription.swift
//  TablePro
//

import Foundation

// What a Save would write beyond the grid's rows: what the sidebar staged to truncate, drop or comment.
struct StagedObjectNames: Equatable {
    var truncated: [String] = []
    var dropped: [String] = []
    // Already worded, in the order staged: "drop sales", "comment on orders_view".
    var objectChanges: [String] = []

    var count: Int { truncated.count + dropped.count + objectChanges.count }
    var isEmpty: Bool { truncated.isEmpty && dropped.isEmpty && objectChanges.isEmpty }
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
            localized: "^[\(total) unsaved change](inflect: true)",
            locale: locale
        ).characters)
        var parts: [String] = []
        if rows.added > 0 { parts.append(String.localizedStringWithFormat(String(localized: "%lld added"), rows.added)) }
        if rows.edited > 0 { parts.append(String.localizedStringWithFormat(String(localized: "%lld edited"), rows.edited)) }
        if rows.deleted > 0 { parts.append(String.localizedStringWithFormat(String(localized: "%lld deleted"), rows.deleted)) }
        let named = objects.truncated.sorted().map { String(format: String(localized: "delete all rows of %@"), $0) }
            + objects.dropped.sorted().map { String(format: String(localized: "drop %@"), $0) }
            + objects.objectChanges
        parts += named.prefix(maximumNamedObjects)
        if named.count > maximumNamedObjects {
            parts.append(String.localizedStringWithFormat(String(localized: "%lld more"), Int64(named.count - maximumNamedObjects)))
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
