//
//  MainContentCoordinator+ContainerChange.swift
//  TablePro
//

import Foundation

extension MainContentCoordinator {
    // Everything the tab was doing belongs to the object it named: its run, its edit in progress and the cached metadata.
    internal func retargetTab(_ tabId: UUID) {
        existingGridModel(forTab: tabId)?.discardEditing()
        flushColumnLayoutPersistence()
        supersedeExecution(for: tabId)
        releaseRetargetedTabState(for: tabId)
    }

    // A rebind is a retarget: rows read from the old container must never land, or stay editable, under the new one.
    internal func changeQueryContainer(of tabId: UUID, to name: String, target: ContainerSwitchTarget?) {
        guard canChangeContainer(of: tabId, to: name, target: target) else { return }
        // Asked before the tab moves, so Cancel leaves the staged edits with the database their rows came from.
        confirmDiscardChangesIfNeeded(forTab: tabId, action: .containerChange) { [weak self] confirmed in
            guard confirmed else { return }
            self?.rebindQueryTab(tabId, to: name, target: target)
        }
    }

    // The activity area's one switch: a focused query tab moves with the pick, anything else moves the window.
    internal func pickContainer(_ name: String, target: ContainerSwitchTarget) async {
        switch containerPickRoute(for: target) {
        case .rebindTab(let tabId):
            changeQueryContainer(of: tabId, to: name, target: target)
        case .switchWithTab(let tabId):
            await switchDatabase(to: name, bringing: tabId)
        case .browse:
            await switchContainer(to: name, target: target)
        }
    }

    internal func containerPickRoute(for target: ContainerSwitchTarget) -> QueryContainerRebinding.Route {
        QueryContainerRebinding.route(
            picking: target,
            selectedTab: tabManager.selectedTab.map { ($0.id, $0.tabType) },
            switchable: PluginManager.shared.switchableContainers(for: connection.type),
            schemaScopesNames: PluginManager.shared.schemaSwitchScopesUnqualifiedNames(for: connection.type)
        )
    }

    // Asked before the window moves, so Cancel leaves both where they were. A failed switch leaves the tab too.
    private func switchDatabase(to name: String, bringing tabId: UUID) async {
        guard tabManager.selectedTabId == tabId, !tabExecution.isExecuting(tabId) else { return }
        guard canChangeContainer(of: tabId, to: name, target: .database) else {
            await switchDatabase(to: name)
            return
        }
        let confirmed = await withCheckedContinuation { continuation in
            confirmDiscardChangesIfNeeded(forTab: tabId, action: .containerChange) { continuation.resume(returning: $0) }
        }
        guard confirmed, await switchDatabase(to: name) else { return }
        rebindQueryTab(tabId, to: name, target: .database)
    }

    private func rebindQueryTab(_ tabId: UUID, to name: String, target: ContainerSwitchTarget?) {
        guard canChangeContainer(of: tabId, to: name, target: target) else { return }
        retargetTab(tabId)
        guard tabManager.mutate(tabId: tabId, { tab in
            QueryContainerRebinding.rebind(&tab.tableContext, to: name, target: target)
            // Rows still on screen were read from the old container; Load More would page them from the new one.
            tab.pagination.resetLoadMore()
        }) else { return }
        tabManager.markTabRenamed(tabId)
        SchemaProviderRegistry.shared.reclaimUnheldProviders(for: connectionId)
        let rebound = tabManager.tabs.first { $0.id == tabId }
        guard ContainerChangeRerunPolicy.reruns(showing: rebound?.display.activeResultSet) else { return }
        // The statement at the caret may not be the one that produced the rows, so a write asks first.
        runQuery(onTab: tabId, viewport: .firstRow, extraCapabilities: .confirmsWrites)
    }

    // What the activity area and its menus name: the focused query tab's own container, where its SQL runs and where a
    // pick moves it; the window's for any other tab. Naming the window's let a moved tab run in another schema unseen.
    internal func activityContainer(_ target: ContainerSwitchTarget) -> String? {
        if let tabId = containerPickRoute(for: target).tabId,
           let tab = tabManager.tabs.first(where: { $0.id == tabId }) {
            return container(target, of: tab)
        }
        switch target {
        case .database: return toolbarState.currentDatabase.isEmpty ? nil : toolbarState.currentDatabase
        case .schema: return toolbarState.currentSchema
        }
    }

    // The database whose schemas the schema pickers list: the focused query tab's when a schema pick moves the tab,
    // which keeps its database; else the window's.
    internal var schemaPickDatabase: String {
        guard containerPickRoute(for: .schema).tabId != nil,
              PluginManager.shared.switchableContainers(for: connection.type).contains(.database),
              let database = activityContainer(.database), !database.isEmpty else { return browseDatabaseName }
        return database
    }

    // The dimensions a running query tab holds: a pick in one would land the run's rows under another container.
    internal var runLockedContainers: [ContainerSwitchTarget] {
        PluginManager.shared.switchableContainers(for: connection.type).filter { target in
            containerPickRoute(for: target).tabId.map { tabExecution.isExecuting($0) } ?? false
        }
    }

    private func container(_ target: ContainerSwitchTarget, of tab: QueryTab) -> String? {
        let scope = scope(for: tab)
        switch target {
        case .database: return scope?.database
        case .schema: return scope?.schema
        }
    }

    // Refused while the tab runs: a running tab moved elsewhere would land its rows under the new database.
    private func canChangeContainer(of tabId: UUID, to name: String, target: ContainerSwitchTarget?) -> Bool {
        guard tabManager.selectedTabId == tabId, !tabExecution.isExecuting(tabId),
              let tab = tabManager.tabs.first(where: { $0.id == tabId }) else { return false }
        guard let target else { return tabManager.containerName(of: tab) != name }
        return container(target, of: tab) != name
    }
}
