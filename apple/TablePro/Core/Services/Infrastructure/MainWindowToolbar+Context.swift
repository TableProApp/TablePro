//
//  MainWindowToolbar+Context.swift
//  TablePro
//

import AppKit
import TableProPluginKit

internal extension MainWindowToolbar {
    // A disconnected workspace has no coordinator, but its window commands must still work.
    var host: MainSplitViewController? {
        windowController ?? coordinator?.splitViewController
    }

    // Typing never reshapes the toolbar: of the transient state, only a change being staged or saved reaches the key.
    func currentVisibilityKey() -> ToolbarContext.VisibilityKey {
        let tab = coordinator?.tabManager.selectedTab
        // The workspace's own type, so a dropped session does not change what the engine can do.
        let databaseType = host?.workspaces.selected?.connection?.type ?? coordinator?.connection.type
        return ToolbarContext.VisibilityKey(
            tabKind: tab?.tabType,
            resultsMode: tab?.display.resultsViewMode,
            contentMode: host?.contentMode ?? .browse,
            supportsImport: databaseType.map { PluginManager.shared.supportsImport(for: $0) } ?? false,
            stagesObjectChanges: tab?.tabType == .objectSource && tab?.display.objectRef?.kind == .userType,
            showsDebugItems: debugItemsEnabled(),
            hasPendingChange: coordinator?.toolbarState.pendingChange != nil
        )
    }

    // `isConnected` counts a reconnect in progress as up: a backoff writes `.connecting` while the tabs and rows stay on screen.
    func currentContext() -> ToolbarContext {
        let host = self.host
        let state = coordinator?.toolbarState
        let debugger = (host?.contentMode ?? .browse) == .browse ? coordinator?.frontRoutineDebugController : nil
        let tabId = coordinator?.tabManager.selectedTab?.id
        let execution = coordinator?.tabExecution
        return ToolbarContext(
            key: currentVisibilityKey(),
            isConnected: state.map { Self.hasLiveSession($0.connectionState) } ?? false,
            hasSelectedWorkspace: host?.hasSelectedWorkspace ?? false,
            canToggleTrailingPane: host?.canToggleTrailingPane ?? false,
            pendingChange: state?.pendingChange,
            hasDataPendingChanges: state?.hasDataPendingChanges ?? false,
            blocksAllWrites: state?.safeModeLevel.blocksAllWrites ?? false,
            canAddRow: coordinator?.canAddRow ?? false,
            canRestorePreviousValues: coordinator?.canRewindSelectedTab ?? false,
            canNavigateBack: coordinator?.canNavigateBack ?? false,
            canNavigateForward: coordinator?.canNavigateForward ?? false,
            hasQueryText: state?.hasQueryText ?? false,
            isQueryExecuting: tabId.flatMap { id in execution.map { $0.isBusy(id) } } ?? false,
            isQueryStoppable: tabId.flatMap { id in execution.map { $0.isStoppable(id) } } ?? false,
            debugCommands: debugger.map { controller in
                Set(PluginDebugCommand.hostCommands.filter { controller.canPerform($0) })
            } ?? [],
            canStopDebugging: debugger?.canStop ?? false,
            isPresentingSheet: coordinator?.isPresentingSheet ?? false
        )
    }
}
