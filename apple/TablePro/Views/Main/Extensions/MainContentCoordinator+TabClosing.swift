//
//  MainContentCoordinator+TabClosing.swift
//  TablePro
//

import Foundation

extension MainContentCoordinator {
    // User-initiated, the consent `clearForUserClosedAllTabs` needs; automatic paths never clear saved tabs.
    func closeTabsByUser(ids: [UUID]) {
        flushColumnLayoutPersistence()
        for id in ids {
            guard let tab = tabManager.tabs.first(where: { $0.id == id }) else { continue }
            // A close removes the tab before the selection moves, so this is the only save of filter rows never applied.
            saveLastFilters(of: tab)
            if tab.tabType.isTransient {
                RoutineDebugSessions.shared.endSession(forTab: id, window: contentWindow)
                LiveMessageSessions.shared.end(tabId: id)
                TerminalSessions.shared.end(tabId: id)
            } else {
                RecentlyClosedTabStore.shared.push(tab: tab, connection: connection)
            }
            releaseResources(of: tab)
            releaseExecution(of: tab)
            tabManager.closeTab(id: id)
        }
        guard tabManager.tabs.allSatisfy({ $0.tabType.isTransient }) else { return }
        persistence.clearForUserClosedAllTabs()
    }

    // Not a close, so nothing goes to Reopen Closed Tab; the unparented source view will not save, so this is the only save.
    internal func takeTabForMove(id: UUID) -> QueryTab? {
        guard canMoveTabToConnection(id),
              let tab = tabManager.tabs.first(where: { $0.id == id }) else { return nil }
        let moved = enrichedForPersistence(tab)
        // The live caret is the moved tab's: closing selects a neighbour without mounting its editor, so the save would write it there.
        if tabManager.selectedTabId == id {
            cursorPositions = []
        }
        flushColumnLayoutPersistence()
        releaseResources(of: tab)
        releaseExecution(of: tab)
        tabSessionRegistry.unregister(id: id)
        tabManager.closeTab(id: id)
        cleanupTabCaches(openTabIds: Set(tabManager.tabs.map(\.id)))
        services.schemaProviderRegistry.reclaimUnheldProviders(for: connectionId)
        persistence.saveAggregated()
        // Moving the last tab out empties the connection like closing it; left on disk, the tab would restore here as a duplicate.
        if Self.aggregatedTabs(for: connectionId).isEmpty {
            persistence.clearForUserClosedAllTabs()
        }
        return moved
    }

    // Not a user close: nothing goes to Reopen Closed Tab (it would reopen onto an error) and the saved tab set is kept.
    func closeTabsForRemovedObjects(ids: [UUID]) {
        for id in ids {
            // Discarded, not flushed: the object is gone and its saved layout was cleared, so a write would put it back.
            releaseGridModel(forTab: id, persistingLayout: false)
            guard let tab = tabManager.tabs.first(where: { $0.id == id }) else { continue }
            releaseResources(of: tab)
            releaseExecution(of: tab)
            tabSessionRegistry.removeTableRows(for: id)
            tabManager.closeTab(id: id)
        }
    }

    // After a close as well as on its own: a view can write a closed tab's entry again on its last update.
    func cleanupTabCaches(openTabIds: Set<UUID>) {
        for tabId in tabIdsHoldingState.subtracting(openTabIds) {
            releaseState(ofTab: tabId, on: .close)
        }
        editorUndoHistories.forgetAll(except: openTabIds)
        toolbarState.forgetQueryTimings(keeping: openTabIds)
    }

    func releaseStateOfAllTabs() {
        for tabId in tabIdsHoldingState {
            releaseState(ofTab: tabId, on: .close)
        }
    }

    private enum TabStateRelease {
        case close
        // The tab keeps its id and names another object.
        case retarget
    }

    // The one list of what the coordinator holds per tab: a new store is released here and counted in
    // `tabIdsHoldingState`. All are keyed by tab id, so a stale entry would hand its state to the next tab given that id.
    private func releaseState(ofTab tabId: UUID, on release: TabStateRelease) {
        tabsWithStagedPrincipals.remove(tabId)
        take(\.structureSessions, tabId)?.releaseViewWiring()
        take(\.structureKindRechecks, tabId)
        take(\.createTableDrafts, tabId)
        take(\.erDiagramModels, tabId)
        take(\.tableHealthModels, tabId)?.cancel()
        take(\.tableMetadataCache, tabId)
        take(\.tableMetadataFailures, tabId)
        forgetCatalogPage(ofTab: tabId)
        // Back, undo and the grid's layout belong to the tab, not to the object it named.
        guard release == .close else { return }
        take(\.userTypeEditors, tabId)
        take(\.objectInspectors, tabId)
        take(\.displayFormatsCache, tabId)
        take(\.chartOptions, tabId)
        take(\.navigationHistories, tabId)
        editorUndoHistories.forget(tabId)
        liveQueries.leave(tabId)
        releaseGridModel(forTab: tabId)
        releaseEdits(ofTab: tabId)
    }

    private var tabIdsHoldingState: Set<UUID> {
        var ids = tabsWithStagedPrincipals
        ids.formUnion(liveQueries.tabIds)
        ids.formUnion(structureSessions.keys)
        ids.formUnion(structureKindRechecks.keys)
        ids.formUnion(createTableDrafts.keys)
        ids.formUnion(erDiagramModels.keys)
        ids.formUnion(tableHealthModels.keys)
        ids.formUnion(tableMetadataCache.keys)
        ids.formUnion(tableMetadataFailures.keys)
        ids.formUnion(catalogPageReloads.keys)
        ids.formUnion(userTypeEditors.keys)
        ids.formUnion(objectInspectors.keys)
        ids.formUnion(displayFormatsCache.keys)
        ids.formUnion(chartOptions.keys)
        ids.formUnion(navigationHistories.keys)
        ids.formUnion(dataGridEntries.keys)
        ids.formUnion(tabEdits.keys)
        return ids
    }

    // Writes only when the tab has an entry: any write to a published store redraws the window.
    @discardableResult
    private func take<Value>(
        _ store: ReferenceWritableKeyPath<MainContentCoordinator, [UUID: Value]>,
        _ tabId: UUID
    ) -> Value? {
        guard self[keyPath: store][tabId] != nil else { return nil }
        return self[keyPath: store].removeValue(forKey: tabId)
    }

    // A retarget keeps the id, so stale caches (staged ALTERs) would prompt to apply the previous table's changes.
    func releaseRetargetedTabState(for tabId: UUID) {
        releaseState(ofTab: tabId, on: .retarget)
        tabSessionRegistry.forgetFreshness(for: tabId)
        // Rows read from the old target must not stay editable under the new one.
        dropEdits(ofReplacedResultIn: tabId)
        toolbarState.hasCreateTablePending = false
        toolbarState.hasPrincipalChanges = false
        toolbarState.hasTypeChanges = false
    }

    // Before `closeTab(id:)`, which hides the tab from `handleTabChange`; stale edits would later save to the wrong database.
    private func releaseResources(of tab: QueryTab) {
        releaseState(ofTab: tab.id, on: .close)
        guard isSelectedTab(tab) else { return }
        toolbarState.hasCreateTablePending = false
        toolbarState.hasPrincipalChanges = false
        toolbarState.hasTypeChanges = false
    }

    // A closed tab kept its registry claim, so a reopened tab with the same id had its load refused as a duplicate.
    internal func releaseExecution(of tab: QueryTab) {
        reportEndedExecutions(tabExecution.invalidate(tab.id, reason: .abandoned).map { [$0] } ?? [])
        cancelTableLoad(for: tab.id)
        cancelRowCountTask(for: tab.id)
        cancelPhase2Work(forTab: tab.id, closingTab: true)
        cancelQueryTask(for: tab.id, delivery: .background)
    }
}
