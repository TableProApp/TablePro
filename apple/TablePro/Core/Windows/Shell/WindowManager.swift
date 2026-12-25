//
//  WindowManager.swift
//  TablePro
//

import AppKit
import os
import SwiftUI

@MainActor
internal final class WindowManager {
    nonisolated private static let lifecycleLogger = Logger(subsystem: "com.TablePro", category: "NativeTabLifecycle")
    nonisolated private static let moveLogger = Logger(subsystem: "com.TablePro", category: "TabConnectionMove")

    internal static let shared = WindowManager()

    private var controllers: [ObjectIdentifier: TabWindowController] = [:]
    private var closeObservers: [ObjectIdentifier: NSObjectProtocol] = [:]

    private init() {}

    // MARK: - Open

    internal func openTab(payload: EditorTabPayload, activate: Bool = true, autoConnect: Bool = false) {
        AppActivationPolicyController.shared.enterForeground()
        if let host = host(for: payload.connectionId) {
            if let existing = host.workspaces.workspace(for: payload.connectionId) {
                host.workspaces.select(payload.connectionId)
                existing.open(payload)
                // Dials only where a new window would: never one the user canceled or disconnected.
                if autoConnect {
                    host.startActivationConnectIfNeeded(requested: true)
                }
            } else {
                host.adoptWorkspace(payload: payload, autoConnect: autoConnect)
            }
            if activate {
                host.view.window?.makeKeyAndOrderFront(nil)
                AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
            }
            Self.lifecycleLogger.info(
                "[open] WindowManager adopted into existing window connId=\(payload.connectionId, privacy: .public)"
            )
            return
        }
        openInNewWindow(payload: payload, activate: activate, autoConnect: autoConnect)
    }

    // MARK: - Reopen

    internal func reopen(
        _ tab: QueryTab,
        connectionId: UUID,
        isStillClosed: @escaping () -> Bool,
        onAdopted: @escaping () -> Void
    ) {
        AppActivationPolicyController.shared.enterForeground()
        let host = host(for: connectionId)
        if let host, let workspace = host.workspaces.workspace(for: connectionId) {
            host.workspaces.select(connectionId)
            workspace.adoptRestoredTab(tab, isStillClosed: isStillClosed, onAdopted: onAdopted)
            bringToFront(host.view.window)
            return
        }

        guard isStillClosed(),
              let connection = DatabaseManager.shared.activeSessions[connectionId]?.connection
        else {
            AppActivationPolicyController.shared.reevaluate()
            return
        }
        let payload = EditorTabPayload(
            connectionId: connectionId,
            tabType: tab.tabType,
            tableName: tab.tableContext.tableName,
            databaseName: tab.tableContext.databaseName,
            schemaName: tab.tableContext.schemaName,
            isView: tab.tableContext.isView,
            objectType: tab.tableContext.objectType,
            sourceFileURL: tab.content.sourceFileURL,
            erDiagramSchemaKey: tab.display.erDiagramSchemaKey,
            tabTitle: tab.title,
            intent: .openContent
        )
        let state = SessionStateFactory.create(connection: connection, payload: nil)
        state.tabManager.seed(with: tab)
        state.coordinator.handleTabChange(from: nil, to: tab.id, tabs: [tab])
        SessionStateFactory.registerPending(state, for: payload.id)

        let window: NSWindow?
        if let host {
            host.adoptWorkspace(payload: payload, autoConnect: false)
            window = host.view.window
        } else {
            window = buildWindow(payload: payload, sessionState: state, autoConnect: false)
        }
        guard Self.coordinator(in: window, for: connectionId) === state.coordinator else {
            Self.lifecycleLogger.error(
                "[open] WindowManager.reopen tab reached no workspace connId=\(connectionId, privacy: .public)"
            )
            SessionStateFactory.removePending(for: payload.id)
            MainContentCoordinator.activeCoordinators.removeValue(forKey: state.coordinator.instanceId)
            AppActivationPolicyController.shared.reevaluate()
            return
        }
        onAdopted()
        bringToFront(window)
    }

    private static func coordinator(in window: NSWindow?, for connectionId: UUID) -> MainContentCoordinator? {
        (window?.contentViewController as? MainSplitViewController)?
            .workspaces.workspace(for: connectionId)?.sessionState?.coordinator
    }

    internal func bringToFront(_ window: NSWindow?) {
        guard let window else { return }
        window.makeKeyAndOrderFront(nil)
        AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
    }

    internal func frontmostHost() -> MainSplitViewController? {
        if let key = NSApp.keyWindow, key.isVisible,
           let host = key.contentViewController as? MainSplitViewController {
            return host
        }
        return NSApp.windows
            .filter(\.isVisible)
            .compactMap { $0.contentViewController as? MainSplitViewController }
            .first
    }

    // Front to back and visible or not: a hidden app or a minimized window still has a selection to restore.
    internal func shownConnectionId() -> UUID? {
        let ordered = ([NSApp.keyWindow].compactMap { $0 } + NSApp.orderedWindows)
            .lazy
            .compactMap { $0.contentViewController as? MainSplitViewController }
        return (ordered.first ?? hosts().first)?.workspaces.selectedConnectionId
    }

    private func host(for connectionId: UUID) -> MainSplitViewController? {
        let candidates = hosts()
        guard !candidates.isEmpty else { return nil }
        let frontmost = frontmostHost()
        let frontmostIndex = frontmost.flatMap { front in
            candidates.firstIndex { $0 === front }
        }
        guard let index = WindowHostSelection.hostIndex(
            forConnection: connectionId,
            hostedConnections: candidates.map(\.workspaces.connectionIds),
            frontmostIndex: frontmostIndex
        ) else { return nil }
        return candidates.indices.contains(index) ? candidates[index] : nil
    }

    internal func canMoveToNewWindow(connectionId: UUID) -> Bool {
        let owning = hosts().filter { $0.workspaces.contains(connectionId) }
        guard owning.count == 1, let host = owning.first else { return false }
        return host.workspaces.count > 1
    }

    internal func moveToNewWindow(connectionId: UUID) {
        guard canMoveToNewWindow(connectionId: connectionId),
              let host = hosts().first(where: { $0.workspaces.contains(connectionId) }),
              let workspace = host.workspaces.remove(connectionId) else { return }

        let payload = EditorTabPayload(connectionId: connectionId, intent: .restoreOrDefault)
        guard openStandaloneWindow(payload: payload, adopting: workspace) else {
            host.workspaces.insert(workspace)
            return
        }
    }

    @discardableResult
    internal func openTabInNewWindow(connectionId: UUID, tabId: UUID, droppedAt dropPoint: NSPoint? = nil) -> Bool {
        guard let origin = workspaces(for: connectionId).first(where: { workspace in
            workspace.sessionState?.tabManager.tabs.contains { $0.id == tabId } ?? false
        }),
            let sourceState = origin.sessionState,
            let connection = DatabaseManager.shared.activeSessions[connectionId]?.connection
        else { return false }

        let needsMetadataAndCount = sourceState.coordinator.abandonAutomaticTableReads(of: tabId)
        guard let tab = sourceState.tabManager.tabs.first(where: { $0.id == tabId }) else { return false }

        let payload = EditorTabPayload(
            connectionId: connectionId,
            tabType: tab.tabType,
            tableName: tab.tableContext.tableName,
            databaseName: tab.tableContext.databaseName,
            schemaName: tab.tableContext.schemaName,
            sourceFileURL: tab.content.sourceFileURL,
            tabTitle: tab.title,
            intent: .openContent
        )
        let moved = sourceState.coordinator.enrichedForPersistence(tab)
        let state = SessionStateFactory.create(connection: connection, payload: nil)
        state.tabManager.seed(with: moved)

        if let liveSession = sourceState.coordinator.tabSessionRegistry.session(for: tabId) {
            state.coordinator.tabSessionRegistry.register(liveSession)
        }

        state.coordinator.handleTabChange(from: nil, to: moved.id, tabs: [moved])
        SessionStateFactory.registerPending(state, for: payload.id)

        guard let window = buildWindow(payload: payload, sessionState: state, autoConnect: false) else {
            SessionStateFactory.removePending(for: payload.id)
            sourceState.coordinator.lazyLoadCurrentTabIfNeeded()
            if needsMetadataAndCount { sourceState.coordinator.resumeTableMetadataAndCount(of: tab) }
            return false
        }

        sourceState.coordinator.tabSessionRegistry.unregister(id: tabId)
        sourceState.tabManager.closeTab(id: tabId)
        if needsMetadataAndCount { state.coordinator.resumeTableMetadataAndCount(of: moved) }

        (window.contentViewController as? MainSplitViewController)?.hostsDetachedTab = true

        if let dropPoint {
            window.setFrameTopLeftPoint(NSPoint(x: dropPoint.x - Self.droppedWindowInset.width, y: dropPoint.y + Self.droppedWindowInset.height))
        }
        window.makeKeyAndOrderFront(nil)
        AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
        return true
    }

    // Puts the new window's titlebar under the pointer that dropped the tab.
    private static let droppedWindowInset = NSSize(width: 120, height: 20)

    // A tab dropped on another window of its connection. Both windows share the session, so only the tab moves.
    @discardableResult
    internal func moveTab(_ tabId: UUID, into target: ConnectionWorkspace, at index: Int) -> Bool {
        guard let origin = workspaces(for: target.connectionId).first(where: { workspace in
            workspace !== target && workspace.sessionState?.tabManager.tabs.contains { $0.id == tabId } == true
        }),
            let sourceState = origin.sessionState,
            let targetState = target.sessionState
        else { return false }

        let needsMetadataAndCount = sourceState.coordinator.abandonAutomaticTableReads(of: tabId)
        guard let tab = sourceState.tabManager.tabs.first(where: { $0.id == tabId }) else { return false }

        let moved = sourceState.coordinator.enrichedForPersistence(tab)
        if let liveSession = sourceState.coordinator.tabSessionRegistry.session(for: tabId) {
            targetState.coordinator.tabSessionRegistry.register(liveSession)
        }
        sourceState.coordinator.tabSessionRegistry.unregister(id: tabId)
        sourceState.tabManager.closeTab(id: tabId)

        targetState.tabManager.adoptTab(moved, claimFocus: true)
        targetState.tabManager.moveTab(id: moved.id, to: index)
        if needsMetadataAndCount { targetState.coordinator.resumeTableMetadataAndCount(of: moved) }
        host(containing: target)?.view.window?.makeKeyAndOrderFront(nil)
        return true
    }

    private func host(containing workspace: ConnectionWorkspace) -> MainSplitViewController? {
        hosts().first { $0.workspaces.workspace(for: workspace.connectionId) === workspace }
    }

    // MARK: - Move Tab to Connection

    internal func moveQueryTab(
        tabId: UUID,
        from sourceConnectionId: UUID,
        in sourceHost: MainSplitViewController,
        to targetConnectionId: UUID
    ) {
        guard targetConnectionId != sourceConnectionId,
              let source = sourceHost.workspaces.workspace(for: sourceConnectionId)?.sessionState?.coordinator,
              source.canMoveTabToConnection(tabId)
        else {
            Self.moveLogger.info("[move] refused at request tabId=\(tabId, privacy: .public)")
            return
        }
        guard let (targetHost, target) = moveTarget(for: targetConnectionId, adoptingInto: sourceHost) else {
            Self.moveLogger.error(
                "[move] target connection no longer exists connId=\(targetConnectionId, privacy: .public)"
            )
            return
        }

        targetHost.selectHostedConnection(targetConnectionId)
        bringToFront(targetHost.view.window)
        if DatabaseManager.shared.activeSessions[targetConnectionId]?.reportedStatus.isConnected != true {
            targetHost.reconnectWorkspaceIfIdle(targetConnectionId, adoptsSSHProfileEdits: false)
        }
        target.queueMove(PendingTabMove(tabId: tabId, source: source) { [weak sourceHost] in
            sourceHost?.isShowingInKeyWindow(sourceConnectionId) ?? false
        })
    }

    private func moveTarget(
        for connectionId: UUID,
        adoptingInto sourceHost: MainSplitViewController
    ) -> (MainSplitViewController, ConnectionWorkspace)? {
        if let host = host(for: connectionId), let workspace = host.workspaces.workspace(for: connectionId) {
            return (host, workspace)
        }
        if let workspace = sourceHost.workspaces.workspace(for: connectionId) {
            return (sourceHost, workspace)
        }
        let isKnown = DatabaseManager.shared.activeSessions[connectionId] != nil
            || ConnectionStorage.shared.loadConnections().contains { $0.id == connectionId }
        guard isKnown,
              let workspace = sourceHost.adoptWorkspace(
                  payload: EditorTabPayload(connectionId: connectionId, intent: .restoreOrDefault),
                  autoConnect: true
              )
        else { return nil }
        return (sourceHost, workspace)
    }

    private func buildWindow(
        payload: EditorTabPayload,
        sessionState: SessionStateFactory.SessionState?,
        autoConnect: Bool,
        adopting workspace: ConnectionWorkspace? = nil
    ) -> NSWindow? {
        let controller = TabWindowController(
            payload: payload,
            sessionState: sessionState,
            autoConnect: autoConnect,
            adopting: workspace
        )
        guard let window = controller.window else {
            Self.lifecycleLogger.error(
                "[open] WindowManager.openTab failed: controller has no window payloadId=\(payload.id, privacy: .public)"
            )
            SessionStateFactory.removePending(for: payload.id)
            return nil
        }
        retain(controller: controller, window: window)
        return window
    }

    @discardableResult
    private func openStandaloneWindow(payload: EditorTabPayload, adopting workspace: ConnectionWorkspace) -> Bool {
        guard let window = buildWindow(
            payload: payload,
            sessionState: nil,
            autoConnect: false,
            adopting: workspace
        ) else { return false }

        window.makeKeyAndOrderFront(nil)
        AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
        return true
    }

    internal func openInNewWindow(
        payload: EditorTabPayload,
        activate: Bool,
        autoConnect: Bool
    ) {
        let t0 = Date()
        Self.lifecycleLogger.info(
            "[open] WindowManager.openTab start payloadId=\(payload.id, privacy: .public) connId=\(payload.connectionId, privacy: .public) intent=\(payload.intent.rawValue, privacy: .public) skipAutoExecute=\(payload.skipAutoExecute) activate=\(activate)"
        )

        let resolvedConnection = DatabaseManager.shared.activeSessions[payload.connectionId]?.connection
        var preCreatedSessionState: SessionStateFactory.SessionState?
        if let resolvedConnection {
            let state = SessionStateFactory.create(connection: resolvedConnection, payload: payload)
            SessionStateFactory.registerPending(state, for: payload.id)
            preCreatedSessionState = state
        }

        guard let window = buildWindow(
            payload: payload,
            sessionState: preCreatedSessionState,
            autoConnect: autoConnect
        ) else {
            AppActivationPolicyController.shared.reevaluate()
            return
        }

        if activate {
            window.makeKeyAndOrderFront(nil)
            AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
        } else {
            window.orderFront(nil)
        }

        Self.lifecycleLogger.info(
            "[open] WindowManager.openTab done payloadId=\(payload.id, privacy: .public) elapsedMs=\(Int(Date().timeIntervalSince(t0) * 1_000))"
        )
    }

    // MARK: - Retention

    private func retain(controller: TabWindowController, window: NSWindow) {
        let key = ObjectIdentifier(window)
        controllers[key] = controller
        closeObservers[key] = NotificationCenter.default.addObserver(
            forName: NSWindow.willCloseNotification,
            object: window,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.release(windowKey: key)
            }
        }
        // The window's first workspace joined before its registry reported membership changes.
        SessionRecoveryTracker.sync()
    }

    private func release(windowKey: ObjectIdentifier) {
        if let observer = closeObservers.removeValue(forKey: windowKey) {
            NotificationCenter.default.removeObserver(observer)
        }
        controllers.removeValue(forKey: windowKey)
    }

    // MARK: - Helpers

    internal func hasOpenWindow(for connectionId: UUID) -> Bool {
        hosts().contains { $0.workspaces.contains(connectionId) }
    }

    internal func coordinator(for connectionId: UUID) -> MainContentCoordinator? {
        hosts()
            .lazy
            .compactMap { $0.workspaces.workspace(for: connectionId)?.sessionState?.coordinator }
            .first
    }

    internal func coordinator(for connectionId: UUID, in window: NSWindow?) -> MainContentCoordinator? {
        let host = window?.contentViewController as? MainSplitViewController
        return host?.workspaces.workspace(for: connectionId)?.sessionState?.coordinator
            ?? coordinator(for: connectionId)
    }

    private func hosts() -> [MainSplitViewController] {
        controllers.values.compactMap { $0.window?.contentViewController as? MainSplitViewController }
    }

    internal func allConnectionIds() -> Set<UUID> {
        Set(hosts().flatMap(\.workspaces.connectionIds))
    }

    internal func hostedWorkspaces() -> [ConnectionWorkspace] {
        hosts().flatMap(\.workspaces.workspaces)
    }

    internal func workspace(for connectionId: UUID) -> ConnectionWorkspace? {
        workspaces(for: connectionId).first
    }

    internal func workspaces(for connectionId: UUID) -> [ConnectionWorkspace] {
        hosts().compactMap { $0.workspaces.workspace(for: connectionId) }
    }

    internal func coordinators(for connectionId: UUID) -> [MainContentCoordinator] {
        workspaces(for: connectionId).compactMap { $0.sessionState?.coordinator }
    }

    internal func frontmostCoordinator(for connectionId: UUID) -> MainContentCoordinator? {
        let hosting = hosts().compactMap { host -> (window: NSWindow?, coordinator: MainContentCoordinator)? in
            guard let coordinator = host.workspaces.workspace(for: connectionId)?.sessionState?.coordinator else {
                return nil
            }
            return (host.view.window, coordinator)
        }
        guard hosting.count > 1 else { return hosting.first?.coordinator }
        let order = NSApp.orderedWindows
        return hosting.min { lhs, rhs in
            let left = lhs.window.flatMap { order.firstIndex(of: $0) } ?? Int.max
            let right = rhs.window.flatMap { order.firstIndex(of: $0) } ?? Int.max
            return left < right
        }?.coordinator
    }

    internal func hostedCoordinators() -> [MainContentCoordinator] {
        hostedWorkspaces().compactMap { $0.sessionState?.coordinator }
    }

    // A second window showing the same connection has it selected already, so it is told rather than left to discover.
    internal func hostControllers(for connectionId: UUID) -> [MainSplitViewController] {
        hosts().filter { $0.workspaces.workspace(for: connectionId) != nil }
    }

    internal func window(for connectionId: UUID) -> NSWindow? {
        hostingController(for: connectionId)?.window
    }

    internal func shownConnection(besides connectionId: UUID) -> UUID? {
        guard let host = window(for: connectionId)?.contentViewController as? MainSplitViewController
        else { return nil }
        let showing = host.workspaces.selectedConnectionId
        return showing == connectionId ? nil : showing
    }

    internal func show(_ connectionId: UUID?, inWindowHosting hostedId: UUID) {
        guard let connectionId,
              let host = window(for: hostedId)?.contentViewController as? MainSplitViewController,
              host.workspaces.contains(connectionId)
        else { return }
        host.selectHostedConnection(connectionId)
    }

    internal func hostingController(for connectionId: UUID) -> NSWindowController? {
        controllers.values.first { controller in
            guard let host = controller.window?.contentViewController as? MainSplitViewController
            else { return false }
            return host.workspaces.contains(connectionId)
        }
    }

    internal func closeWindow(for connectionId: UUID) {
        let targets = controllers.values.compactMap { controller -> (NSWindow, MainSplitViewController)? in
            guard let window = controller.window,
                  let host = window.contentViewController as? MainSplitViewController,
                  host.workspaces.contains(connectionId) else { return nil }
            return (window, host)
        }
        guard !targets.isEmpty else { return }

        SessionTabStatePersister().persistTabState(for: connectionId)

        var closedAnywhere = false
        for (window, host) in targets {
            guard let removed = host.workspaces.remove(connectionId) else { continue }
            removed.teardown()
            closedAnywhere = true
            if host.workspaces.isEmpty {
                window.close()
            }
        }
        guard closedAnywhere else { return }

        WindowLifecycleMonitor.shared.unregisterWindows(for: connectionId)
        Task { await DatabaseManager.shared.disconnectSession(connectionId) }
    }

    internal static func isMainWindow(_ window: NSWindow) -> Bool {
        guard let raw = window.identifier?.rawValue else { return false }
        return raw == "main" || raw.hasPrefix("main-")
    }
}
