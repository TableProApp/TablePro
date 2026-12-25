import SwiftUI

// The search field Find puts the cursor in: the one in the column in use, or side by side the nearest that shows.
nonisolated enum FindTarget: Hashable, Sendable {
    case library
    case navigator
    case table

    // `fields`: the search fields that exist. `detailShowsRow`: a row opened from a table or a result fills the detail
    // column, where a text view may answer Command-F itself.
    static func resolve(
        columnInUse: NavigationSplitViewColumn,
        visibility: NavigationSplitViewVisibility,
        isCollapsed: Bool,
        fields: Set<FindTarget>,
        detailShowsRow: Bool
    ) -> FindTarget? {
        let own = field(in: columnInUse)
        guard !isCollapsed else { return fields.contains(own) ? own : nil }
        let shown = shownFields(fields, visibility: visibility)
        if shown.contains(own) { return own }
        if own == .table, detailShowsRow, shown.contains(.navigator) { return nil }
        return [.navigator, .table, .library].first { shown.contains($0) }
    }

    private static func field(in column: NavigationSplitViewColumn) -> FindTarget {
        if column == .sidebar { return .library }
        return column == .content ? .navigator : .table
    }

    // A tucked-away library is still reached while it is the only list there is, as on a portrait iPad at launch.
    private static func shownFields(
        _ fields: Set<FindTarget>, visibility: NavigationSplitViewVisibility
    ) -> Set<FindTarget> {
        if visibility == .detailOnly { return fields.intersection([.table]) }
        if visibility == .doubleColumn, fields != [.library] { return fields.subtracting([.library]) }
        return fields
    }
}
