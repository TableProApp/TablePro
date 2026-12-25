//
//  ConnectionWorkspace.swift
//  TablePro
//

import AppKit
import Combine
import Foundation

@MainActor
internal final class ConnectionWorkspace {
    internal let connectionId: UUID
    internal private(set) var payload: EditorTabPayload?
    internal let autoConnect: Bool

    internal var payloadConnection: DatabaseConnection?

    internal var session: ConnectionSession? {
        didSet {
            sessionRevision &+= 1
            recordBrowsedContainer()
        }
    }

    internal private(set) var sessionRevision = 0

    internal var sessionState: SessionStateFactory.SessionState?
    internal var trailingPaneState: TrailingPaneState?
    internal var attemptToken: UUID?
    internal var phase: ConnectionWindowPhase

    // Per workspace: one window hosts several connections, and a shared stack undid one connection's edit from another.
    internal let undoManager: UndoManager
    internal let panes = WorkspacePanes()

    internal let agentSessions: AgentSessionRegistry

    // A driver install or a browser sign-in the unavailable pane runs before it connects again.
    internal let paneActivity = ConnectionPaneActivity()
    internal var pendingSignIn: PendingSignIn?
    internal var linkCredentials: LinkCredentials?
    internal let serverShell = ServerShell()

    internal private(set) var openedContainers: Set<String> = []

    internal let openedAt = Date()

    private var browseCancellable: AnyCancellable?
    private var statusCancellable: AnyCancellable?
    private var tabsCancellable: AnyCancellable?
    private var catalogCancellable: AnyCancellable?

    private var isReleased = false

    internal init(
        connectionId: UUID,
        payload: EditorTabPayload?,
        autoConnect: Bool,
        payloadConnection: DatabaseConnection?,
        session: ConnectionSession?,
        sessionState: SessionStateFactory.SessionState?,
        trailingPaneState: TrailingPaneState?,
        phase: ConnectionWindowPhase,
        agentSessions: AgentSessionRegistry = .shared
    ) {
        self.connectionId = connectionId
        self.payload = payload
        self.autoConnect = autoConnect
        self.payloadConnection = payloadConnection
        self.session = session
        self.sessionState = sessionState
        self.trailingPaneState = trailingPaneState
        self.phase = phase
        self.agentSessions = agentSessions
        self.undoManager = UndoManager()
        observeBrowsedContainer()
        recordBrowsedContainer()
    }

    private func observeBrowsedContainer() {
        browseCancellable = AppEvents.shared.browseContainerChanged
            .filter { [connectionId] changed in changed == connectionId }
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                self?.recordBrowsedContainer()
            }
        statusCancellable = AppEvents.shared.connectionStatusChanged
            .filter { [connectionId] change in change.connectionId == connectionId }
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                self?.recordBrowsedContainer()
            }
        tabsCancellable = AppEvents.shared.workspaceTabsChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                self?.recordTabContainers()
            }
        catalogCancellable = AppCommands.shared.containerChanged
            .filter { [connectionId] change in change.connectionId == connectionId }
            .receive(on: RunLoop.main)
            .sink { [weak self] change in
                guard let self, let type = self.connection?.type else { return }
                self.adoptContainerChange(change, target: PluginManager.shared.containerSwitchTarget(for: type))
            }
    }

    internal func adoptContainerChange(_ change: DatabaseContainerChange, target: ContainerSwitchTarget?) {
        guard let name = WorkspaceAnchoring.entryName(of: change.container, target: target),
              openedContainers.contains(name)
        else { return }
        closeContainer(name)
        guard case .renamed(let newName) = change.kind else { return }
        openContainer(newName)
    }

    private func recordBrowsedContainer() {
        guard !isReleased else { return }
        guard let container = WorkspaceRailStore.browsedWorkspace(for: connectionId)?.container else { return }
        openContainer(container)
    }

    private func recordTabContainers() {
        guard !isReleased, let type = connection?.type else { return }
        let target = PluginManager.shared.containerSwitchTarget(for: type)
        let held = WorkspaceAnchoring.containers(
            in: sessionState?.coordinator.tabManager.tabs ?? [],
            target: target
        )
        for container in held {
            openContainer(container)
        }
    }

    internal func openContainer(_ container: String) {
        guard !isReleased, !container.isEmpty, container != closingContainer else { return }
        guard openedContainers.insert(container).inserted else { return }
        AppEvents.shared.connectionWindowsChanged.send()
    }

    internal func closeContainer(_ container: String) {
        guard openedContainers.remove(container) != nil else { return }
        AppEvents.shared.connectionWindowsChanged.send()
    }

    internal private(set) var closingContainer: String?

    internal func beginClosing(_ container: String) {
        guard closingContainer != container else { return }
        closingContainer = container
        AppEvents.shared.connectionWindowsChanged.send()
    }

    internal func endClosing() {
        guard closingContainer != nil else { return }
        closingContainer = nil
        AppEvents.shared.connectionWindowsChanged.send()
    }

    private var pendingOpens: [PendingOpen] = []

    private enum PendingOpen {
        case payload(EditorTabPayload)
        case restoredTab(QueryTab, isStillClosed: () -> Bool, onAdopted: () -> Void)
        case move(PendingTabMove)
    }

    internal var connection: DatabaseConnection? {
        payloadConnection ?? session?.connection
    }

    internal var resolvedPane: ConnectionWindowPane {
        ConnectionWindowPaneResolver.pane(
            phase: phase,
            hasConnection: connection != nil,
            hasRenderableSession: session != nil && trailingPaneState != nil && sessionState != nil,
            awaitsAutoConnect: autoConnect
        )
    }

    internal var paneRenderKey: WorkspacePaneRenderKey {
        WorkspacePaneRenderKey(
            pane: resolvedPane,
            connection: connection,
            sessionRevision: sessionRevision
        )
    }

    // The session's tabs were saved as it went down, so a reconnect restores them rather than opening the founding content again.
    internal func retireFoundingPayload() {
        guard let payload, payload.intent != .restoreOrDefault else { return }
        self.payload = EditorTabPayload(connectionId: connectionId, intent: .restoreOrDefault)
    }

    internal func open(_ payload: EditorTabPayload) {
        guard let sessionState, let connection else {
            pendingOpens.append(.payload(payload))
            return
        }
        EditorTabOpener.apply(
            payload,
            to: sessionState.tabManager,
            connection: connection,
            toolbarState: sessionState.toolbarState
        )
    }

    internal func adoptRestoredTab(
        _ tab: QueryTab,
        isStillClosed: @escaping () -> Bool,
        onAdopted: @escaping () -> Void
    ) {
        guard let coordinator = sessionState?.coordinator else {
            pendingOpens.append(.restoredTab(tab, isStillClosed: isStillClosed, onAdopted: onAdopted))
            return
        }
        guard isStillClosed() else { return }
        coordinator.adoptRestoredTab(tab)
        onAdopted()
    }

    internal func queueMove(_ move: PendingTabMove) {
        guard phase == .connected, let coordinator = sessionState?.coordinator else {
            pendingOpens.append(.move(move))
            return
        }
        coordinator.land(move, afterWaiting: false)
    }

    internal func dropPendingMoves(reason: String) {
        var dropped: [PendingTabMove] = []
        pendingOpens.removeAll { pending in
            guard case .move(let move) = pending else { return false }
            dropped.append(move)
            return true
        }
        for move in dropped {
            move.drop(reason: reason)
        }
        sessionState?.coordinator.dropMovesAwaitingRestore(reason: reason)
    }

    internal func drainPendingPayloads() {
        guard !pendingOpens.isEmpty else { return }
        let queued = pendingOpens
        pendingOpens.removeAll()
        for pending in queued {
            switch pending {
            case .payload(let payload):
                open(payload)
            case .restoredTab(let tab, let isStillClosed, let onAdopted):
                adoptRestoredTab(tab, isStillClosed: isStillClosed, onAdopted: onAdopted)
            case .move(let move):
                guard let coordinator = sessionState?.coordinator else {
                    pendingOpens.append(.move(move))
                    continue
                }
                coordinator.land(move, afterWaiting: true)
            }
        }
    }

    internal func teardown() {
        isReleased = true
        paneActivity.cancel()
        serverShell.close()
        dropPendingMoves(reason: "workspace closed")
        browseCancellable = nil
        statusCancellable = nil
        tabsCancellable = nil
        catalogCancellable = nil
        openedContainers = []
        panes.teardown()
        trailingPaneState?.teardown()
        trailingPaneState = nil
        sessionState?.coordinator.teardown()
        sessionState = nil
        session = nil
        MainContentCoordinator.endTabSessionIfUnhosted(for: connectionId, closing: self)
        undoManager.removeAllActions()
        // A stream or a card waiting for an answer would keep running with nothing on screen. Deferred until this
        // workspace has left the window's registry.
        let connectionId = self.connectionId
        let agentSessions = self.agentSessions
        Task { @MainActor in
            agentSessions.stopSessionsIfUnhosted(for: connectionId)
        }
    }
}
