import Combine
import Foundation
import TableProFFI

@MainActor
final class HistoryPanelState: ObservableObject {
    let connectionId: UUID

    // Published: each is read from a SwiftUI body, and a plain `var` on an `ObservableObject` announces nothing.
    @Published var showsAllConnections: Bool { didSet { persistIfChanged(oldValue != showsAllConnections) } }
    @Published var pinnedConnectionId: UUID? { didSet { persistIfChanged(oldValue != pinnedConnectionId) } }
    @Published var sources: Set<QueryHistorySource> { didSet { persistIfChanged(oldValue != sources) } }
    @Published var dateRange: HistoryDateRange { didSet { persistIfChanged(oldValue != dateRange) } }
    @Published var outcome: QueryHistoryOutcome { didSet { persistIfChanged(oldValue != outcome) } }

    // Not persisted: a stale search on relaunch reads as an empty history, not as a filter left behind.
    @Published var searchText: String = ""

    // Device-local and shared by every connection: pausing is a decision about this Mac, not one database.
    var isCapturePaused: Bool {
        get { QueryHistoryCaptureState.shared.isPaused }
        set { QueryHistoryCaptureState.shared.isPaused = newValue }
    }

    // The active project's connections, or nil in All Connections, where a run whose connection is gone still shows.
    var projectConnectionIds: @MainActor () -> Set<UUID>? = { ConnectionScope.shared.allowedConnectionIds }

    private init(connectionId: UUID) {
        self.connectionId = connectionId
        let preferences = HistoryPanelPreferencesStorage.load(for: connectionId)
        showsAllConnections = preferences.showsAllConnections
        pinnedConnectionId = preferences.pinnedConnectionId
        sources = preferences.sources
        dateRange = preferences.dateRange
        outcome = preferences.outcome
    }

    var scope: QueryHistoryScope {
        if let pinnedConnectionId {
            return .connection(pinnedConnectionId)
        }
        return showsAllConnections ? .all : .connection(connectionId)
    }

    var showsConnectionColumn: Bool {
        scope.connectionId != connectionId
    }

    func filter(referenceDate: Date = Date()) -> QueryHistoryFilter {
        let trimmed = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        return QueryHistoryFilter(
            scope: scope,
            sources: sources,
            outcome: outcome,
            searchText: trimmed.isEmpty ? nil : trimmed,
            since: dateRange.since(from: referenceDate),
            allowedConnectionIds: scope == .all ? projectConnectionIds() : nil
        )
    }

    // The core's History pane filter decides what counts as untouched, so every app shows the same empty state.
    var hasNarrowingFilter: Bool {
        (try? historyPaneFilterIsDefault(filter: paneFilter)) == false
    }

    var paneFilter: HistoryPaneFilter {
        HistoryPaneFilter(
            text: searchText,
            connectionId: nil,
            sources: sources.map(CoreHistoryMapping.sourceTag),
            status: outcome.statusTag,
            range: dateRange.rangeTag
        )
    }

    func resetFilters() {
        let defaults = HistoryPanelPreferences.default
        searchText = ""
        dateRange = defaults.dateRange
        outcome = defaults.outcome
        sources = defaults.sources
    }

    private func persistIfChanged(_ changed: Bool) {
        guard changed else { return }
        HistoryPanelPreferencesStorage.save(
            HistoryPanelPreferences(
                showsAllConnections: showsAllConnections,
                pinnedConnectionId: pinnedConnectionId,
                sources: sources,
                dateRange: dateRange,
                outcome: outcome
            ),
            for: connectionId
        )
    }

    private static var registry: [UUID: HistoryPanelState] = [:]

    static func forConnection(_ id: UUID) -> HistoryPanelState {
        if let existing = registry[id] { return existing }
        let state = HistoryPanelState(connectionId: id)
        registry[id] = state
        return state
    }

    static func removeConnection(_ id: UUID) {
        registry.removeValue(forKey: id)
    }
}

extension QueryHistoryOutcome {
    var statusTag: HistoryStatusTag {
        switch self {
        case .any: .any
        case .succeeded: .succeeded
        case .failed: .failed
        }
    }
}

extension HistoryDateRange {
    var rangeTag: HistoryRangeTag {
        switch self {
        case .lastHour: .lastHour
        case .today: .today
        case .week: .lastSevenDays
        case .month: .lastFourWeeks
        case .all: .allTime
        }
    }
}
