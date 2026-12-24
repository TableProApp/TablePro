import SwiftUI
import TableProModels

// The detail column of the open connection: a table, the query editor, nothing picked yet, or why there is no session.
struct ConnectionDetailColumn: View {
    @Environment(ConnectionCoordinatorStore.self) private var coordinatorStore
    @Environment(ScenePresenter.self) private var presenter
    let connection: DatabaseConnection?

    var body: some View {
        if let connection {
            let coordinator = coordinatorStore.existing(connection.id)
            let screen = ConnectedScreen.resolve(coordinator, isHeldByEditor: presenter.isHeldByEditor)
            if let coordinator, screen.showsNavigators {
                ConnectionDetailContent(coordinator: coordinator)
            } else {
                ConnectionStateView(connection: connection, coordinator: coordinator, screen: screen)
            }
        }
    }
}

private struct ConnectionDetailContent: View {
    @Environment(AppState.self) private var appState
    @Environment(ScenePresenter.self) private var presenter
    let coordinator: ConnectionCoordinator

    var body: some View {
        NavigationStack {
            content
                .connectionStatusToolbar(
                    for: coordinator,
                    location: coordinator.detail == nil ? nil : coordinator.location.underObject,
                    onEditConnection: presenter.editAction(for: coordinator.connection, in: appState)
                )
                .transactionBar(for: coordinator)
                // On what the stack shows, not on the stack: a collapsed split view that has taken the column off screen
                // never counts a replaced stack as back on it, so a table's load is cancelled and restarted forever.
                .id(DetailKey(connectionId: coordinator.connection.id, detail: identity))
        }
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
