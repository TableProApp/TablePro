//
//  MainContentCommandActions+ResultStatus.swift
//  TablePro
//

import Foundation

// The commands that left the status bar: the readout's two actions and the column choices.
extension MainContentCommandActions {
    var readoutActions: [ResultReadoutAction] {
        coordinator?.selectedTabReadoutActions ?? []
    }

    func countRowsExactly() {
        guard readoutActions.contains(.countExactly), let coordinator else { return }
        coordinator.paginationCoordinator.requestExactRowCount()
    }

    func fetchAllRows() {
        guard readoutActions.contains(.fetchAll), let coordinator else { return }
        coordinator.fetchAllRows()
    }

    var resultColumnMenuState: ResultColumnMenuState? {
        coordinator?.resultColumnMenuState
    }

    func toggleResultColumn(_ name: String) {
        guard resultColumnMenuState?.columns.contains(name) == true, let coordinator else { return }
        coordinator.toggleColumnVisibility(name)
    }

    func showAllResultColumns() {
        guard resultColumnMenuState?.hasHiddenColumns == true, let coordinator else { return }
        coordinator.showAllColumns()
    }

    func hideAllResultColumns() {
        guard let state = resultColumnMenuState, state.hasVisibleColumns, let coordinator else { return }
        coordinator.hideAllColumns(state.columns)
    }

    func resetResultColumns() {
        guard resultColumnMenuState != nil, let coordinator else { return }
        coordinator.resetColumns()
    }
}
