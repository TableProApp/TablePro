import SwiftUI
import TableProUIModels

internal struct SlowQueryListView: View {
    internal let queries: [DashboardSlowQuery]
    internal let state: ToolPanelState
    internal let databaseType: DatabaseType
    internal let retry: @MainActor () -> Void

    @StateObject private var grid = StructureListGridModel<SlowQueryGridRows.RowID>(
        accessibilityLabel: String(localized: "Slow Queries")
    )
    @StateObject private var selection = StructureListSelection<SlowQueryGridRows.RowID>()

    internal var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ToolPanelHeader(
                title: String(localized: "Slow Queries"),
                systemImage: "tortoise",
                count: queries.count,
                state: state,
                retry: retry
            )
            if case .loaded = state {
                table
            } else {
                ToolPanelInlineState(
                    state: state,
                    loading: String(localized: "Loading slow queries"),
                    empty: String(localized: "No slow queries"),
                    retry: retry
                )
                .gridStandInBackground()
            }
        }
    }

    private var table: some View {
        let selection = selection
        return StructureListGrid(
            model: grid,
            columns: SlowQueryGridRows.titles,
            defaultWidths: SlowQueryGridRows.widths,
            minimumWidths: SlowQueryGridRows.minimumWidths,
            rows: SlowQueryGridRows.rows(for: queries),
            databaseType: databaseType,
            selectedIDs: selection.ids,
            select: { selection.ids = $0 },
            sortState: nil
        )
    }
}

internal enum SlowQueryGridRows {
    // A running query keeps its row across refreshes while its duration grows, so the duration is
    // not part of the identity; the same statement twice is told apart by its occurrence.
    internal struct RowID: Hashable {
        internal let statement: String
        internal let user: String
        internal let database: String
        internal let occurrence: Int
    }

    internal static var titles: [String] {
        [
            String(localized: "Duration"),
            String(localized: "Query"),
            String(localized: "User"),
            String(localized: "Database"),
        ]
    }

    internal static let durationColumn = 0
    internal static let widths: [CGFloat] = [80, 420, 100, 100]
    internal static let minimumWidths: [CGFloat] = [50, 120, 60, 60]

    internal static func rows(for queries: [DashboardSlowQuery]) -> [StructureListRow<RowID>] {
        var seen: [RowID: Int] = [:]
        return queries.map { query in
            let base = RowID(statement: query.query, user: query.user, database: query.database, occurrence: 0)
            let occurrence = seen[base, default: 0]
            seen[base] = occurrence + 1
            return StructureListRow(
                id: RowID(statement: query.query, user: query.user, database: query.database, occurrence: occurrence),
                values: [query.duration, query.query, query.user, query.database],
                tones: [durationColumn: .caution]
            )
        }
    }
}
