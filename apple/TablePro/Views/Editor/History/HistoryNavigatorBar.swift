import SwiftUI

// The top of the History navigator: the search field, the filter menu and the actions menu. A sidebar is too narrow
// for one pop-up per filter, so the filters share one menu, as Console's do.
struct HistoryNavigatorBar: View {
    @ObservedObject var viewModel: HistoryPanelViewModel
    @ObservedObject var state: HistoryPanelState

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 6) {
                NativeSearchField(
                    text: $state.searchText,
                    placeholder: String(localized: "Search History"),
                    controlSize: .small,
                    accessibilityIdentifier: "query-history-search-field"
                )
                filterMenu
                actionsMenu
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)

            if state.isCapturePaused {
                pausedNotice
            }
        }
        .onChange(of: state.searchText) { _ in
            viewModel.scheduleSearchReload()
        }
        .onChange(of: state.showsAllConnections) { _ in reload() }
        .onChange(of: state.dateRange) { _ in reload() }
        .onChange(of: state.outcome) { _ in reload() }
        .onChange(of: state.sources) { _ in reload() }
    }

    private var filterMenu: some View {
        Menu {
            Picker(String(localized: "Connections"), selection: $state.showsAllConnections) {
                Text("This Connection").tag(false)
                Text("All Connections").tag(true)
            }
            .pickerStyle(.inline)

            Section(String(localized: "Source")) {
                ForEach(QueryHistorySource.allCases) { source in
                    Toggle(source.displayName, isOn: binding(for: source))
                }
                Button(String(localized: "My Queries Only")) {
                    state.sources = QueryHistorySource.userAuthored
                }
                Button(String(localized: "Every Source")) {
                    state.sources = Set(QueryHistorySource.allCases)
                }
            }

            Picker(String(localized: "Time Range"), selection: $state.dateRange) {
                ForEach(HistoryDateRange.allCases) { range in
                    Text(range.title).tag(range)
                }
            }
            .pickerStyle(.inline)

            Picker(String(localized: "Outcome"), selection: $state.outcome) {
                ForEach(QueryHistoryOutcome.allCases, id: \.self) { outcome in
                    Text(outcome.displayName).tag(outcome)
                }
            }
            .pickerStyle(.inline)

            Divider()
            Button(String(localized: "Clear Filters")) {
                state.resetFilters()
                reload()
            }
            .disabled(!state.hasNarrowingFilter)
        } label: {
            Label(
                String(localized: "Filter History"),
                systemImage: state.hasNarrowingFilter
                    ? "line.3.horizontal.decrease.circle.fill"
                    : "line.3.horizontal.decrease.circle"
            )
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .labelStyle(.iconOnly)
        .fixedSize()
        .help(String(localized: "Filter History"))
        // The filled symbol is the only other sign that a filter narrows the list.
        .accessibilityValue(state.hasNarrowingFilter ? String(localized: "Filtered") : "")
        .accessibilityIdentifier("query-history-filter-menu")
        .menuAccessibilityLabel(String(localized: "Filter History"))
    }

    private var actionsMenu: some View {
        Menu {
            Button(state.isCapturePaused ? String(localized: "Resume Recording") : String(localized: "Pause Recording")) {
                state.isCapturePaused.toggle()
            }
            Divider()
            Button(String(localized: "Clear History…")) {
                confirmClear()
            }
            .disabled(viewModel.isEmpty)
        } label: {
            Label(String(localized: "History Actions"), systemImage: "ellipsis.circle")
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .labelStyle(.iconOnly)
        .fixedSize()
        .help(String(localized: "History Actions"))
        .accessibilityIdentifier("query-history-actions-menu")
        .menuAccessibilityLabel(String(localized: "History Actions"))
    }

    private var pausedNotice: some View {
        HStack(spacing: 6) {
            Image(systemName: "pause.circle")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            Text("Not recording new queries on this Mac.")
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 4)
            Button(String(localized: "Resume")) {
                state.isCapturePaused = false
            }
            .buttonStyle(.link)
            .font(.caption)
        }
        .padding(.horizontal, 12)
        .padding(.bottom, 6)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("query-history-paused-banner")
    }

    private func binding(for source: QueryHistorySource) -> Binding<Bool> {
        Binding(
            get: { state.sources.contains(source) },
            set: { isOn in
                var updated = state.sources
                if isOn {
                    updated.insert(source)
                } else {
                    updated.remove(source)
                }
                guard !updated.isEmpty else { return }
                state.sources = updated
            }
        )
    }

    private func confirmClear() {
        Task { @MainActor in
            let confirmed = await AlertHelper.confirmDestructive(
                title: String(localized: "Clear Query History?"),
                message: HistoryClearSummary.message(
                    showsAllConnections: state.showsAllConnections,
                    sources: state.sources,
                    outcome: state.outcome,
                    dateRange: state.dateRange,
                    searchText: state.searchText
                ),
                confirmButton: String(localized: "Clear"),
                cancelButton: String(localized: "Cancel")
            )
            guard confirmed else { return }
            await viewModel.clearVisibleScope()
        }
    }

    private func reload() {
        Task { await viewModel.reload() }
    }
}
