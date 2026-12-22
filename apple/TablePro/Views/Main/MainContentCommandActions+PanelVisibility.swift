//
//  MainContentCommandActions+PanelVisibility.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// Each reads the state its toggle writes, so the menu title matches what the command does.
extension MainContentCommandActions {
    var isFilterBarVisible: Bool {
        guard let coordinator, let index = coordinator.tabManager.selectedTabIndex else { return false }
        return coordinator.tabManager.tabs[index].filterState.isVisible
    }

    var isResultsVisible: Bool {
        guard let coordinator, let index = coordinator.tabManager.selectedTabIndex else { return false }
        return !coordinator.tabManager.tabs[index].display.isResultsCollapsed
    }

    // Parameters exist once a run found them in the SQL; until then there is no pane to show.
    var hasQueryParameters: Bool {
        guard let tab = coordinator?.tabManager.selectedTab, tab.tabType == .query else { return false }
        return !tab.content.queryParameters.isEmpty
    }

    var isQueryParameterPaneVisible: Bool {
        hasQueryParameters && coordinator?.tabManager.selectedTab?.content.isParameterPanelVisible == true
    }

    func toggleQueryParameters() {
        guard hasQueryParameters, let coordinator, let tabId = coordinator.tabManager.selectedTabId else { return }
        coordinator.tabManager.mutate(tabId: tabId) { $0.content.isParameterPanelVisible.toggle() }
    }
}

// The switcher was the only route to JSON and Chart; the HIG wants a menu command for any control not in the menu bar.
extension MainContentCommandActions {
    var resultsViewMode: ResultsViewMode? {
        coordinator?.tabManager.selectedTab?.display.resultsViewMode
    }

    // Recomputed, not read from the status bar: the View menu validates while no status bar is on screen.
    var availableResultsViewModes: [ResultsViewMode] {
        guard let coordinator, let tab = coordinator.tabManager.selectedTab else { return [] }
        let tableRows = coordinator.tabSessionRegistry.existingTableRows(for: tab.id)
        return ResultsModeAvailability.modes(
            tabType: tab.tabType,
            hasTableName: tab.tableContext.tableName != nil,
            hasColumns: !(tableRows?.columns.isEmpty ?? true),
            hasSpatialColumn: !tab.display.spatialColumns.isEmpty,
            hasServerOutput: !(tab.display.activeResultSet?.serverOutput.isEmpty ?? true)
        )
    }

    func setResultsViewMode(_ mode: ResultsViewMode) {
        guard let coordinator, let tabId = coordinator.tabManager.selectedTab?.id else { return }
        guard availableResultsViewModes.contains(mode) else { return }
        coordinator.commitActiveGridEdit()
        coordinator.tabManager.mutate(tabId: tabId) { $0.display.resultsViewMode = mode }
        // A tab opened in Structure has not read its rows yet.
        if let tab = coordinator.tabManager.selectedTab, coordinator.canAutoLoadTableTab(tab) {
            coordinator.lazyLoadCurrentTabIfNeeded()
        }
    }
}
