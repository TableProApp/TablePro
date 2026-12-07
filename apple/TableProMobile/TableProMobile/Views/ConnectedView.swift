import SwiftUI
import TableProConnectionLibrary
import TableProDatabase
import TableProModels
import TableProUIModels

// The content column: the connection's state while it opens, then its navigators. Its lifetime is OpenConnectionHost's.
struct ConnectedView: View {
    @Environment(AppState.self) private var appState
    @Environment(ConnectionCoordinatorStore.self) private var coordinatorStore
    @Environment(ScenePresenter.self) private var presenter
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    let connection: DatabaseConnection
    let disconnect: () -> Void

    @State private var databaseSwitchAwaitingRollBack: String?
    @State private var isConfirmingDisconnect = false
    @State private var savedQueryFolderExpansion: Set<UUID> = []

    private var displayTitle: String {
        connection.name.isEmpty ? connection.host : connection.name
    }

    private var liveRecord: DatabaseConnection {
        appState.connections.first { $0.id == connection.id } ?? connection
    }

    var body: some View {
        if let coordinator = coordinatorStore.existing(connection.id) {
            screen(for: coordinator)
                .environment(coordinator)
        } else {
            statusScreen(connectingView(nil))
        }
    }

    @ViewBuilder
    private func screen(for coordinator: ConnectionCoordinator) -> some View {
        switch ConnectedScreen.resolve(
            phase: coordinator.phase,
            isReconnecting: coordinator.isReconnecting,
            isHeldByEditor: presenter.isHeldByEditor
        ) {
        case .connecting:
            statusScreen(connectingView(coordinator))
        case .notConnected:
            statusScreen(notConnectedView)
        case .failed(let error):
            statusScreen(unavailableView(
                error,
                title: String(format: String(localized: "Couldn't Connect to %@"), displayTitle),
                systemImage: nil,
                retryTitle: String(localized: "Try Again")
            ) { presenter.retryConnect() })
        case .lost(let error):
            let presentation = ConnectionStatusPresentation(coordinator.displayStatus)
            // The toolbar's Reconnect: a redial where the window was, not a fresh open of the saved database.
            statusScreen(unavailableView(error, title: presentation.title, systemImage: presentation.symbol?.systemName) {
                await coordinator.reconnect()
            })
        case .navigators:
            navigators(coordinator)
        }
    }

    private func statusScreen(_ content: some View) -> some View {
        content
            .navigationTitle(displayTitle)
            .navigationBarTitleDisplayMode(.inline)
    }

    private func unavailableView(
        _ error: AppError,
        title: String?,
        systemImage: String?,
        retryTitle: String = String(localized: "Reconnect"),
        retry: @escaping () async -> Void
    ) -> some View {
        ErrorView(
            error: error,
            title: title,
            systemImage: systemImage,
            retryTitle: retryTitle,
            onRetry: error.canRetry ? retry : nil,
            onEditConnection: connection.isSample ? nil : { presenter.present(.editConnection(liveRecord)) }
        )
    }

    // A cancelled connect is neither a failure nor a lost session, so it offers Connect and no error.
    private var notConnectedView: some View {
        ContentUnavailableView {
            Text(String(localized: "Not Connected"))
        } actions: {
            Button(String(localized: "Connect")) { presenter.retryConnect() }
                .buttonStyle(.borderedProminent)
        }
    }

    private func connectingView(_ coordinator: ConnectionCoordinator?) -> some View {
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

    // MARK: - Navigators

    private func navigators(_ coordinator: ConnectionCoordinator) -> some View {
        @Bindable var coordinator = coordinator
        // Side by side, the detail column already shows the status and the transaction bar.
        let isCollapsed = horizontalSizeClass == .compact
        // An unsaved row edit in the detail column would be thrown away by anything here that replaces it.
        return navigatorList(coordinator)
            .disabled(coordinator.isSwitching || presenter.isHeldByEditor)
            .topSafeAreaBar {
                Picker("Navigator", selection: $coordinator.navigator) {
                    Text("Objects").tag(ConnectionNavigator.objects)
                    Text("Queries").tag(ConnectionNavigator.queries)
                    Text("History").tag(ConnectionNavigator.history)
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .padding(.horizontal, 16)
                .padding(.bottom, 8)
            }
            .navigationTitle(displayTitle)
            .navigationBarTitleDisplayMode(.inline)
            .toolbarTitleMenu { titleMenu(coordinator) }
            .toolbar { navigatorToolbar(coordinator) }
            .connectionStatusToolbar(for: coordinator, isEnabled: isCollapsed)
            .transactionBar(for: coordinator, isEnabled: isCollapsed)
            .confirmationDialog(
                String(localized: "Switch Database?"),
                isPresented: Binding(
                    get: { databaseSwitchAwaitingRollBack != nil },
                    set: { if !$0 { databaseSwitchAwaitingRollBack = nil } }
                ),
                titleVisibility: .visible,
                presenting: databaseSwitchAwaitingRollBack
            ) { database in
                Button(String(localized: "Switch"), role: .destructive) {
                    Task { await coordinator.switchDatabase(to: database) }
                }
            } message: { _ in
                Text(String(
                    format: String(localized: "The database “%@” has an open transaction. Switching rolls it back and discards its uncommitted changes."),
                    coordinator.activeDatabase
                ))
            }
            .confirmationDialog(
                String(format: String(localized: "Disconnect from %@?"), displayTitle),
                isPresented: $isConfirmingDisconnect,
                titleVisibility: .visible
            ) {
                Button(String(localized: "Disconnect"), role: .destructive, action: disconnect)
            } message: {
                Text("The open transaction is rolled back and its uncommitted changes are discarded.")
            }
    }

    @ViewBuilder
    private func navigatorList(_ coordinator: ConnectionCoordinator) -> some View {
        switch coordinator.navigator {
        case .objects:
            TableListView(connectionId: connection.id)
        case .queries:
            savedQueries(coordinator)
        case .history:
            QueryHistoryView()
        }
    }

    @ViewBuilder
    private func savedQueries(_ coordinator: ConnectionCoordinator) -> some View {
        switch appState.savedQueries.status {
        case .ready:
            SavedQueryListView(connectionId: connection.id, expandedFolderIds: $savedQueryFolderExpansion) { sql in
                coordinator.openQueryEditor(with: SavedQueryDraft.editorText(opening: sql))
                presenter.showDetail()
            }
        case .loading:
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .failed:
            ContentUnavailableView {
                Label("Saved Queries Unavailable", systemImage: "exclamationmark.triangle")
            } description: {
                Text("TablePro could not read your saved queries. Nothing on this device has been changed.")
            } actions: {
                Button("Try Again") {
                    appState.savedQueries.retryLoadIfFailed()
                }
                .buttonStyle(.borderedProminent)
            }
        }
    }

    @ToolbarContentBuilder
    private func navigatorToolbar(_ coordinator: ConnectionCoordinator) -> some ToolbarContent {
        if let badge = SafeModeBadge(level: connection.safeModeLevel, proof: .current) {
            ToolbarItem(placement: .topBarTrailing) {
                Label(badge.title, systemImage: badge.symbolName)
                    .foregroundStyle(badge.tint == .blocked ? Color.red : Color.orange)
            }
        }
        ToolbarItem(placement: .topBarTrailing) {
            Button {
                coordinator.openQueryEditor()
                presenter.showDetail()
            } label: {
                Label("Query Editor", systemImage: "square.and.pencil")
            }
            .disabled(presenter.isHeldByEditor)
        }
    }

    // MARK: - Title Menu

    @ViewBuilder
    private func titleMenu(_ coordinator: ConnectionCoordinator) -> some View {
        if coordinator.supportsDatabaseSwitching && coordinator.databases.count > 1 {
            Picker(selection: Binding(
                get: { coordinator.activeDatabase },
                set: { requestDatabaseSwitch(to: $0, on: coordinator) }
            )) {
                ForEach(coordinator.databases, id: \.self) { database in
                    Text(verbatim: database).tag(database)
                }
            } label: {
                Label("Database", systemImage: "cylinder.split.1x2")
            }
            .pickerStyle(.menu)
            .disabled(coordinator.isSwitching || presenter.isHeldByEditor || coordinator.anotherWindowHoldsEditor)
        }
        if coordinator.supportsSchemas && coordinator.schemas.count > 1 {
            Picker(selection: Binding(
                get: { coordinator.activeSchema },
                set: { schema in Task { await coordinator.switchSchema(to: schema) } }
            )) {
                ForEach(coordinator.schemas, id: \.self) { schema in
                    Text(verbatim: schema).tag(schema)
                }
            } label: {
                Label("Schema", systemImage: "square.3.layers.3d")
            }
            .pickerStyle(.menu)
            .disabled(coordinator.isSwitching || presenter.isHeldByEditor)
        }
        Section {
            Button {
                presenter.present(.connectionInfo(connection.id))
            } label: {
                Label("Connection Info", systemImage: "info.circle")
            }
            if ConnectionStatusPresentation(coordinator.displayStatus).offersDisconnect {
                Button(role: .destructive) {
                    if coordinator.transactionHold != nil {
                        isConfirmingDisconnect = true
                    } else {
                        disconnect()
                    }
                } label: {
                    Label("Disconnect", systemImage: "xmark.circle")
                }
                .disabled(presenter.isHeldByEditor || coordinator.anotherWindowHoldsEditor)
            }
        }
    }

    private func requestDatabaseSwitch(to database: String, on coordinator: ConnectionCoordinator) {
        guard database != coordinator.activeDatabase else { return }
        if TransactionIndicatorContent.databaseSwitchEndsSession(for: coordinator.connection.type),
           coordinator.transactionHold != nil {
            databaseSwitchAwaitingRollBack = database
        } else {
            Task { await coordinator.switchDatabase(to: database) }
        }
    }
}
