//
//  MainContentCoordinator+Refresh.swift
//  TablePro
//

import AppKit
import Combine
import Foundation
import TableProSQLGrammar

extension MainContentCoordinator {
    // MARK: - Refresh Handling

    private static let refreshCoalesceInterval: Duration = .milliseconds(250)

    func requestRefresh(hasPendingTableOps: Bool, onDiscard: @escaping () -> Void) {
        if refreshCoalesceTask == nil {
            fireRefresh(hasPendingTableOps: hasPendingTableOps, onDiscard: onDiscard)
        } else {
            refreshPendingTrailing = true
        }
        let requestedTabId = tabManager.selectedTabId
        refreshCoalesceTask?.cancel()
        refreshCoalesceTask = Task { [weak self] in
            try? await Task.sleep(for: Self.refreshCoalesceInterval)
            guard let self, !Task.isCancelled else { return }
            self.refreshCoalesceTask = nil
            if self.refreshPendingTrailing {
                self.refreshPendingTrailing = false
                // A tab selected since the request is not the one it asked to refresh.
                guard self.tabManager.selectedTabId == requestedTabId else { return }
                self.fireRefresh(hasPendingTableOps: hasPendingTableOps, onDiscard: onDiscard)
            }
        }
    }

    private func fireRefresh(hasPendingTableOps: Bool, onDiscard: @escaping () -> Void) {
        handleRefresh(hasPendingTableOps: hasPendingTableOps, onDiscard: onDiscard)
        services.catalogChangeService.record(.changed(CatalogChange(connectionId: connectionId, kinds: .everything)))
    }

    func handleRefresh(
        hasPendingTableOps: Bool,
        onDiscard: @escaping () -> Void
    ) {
        guard let (tab, _) = tabManager.selectedTabAndIndex else { return }
        switch tab.tabType {
        case .versionHistory, .tableListing, .serverDashboard, .insights, .objectSource:
            AppEvents.shared.tabRefreshRequested.send(tab.id)
            return
        case .tableHealth:
            if let model = tableHealthModels[tab.id] {
                Task { await model.refresh() }
            }
            return
        case .erDiagram:
            if let diagram = erDiagramModels[tab.id] {
                Task { await diagram.refresh() }
            }
            return
        case .usersRoles:
            usersRolesActions?.refresh()
            return
        case .query, .table, .createTable, .routineDebug, .liveMessages, .terminal:
            break
        }
        if tab.display.resultsViewMode == .structure {
            activeStructureSession?.refresh()
            return
        }
        reloadActiveTableData(hasPendingTableOps: hasPendingTableOps, onDiscard: onDiscard)
    }

    func reloadActiveTableData(
        hasPendingTableOps: Bool,
        onDiscard: @escaping () -> Void
    ) {
        guard let (tab, _) = tabManager.selectedTabAndIndex,
              tab.tabType == .table,
              tab.display.resultsViewMode != .structure else { return }

        let tabId = tab.id
        commitActiveGridEdit()
        let manager = changeManager(forTab: tabId)
        guard manager.hasChanges || hasPendingTableOps else {
            reloadTableTab(tabId, keepingRowCount: true)
            return
        }

        Task {
            let outcome = await resolveUnsavedChanges(forTab: tabId, action: .refresh, includingTableOperations: true)
            guard outcome.proceeds, tabManager.tabs.contains(where: { $0.id == tabId }) else { return }
            if outcome == .discard {
                onDiscard()
                rowEditingCoordinator.restoreRowBufferToOriginals(forTab: tabId)
                manager.clearChangesAndUndoHistory()
            }
            guard tabManager.tabs.first(where: { $0.id == tabId })?.tabType == .table else { return }
            reloadTableTab(tabId, keepingRowCount: true)
        }
    }

    func reloadTableTab(
        _ tabId: UUID,
        builtOn schema: SchemaColumnStore.Entry? = nil,
        keepingRowCount: Bool = false
    ) {
        guard tabManager.tabs.contains(where: { $0.id == tabId }) else { return }
        stopExecution(for: tabId)
        if keepingRowCount {
            keepRowCountForRefresh(tabId)
        } else {
            tabManager.mutate(tabId: tabId) { $0.pagination.retireDerivedRowCount() }
        }
        filterCoordinator.rebuildTableQuery(forTab: tabId, builtOn: schema)
        if let schema { noteCatalogPageQuery(ofTab: tabId, builtOn: schema) }
        runQuery(onTab: tabId, viewport: .keepPlace)
        // The next tick counts from this load settling, not from the last one.
        if tabManager.selectedTabId == tabId {
            restartAutoRefresh()
        }
    }

    private func keepRowCountForRefresh(_ tabId: UUID) {
        guard let tab = tabManager.tabs.first(where: { $0.id == tabId }) else { return }
        let threshold = AppSettingsManager.shared.dataGrid.countRowsIfEstimateLessThan
        let effect = SavedRowsCountEffect.effect(
            on: SavedRowsCountEffect.Tab(
                narrowsRows: tab.filterState.narrowsRows(
                    browseSearchIsSupported: filterCoordinator.usesBrowseSearch
                ),
                showsTruncatedTable: false,
                totalRowCount: tab.pagination.totalRowCount
            ),
            threshold: threshold
        )
        // A large total stays as an estimate: a capped recount would clear it instead of updating it.
        tabManager.mutate(tabId: tabId) { tab in
            switch effect {
            case .estimate:
                tab.pagination.keepTotalAsEstimate()
            case .retire:
                tab.pagination.retireDerivedRowCount()
            }
        }
    }
}
