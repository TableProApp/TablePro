import SwiftUI
import TableProModels

// A connection with no session to browse: opening, refused, or not open. It takes the column people look at, which is
// the detail column where the columns sit side by side.
struct ConnectionStateView: View {
    @Environment(AppState.self) private var appState
    @Environment(ScenePresenter.self) private var presenter
    let connection: DatabaseConnection
    let coordinator: ConnectionCoordinator?
    let screen: ConnectedScreen

    private var displayTitle: String {
        connection.name.isEmpty ? connection.host : connection.name
    }

    var body: some View {
        switch screen {
        case .connecting:
            connectingView
        case .notConnected:
            notConnectedView
        case .failed(let error):
            ErrorView(
                error: error,
                title: String(format: String(localized: "Couldn't Connect to %@"), displayTitle),
                onRetry: error.canRetry ? { presenter.retryConnect() } : nil,
                onEditConnection: presenter.editAction(for: connection, in: appState)
            )
        case .navigators:
            EmptyView()
        }
    }

    // A cancelled connect is neither a failure nor a lost session, so it offers Connect and no error.
    private var notConnectedView: some View {
        ContentUnavailableView {
            Text(String(localized: "Not Connected"))
        } description: {
            if let coordinator {
                Text(verbatim: coordinator.notConnectedReason)
            }
        } actions: {
            Button(String(localized: "Connect")) { presenter.retryConnect() }
                .buttonStyle(.borderedProminent)
            if let editConnection = presenter.editAction(for: connection, in: appState) {
                Button("Edit Connection", action: editConnection)
                    .buttonStyle(.bordered)
            }
        }
    }

    private var connectingView: some View {
        VStack(spacing: 16) {
            ProgressView {
                Text(String(format: String(localized: "Connecting to %@..."), displayTitle))
            }
            Button(String(localized: "Cancel"), role: .cancel) {
                coordinator?.cancelConnect()
            }
            .buttonStyle(.bordered)
            .disabled(coordinator == nil)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
