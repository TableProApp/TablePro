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
        if let host = hostedTabRouting.revealTab(editing: origin) {
            host.followTeamQueries()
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

    // Also after a restore and a reveal: the library can have changed while the tab wasn't here to hear of it.
    func followTeamQueries() {
        guard teamLibrary.isContentCurrent else { return }
        for tab in tabManager.tabs where tab.content.teamOrigin != nil {
            flushEditorText(forTab: tab.id)
            guard let held = tabManager.tabs.first(where: { $0.id == tab.id }),
                  let origin = held.content.teamOrigin else { continue }
            if !teamLibrary.hasLost(origin.teamID) { liveQueries.vaultIsBack(for: tab.id) }
            if let session = liveQueries.session(for: tab.id) {
                followLiveQuery(held, origin, session)
                continue
            }
            guard let current = teamLibrary.content.query(rowID: origin.rowID),
                  let next = origin.following(
                      current,
                      text: held.content.query,
                      hold: teamLibrary.hold(teamID: origin.teamID, queryID: origin.id)
                  ) else { continue }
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
    // False keeps the tab open with its text: the team didn't take all of it, and nothing else holds it.
    // One save per tab at a time: the next starts from what this one leaves, or it would contest this person's own text.
    func saveTeamQuery(onTab tabId: UUID) async -> Bool {
        while let running = teamQuerySaves[tabId] {
            guard await running.value else { return false }
        }
        let save = Task { @MainActor in
            // Cleared before anyone waiting resumes.
            defer { teamQuerySaves[tabId] = nil }
            return await runTeamQuerySave(onTab: tabId)
        }
        teamQuerySaves[tabId] = save
        guard await save.value else { return false }
        // Typed while the save ran, so a close that asked to save waits.
        coordinator?.flushEditorText(forTab: tabId)
        return coordinator?.tabManager.tabs.first { $0.id == tabId }?.content.isTeamQueryDirty == false
    }

    // Whether the team took the text the tab had when the save began.
    private func runTeamQuerySave(onTab tabId: UUID) async -> Bool {
        guard let coordinator else { return false }
        coordinator.flushEditorText(forTab: tabId)
        guard let tab = coordinator.tabManager.tabs.first(where: { $0.id == tabId }),
              let origin = tab.content.teamOrigin else { return false }
        let text = tab.content.query
        var edited = origin.argument
        edited.query = text
        coordinator.liveQueries.session(for: tabId)?.saves(text)
        let outcome = await TeamQuerySaving.save(
            edited, origin: origin, refused: origin.refusedArgument, through: coordinator.teamLibrary
        )
        switch outcome {
        case .saved:
            coordinator.flushEditorText(forTab: tabId)
            coordinator.tabManager.mutate(tabId: tabId) { $0.content.teamOrigin?.recordSave(of: text) }
            // A teammate's change that arrived meanwhile was left alone while the tab counted as unsaved.
            coordinator.followTeamQueries()
            coordinator.refreshUnsavedIndicator()
            return true
        case .conflicts:
            if !isAskingAboutQuery { coordinator.showsTeamLibraryConflicts = true }
            return false
        case .canceled:
            return false
        case .gone(let reason):
            // The tab lets go of the team's query only once the text is saved somewhere else.
            await offerCopy(ofTab: tabId, reason: reason, button: String(localized: "Save as New Query…")) { [weak coordinator] in
                coordinator?.liveQueries.leave(tabId)
                coordinator?.tabManager.mutate(tabId: tabId) { $0.content.teamOrigin = nil }
                coordinator?.refreshUnsavedIndicator()
            }
            return false
        case .refused(let reason):
            coordinator.tabManager.mutate(tabId: tabId) { $0.content.teamOrigin?.recordRefusal(of: text) }
            await offerCopy(ofTab: tabId, reason: reason, button: String(localized: "Save to My Queries…"))
            return false
        case .failed(let reason):
            await offerCopy(ofTab: tabId, reason: reason, button: String(localized: "Save to My Queries…"))
            return false
        }
    }

    // The window shows one of these at a time, and a close of several tabs can come to a second query meanwhile. That one
    // stays open with its text.
    private var isAskingAboutQuery: Bool {
        coordinator?.favoriteDialogQuery != nil || coordinator?.showsTeamLibraryConflicts == true
    }

    private func offerCopy(
        ofTab tabId: UUID,
        reason: String,
        button: String,
        onSaved: @escaping @MainActor () -> Void = {}
    ) async {
        guard let coordinator, !isAskingAboutQuery,
              let name = coordinator.tabManager.tabs.first(where: { $0.id == tabId })?.content.teamOrigin?.name,
              await offerQueryCopy(name, reason, button, closeAnchorWindow), !isAskingAboutQuery else { return }
        // Typing goes on during a save.
        coordinator.flushEditorText(forTab: tabId)
        guard let text = coordinator.tabManager.tabs.first(where: { $0.id == tabId })?.content.query else { return }
        coordinator.favoriteDialogQuery = FavoriteDialogQuery(query: text, onSaved: onSaved)
    }

    static func askToKeepCopy(of name: String, reason: String, button: String, in window: NSWindow?) async -> Bool {
        await AlertHelper.ask(
            AlertContent(
                title: String(format: String(localized: "Couldn't Save “%@”"), name),
                message: reason,
                kind: .choice([AlertChoice(button, isDefault: true)])
            ),
            in: window
        ).answer == 0
    }
}
