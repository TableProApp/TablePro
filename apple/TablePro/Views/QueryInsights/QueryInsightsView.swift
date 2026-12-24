import SwiftUI
import TableProUtilities

struct QueryInsightsView: View {
    @ObservedObject var viewModel: QueryInsightsViewModel
    @ObservedObject var coordinator: MainContentCoordinator

    // `requiresPro` only draws the scrim; activation needs the same answer, and observed, so a sign-in repaints.
    @ObservedObject private var featureAccess = FeatureAccess.shared
    @State private var selection: QueryInsightsRowID?

    private var isUnlocked: Bool {
        featureAccess.isAvailable(.queryInsights)
    }

    var body: some View {
        ToolScaffold(
            state: state,
            refresh: ToolRefresh(
                isRefreshing: viewModel.isRefreshing,
                lastUpdated: viewModel.lastRefreshDate,
                identifier: "query-insights-refresh-button"
            ) {
                Task { await viewModel.reload() }
            }
        ) {
            QueryInsightsFilterControls(viewModel: viewModel)
            if state == nil, isUnlocked {
                Button(String(localized: "Open in New Tab")) { loadSelection() }
                    .disabled(selectedQuery == nil)
                    .help(String(localized: "Open the selected query in a new tab"))
                    .accessibilityIdentifier("query-insights-load-in-editor")
            }
        } content: {
            if isUnlocked {
                panels
            } else {
                Color.clear
            }
        }
        .requiresPro(.queryInsights)
        .task(id: isUnlocked) {
            guard isUnlocked else { return }
            await viewModel.activate()
        }
        .onDisappear {
            viewModel.deactivate()
        }
    }

    // Locked, the Pro gate covers the pane, so no state shows under it.
    private var state: PaneState? {
        guard isUnlocked else { return nil }
        guard viewModel.hasLoadedContent else {
            return .loading(PaneState.Loading(title: String(localized: "Reading query history")))
        }
        if viewModel.isStoreUnavailable {
            return .failed(PaneState.Failure(
                title: String(localized: "History Unavailable"),
                message: String(localized: "The query history database could not be opened, so there is nothing to summarize."),
                primary: PaneAction(String(localized: "Try Again"), identifier: "query-insights-retry") {
                    Task { await viewModel.reload() }
                }
            ))
        }
        guard viewModel.snapshot.isEmpty else { return nil }
        if viewModel.hasNarrowingFilter {
            return .empty(PaneState.Empty(
                title: String(localized: "No Queries Match"),
                message: String(localized: "No queries ran in this range, from the sources you selected."),
                systemImage: "line.3.horizontal.decrease.circle",
                primary: PaneAction(String(localized: "Reset Filters"), identifier: "query-insights-reset-filters") {
                    viewModel.resetFilters()
                }
            ))
        }
        return .empty(PaneState.Empty(
            title: String(localized: "No Queries Yet"),
            message: String(localized: "Run some queries and this tab will show which you run most, which run slowest, and which got slower."),
            systemImage: "chart.bar.xaxis"
        ))
    }

    private var panels: some View {
        List(selection: $selection) {
            QueryInsightsSummaryBar(totals: viewModel.snapshot.totals)
                .listRowSeparator(.hidden)

            QueryInsightsSection(
                title: String(localized: "Activity"),
                systemImage: "chart.bar.xaxis",
                isEmpty: viewModel.snapshot.activity.isEmpty,
                emptyMessage: String(localized: "No queries in this range.")
            ) {
                QueryInsightsActivityChart(
                    buckets: viewModel.snapshot.activity,
                    granularity: viewModel.snapshot.granularity
                )
                .listRowSeparator(.hidden)
            }

            QueryInsightsSection(
                title: String(localized: "Most Run"),
                systemImage: "arrow.triangle.2.circlepath",
                isEmpty: viewModel.snapshot.mostRun.isEmpty,
                emptyMessage: String(localized: "No queries in this range.")
            ) {
                QueryInsightsGroupList(
                    panel: .mostRun,
                    groups: viewModel.snapshot.mostRun,
                    metric: .callCount
                )
            }

            QueryInsightsSection(
                title: String(localized: "Slowest"),
                systemImage: "tortoise",
                accessory: AnyView(slowestRankingPicker),
                isEmpty: viewModel.snapshot.slowest.isEmpty,
                emptyMessage: slowestEmptyMessage
            ) {
                QueryInsightsGroupList(
                    panel: .slowest,
                    groups: viewModel.snapshot.slowest,
                    metric: .duration(viewModel.slowestRanking)
                )
            }

            QueryInsightsSection(
                title: String(localized: "Got Slower"),
                systemImage: "chart.line.uptrend.xyaxis",
                isEmpty: viewModel.snapshot.regressions.isEmpty,
                emptyMessage: regressionEmptyMessage
            ) {
                QueryInsightsRegressionList(regressions: viewModel.snapshot.regressions)
            }

            QueryInsightsSection(
                title: String(localized: "Failures"),
                systemImage: "exclamationmark.triangle",
                isEmpty: viewModel.snapshot.failures.isEmpty,
                emptyMessage: String(localized: "No query failed in this range.")
            ) {
                QueryInsightsGroupList(
                    panel: .failures,
                    groups: viewModel.snapshot.failures,
                    metric: .failures
                )
            }
        }
        .listStyle(.inset)
        .accessibilityLabel(String(localized: "Query Insights"))
        .contextMenu(forSelectionType: QueryInsightsRowID.self) { rows in
            if let query = query(for: rows) {
                Button(String(localized: "Copy Query")) { ClipboardService.shared.writeText(query) }
                Button(String(localized: "Open in New Tab")) { load(query) }
            }
        } primaryAction: { rows in
            if let query = query(for: rows) {
                load(query)
            }
        }
        .onCopyCommand {
            guard let selectedQuery else { return [] }
            return [NSItemProvider(object: selectedQuery as NSString)]
        }
    }

    private var selectedQuery: String? {
        selection.flatMap { viewModel.snapshot.query(for: $0) }
    }

    private func query(for rows: Set<QueryInsightsRowID>) -> String? {
        rows.first.flatMap { viewModel.snapshot.query(for: $0) }
    }

    private func loadSelection() {
        guard let selectedQuery else { return }
        load(selectedQuery)
    }

    private var slowestRankingPicker: some View {
        Picker(String(localized: "Rank By"), selection: $viewModel.slowestRanking) {
            ForEach(QueryInsightsSlowestRanking.allCases) { ranking in
                Text(ranking.displayName).tag(ranking)
            }
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .fixedSize()
        .accessibilityIdentifier("query-insights-slowest-ranking")
    }

    /// Says which floor hid everything, because "nothing here" reads as a broken panel when the
    /// user can see in the list above that queries did run.
    private var slowestEmptyMessage: String {
        guard viewModel.slowestRanking == .averageTime else {
            return String(localized: "No queries in this range.")
        }
        return String(
            format: String(
                localized: "No query ran at least %lld times, which is the minimum for an average to mean anything.",
                comment: "Empty state for the average-time ranking, %lld is a run count"
            ),
            QueryInsightsRequest.minimumMeanRankingCalls
        )
    }

    private var regressionEmptyMessage: String {
        String(
            format: String(
                localized: """
                    Nothing got at least %1$lld%% slower than the period before. A query needs \
                    %2$lld runs in both periods, and has to have grown by at least %3$@.
                    """,
                comment: "Empty state for regressions: %1$lld is a percentage, %2$lld a run count, %3$@ a duration"
            ),
            Int((QueryInsightsRequest.regressionRatio - 1) * 100),
            QueryInsightsRequest.minimumRegressionSamples,
            QueryDurationFormatter.string(from: QueryInsightsRequest.minimumRegressionIncrease)
        )
    }

    /// A shape can be aggregated across several connections, so there is no one connection it came
    /// from. It opens in the window the user is looking at, which is the one they can run it in.
    private func load(_ query: String) {
        coordinator.openQuery(
            query,
            on: coordinator.connectionId,
            databaseName: coordinator.browseDatabaseName,
            intent: .openInNewTab
        )
    }
}
