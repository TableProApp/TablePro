import SwiftUI

// Observes the refresh status alone, so the spinner and the clock redraw the bar and not every pane.
struct DashboardPaneBar: View {
    @ObservedObject var viewModel: ServerDashboardViewModel
    @ObservedObject private var status: DashboardRefreshStatus

    init(viewModel: ServerDashboardViewModel) {
        _viewModel = ObservedObject(wrappedValue: viewModel)
        _status = ObservedObject(wrappedValue: viewModel.refreshStatus)
    }

    var body: some View {
        ToolPaneBar(
            scope: nil,
            refresh: ToolRefresh(
                isRefreshing: status.isRefreshing,
                lastUpdated: status.lastRefreshDate,
                identifier: "server-dashboard-refresh",
                autoRefresh: ToolAutoRefresh(interval: $viewModel.refreshInterval, isPaused: $viewModel.isPaused)
            ) {
                Task { await viewModel.refreshNow() }
            }
        ) {
            EmptyView()
        }
    }
}
