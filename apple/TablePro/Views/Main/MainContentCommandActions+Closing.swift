//
//  MainContentCommandActions+Closing.swift
//  TablePro
//

import AppKit

extension MainContentCommandActions {
    // Asked only when nothing is unsaved; otherwise the save question names the work. Stopping waits for the close.
    internal func confirmsStoppingWork(_ work: [RunningWork]) async -> Bool {
        guard let prompt = RunningWorkPrompt.make(action: .close, work: work) else { return true }
        return await confirmStoppingWork(prompt, closeAnchorWindow)
    }

    internal func stop(_ work: [RunningWork]) {
        for item in work { item.cancel() }
    }

    func holdsWorkOnWindowClose() -> Bool {
        commitsEditsThenHasUnsavedWorkInWindow() || !workInWindow.isEmpty
    }

    // Every connection in the window, since closing it closes them all.
    func commitsEditsThenHasUnsavedWorkInWindow() -> Bool {
        MainContentCoordinator.commitsEditsThenHasUnsavedWork(in: coordinatorsInWindow)
    }

    // Every hosted connection, also one with no coordinator yet: an agent reply runs without one.
    var workInWindow: [RunningWork] {
        let coordinators: [MainContentCoordinator]
        var connectionIds: Set<UUID>
        if let host = window?.contentViewController as? MainSplitViewController {
            coordinators = host.workspaces.workspaces.compactMap { $0.sessionState?.coordinator }
            connectionIds = Set(host.workspaces.connectionIds)
        } else {
            coordinators = [coordinator].compactMap { $0 }
            connectionIds = []
        }
        connectionIds.formUnion(coordinators.map(\.connectionId))
        return runningWork(.window(ids: Set(coordinators.compactMap(\.windowId)), connectionIds: connectionIds))
    }

    // Asks before closing unsaved work (HIG); like NSDocument, the tab stays open when the save leaves work unsaved.
    func closeTabAwaiting(id: UUID) async {
        guard let coordinator else { return }
        // An open cell editor or the editor's pending text is unsaved work too, so it lands before the tab is read.
        if coordinator.tabManager.selectedTabId == id {
            coordinator.commitStageableEdit()
        }
        guard let tab = coordinator.tabManager.tabs.first(where: { $0.id == id }) else { return }
        let work = runningWork(.tabs([id]))
        guard !work.isEmpty || coordinator.hasUnsavedWork(in: tab) else {
            coordinator.closeTabsByUser(ids: [id])
            return
        }
        guard coordinator.tabClosesInFlight.insert(id).inserted else { return }
        defer { coordinator.tabClosesInFlight.remove(id) }

        let previousSelection = coordinator.tabManager.selectedTabId
        revealTab(id)

        guard coordinator.hasUnsavedWork(in: tab) else {
            guard await confirmsStoppingWork(work) else {
                if coordinator.tabManager.selectedTabId == id { restoreSelection(previousSelection) }
                return
            }
            stop(work)
            closeRevealedTab(id, returningTo: previousSelection)
            return
        }

        switch await confirmSaveChanges(
            RunningWorkPrompt.saveMessage(
                String(localized: "Your changes will be lost if you don't save them."),
                action: .close,
                alsoStopping: work
            ),
            closeAnchorWindow
        ) {
        case .save:
            // A tab picked during the prompt refuses the save, and with it the close: its editors are not this tab's.
            guard await saveWork(onTab: id) else { return }
            stop(work)
            closeRevealedTab(id, returningTo: previousSelection)
        case .dontSave:
            stop(work)
            closeRevealedTab(id, returningTo: previousSelection)
        case .cancel:
            guard coordinator.tabManager.selectedTabId == id else { return }
            restoreSelection(previousSelection)
        }
    }

    // A save can wait on the server; a tab the user picked meanwhile is a newer choice than the one this close set aside.
    func closeRevealedTab(_ id: UUID, returningTo previousSelection: UUID?) {
        guard let coordinator else { return }
        let stillShowsClosingTab = coordinator.tabManager.selectedTabId == id
        coordinator.closeTabsByUser(ids: [id])
        guard stillShowsClosingTab else { return }
        restoreSelection(previousSelection)
    }

    // Save and discard read the selected tab, and the user should see the work the alert asks about.
    func revealTab(_ id: UUID) {
        guard let coordinator, coordinator.tabManager.selectedTabId != id else { return }
        coordinator.tabManager.selectedTabId = id
    }

    // The selection moved only for the alert; a closed front tab lands on its neighbour since the tab to restore is gone.
    func restoreSelection(_ id: UUID?) {
        guard let coordinator,
              let id,
              coordinator.tabManager.selectedTabId != id,
              coordinator.tabManager.tabs.contains(where: { $0.id == id }) else { return }
        coordinator.tabManager.selectedTabId = id
    }

    // False while work is still staged after the attempt (review sheet, refused or cancelled DDL, file conflict, Save As cancel).
    func saveSelectedTabWork() async -> Bool {
        await saveWork(onTab: coordinator?.tabManager.selectedTabId)
    }

    // False once another tab is in front or the tab is gone: the mounted editors, grid and inspector it saves are the front tab's.
    private func isShowing(_ tabId: UUID?) -> Bool {
        guard let manager = coordinator?.tabManager else { return false }
        return manager.selectedTabId == tabId && (tabId == nil || manager.selectedTabIndex != nil)
    }

    func saveWork(onTab tabId: UUID?) async -> Bool {
        guard let coordinator = coordinator else { return true }
        let stillOnTab = { self.isShowing(tabId) }
        guard stillOnTab() else { return false }
        // Whatever the commit leaves in a value window cannot be staged, so the save stops and the window keeps it.
        guard coordinator.commitStageableEdit() else { return false }
        if let tabId, coordinator.holdsUnstagedDraft(inTab: tabId) { return false }

        if isUsersRolesTab, coordinator.usersRolesActions?.hasChanges() == true {
            coordinator.usersRolesActions?.reviewAndApply()
            return false
        }

        // Keyed on the session, not resultsViewMode, which let a Data-view or background tab close over its staged ALTERs.
        if let tabId,
           let session = coordinator.structureSessions[tabId],
           session.changeManager.hasChanges {
            guard await session.applyStagedChanges(coordinator: coordinator).allowsClose, stillOnTab() else {
                return false
            }
        }
        guard await applyDiagramEdits(ofTab: tabId, in: coordinator), stillOnTab() else { return false }
        guard await applyTypeChanges(ofTab: tabId), stillOnTab() else { return false }
        return await saveRowsThenFile(onTab: tabId)
    }

    // A query result's edits and the tab's .sql file are separate work that one Save answers for; it stops at the first failure.
    func saveRowsThenFile(onTab tabId: UUID?) async -> Bool {
        guard let coordinator else { return true }
        guard isShowing(tabId) else { return false }
        // The grid save writes the inspector's edits too: they are staged in the same change manager.
        if hasDataWork {
            guard await saveDataWorkAwaiting(onTab: tabId) else { return false }
        } else if trailingPaneState.inspector.editState.hasEdits {
            guard await saveInspectorEditsAwaiting(), isShowing(tabId) else { return false }
        }
        if let tab = coordinator.tabManager.selectedTab, tab.content.isTeamQueryDirty {
            return await saveTeamQuery(onTab: tab.id)
        }
        guard coordinator.tabManager.selectedTab?.content.isFileDirty == true else { return true }
        return await saveSelectedFileAwaiting()
    }

    // The grid's edits and the sidebar's staged table operations, the part an unsaved-changes prompt asks to save first.
    // Only the grid's rows, for a prompt that counted and would discard only them: the sidebar's staged drops wait.
    func saveRowEditsAwaiting(onTab tabId: UUID?) async -> Bool {
        guard let coordinator, isShowing(tabId) else { return false }
        guard coordinator.changeManager.hasChanges else { return true }
        guard coordinator.admitsSheetCommand() else { return false }
        let saved = await withCheckedContinuation { continuation in
            coordinator.saveCompletionContinuation = continuation
            var truncates: Set<DatabaseTreeTableRef> = []
            var deletes: Set<DatabaseTreeTableRef> = []
            var options: [DatabaseTreeTableRef: TableOperationOptions] = [:]
            coordinator.saveChanges(pendingTruncates: &truncates, pendingDeletes: &deletes, tableOperationOptions: &options)
            coordinator.takeSaveCompletion()?.resume(returning: false)
        }
        return saved && isShowing(tabId)
    }

    // Rows and tables first, then the staged object changes, so a failed row save leaves every drop staged.
    // False while anything is left to save, so a close that asked to save stops rather than drop a late change.
    func saveDataWorkAwaiting(onTab tabId: UUID?) async -> Bool {
        guard let coordinator, isShowing(tabId) else { return false }
        guard hasDataWork else { return true }
        guard coordinator.admitsSheetCommand() else { return false }
        let objectBatch = coordinator.stagedObjectEntries
        if hasRowOrTableWork {
            let saved = await withCheckedContinuation { continuation in
                coordinator.saveCompletionContinuation = continuation
                saveDataWork()
                // Still there when the grid save never started, which reports nothing back.
                coordinator.takeSaveCompletion()?.resume(returning: false)
            }
            guard saved, isShowing(tabId) else { return false }
        }
        guard await coordinator.saveStagedObjectOperations(objectBatch) else { return false }
        return !hasDataWork && isShowing(tabId)
    }
}
