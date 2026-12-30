//
//  MainContentCoordinator+TabRestore.swift
//  TablePro
//

import AppKit
import Foundation
import os

internal enum RestoreLoadTiming {
    case immediate
    case deferred
}

extension MainContentCoordinator {
    /// The table load runs only for a tab that came from disk. A present tab was opened by whoever
    /// put it there, which already loaded it or chose not to.
    ///
    /// The container switch is awaited, because a tab moved in after the restore binds to the
    /// database the connection is browsing, and that has to be the restored one.
    private func restoreConnectionContext(
        for selected: QueryTab,
        loadsSelectedTab: Bool,
        activeDatabase: String?,
        activeSchema: String?,
        loadTiming: RestoreLoadTiming
    ) async {
        let isTableTab = loadsSelectedTab
            && selected.tabType == .table
            && !selected.content.query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty

        guard loadTiming == .immediate else {
            if isTableTab {
                deferredRestoreLoadTabId = selected.id
            }
            return
        }

        guard let session = DatabaseManager.shared.activeSessions[connection.id], session.isConnected else {
            if isTableTab { parkedTableLoad = ParkedTableLoad(tabId: selected.id, trigger: .restore) }
            return
        }

        await switchContainers(database: activeDatabase, schema: activeSchema)
        // A tab picked while the switch ran loads as a selection, not as this restore.
        if isTableTab, tabManager.selectedTab?.id == selected.id {
            lazyLoadCurrentTabIfNeeded(trigger: .restore)
        }
    }

    /// The present tabs are read here, after the disk read, because more can arrive while it is in
    /// flight. `RestoredTabMerge` says why this merges.
    func applyRestoredGroup(
        _ tabs: [QueryTab],
        selectedTabId: UUID?,
        activeDatabase: String? = nil,
        activeSchema: String? = nil,
        loadTiming: RestoreLoadTiming = .immediate
    ) async {
        let heldElsewhere = Set(
            WindowManager.shared.coordinators(for: connection.id)
                .filter { $0 !== self }
                .flatMap { $0.tabManager.tabs.map(\.id) }
        )
        let merge = RestoredTabMerge.merge(
            restored: tabs,
            restoredSelection: selectedTabId,
            present: tabManager.tabs,
            presentSelection: tabManager.selectedTabId,
            heldElsewhere: heldElsewhere
        )
        guard !merge.restoredTabIds.isEmpty else { return }
        let entry = restoredEntry(
            selecting: merge.selectedTabId,
            among: merge.tabs,
            restoredTabIds: merge.restoredTabIds,
            activeDatabase: activeDatabase,
            activeSchema: activeSchema
        )
        tabManager.tabs = merge.tabs
        /// The entry goes in front before the selection is written, so restoring a tab is never read
        /// as the user picking one in another entry, which would switch the database on its own.
        tabManager.show(container: entry.container ?? tabManager.visibleContainer)
        tabManager.bindUnboundTabs()
        if let selection = merge.selectedTabId,
           let tab = tabManager.tabs.first(where: { $0.id == selection }),
           tabManager.isVisible(tab) {
            tabManager.selectedTabId = selection
        }
        for renamedId in merge.renamedTabIds {
            tabManager.markTabRenamed(renamedId)
        }
        followTeamQueries()

        guard let selected = tabManager.selectedTab else { return }
        let selectedIsRestored = merge.restoredTabIds.contains(selected.id)

        if selectedIsRestored,
            selected.tabType == .table,
            !selected.content.query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        {
            restoreLastHiddenColumnsForTable()
        }

        /// Every restored table tab, not just the selected one. A tab whose filters were never loaded
        /// holds an empty set, and the next tab switch saves that over the filters the reader left on
        /// the table, because an empty set is what the storage reads as a delete. The hidden columns
        /// above go first, so the query this rebuilds for the selected tab selects the right ones.
        for index in tabManager.tabs.indices
            where tabManager.tabs[index].tabType == .table && merge.restoredTabIds.contains(tabManager.tabs[index].id) {
            restoreFilters(forTabAt: index)
        }

        await restoreConnectionContext(
            for: selected,
            loadsSelectedTab: selectedIsRestored,
            activeDatabase: entry.database,
            activeSchema: entry.schema,
            loadTiming: loadTiming
        )
    }

    private func restoredEntry(
        selecting selection: UUID?,
        among tabs: [QueryTab],
        restoredTabIds: Set<UUID>,
        activeDatabase: String?,
        activeSchema: String?
    ) -> RestoredEntry {
        let selected = tabs.first { $0.id == selection }
        return RestoredEntry.resolve(
            selected: selected,
            isPresent: selected.map { !restoredTabIds.contains($0.id) } ?? false,
            target: tabManager.containerTarget,
            activeDatabase: activeDatabase,
            activeSchema: activeSchema
        )
    }

    // `keepingEntry`: the window was opened on content, which decides the database it shows, even when it names none.
    internal func restoreSavedTabs(keepingEntry: Bool = false) async {
        /// The split view controller owns the window and is wired up before the content view is built,
        /// unlike the content view's own window, which arrives from `configureWindow`.
        guard let window = splitViewController?.view.window else {
            Self.lifecycleLogger.error(
                "[open] restoreSavedTabs has no window windowId=\(self.windowId?.uuidString ?? "nil", privacy: .public)"
            )
            return
        }
        // The connected panes lay out on the window's next frame; a read that landed first built the
        // restored tab in that turn, one stall of both. Waited before the read, so the saves the read
        // unlocks never see a tab list the restore has not merged into yet.
        await window.nextFrame()
        guard !isTearingDown else { return }
        let restoreStart = Date()
        let result = await persistence.restoreFromDisk()
        Self.lifecycleLogger.info(
            "[open] restoreFromDisk done windowId=\(self.windowId?.uuidString ?? "nil", privacy: .public) tabsRestored=\(result.tabs.count) source=\(String(describing: result.source), privacy: .public) elapsedMs=\(Int(Date().timeIntervalSince(restoreStart) * 1_000))"
        )
        guard !result.tabs.isEmpty, !isTearingDown else { return }

        var restoredTabs = result.tabs
        for i in restoredTabs.indices where restoredTabs[i].tabType == .table {
            if let tableName = restoredTabs[i].tableContext.tableName {
                do {
                    restoredTabs[i].content.query = try QueryTab.buildBaseTableQuery(
                        tableName: tableName,
                        databaseType: connection.type,
                        schemaName: restoredTabs[i].tableContext.schemaName,
                        browse: restoredTabs[i].id
                    )
                } catch {
                    Self.lifecycleLogger.error(
                        "[open] buildBaseTableQuery failed for restored tab table=\(tableName, privacy: .private(mask: .hash)): \(error.publicLogShape, privacy: .public)"
                    )
                }
            }
        }

        /// One window hosts every connection, so a connection's saved tabs all belong to the one
        /// tab list. The old shape split them across windows by a saved group index, which now
        /// has nowhere to go: a group handed back to `openTab` restores nothing and the next
        /// autosave erases it.
        await applyRestoredGroup(
            restoredTabs,
            selectedTabId: result.selectedTabId ?? restoredTabs.first?.id,
            activeDatabase: keepingEntry ? nil : result.lastActiveDatabase,
            activeSchema: keepingEntry ? nil : result.lastActiveSchema,
            loadTiming: window.isKeyWindow ? .immediate : .deferred
        )
    }
}
