import SwiftUI
import TableProModels

// The detail column of the open connection: a table, the query editor, or nothing picked yet.
struct ConnectionDetailColumn: View {
    @Environment(ConnectionCoordinatorStore.self) private var coordinatorStore
    @Environment(ScenePresenter.self) private var presenter
    let connectionId: UUID?

    var body: some View {
        if let connectionId, let coordinator = coordinatorStore.existing(connectionId), showsDetail(of: coordinator) {
            ConnectionDetailContent(coordinator: coordinator)
        }
    }

    private func showsDetail(of coordinator: ConnectionCoordinator) -> Bool {
        let screen = ConnectedScreen.resolve(
            phase: coordinator.phase,
            isReconnecting: coordinator.isReconnecting,
            isHeldByEditor: presenter.isHeldByEditor
        )
        guard case .navigators = screen else { return false }
        return true
    }
}

private struct ConnectionDetailContent: View {
    let coordinator: ConnectionCoordinator

    var body: some View {
        NavigationStack {
            content
                .connectionStatusToolbar(
                    for: coordinator,
                    location: coordinator.detail == nil ? nil : coordinator.location.underObject
                )
                .transactionBar(for: coordinator)
        }
        .id(DetailKey(connectionId: coordinator.connection.id, detail: identity))
        .environment(coordinator)
    }

    @ViewBuilder
    private var content: some View {
        switch coordinator.detail {
        case .table(let table):
            DataBrowserView(table: table)
                .disabled(coordinator.isSwitching)
        case .queryEditor:
            QueryEditorView(connectionId: coordinator.connection.id)
                .disabled(coordinator.isSwitching)
        case nil:
            ContentUnavailableView(
                coordinator.objectNoun.noneSelectedTitle,
                systemImage: "tablecells",
                description: Text(verbatim: coordinator.objectNoun.noneSelectedMessage)
            )
        }
    }

    // A table reopens with each database switch; the editor keeps its text and results across one.
    private var identity: DetailIdentity {
        switch coordinator.detail {
        case .table:
            .table(TableBrowserIdentity(coordinator.selectedTable, coordinator.activeDatabase))
        case .queryEditor:
            .queryEditor
        case nil:
            .empty
        }
    }
}

// Keyed by the connection too, so switching connections never hands one connection's editor state to another.
nonisolated private struct DetailKey: Hashable {
    let connectionId: UUID
    let detail: DetailIdentity
}

nonisolated private enum DetailIdentity: Hashable {
    case table(TableBrowserIdentity)
    case queryEditor
    case empty
}
