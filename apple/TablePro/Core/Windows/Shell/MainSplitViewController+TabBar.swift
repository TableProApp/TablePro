//
//  MainSplitViewController+TabBar.swift
//  TablePro
//

import AppKit

internal enum EditorTabBarHold: Hashable {
    case rename
    case drag
}

internal extension MainSplitViewController {
    // Before macOS 26 the bar stacks above the pane host, outside the backdrop the host draws.
    static var stackedTabBarBackdrop: NSView? {
        if #available(macOS 26.0, *) { return nil }
        return DetailColumnBackdrop.makeView()
    }

    func refreshTabStripPane(of workspace: ConnectionWorkspace) {
        let pane = workspace.panes.tabStrip
        pane.onTabCountChange = { [weak self, weak workspace] in
            guard let self, let workspace, workspace === self.workspaces.selected else { return }
            self.applyTabStripVisibility()
        }
        guard let sessionState = workspace.sessionState else {
            pane.unbind()
            return
        }
        pane.bind(
            tabManager: sessionState.tabManager,
            execution: TabExecutionObservation(owner: sessionState.coordinator),
            pending: TabPendingChangesObservation(owner: sessionState.coordinator),
            target: workspace.connection.flatMap { PluginManager.shared.containerSwitchTarget(for: $0.type) },
            commands: makeTabCommands(for: workspace, sessionState: sessionState)
        )
    }

    func showSelectedTabStrip() {
        tabBar.show(workspaces.selected?.panes.tabStrip)
        applyTabStripVisibility(animated: false)
    }

    func applyTabStripVisibility(animated: Bool = true) {
        syncConnectionNotices()
        let shows = showsEditorTabStrip
        guard shows == tabBarHost.isHidden else { return }
        if !shows { tabBar.endEditing() }
        tabBarHost.setHidden(!shows, animated: animated && view.window?.isVisible == true && !reducesMotion())
    }

    // The notices follow the connection on screen, and only while its content shows.
    func syncConnectionNotices() {
        let shown = currentPane == .content ? workspaces.selected?.connectionId : nil
        if connectionNotices.target.connectionId != shown {
            connectionNotices.target.connectionId = shown
        }
        connectionNotices.refreshVisibility()
    }

    func holdTabBar(_ hold: EditorTabBarHold, animated: Bool = true) {
        guard tabBarHolds.insert(hold).inserted else { return }
        applyTabStripVisibility(animated: animated)
    }

    func releaseTabBar(_ hold: EditorTabBarHold) {
        guard tabBarHolds.remove(hold) != nil else { return }
        applyTabStripVisibility()
    }

    var isAlwaysShowTabBarOn: Bool {
        AppSettingsManager.shared.tabs.alwaysShowTabBar
    }

    var showsEditorTabStrip: Bool {
        ConnectionWindowPaneResolver.showsTabStrip(
            alwaysShow: isAlwaysShowTabBarOn || !tabBarHolds.isEmpty,
            tabCount: workspaces.selected?.sessionState?.tabManager.visibleTabs.count ?? 0,
            pane: currentPane
        )
    }

    func toggleTabBar() {
        AppSettingsManager.shared.tabs.alwaysShowTabBar.toggle()
    }

    // With the bar hidden a lone preview tab has no tab to double-click, so the Window menu keeps it instead.
    @objc func keepEditorTabOpen(_ sender: Any?) {
        guard let manager = workspaces.selected?.sessionState?.tabManager,
              let id = manager.selectedTab?.id,
              manager.canPromotePreviewTab(id: id)
        else { return }
        manager.promotePreviewTab(id: id)
        if #available(macOS 14.0, *) {
            FeatureTipSignals.tableKeptOpen()
        }
    }

    var canKeepSelectedEditorTabOpen: Bool {
        guard let manager = workspaces.selected?.sessionState?.tabManager,
              let id = manager.selectedTab?.id
        else { return false }
        return manager.canPromotePreviewTab(id: id)
    }

    // `NSWindow` declares this selector for its own tabs, which a connection window never has. This controller answers first.
    @objc func moveTabToNewWindow(_ sender: Any?) {
        guard let workspace = workspaces.selected,
              let id = workspace.sessionState?.tabManager.selectedTab?.id,
              Self.canMoveTabToNewWindow(id, from: workspace)
        else { return }
        WindowManager.shared.openTabInNewWindow(connectionId: workspace.connectionId, tabId: id)
    }

    var canMoveSelectedTabToNewWindow: Bool {
        guard let workspace = workspaces.selected,
              let id = workspace.sessionState?.tabManager.selectedTab?.id
        else { return false }
        return Self.canMoveTabToNewWindow(id, from: workspace)
    }

    private static func canMoveTabToNewWindow(_ id: UUID, from workspace: ConnectionWorkspace) -> Bool {
        guard let sessionState = workspace.sessionState,
              let tab = sessionState.tabManager.tabs.first(where: { $0.id == id })
        else { return false }
        return EditorTabDetachPolicy.canDetach(
            tabType: tab.tabType,
            tabCount: sessionState.tabManager.tabs.count,
            hasUnsavedWork: sessionState.coordinator.hasUnsavedWork(forTab: id),
            isBusy: sessionState.coordinator.holdsWorkThatCannotMove(tab),
            // Not the driver handle, which stays installed through a reconnect and after the monitor gives up.
            isConnected: DatabaseManager.shared.activeSessions[workspace.connectionId]?
                .reportedStatus.isConnected == true
        )
    }

    // The strip holds the field, so a hidden bar shows for the edit and goes again once it ends.
    @objc func renameEditorTab(_ sender: Any?) {
        guard let workspace = workspaces.selected,
              let id = workspace.sessionState?.tabManager.selectedTab?.id
        else { return }
        let strip = workspace.panes.tabStrip.stripView
        guard tabBarHost.isHidden else {
            strip.beginRename(id)
            return
        }
        // At once, so the tabs have their widths before the field goes into one.
        holdTabBar(.rename, animated: false)
        view.window?.layoutIfNeeded()
        // A turn later: the strip is still unwinding its edit when it reports the end.
        strip.onRenameEnd = { [weak self] in
            DispatchQueue.main.async { self?.releaseTabBar(.rename) }
        }
        strip.beginRename(id)
        guard !strip.isRenaming else { return }
        // AppKit can add a shown accessory to the window only on its next layout pass.
        DispatchQueue.main.async { [weak self, weak strip] in
            guard let self, let strip else { return }
            strip.beginRename(id)
            guard !strip.isRenaming else { return }
            strip.onRenameEnd = nil
            self.releaseTabBar(.rename)
        }
    }

    var canRenameSelectedEditorTab: Bool {
        guard let manager = workspaces.selected?.sessionState?.tabManager,
              let id = manager.selectedTab?.id
        else { return false }
        return manager.canRenameTab(id: id)
    }

    private static func split(at screenPoint: NSPoint) -> MainSplitViewController? {
        let number = NSWindow.windowNumber(at: screenPoint, belowWindowWithWindowNumber: 0)
        return NSApp.window(withWindowNumber: number)?.contentViewController as? MainSplitViewController
    }

    private static func tabStripContains(screenPoint: NSPoint) -> Bool {
        guard let split = split(at: screenPoint), let window = split.view.window, !split.tabBarHost.isHidden else {
            return false
        }
        let band = split.tabBar.view
        return window.convertToScreen(band.convert(band.bounds, to: nil)).contains(screenPoint)
    }

    private static weak var splitHoldingTabBarForDrag: MainSplitViewController?

    // A tab dragged over another window of its connection shows that window's hidden bar, as Safari does,
    // so the tab has a strip to land on. Nil when the drag ends.
    static func holdTabBarUnderDrag(ofTabFrom connectionId: UUID, at screenPoint: NSPoint?) {
        holdTabBarForDrag(ofTabFrom: connectionId, over: screenPoint.flatMap { split(at: $0) })
    }

    static func holdTabBarForDrag(ofTabFrom connectionId: UUID, over split: MainSplitViewController?) {
        let target = split?.workspaces.selected?.connectionId == connectionId ? split : nil
        guard target !== splitHoldingTabBarForDrag else { return }
        splitHoldingTabBarForDrag?.releaseTabBar(.drag)
        splitHoldingTabBarForDrag = target
        target?.holdTabBar(.drag)
    }

    // The workspace is held weakly: it owns the pane these closures live in.
    private func makeTabCommands(
        for workspace: ConnectionWorkspace,
        sessionState: SessionStateFactory.SessionState
    ) -> EditorTabCommands {
        let manager = sessionState.tabManager
        return EditorTabCommands(
            connectionId: workspace.connectionId,
            activate: { [weak manager] id in
                guard let manager, manager.selectedTabId != id else { return }
                TabSwitchTracer.shared.requestSwitch(.tabStrip, to: id)
                manager.selectedTabId = id
            },
            newTab: { [weak workspace] in
                workspace?.sessionState?.coordinator.commandActions?.newTab()
            },
            keepOpen: { [weak manager] id in
                manager?.promotePreviewTab(id: id)
                if #available(macOS 14.0, *) {
                    FeatureTipSignals.tableKeptOpen()
                }
            },
            canKeepOpen: { [weak manager] id in manager?.canPromotePreviewTab(id: id) ?? false },
            isPinned: { [weak manager] id in manager?.isPinned(id: id) ?? false },
            setPinned: { [weak manager] id, pinned in manager?.setPinned(pinned, id: id) },
            canRename: { [weak manager] id in manager?.canRenameTab(id: id) ?? false },
            renameSeed: { [weak manager] id in
                manager?.tabs.first { $0.id == id }.map {
                    EditorTabRenameSeed(text: $0.title, placeholder: $0.automaticName)
                }
            },
            beginRename: { [weak workspace] id in
                workspace?.panes.tabStrip.stripView.beginRename(id)
            },
            rename: { [weak manager] id, text in
                manager?.renameTab(id: id, to: text)
                return manager?.tabs.first { $0.id == id }?.title
            },
            close: { [weak workspace] id in
                workspace?.sessionState?.coordinator.commandActions?.closeTab(id: id)
            },
            closeOthers: { [weak workspace] id in
                workspace?.sessionState?.coordinator.commandActions?.closeOtherTabs(anchoredOn: id)
            },
            canCloseOthers: { [weak workspace] id in
                workspace?.sessionState?.coordinator.commandActions?.canCloseOtherTabs(anchoredOn: id) ?? false
            },
            closeAll: { [weak workspace] in
                workspace?.sessionState?.coordinator.commandActions?.closeAllTabs()
            },
            canCloseAll: { [weak workspace] in
                workspace?.sessionState?.coordinator.commandActions?.canCloseAllTabs ?? false
            },
            moveTab: { [weak manager] id, destination in manager?.moveTab(id: id, to: destination) },
            canMove: { [weak manager] id, offset in manager?.canMoveTab(id: id, by: offset) ?? false },
            moveBy: { [weak manager] id, offset in manager?.moveTab(id: id, by: offset) },
            tearOff: { [weak workspace] id, dropPoint in
                guard let connectionId = workspace?.connectionId else { return }
                WindowManager.shared.openTabInNewWindow(connectionId: connectionId, tabId: id, droppedAt: dropPoint)
            },
            canTearOff: { [weak workspace] id in
                guard let workspace else { return false }
                return Self.canMoveTabToNewWindow(id, from: workspace)
            },
            receiveTab: { [weak workspace] id, index in
                guard let workspace else { return false }
                return WindowManager.shared.moveTab(id, into: workspace, at: index)
            },
            isOverTabStrip: { Self.tabStripContains(screenPoint: $0) },
            dragMoved: { [connectionId = workspace.connectionId] in
                Self.holdTabBarUnderDrag(ofTabFrom: connectionId, at: $0)
            },
            // The selection is left alone: selecting first would judge the tab against the grid edits it replaced.
            moveToConnection: { [weak self] id in
                self?.presentMoveTabPicker(tabId: id)
            },
            offersMoveToConnection: { [weak manager] id in
                manager?.tabs.first { $0.id == id }?.tabType == .query
            },
            canMoveToConnection: { [weak workspace] id in
                workspace?.sessionState?.coordinator.canMoveTabToConnection(id) ?? false
            }
        )
    }
}
