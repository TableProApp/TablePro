import AppKit
import SwiftUI

struct HistoryListPane: View {
    @ObservedObject var viewModel: HistoryPanelViewModel
    let actions: HistoryEntryActions

    var body: some View {
        content
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    @ViewBuilder
    private var content: some View {
        if viewModel.isLoading, !viewModel.hasLoadedOnce {
            // A local history answers within a frame, so the column stays blank rather than flashing a spinner.
            Color.clear
        } else if viewModel.isEmpty {
            emptyState
        } else {
            entryList
        }
    }

    // A history is read by arrowing through it, so the list owns the keyboard: Return opens the query and
    // Command-Return runs it, as in the spec for every navigator that holds SQL.
    private var entryList: some View {
        FieldDrivenList(
            sections: viewModel.sections.map { section in
                FieldDrivenListSection(
                    id: String(section.day.timeIntervalSince1970),
                    title: QueryHistoryGrouping.title(for: section.day),
                    items: section.entries
                )
            },
            selection: selectionBinding,
            accessibilityLabel: String(localized: "Query History"),
            rowHeight: 40,
            usesSourceListStyle: true,
            onPrimaryAction: { id in
                guard let entry = entry(id) else { return }
                actions.load(entry)
            },
            onAlternateAction: { id in
                guard let entry = entry(id), actions.canRun(entry) else {
                    NSSound.beep()
                    return
                }
                actions.runInNewTab(entry)
            },
            menuItems: { ids in menuItems(for: ids) },
            acceptsFocus: true,
            onDeleteCommand: { Task { await viewModel.deleteSelection() } },
            onCopyCommand: {
                guard let entry = viewModel.selectedEntry else { return }
                actions.copy(entry)
            },
            accessibilityIdentifier: "query-history-list",
            row: { entry in
                HistoryRowView(entry: entry, connectionLabel: viewModel.connectionLabel(for: entry))
            }
        )
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if viewModel.hasMore {
                loadMoreBar
            }
        }
    }

    private var selectionBinding: Binding<Set<UUID>> {
        Binding(
            get: { viewModel.selectedEntryId.map { [$0] } ?? [] },
            set: { viewModel.selectedEntryId = $0.first }
        )
    }

    private func entry(_ id: UUID) -> QueryHistoryEntry? {
        viewModel.sections.lazy.flatMap(\.entries).first { $0.id == id }
    }

    private var loadMoreBar: some View {
        HStack {
            Spacer()
            Button {
                Task { await viewModel.loadMore() }
            } label: {
                if viewModel.isLoadingMore {
                    ProgressView().controlSize(.small)
                } else {
                    Text("Load More")
                }
            }
            .buttonStyle(.link)
            .disabled(viewModel.isLoadingMore)
            .accessibilityIdentifier("query-history-load-more")
            Spacer()
        }
        .padding(.vertical, 6)
    }

    @ViewBuilder
    private var emptyState: some View {
        Group {
            if viewModel.isStoreUnavailable {
                UnavailableStateView {
                    Label(String(localized: "Query History Is Unavailable"), systemImage: "exclamationmark.triangle")
                } description: {
                    Text("TablePro could not open its query history database, so nothing is being recorded and nothing can be shown. Your existing history is still on disk.")
                }
            } else if viewModel.state.hasNarrowingFilter {
                UnavailableStateView {
                    Label(String(localized: "No Matching Queries"), systemImage: "magnifyingglass")
                } description: {
                    Text("No query matches the current search and filters.")
                } actions: {
                    Button(String(localized: "Clear Filters")) {
                        viewModel.state.resetFilters()
                        Task { await viewModel.reload() }
                    }
                }
            } else {
                UnavailableStateView {
                    Label(String(localized: "No History Yet"), systemImage: "clock")
                } description: {
                    Text(viewModel.state.showsAllConnections
                        ? String(localized: "Queries you run show here.")
                        : String(localized: "Queries you run on this connection show here."))
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("query-history-empty")
    }

    private func menuItems(for ids: Set<UUID>) -> [FieldDrivenMenuItem] {
        guard let id = ids.first, let entry = entry(id) else { return [] }
        var items = [FieldDrivenMenuItem(title: String(localized: "Open in New Tab")) { actions.load(entry) }]
        if actions.canRun(entry) {
            items.append(FieldDrivenMenuItem(title: String(localized: "Run in New Tab")) { actions.runInNewTab(entry) })
        }
        return items + [
            .separator,
            FieldDrivenMenuItem(title: String(localized: "Copy Query")) { actions.copy(entry) },
            FieldDrivenMenuItem(title: String(localized: "Save Query…")) { actions.saveQuery(entry) },
            .separator,
        ] + rewindItems(for: entry) + [
            FieldDrivenMenuItem(title: String(localized: "Delete")) {
                Task { await viewModel.delete(entry) }
            },
        ]
    }

    // Only a grid save has rows to put back. Everything else in this list is SQL somebody typed.
    private func rewindItems(for entry: QueryHistoryEntry) -> [FieldDrivenMenuItem] {
        guard entry.source == .rowEdit, actions.canRestorePreviousValues(entry) else { return [] }
        return [
            FieldDrivenMenuItem(title: String(localized: "Restore Previous Values…")) {
                actions.restorePreviousValues(entry)
            },
            .separator,
        ]
    }
}
