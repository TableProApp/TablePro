import SwiftUI
import TableProConnectionLibrary
import TableProModels

extension View {
    func openConnectionHost(_ connection: DatabaseConnection?, close: @escaping () -> Void) -> some View {
        modifier(OpenConnectionHost(connection: connection, close: close))
    }
}

// The open connection's lifetime sits on the split view, which never leaves the screen: a collapsed split view takes
// the content column off screen whenever the detail is pushed, and that would cancel an open or a reload in flight.
private struct OpenConnectionHost: ViewModifier {
    @Environment(AppState.self) private var appState
    @Environment(ConnectionCoordinatorStore.self) private var coordinatorStore
    @Environment(ScenePresenter.self) private var presenter
    @Environment(SceneMenuState.self) private var menuState: SceneMenuState?
    @Environment(\.scenePhase) private var scenePhase

    let connection: DatabaseConnection?
    let close: () -> Void

    @State private var menuOwner = UUID()
    @State private var heldCoordinator: ConnectionCoordinator?
    @State private var hapticSuccess = false
    @State private var hapticError = false
    @State private var showDeletedAlert = false
    @State private var dataImport: IdentifiableURL?
    @State private var dataImportMove: PendingDataImport?
    // Stands in while no connection is open, so the prompt modifier never comes and goes with the split view under it.
    @State private var idlePrompts = ConnectionPromptQueue()

    private var connectionId: UUID? { connection?.id }

    private var coordinator: ConnectionCoordinator? {
        connectionId.flatMap { coordinatorStore.existing($0) }
    }

    private var liveRecord: DatabaseConnection? {
        guard let connectionId else { return nil }
        return appState.connections.first { $0.id == connectionId }
    }

    private var isRemoved: Bool {
        connectionId.map { appState.isConnectionRemoved($0) } ?? false
    }

    private var request: OpenRequest {
        OpenRequest(
            connectionId: connectionId,
            generation: connectionId.map { coordinatorStore.generation(for: $0) } ?? 0,
            attempts: presenter.connectAttempts
        )
    }

    private var sessionSignals: SessionSignals? {
        guard let connectionId else { return nil }
        let transactions = appState.sessionTransactions
        return SessionSignals(
            rollBacks: transactions.rollBackCount(for: connectionId),
            catalogGeneration: appState.catalogChanges.generation(for: connectionId),
            isBusy: transactions.isBusy(connectionId),
            sessionRevision: appState.sessionRevision(for: connectionId)
        )
    }

    private var editorHold: EditorHoldTarget {
        EditorHoldTarget(coordinator: coordinator.map(ObjectIdentifier.init), isHeld: presenter.isHeldByEditor)
    }

    // Before the session is up the database is only the one remembered from last time, so the connection stands alone.
    private var windowTitle: String? {
        guard let connection else { return nil }
        guard let coordinator, isConnected || coordinator.isLost else {
            return connection.name.isEmpty ? connection.host : connection.name
        }
        return coordinator.location.windowTitle
    }

    func body(content: Content) -> some View {
        content
            .task(id: request) { await open() }
            .onChange(of: windowTitle, initial: true) { _, title in presenter.windowTitle = title }
            .onChange(of: presenter.pendingTable) { _, _ in
                guard let coordinator, let connectionId, let table = presenter.takeTable(for: connectionId) else { return }
                coordinator.pendingTableName = table
                showPendingTable(on: coordinator)
            }
            .onChange(of: scenePhase) { _, phase in
                guard phase == .active else { return }
                Task { await coordinator?.reconnectIfNeeded() }
            }
            .onChange(of: connectionId.flatMap { appState.tunnelDeaths[$0] }) {
                Task { await coordinator?.reconnectIfNeeded() }
            }
            .onChange(of: sessionSignals) { old, new in
                guard let old, let new, let coordinator else { return }
                if new.rollBacks != old.rollBacks {
                    Task { await coordinator.reloadAfterRollBack() }
                }
                // A reload that would have read a busy session waits for it.
                if new.catalogGeneration != old.catalogGeneration || (old.isBusy && !new.isBusy) {
                    Task { await coordinator.reloadChangedCatalog() }
                }
                if new.sessionRevision != old.sessionRevision {
                    Task { await coordinator.followLiveSession() }
                }
            }
            .onChange(of: editorHold, initial: true) { syncEditorHold() }
            .onChange(of: coordinator.map(ObjectIdentifier.init), initial: true) { publishNavigators() }
            .onChange(of: [showsNavigators, presenter.isHeldByEditor, coordinator?.detail != nil]) { publishNavigators() }
            .onChange(of: isRemoved, initial: true) { _, removed in
                guard removed else { return }
                showDeletedAlert = true
            }
            .alert(String(localized: "Connection Deleted"), isPresented: $showDeletedAlert) {
                Button("OK", role: .cancel) { close() }
            } message: {
                Text("This connection no longer exists. It may have been removed from another device.")
            }
            .alert(
                coordinator?.failureAlertTitle ?? "",
                isPresented: failureAlertPresented
            ) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(coordinator?.failureAlertMessage ?? "")
            }
            .userActivity(SceneIntent.viewConnectionActivity, isActive: offersHandoff) { activity in
                guard let connection else { return }
                activity.title = connection.name.isEmpty ? connection.host : connection.name
                activity.isEligibleForHandoff = true
                activity.userInfo = ["connectionId": connection.id.uuidString]
            }
            // A file opened from another app waits for the session, so it lands on a connected one.
            .onChange(of: presenter.pendingDataImport, initial: true) { _, _ in
                takePendingDataImport()
            }
            .onChange(of: isConnected) { _, _ in
                takePendingDataImport()
            }
            .sheet(item: $dataImport, onDismiss: dataImportDidDismiss) { item in
                if let coordinator {
                    MobileImportSheet(fileURL: item.url, connectionChoice: importConnectionChoice)
                        .environment(appState)
                        .environment(coordinator)
                }
            }
            // Here, not on the content column: a collapsed split view takes that column off screen whenever the
            // detail is pushed, and a prompt with no screen is turned down.
            .connectionPrompts(coordinator?.prompts ?? idlePrompts)
            .sensoryFeedback(.success, trigger: hapticSuccess)
            .sensoryFeedback(.error, trigger: hapticError)
    }

    // Try Again runs here too, so closing the connection abandons it the way it abandons the first attempt.
    private func open() async {
        guard let connectionId, let record = liveRecord else { return }
        let resolved = coordinatorStore.coordinator(for: record, appState: appState)
        if let table = presenter.takeTable(for: connectionId) {
            resolved.pendingTableName = table
        }
        if case .connected = resolved.phase {
            showPendingTable(on: resolved)
            // The session can die while the connection is not shown, and nothing else pings it before a read fails.
            await resolved.reconnectIfNeeded()
            return
        }
        let wantsTable = resolved.pendingTableName != nil
        await resolved.connect()
        guard !Task.isCancelled else { return }
        switch resolved.phase {
        case .connected:
            if wantsTable, resolved.pendingTableName == nil, resolved.selectedTable != nil {
                presenter.showDetail()
            }
            await resolved.loadHistory()
            hapticSuccess.toggle()
        case .lost:
            // A lost open comes back to the navigators through Reconnect, which never runs this task.
            await resolved.loadHistory()
            hapticError.toggle()
        case .failed:
            hapticError.toggle()
        case .notConnected, .connecting:
            break
        }
    }

    private func showPendingTable(on coordinator: ConnectionCoordinator) {
        guard coordinator.pendingTableName != nil else { return }
        coordinator.navigateToPendingTable()
        guard coordinator.pendingTableName == nil else { return }
        presenter.showDetail()
    }

    // The coordinator that leaves the screen stops holding its session for an edit made on it.
    private func syncEditorHold() {
        let current = coordinator
        if let previous = heldCoordinator, previous !== current {
            previous.isHeldByEditor = false
        }
        heldCoordinator = current
        current?.isHeldByEditor = presenter.isHeldByEditor
    }

    private func publishNavigators() {
        guard let coordinator else {
            menuState?.withdrawNavigators(menuOwner)
            return
        }
        menuState?.publishNavigators(ConnectionNavigatorActions(
            // A row with unsaved edits holds the detail column, and an unconnected one shows no editor.
            canShowQueryEditor: showsNavigators && !presenter.isHeldByEditor,
            hasDetail: coordinator.detail != nil,
            select: { [presenter] navigator in
                coordinator.navigator = navigator
                presenter.compactColumn = .content
            },
            showQueryEditor: { [presenter] in
                guard !presenter.isHeldByEditor else { return }
                coordinator.openQueryEditor()
                presenter.showDetail()
            }
        ), from: menuOwner)
    }

    private var showsNavigators: Bool {
        ConnectedScreen.resolve(coordinator, isHeldByEditor: presenter.isHeldByEditor).showsNavigators
    }

    private var isConnected: Bool {
        guard let coordinator, case .connected = coordinator.phase else { return false }
        return true
    }

    private var offersHandoff: Bool {
        guard let connection else { return false }
        return appState.offersHandoff(for: connection)
    }

    private var failureAlertPresented: Binding<Bool> {
        Binding(
            get: { coordinator?.showFailureAlert ?? false },
            set: { coordinator?.showFailureAlert = $0 }
        )
    }

    private func takePendingDataImport() {
        guard dataImport == nil, let connectionId, isConnected,
              let url = presenter.takeDataImport(for: connectionId) else { return }
        dataImport = IdentifiableURL(url: url)
    }

    private var importConnectionChoice: ImportConnectionChoice {
        ImportConnectionChoice { id, url in
            dataImportMove = PendingDataImport(connectionId: id, fileURL: url)
        }
    }

    // Moved only once this sheet is gone, so the other connection opens with no sheet still on screen.
    private func dataImportDidDismiss() {
        guard let move = dataImportMove else {
            takePendingDataImport()
            return
        }
        dataImportMove = nil
        presenter.moveDataImport(move.fileURL, to: move.connectionId)
    }
}

nonisolated private struct OpenRequest: Equatable {
    let connectionId: UUID?
    let generation: Int
    let attempts: Int
}

nonisolated private struct SessionSignals: Equatable {
    let rollBacks: Int
    let catalogGeneration: Int
    let isBusy: Bool
    let sessionRevision: Int
}

nonisolated private struct EditorHoldTarget: Equatable {
    let coordinator: ObjectIdentifier?
    let isHeld: Bool
}
