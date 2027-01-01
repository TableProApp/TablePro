//
//  MainSplitViewController+LiveEditing.swift
//  TablePro
//

import AppKit

extension MainSplitViewController {
    @objc func toggleEditTogether(_ sender: Any?) {
        guard let tabId = selectedQueryTabId else { return }
        commandActions?.coordinator?.toggleEditTogether(tabId)
    }

    var isEditingTogether: Bool {
        commandActions?.coordinator?.liveQueries.session(for: selectedQueryTabId) != nil
    }

    var canEditTogether: Bool {
        guard let coordinator = commandActions?.coordinator, let tabId = selectedQueryTabId else { return false }
        return isEditingTogether || (!coordinator.liveQueries.joining.contains(tabId) && coordinator.liveOrigin(ofTab: tabId) != nil)
    }
}
