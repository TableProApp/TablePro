import SwiftUI
import TableProUIModels

struct MetricsBarView: View {
    let metrics: [DashboardMetric]
    let state: ToolPanelState
    let retry: @MainActor () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ToolPanelHeader(
                title: String(localized: "Server Metrics"),
                systemImage: "speedometer",
                state: state,
                retry: retry
            )
            if case .loaded = state {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 16) {
                        ForEach(metrics) { metric in
                            metricCard(metric)
                        }
                    }
                    .padding(.horizontal, 12)
                    .padding(.bottom, 8)
                }
            } else {
                ToolPanelInlineState(
                    state: state,
                    loading: String(localized: "Loading metrics"),
                    empty: String(localized: "No metrics"),
                    retry: retry
                )
            }
        }
    }

    private func metricCard(_ metric: DashboardMetric) -> some View {
        GroupBox {
            HStack(spacing: 8) {
                Image(systemName: metric.icon)
                    .foregroundStyle(.secondary)
                    .frame(width: 16)
                    .accessibilityHidden(true)

                VStack(alignment: .leading, spacing: 2) {
                    Text(metric.label)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                    HStack(alignment: .firstTextBaseline, spacing: 2) {
                        Text(metric.value)
                            .font(.system(.body, design: .monospaced))
                            .fontWeight(.medium)
                            .monospacedDigit()
                        if !metric.unit.isEmpty {
                            Text(metric.unit)
                                .font(.caption2)
                                .foregroundStyle(.secondary)
                        }
                    }
                }
            }
        }
    }
}
