import AppKit
import SwiftUI

// The History navigator: the query history of this connection, or of every connection, in the sidebar. The selected
// entry's details go to the window's inspector.
struct HistoryNavigatorView: View {
    // Unobserved: the navigator reads nothing published off the coordinator, it only calls actions on it.
    let coordinator: MainContentCoordinator

    @ObservedObject private var viewModel: HistoryPanelViewModel
    @ObservedObject private var panelState: HistoryPanelState

    @State private var saveQueryItem: FavoriteDialogQuery?

    init(coordinator: MainContentCoordinator) {
        self.coordinator = coordinator
        let model = coordinator.historyNavigatorModel()
        self.viewModel = model
        self.panelState = model.state
    }

    private var connectionId: UUID { coordinator.connectionId }

    var body: some View {
        VStack(spacing: 0) {
            HistoryNavigatorBar(viewModel: viewModel, state: panelState)
            HistoryListPane(
                viewModel: viewModel,
                actions: actions
            )
        }
        .task {
            await viewModel.activate()
        }
        .onAppear {
            if #available(macOS 14.0, *) {
                FeatureTipSignals.queryHistoryShown()
            }
            inspect(viewModel.selectedEntry)
        }
        .onDisappear {
            viewModel.deactivate()
            coordinator.trailingPaneState?.inspector.historyInspection = nil
        }
        .onChange(of: viewModel.selectedEntryId) { _ in
            inspect(viewModel.selectedEntry)
        }
        .sheet(item: $saveQueryItem) { item in
            FavoriteEditDialog(
                connectionId: connectionId,
                favorite: nil,
                initialQuery: item.query,
                folders: coordinator.queriesViewModel?.nodes.collectFolders() ?? []
            )
        }
    }

    private var actions: HistoryEntryActions {
        HistoryEntryActions(
            connectionId: connectionId,
            load: { load($0) },
            runInNewTab: { runInNewTab($0) },
            copy: { ClipboardService.shared.writeText($0.query) },
            saveQuery: { saveQueryItem = FavoriteDialogQuery(query: $0.query) },
            canRestorePreviousValues: { entry in
                entry.connectionId == connectionId && coordinator.canRestoreSave(historyId: entry.id)
            },
            restorePreviousValues: { coordinator.rewindSave(historyId: $0.id) }
        )
    }

    // The inspector shows the entry the user picked here until a row or a tab is picked in the editor.
    private func inspect(_ entry: QueryHistoryEntry?) {
        guard let inspector = coordinator.trailingPaneState?.inspector else { return }
        guard let entry else {
            inspector.historyInspection = nil
            return
        }
        inspector.historyInspection = HistoryInspection(
            entry: entry,
            connectionLabel: viewModel.connectionLabel(for: entry),
            actions: actions
        )
    }

    private func load(_ entry: QueryHistoryEntry) {
        coordinator.openQuery(
            entry.query,
            on: entry.connectionId,
            databaseName: entry.databaseName,
            intent: .loadIntoFrontTab
        )
    }

    // Running belongs to the connection that recorded the query; a foreign entry loads into its own window instead.
    private func runInNewTab(_ entry: QueryHistoryEntry) {
        guard entry.connectionId == connectionId else { return }
        coordinator.openQuery(
            entry.query,
            on: entry.connectionId,
            databaseName: entry.databaseName,
            intent: .runInNewTab
        )
    }
}

// What a history entry offers, shared by the navigator's rows and the inspector.
struct HistoryEntryActions {
    let connectionId: UUID
    let load: (QueryHistoryEntry) -> Void
    let runInNewTab: (QueryHistoryEntry) -> Void
    let copy: (QueryHistoryEntry) -> Void
    let saveQuery: (QueryHistoryEntry) -> Void
    let canRestorePreviousValues: (QueryHistoryEntry) -> Bool
    let restorePreviousValues: (QueryHistoryEntry) -> Void

    func canRun(_ entry: QueryHistoryEntry) -> Bool {
        entry.connectionId == connectionId
    }
}

// Compared by entry: the actions are rebuilt with each navigator update and never change what is drawn.
struct HistoryInspection: Equatable {
    let entry: QueryHistoryEntry
    let connectionLabel: HistoryConnectionLabel?
    let actions: HistoryEntryActions

    static func == (lhs: HistoryInspection, rhs: HistoryInspection) -> Bool {
        lhs.entry.id == rhs.entry.id && lhs.connectionLabel == rhs.connectionLabel
    }
}
