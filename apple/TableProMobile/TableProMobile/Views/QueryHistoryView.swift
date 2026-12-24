import SwiftUI

struct QueryHistoryView: View {
    @Environment(ConnectionCoordinator.self) private var coordinator
    @Environment(ScenePresenter.self) private var presenter
    @State private var showClearConfirmation = false
    @State private var searchText = ""

    private var shownItems: [QueryHistoryItem] {
        let newestFirst = coordinator.queryHistory.reversed()
        let term = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !term.isEmpty else { return Array(newestFirst) }
        return newestFirst.filter { $0.query.localizedCaseInsensitiveContains(term) }
    }

    var body: some View {
        let shown = shownItems
        List {
            ForEach(shown) { item in
                Button {
                    coordinator.openQueryEditor(with: item.query)
                    presenter.showDetail()
                } label: {
                    VStack(alignment: .leading, spacing: 4) {
                        HStack(alignment: .firstTextBaseline, spacing: 6) {
                            if !item.wasSuccessful {
                                Image(systemName: "exclamationmark.circle.fill")
                                    .font(.footnote)
                                    .foregroundStyle(.red)
                                    .accessibilityLabel(item.errorMessage ?? String(localized: "Failed"))
                            }
                            Text(verbatim: item.query)
                                .font(.system(.footnote, design: .monospaced))
                                .lineLimit(3)
                                .foregroundStyle(Color.primary)
                        }
                        if let errorMessage = item.errorMessage {
                            Text(errorMessage)
                                .font(.caption2)
                                .foregroundStyle(.red)
                                .lineLimit(2)
                        }
                        Text(item.timestamp, style: .relative)
                            .font(.caption2)
                            .foregroundStyle(Color.secondary)
                    }
                    .dimmedWhenDisabled()
                }
                .contextMenu {
                    Button {
                        ClipboardExporter.copyToClipboard(item.query)
                    } label: {
                        Label("Copy Query", systemImage: "doc.on.doc")
                    }
                }
            }
            .onDelete { indexSet in
                for index in indexSet {
                    coordinator.deleteHistoryItem(shown[index].id)
                }
            }

            if searchText.isEmpty, !coordinator.queryHistory.isEmpty || coordinator.keepsDamagedHistoryCopy {
                Section {
                    Button(String(localized: "Clear All History…"), role: .destructive) {
                        showClearConfirmation = true
                    }
                } footer: {
                    if coordinator.keepsDamagedHistoryCopy {
                        Text("A damaged history file from every connection was kept on this device. Clear All History deletes it.")
                    }
                }
            }
        }
        .listStyle(.insetGrouped)
        .confirmationDialog(
            ConfirmationText.clearHistoryTitle(coordinator.displayName),
            isPresented: $showClearConfirmation,
            titleVisibility: .visible
        ) {
            Button(String(localized: "Clear All"), role: .destructive) {
                coordinator.clearHistory()
            }
        } message: {
            Text(ConfirmationText.clearHistoryMessage(deletesDamagedCopy: coordinator.keepsDamagedHistoryCopy))
        }
        .navigatorSearch(text: $searchText, prompt: Text("Search History"))
        .overlay {
            if coordinator.queryHistory.isEmpty, !coordinator.keepsDamagedHistoryCopy {
                ContentUnavailableView(
                    "No History",
                    systemImage: "clock",
                    description: Text("Queries you run appear here.")
                )
            } else if shown.isEmpty, !searchText.isEmpty {
                ContentUnavailableView.search(text: searchText)
            }
        }
    }
}
