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
            guard confirmed, let self, canChangeContainer(of: tabId, to: name, target: target) else { return }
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
    }

    // The activity area's one switch: a focused query tab moves with the pick, anything else moves the window.
    internal func pickContainer(_ name: String, target: ContainerSwitchTarget) async {
        switch containerPickRoute(for: target) {
        case .rebindTab(let tabId):
            changeQueryContainer(of: tabId, to: name, target: target)
        case .browse:
            await switchContainer(to: name, target: target)
        }
    }

    internal func containerPickRoute(for target: ContainerSwitchTarget) -> QueryContainerRebinding.Route {
        QueryContainerRebinding.route(
            picking: target,
            selectedTab: tabManager.selectedTab.map { ($0.id, $0.tabType) },
            switchable: PluginManager.shared.switchableContainers(for: connection.type)
        )
    }

    // What the activity area and its menus name: the focused query tab's own container, where its SQL runs and where a
    // pick moves it; the window's for any other tab. Naming the window's let a moved tab run in another schema unseen.
    internal func activityContainer(_ target: ContainerSwitchTarget) -> String? {
        if case .rebindTab(let tabId) = containerPickRoute(for: target),
           let tab = tabManager.tabs.first(where: { $0.id == tabId }) {
            return container(target, of: tab)
        }
        switch target {
        case .database: return toolbarState.currentDatabase.isEmpty ? nil : toolbarState.currentDatabase
        case .schema: return toolbarState.currentSchema
        }
    }

    // The database whose schemas the schema pickers list: the focused query tab's, which a schema pick keeps.
    internal var schemaPickDatabase: String {
        guard PluginManager.shared.switchableContainers(for: connection.type).contains(.database),
              let database = activityContainer(.database), !database.isEmpty else { return browseDatabaseName }
        return database
    }

    // A running query tab holds both dimensions: either pick would land the run's rows under another container.
    internal var runLocksContainerPicks: Bool {
        guard let tab = tabManager.selectedTab, tab.tabType == .query else { return false }
        return tabExecution.isExecuting(tab.id)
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
