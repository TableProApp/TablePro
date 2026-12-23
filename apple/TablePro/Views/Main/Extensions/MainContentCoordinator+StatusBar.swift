//
//  MainContentCoordinator+StatusBar.swift
//  TablePro
//

import Foundation

extension MainContentCoordinator {
    func statusBarSnapshot(for tab: QueryTab) -> StatusBarSnapshot {
        StatusBarSnapshot(
            tab: tab,
            tableRows: tabSessionRegistry.existingTableRows(for: tab.id),
            displayRowCount: displayIDs(forTab: tab.id)?.count,
            isFetching: tabExecution.isBusy(tab.id),
            isQueryPlan: tab.display.activeExplainResult != nil,
            isContentWithheld: withholdsContent(of: tab),
            paginationCapability: paginationCapability,
            activeResultStatusMessage: tab.display.activeResultSet?.statusMessage
        )
    }

    private func withholdsContent(of tab: QueryTab) -> Bool {
        if tab.execution.isLoadDeclined { return true }
        return tab.display.resultsViewMode == .chart && !services.featureAccess.isAvailable(.resultCharts)
    }

    // From the model the readout's popover reads, so Data and Query never offer what the popover does not.
    var selectedTabReadoutActions: [ResultReadoutAction] {
        guard let tab = tabManager.selectedTab else { return [] }
        return ResultStatusModel(
            snapshot: statusBarSnapshot(for: tab),
            viewMode: tab.display.resultsViewMode,
            selectedRowCount: 0
        ).readoutActions
    }
}
