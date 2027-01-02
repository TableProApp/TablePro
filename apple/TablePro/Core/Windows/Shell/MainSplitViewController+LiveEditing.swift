//
//  MainSplitViewController+LiveEditing.swift
//  TablePro
//

import AppKit
import TableProFFI

extension MainSplitViewController {
    @objc func toggleEditTogether(_ sender: Any?) {
        guard let tabId = selectedQueryTabId else { return }
        commandActions?.coordinator?.toggleEditTogether(tabId)
    }

    @objc func goToLiveCursor(_ sender: Any?) {
        guard let target = (sender as? NSMenuItem)?.representedObject as? LiveCursorTarget else { return }
        liveSession?.goTo(target.person)
    }

    var liveCursors: [LiveCursorTarget] {
        guard let coordinator = commandActions?.coordinator, let state = liveSession?.state, state.phase == .together else { return [] }
        return LivePeople.once(state.people).map {
            LiveCursorTarget(person: $0, name: coordinator.livePersonName($0.account))
        }
    }

    func canGoToLiveCursor(_ menuItem: NSMenuItem) -> Bool {
        guard let target = menuItem.representedObject as? LiveCursorTarget else { return false }
        return !target.person.selections.isEmpty
    }

    private var liveSession: LiveQuerySession? {
        commandActions?.coordinator?.liveQueries.session(for: selectedQueryTabId)
    }

    var isEditingTogether: Bool {
        liveSession != nil
    }

    var canEditTogether: Bool {
        guard let coordinator = commandActions?.coordinator, let tabId = selectedQueryTabId else { return false }
        return isEditingTogether || (!coordinator.liveQueries.joining.contains(tabId) && coordinator.liveOrigin(ofTab: tabId) != nil)
    }
}
