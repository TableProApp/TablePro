//
//  MainContentCommandActions+BulkClose.swift
//  TablePro
//

import AppKit
import Foundation

extension MainContentCommandActions {
    enum BatchCloseKind: Equatable {
        case all
        // Explicit: a contextual menu acts on the tab under the pointer, which is not always the selected one.
        case others(anchor: UUID)
        case otherDatabases
    }

    func closeAllTabs() {
        Task { await runBatchClose(kind: .all) }
    }

    func closeOtherTabs() {
        guard let anchor = coordinator?.tabManager.selectedTab?.id else { return }
        closeOtherTabs(anchoredOn: anchor)
    }

    func closeOtherTabs(anchoredOn anchor: UUID) {
        Task { await runBatchClose(kind: .others(anchor: anchor)) }
    }

    func closeTabsForOtherDatabases() {
        Task { await runBatchClose(kind: .otherDatabases) }
    }

    var canCloseAllTabs: Bool {
        !tabsToClose(kind: .all).isEmpty
    }

    var canCloseOtherTabs: Bool {
        guard let anchor = coordinator?.tabManager.selectedTab?.id else { return false }
        return canCloseOtherTabs(anchoredOn: anchor)
    }

    func canCloseOtherTabs(anchoredOn anchor: UUID) -> Bool {
        !tabsToClose(kind: .others(anchor: anchor)).isEmpty
    }

    var canCloseTabsForOtherDatabases: Bool {
        guard supportsContainerSwitching else { return false }
        return !tabsToClose(kind: .otherDatabases).isEmpty
    }

    // Named the engine's way: a schema-switching engine's tabs compared against a database name classified nothing.
    var shownContainerName: String {
        coordinator?.tabManager.visibleContainer ?? coordinator?.browseCursorCoordinator.browsedContainer ?? ""
    }

    var closeTabsForOtherDatabasesTitle: String {
        containerSwitchTitle(
            schema: String(localized: "Close Tabs for Other Schemas"),
            database: String(localized: "Close Tabs for Other Databases")
        )
    }

    // What Close does with no tab on screen: the container, else the connection.
    func closeWorkspace() {
        guard let coordinator else {
            Task { await closeWindowAwaiting() }
            return
        }
        if let entry = WorkspaceCloseAction.closableEntry(
            connectionId: connectionId,
            container: coordinator.tabManager.visibleContainer
        ) {
            Task { await WorkspaceCloseAction.close(entry.workspace) }
            return
        }
        Task { await ConnectionCloseAction.close(connectionId: connectionId) }
    }

    // A list edit, not a window close: the window hosts every connection, so closing all tabs leaves this one empty.
    private func runBatchClose(kind: BatchCloseKind) async {
        guard let coordinator, !tabsToClose(kind: kind).isEmpty else { return }
        // An open cell editor or the editor's pending text is unsaved work, so it lands before the victims are read.
        coordinator.commitStageableEdit()
        let victims = tabsToClose(kind: kind)
        let work = runningWork(.tabs(Set(victims.map(\.id))))
        if !hasUnsavedWork(among: victims) {
            guard await confirmsStoppingWork(work) else { return }
        }
        guard case .close(let closable) = await resolveUnsavedWork(in: victims, alsoStopping: work) else { return }
        // A save can suspend long enough for a victim to be pinned.
        let unpinned = Set(coordinator.tabManager.tabs.filter { !$0.isPinned }.map(\.id))
        let closing = Set(victims.map(\.id).filter { closable.contains($0) && unpinned.contains($0) })
        stop(work.filter { $0.tabId.map(closing.contains) ?? false })
        coordinator.closeTabsByUser(ids: victims.map(\.id).filter(closing.contains))
    }

    internal enum UnsavedWorkOutcome: Equatable {
        case cancel
        // Save leaves out any victim it could not actually save.
        case close(Set<UUID>)
    }

    // One prompt for the batch: NSWindow.beginSheet queues a second sheet behind the first instead of presenting it.
    internal func resolveUnsavedWork(in victims: [QueryTab], alsoStopping work: [RunningWork] = []) async -> UnsavedWorkOutcome {
        let everything = Set(victims.map(\.id))
        coordinator?.commitStageableEdit()
        guard hasUnsavedWork(among: victims) else { return .close(everything) }

        let message = RunningWorkPrompt.saveMessage(unsavedWorkMessage(for: victims), action: .close, alsoStopping: work)
        switch await confirmSaveChanges(message, closeAnchorWindow) {
        case .save:
            return .close(await saveVictims(victims))
        case .dontSave:
            return .close(everything)
        case .cancel:
            return .cancel
        }
    }

    // Save cannot reach off-screen grid edits, staged principals or table drafts; those tabs stay open and the alert says so.
    private func unsavedWorkMessage(for victims: [QueryTab]) -> String {
        Self.unsavedWorkMessage(keepsTabsOpen: holdsWorkOnlyItsTabCanSave(among: victims))
    }

    func holdsWorkOnlyItsTabCanSave(among victims: [QueryTab]) -> Bool {
        guard let coordinator else { return false }
        return victims.contains { coordinator.savability(of: $0) == .mountedOnly }
    }

    static func unsavedWorkMessage(keepsTabsOpen: Bool) -> String {
        guard keepsTabsOpen else {
            return String(localized: "Your changes will be lost if you don't save them.")
        }
        return String(
            localized: """
            Your changes will be lost if you don't save them. \
            Tabs whose changes can only be saved from the tab itself stay open.
            """
        )
    }

    // Closing the connection takes every tab, so Save has to reach each one; false keeps the connection open.
    func saveEveryTabsWork() async -> Bool {
        guard let coordinator else { return true }
        guard coordinator.commitStageableEdit() else { return false }
        let tabs = coordinator.tabManager.tabs
        guard !tabs.isEmpty else { return await saveSelectedTabWork() }
        let saved = await saveVictims(tabs)
        return tabs.allSatisfy { saved.contains($0.id) }
    }

    // A victim it cannot save keeps its tab, a file conflict too: the conflict sheet is one window-level slot with no queue.
    private func saveVictims(_ victims: [QueryTab]) async -> Set<UUID> {
        guard let coordinator else { return Set(victims.map(\.id)) }
        let onScreenId = coordinator.tabManager.selectedTabId
        guard await applyStagedStructureEdits(in: victims, besides: onScreenId) else { return [] }
        let savedOnScreen = await saveWorkOnScreen(onScreenId, among: victims)
        guard savedOnScreen || holdsOnlyTeamQuery(onScreenId) else { return [] }

        var closable: Set<UUID> = []
        var files: [(tab: QueryTab, url: URL)] = []
        // A victim picked while the save waited stays open: its mounted work was never saved.
        for victim in victims where victim.id != onScreenId && !coordinator.isSelectedTab(victim) {
            switch coordinator.savability(of: victim) {
            case .nothingAtRisk:
                closable.insert(victim.id)
            case .mountedOnly:
                continue
            case .saveable where victim.content.isTeamQueryDirty:
                if await saveTeamQuery(onTab: victim.id) {
                    closable.insert(victim.id)
                }
            case .saveable:
                guard victim.content.isFileDirty, let url = victim.content.sourceFileURL else {
                    closable.insert(victim.id)
                    continue
                }
                files.append((tab: victim, url: url))
            }
        }
        closable.formUnion(await saveFiles(files))
        if savedOnScreen, let onScreenId, victims.contains(where: { $0.id == onScreenId }) {
            closable.insert(onScreenId)
        }
        return closable
    }

    // One the team didn't take says nothing about the other tabs, so they are still saved.
    private func holdsOnlyTeamQuery(_ tabId: UUID?) -> Bool {
        guard let tab = coordinator?.tabManager.selectedTab, tab.id == tabId else { return false }
        return tab.content.isTeamQueryDirty && !hasDataWork && !trailingPaneState.inspector.editState.hasEdits
    }

    // Always runs: a staged TRUNCATE and inspector edits belong to the connection, and only saveWork(onTab:) applies them.
    private func saveWorkOnScreen(_ onScreenId: UUID?, among victims: [QueryTab]) async -> Bool {
        let onScreenIsAVictim = victims.isEmpty || victims.contains { $0.id == onScreenId }
        guard onScreenIsAVictim else { return true }
        return await saveWork(onTab: onScreenId)
    }

    // Victims only (empty means the whole connection); connection-wide flags count only when the on-screen tab is a victim.
    func hasUnsavedWork(among victims: [QueryTab]) -> Bool {
        guard let coordinator, !victims.isEmpty else { return hasUnsavedWorkInConnection }
        if victims.contains(where: { coordinator.hasUnsavedWork(in: $0) }) { return true }
        guard victims.contains(where: { coordinator.isSelectedTab($0) }) else { return false }
        return coordinator.hasSidebarEdits || coordinator.hasPendingDestructiveTableOps
    }

    // Close All and Close Others act on the visible entry; Other Databases reaches every other entry, empty tabs too.
    private func tabsToClose(kind: BatchCloseKind) -> [QueryTab] {
        guard let coordinator else { return [] }
        let manager = coordinator.tabManager

        switch kind {
        case .all:
            return manager.visibleTabs.filter { !$0.isPinned }
        case .others(let anchor):
            return manager.visibleTabs.filter { $0.id != anchor && !$0.isPinned }
        case .otherDatabases:
            let current = shownContainerName
            // A tab with no container name is in every container, not another one; nil compared to a name made it foreign.
            return manager.tabs.filter { tab in
                guard !tab.isPinned, let name = manager.containerName(of: tab) else { return false }
                return name != current
            }
        }
    }
}
