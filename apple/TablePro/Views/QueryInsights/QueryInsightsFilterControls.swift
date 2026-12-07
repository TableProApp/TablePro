import SwiftUI

// Query Insights' scope and filters in the tool's pane bar; Refresh is the scaffold's.
struct QueryInsightsFilterControls: View {
    @ObservedObject var viewModel: QueryInsightsViewModel

    var body: some View {
        scopePicker
        sourceMenu
        datePicker
    }

    private var scopePicker: some View {
        Picker(String(localized: "Scope"), selection: $viewModel.showsAllConnections) {
            Text("This Connection").tag(false)
            Text("All Connections").tag(true)
        }
        .pickerStyle(.menu)
        .labelsHidden()
        .frame(width: 150)
        .accessibilityIdentifier("query-insights-scope-picker")
    }

    private var datePicker: some View {
        Picker(String(localized: "Date Range"), selection: $viewModel.dateRange) {
            ForEach(HistoryDateRange.allCases) { range in
                Text(range.title).tag(range)
            }
        }
        .pickerStyle(.menu)
        .labelsHidden()
        .frame(width: 130)
        .accessibilityIdentifier("query-insights-date-picker")
    }

    private var sourceMenu: some View {
        Menu {
            ForEach(QueryHistorySource.allCases) { source in
                Toggle(source.displayName, isOn: binding(for: source))
            }
            Divider()
            Button(String(localized: "My Queries Only")) {
                viewModel.sources = QueryHistorySource.userAuthored
            }
            Button(String(localized: "Everything")) {
                viewModel.sources = Set(QueryHistorySource.allCases)
            }
        } label: {
            Label(sourceSummary, systemImage: "line.3.horizontal.decrease.circle")
        }
        .menuStyle(.button)
        .buttonStyle(.borderless)
        .fixedSize()
        .accessibilityIdentifier("query-insights-source-filter")
    }

    private var sourceSummary: String {
        if viewModel.sources == QueryHistorySource.userAuthored {
            return String(localized: "My Queries")
        }
        if viewModel.sources.count == QueryHistorySource.allCases.count {
            return String(localized: "Everything")
        }
        return String(
            format: String(localized: "%lld sources", comment: "Count of selected query history sources"),
            viewModel.sources.count
        )
    }

    // The last source on stays on: an empty set would filter every panel to nothing.
    private func binding(for source: QueryHistorySource) -> Binding<Bool> {
        Binding(
            get: { viewModel.sources.contains(source) },
            set: { isOn in
                var updated = viewModel.sources
                if isOn {
                    updated.insert(source)
                } else {
                    updated.remove(source)
                }
                guard !updated.isEmpty else { return }
                viewModel.sources = updated
            }
        )
    }
}
