import SwiftUI
import TableProConnectionLibrary
import TableProDatabase
import TableProModels
import TableProUIModels

// The content column: the open connection's navigators, and its state until it has a session where no detail column
// sits beside it. Its lifetime is OpenConnectionHost's.
struct ConnectedView: View {
    @Environment(AppState.self) private var appState
    @Environment(ConnectionCoordinatorStore.self) private var coordinatorStore
    @Environment(ScenePresenter.self) private var presenter
    let connection: DatabaseConnection
    // Side by side, the detail column shows the connection's state, its status and the transaction bar. Passed in,
    // because this column's own width class reads compact in a wide window too.
    let isCollapsed: Bool
    let disconnect: () -> Void

    @State private var databaseSwitchAwaitingRollBack: String?
    @State private var isConfirmingDisconnect = false
    @State private var savedQueryFolderExpansion: Set<UUID> = []

    private var displayTitle: String {
        connection.name.isEmpty ? connection.host : connection.name
    }

    var body: some View {
        let coordinator = coordinatorStore.existing(connection.id)
        let screen = ConnectedScreen.resolve(coordinator, isHeldByEditor: presenter.isHeldByEditor)
        if let coordinator, screen.showsNavigators {
            navigators(coordinator)
                .environment(coordinator)
        } else {
            Group {
                if isCollapsed {
                    ConnectionStateView(connection: connection, coordinator: coordinator, screen: screen)
                } else {
                    // The detail column shows the state, with what to do about it.
                    Text(verbatim: ConnectionStatusPresentation(coordinator?.displayStatus ?? .connecting).label)
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .navigationTitle(displayTitle)
            .navigationBarTitleDisplayMode(.inline)
        }
    }

    // MARK: - Navigators

    private func navigators(_ coordinator: ConnectionCoordinator) -> some View {
        // An unsaved row edit in the detail column would be thrown away by anything here that replaces it.
        navigatorList(coordinator)
            .disabled(coordinator.isSwitching || presenter.isHeldByEditor)
            .topSafeAreaBar {
                Picker("Navigator", selection: navigatorSelection(coordinator)) {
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
            .connectionStatusToolbar(
                for: coordinator,
                isEnabled: isCollapsed,
                location: coordinator.location.underConnection,
                onEditConnection: presenter.editAction(for: connection, in: appState)
            )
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
                ConfirmationText.disconnectTitle(displayTitle),
                isPresented: $isConfirmingDisconnect,
                titleVisibility: .visible
            ) {
                Button(String(localized: "Disconnect"), role: .destructive, action: disconnect)
            } message: {
                Text("The open transaction is rolled back and its uncommitted changes are discarded.")
            }
    }

    private func navigatorSelection(_ coordinator: ConnectionCoordinator) -> Binding<ConnectionNavigator> {
        Binding(
            get: { coordinator.navigator },
            set: { navigator in
                coordinator.navigator = navigator
                presenter.noteUse(of: .content)
            }
        )
    }

    private func showQueryEditor(_ coordinator: ConnectionCoordinator) {
        coordinator.openQueryEditor()
        presenter.showDetail()
    }

    @ViewBuilder
    private func navigatorList(_ coordinator: ConnectionCoordinator) -> some View {
        switch coordinator.navigator {
        case .objects:
            TableListView(connectionId: connection.id) { database in
                requestDatabaseSwitch(to: database, on: coordinator)
            }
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
            SavedQueryListView(
                connectionId: connection.id,
                expandedFolderIds: $savedQueryFolderExpansion,
                onOpen: { sql in
                    coordinator.openQueryEditor(with: SavedQueryDraft.editorText(opening: sql))
                    presenter.showDetail()
                },
                onShowEditor: { showQueryEditor(coordinator) }
            )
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
        SafeModeToolbarItem(level: connection.safeModeLevel)
        ToolbarItem(placement: .topBarTrailing) {
            Button {
                showQueryEditor(coordinator)
            } label: {
                Label("Query Editor", systemImage: "square.and.pencil")
            }
            .disabled(presenter.isHeldByEditor)
        }
    }

    // MARK: - Title Menu

    @ViewBuilder
    private func titleMenu(_ coordinator: ConnectionCoordinator) -> some View {
        if coordinator.offersOtherDatabases {
            DatabasePicker(coordinator: coordinator) { requestDatabaseSwitch(to: $0, on: coordinator) }
                .pickerStyle(.menu)
                .disabled(presenter.isHeldByEditor)
        }
        if coordinator.offersOtherSchemas {
            SchemaPicker(coordinator: coordinator)
                .pickerStyle(.menu)
                .disabled(presenter.isHeldByEditor)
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
