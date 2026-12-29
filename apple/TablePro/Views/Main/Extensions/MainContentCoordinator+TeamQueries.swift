//
//  MainContentCoordinator+TeamQueries.swift
//  TablePro
//

import AppKit
import TableProFFI
import TableProUIModels

extension MainContentCoordinator {
    // Save in the tab changes the team's query. Anyone may open one; the team's role decides at Save.
    func openTeamQuery(_ query: TeamLibraryQuery) {
        let origin = TeamQueryOrigin(query)
        if hostedTabRouting.revealTab(editing: origin) {
            AppActivationPolicyController.shared.activate(ignoringOtherApps: true)
            return
        }

        if tabManager.tabs.isEmpty {
            tabManager.addTab(initialQuery: query.query, title: query.name, teamOrigin: origin)
            return
        }

        if let (tab, index) = tabManager.selectedTabAndIndex, tab.isBlankQueryTab, !hasStagedRowEdits(inTab: tab.id) {
            tabManager.mutate(at: index) { tab in
                tab.content.query = query.query
                tab.content.teamOrigin = origin
                tab.title = query.name
            }
            tabManager.markTabRenamed(tab.id)
            return
        }

        WindowManager.shared.openTab(payload: EditorTabPayload(
            connectionId: connection.id,
            tabType: .query,
            databaseName: browseDatabaseName,
            initialQuery: query.query,
            teamOrigin: origin,
            tabTitle: query.name
        ))
    }

    func followTeamQueries(in content: TeamLibraryContent) {
        for tab in tabManager.tabs where tab.content.teamOrigin != nil {
            flushEditorText(forTab: tab.id)
            guard let held = tabManager.tabs.first(where: { $0.id == tab.id }), let origin = held.content.teamOrigin,
                  let current = content.query(rowID: origin.rowID),
                  let next = origin.following(current, text: held.content.query) else { continue }
            let renames = held.title == origin.name && held.title != next.origin.name
            tabManager.mutate(tabId: tab.id) { mutable in
                if mutable.content.query != next.text {
                    mutable.content.query = next.text
                }
                mutable.content.teamOrigin = next.origin
                if renames { mutable.title = next.origin.name }
            }
            if renames { tabManager.markTabRenamed(tab.id) }
        }
    }
}

extension MainContentCommandActions {
    // False keeps the tab open with its text: the team didn't take it, and nothing else holds it.
    func saveTeamQuery(onTab tabId: UUID) async -> Bool {
        guard let coordinator else { return false }
        coordinator.flushEditorText(forTab: tabId)
        guard let tab = coordinator.tabManager.tabs.first(where: { $0.id == tabId }),
              let origin = tab.content.teamOrigin else { return false }
        let text = tab.content.query
        var edited = origin.argument
        edited.query = text
        switch await TeamQuerySaving.save(edited, origin: origin, through: .shared) {
        case .saved(let isSent):
            coordinator.tabManager.mutate(tabId: tabId) { $0.content.teamOrigin?.recordSave(of: text, isSent: isSent) }
            coordinator.refreshUnsavedIndicator()
            return true
        case .conflicts:
            coordinator.showsTeamLibraryConflicts = true
            return false
        case .canceled:
            return false
        case .failed(let reason):
            let savesCopy = await AlertHelper.ask(
                AlertContent(
                    title: String(format: String(localized: "Couldn't Save “%@”"), origin.name),
                    message: reason,
                    kind: .choice([AlertChoice(String(localized: "Save to My Queries…"), isDefault: true)])
                ),
                in: closeAnchorWindow
            ).answer == 0
            if savesCopy {
                coordinator.favoriteDialogQuery = FavoriteDialogQuery(query: text)
            }
            return false
        }
    }
}
