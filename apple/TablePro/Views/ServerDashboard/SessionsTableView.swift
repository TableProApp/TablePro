import SwiftUI
import TableProUIModels

internal struct SessionsTableView: View {
    @ObservedObject internal var viewModel: ServerDashboardViewModel
    @ObservedObject private var selection: StructureListSelection<String>
    @StateObject private var grid = StructureListGridModel<String>(
        accessibilityLabel: String(localized: "Active Sessions")
    )
    @State private var sortState = SessionGridColumns.defaultSort

    internal init(viewModel: ServerDashboardViewModel) {
        _viewModel = ObservedObject(wrappedValue: viewModel)
        _selection = ObservedObject(wrappedValue: viewModel.sessionSelection)
    }

    internal var body: some View {
        let state = viewModel.board.state(of: .activeSessions)
        VStack(alignment: .leading, spacing: 0) {
            ToolPanelHeader(
                title: String(localized: "Active Sessions"),
                systemImage: "person.2",
                count: viewModel.board.sessions.count,
                state: state,
                retry: retry
            ) {
                sessionActions
            }
            if case .loaded = state {
                table
            } else {
                ToolPanelInlineState(
                    state: state,
                    loading: String(localized: "Loading sessions"),
                    empty: String(localized: "No active sessions"),
                    retry: retry
                )
                .gridStandInBackground()
            }
        }
    }

    private var retry: @MainActor () -> Void {
        { [viewModel] in Task { await viewModel.refreshNow() } }
    }

    private var sessionActions: some View {
        let target = SessionGridColumns.actionTarget(selection.ids, in: viewModel.board.sessions)
        let cancellable = target.map(viewModel.canCancel) ?? false
        let killable = target.map(viewModel.canKill) ?? false
        return HStack(spacing: 4) {
            Button {
                guard let target else { return }
                viewModel.confirmCancelQuery(target)
            } label: {
                Image(systemName: "stop.circle")
                    .iconControlArea()
            }
            .disabled(!cancellable)
            .help(help(String(localized: "Stop Query")))
            .accessibilityLabel(target.map {
                String(format: String(localized: "Stop query for session %@"), $0.id)
            } ?? String(localized: "Stop Query"))

            Button {
                guard let target else { return }
                viewModel.confirmKillSession(target)
            } label: {
                // The red marks a live destructive action, so a disabled button keeps the standard glyph.
                if killable {
                    Image(systemName: "xmark.circle")
                        .iconControlArea()
                        .foregroundStyle(.red)
                } else {
                    Image(systemName: "xmark.circle")
                        .iconControlArea()
                }
            }
            .disabled(!killable)
            .help(help(String(localized: "Terminate Session")))
            .accessibilityLabel(target.map {
                String(format: String(localized: "Terminate session %@"), $0.id)
            } ?? String(localized: "Terminate Session"))
        }
        .buttonStyle(.borderless)
    }

    private func help(_ title: String) -> String {
        guard viewModel.isReadOnly else { return title }
        return title + "\n" + String(localized: "Safe Mode is read-only for this connection.")
    }

    private var table: some View {
        let rows = SessionGridColumns.sorted(viewModel.board.sessions, by: sortState).map(SessionGridColumns.row(for:))
        let selection = selection
        return StructureListGrid(
            model: grid,
            columns: SessionGridColumns.titles,
            defaultWidths: SessionGridColumns.widths,
            minimumWidths: SessionGridColumns.minimumWidths,
            rows: rows,
            databaseType: viewModel.databaseType,
            selectedIDs: selection.ids,
            select: { selection.ids = $0 },
            sortState: $sortState
        )
    }
}

internal enum SessionGridColumns {
    internal static let stateColumn = 3
    internal static let durationColumn = 4

    internal static var titles: [String] {
        [
            String(localized: "PID"),
            String(localized: "User"),
            String(localized: "Database"),
            String(localized: "State"),
            String(localized: "Duration"),
            String(localized: "Query"),
        ]
    }

    internal static let widths: [CGFloat] = [70, 100, 100, 110, 80, 360]
    internal static let minimumWidths: [CGFloat] = [50, 60, 60, 60, 50, 120]

    // The longest-running session first, as the dashboard has always opened.
    internal static var defaultSort: SortState {
        SortState(
            columns: [SortColumn(columnIndex: durationColumn, direction: .descending, columnName: String(localized: "Duration"))],
            source: .user
        )
    }

    internal static func values(for session: DashboardSession) -> [String] {
        [session.id, session.user, session.database, session.state, session.duration, session.query]
    }

    internal static func row(for session: DashboardSession) -> StructureListRow<String> {
        var row = StructureListRow(id: session.id, values: values(for: session))
        row.tones[stateColumn] = tone(for: session.activity)
        return row
    }

    internal static func tone(for activity: DashboardSessionActivity) -> StructureListTone? {
        switch activity {
        case .running: .positive
        case .idle: .secondary
        case .idleInTransaction: .caution
        case .waiting: .critical
        case .other: nil
        }
    }

    // Duration sorts by its seconds: the drawn text is a formatted span.
    internal static func sorted(_ sessions: [DashboardSession], by state: SortState) -> [DashboardSession] {
        guard !state.columns.isEmpty else { return sessions }
        let keyed = sessions.enumerated().map { offset, session in
            (offset: offset, session: session, values: values(for: session))
        }
        return keyed.sorted { lhs, rhs in
            for column in state.columns where lhs.values.indices.contains(column.columnIndex) {
                let comparison = compare(lhs.session, rhs.session, lhs.values, rhs.values, column: column.columnIndex)
                guard comparison != .orderedSame else { continue }
                return column.direction == .ascending
                    ? comparison == .orderedAscending
                    : comparison == .orderedDescending
            }
            return lhs.offset < rhs.offset
        }
        .map(\.session)
    }

    // Cancel and Terminate name one session, so several selected rows have no target.
    internal static func actionTarget(_ selectedIDs: Set<String>, in sessions: [DashboardSession]) -> DashboardSession? {
        guard selectedIDs.count == 1, let id = selectedIDs.first else { return nil }
        return sessions.first { $0.id == id }
    }

    private static func compare(
        _ lhs: DashboardSession,
        _ rhs: DashboardSession,
        _ lhsValues: [String],
        _ rhsValues: [String],
        column: Int
    ) -> ComparisonResult {
        guard column == durationColumn else {
            return lhsValues[column].localizedStandardCompare(rhsValues[column])
        }
        if lhs.durationSeconds == rhs.durationSeconds { return .orderedSame }
        return lhs.durationSeconds < rhs.durationSeconds ? .orderedAscending : .orderedDescending
    }
}
