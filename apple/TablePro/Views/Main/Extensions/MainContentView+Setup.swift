//
//  MainContentView+Setup.swift
//  TablePro
//
//  Extension containing initialization, command setup, and database switching
//  for MainContentView. Extracted to reduce main view complexity.
//

import os
import SwiftUI

extension MainContentView {
    // MARK: - Initialization

    func initializeAndRestoreTabs() async {
        guard !coordinator.hasRestoredTabs else {
            MainContentView.lifecycleLogger.info(
                "[open] initializeAndRestoreTabs skipped (already initialized) windowId=\(windowId, privacy: .public)"
            )
            return
        }
        coordinator.hasRestoredTabs = true
        let schemaTaskStart = Date()
        async let schemaLoad: Void = {
            await coordinator.loadSchemaIfNeeded()
            MainContentView.lifecycleLogger.info(
                "[open] loadSchemaIfNeeded done windowId=\(windowId, privacy: .public) elapsedMs=\(Int(Date().timeIntervalSince(schemaTaskStart) * 1_000))"
            )
        }()

        if let payload {
            MainContentView.lifecycleLogger.info(
                "[open] initializeAndRestoreTabs intent=\(payload.intent.rawValue, privacy: .public) windowId=\(windowId, privacy: .public) skipAutoExecute=\(payload.skipAutoExecute)"
            )
            if payload.intent == .openContent {
                await prepareFoundingContent(skipAutoExecute: payload.skipAutoExecute)
            }
        }

        // The merge keeps the founding tab, its selection and its entry in front of the saved ones.
        if coordinator.persistence.readsSavedTabs(foundedWith: payload?.intent) {
            let foundedOnContent = payload.map { $0.intent != .restoreOrDefault } ?? false
            await coordinator.restoreSavedTabs(keepingEntry: foundedOnContent)
        }
        // Before the schema load, which can take seconds, so a move waiting on the restore lands now.
        coordinator.settleTabRestore()
        _ = await schemaLoad
    }

    private func prepareFoundingContent(skipAutoExecute: Bool) async {
        if let selectedTab = tabManager.selectedTab,
            selectedTab.tabType == .table,
            selectedTab.tableContext.tableName != nil
        {
            coordinator.restoreLastHiddenColumnsForTable()
            if !selectedTab.filterState.isFiltering {
                coordinator.restoreFiltersForSelectedTab()
            } else if let tabIndex = tabManager.selectedTabIndex {
                coordinator.rebuildTableQuery(at: tabIndex)
            }
        }
        if skipAutoExecute {
            await coordinator.rebuildSelectedTableQueryForHiddenColumnsIfNeeded()
            return
        }
        guard let selectedTab = tabManager.selectedTab,
              selectedTab.tabType == .table,
              !selectedTab.content.query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        else { return }
        if let session = DatabaseManager.shared.activeSessions[connection.id], session.isConnected {
            coordinator.lazyLoadCurrentTabIfNeeded()
        } else {
            coordinator.parkedTableLoad = ParkedTableLoad(tabId: selectedTab.id, trigger: .userInitiated)
        }
    }

    // MARK: - Command Actions Setup

    // One resolution of what is staged, so commit, its verb and Review Changes agree; staged principals once left Cmd+S dim.
    func updateToolbarPendingState() {
        let selectedTab = tabManager.selectedTab
        let stagedObjectCount = coordinator.stagedObjectOperations.count
        let hasDataChanges = changeManager.hasChanges || !pendingTruncates.isEmpty || !pendingDeletes.isEmpty
            || stagedObjectCount > 0
        // The session, not the mounted view: leaving Structure for Data used to dim Save over staged edits.
        let hasStagedStructure = selectedStructureSession?.hasChanges ?? false
        let previewsSchemaChanges = toolbarState.hasTypeChanges || coordinator.selectedDiagramHasStagedEdits
            || (hasStagedStructure && selectedTab?.display.resultsViewMode == .structure)
        let kind = PendingChangeKind.resolve(
            tabType: selectedTab?.tabType,
            hasDataChanges: hasDataChanges,
            hasStructureChanges: hasStagedStructure || toolbarState.hasTypeChanges
                || coordinator.selectedDiagramHasStagedEdits,
            hasCreateTablePending: toolbarState.hasCreateTablePending,
            hasPrincipalChanges: toolbarState.hasPrincipalChanges,
            isFileDirty: selectedTab?.content.isDocumentDirty ?? false
        )
        let hasPending = kind != nil
        let hasDataPending = PendingChangeKind.offersPreview(
            of: kind,
            hasDataChanges: hasDataChanges,
            previewsSchemaChanges: previewsSchemaChanges
        )
        let count = PendingChangeKind.commitCount(
            of: kind,
            rowChanges: changeManager.changes.count,
            tableOperations: pendingTruncates.count + pendingDeletes.count + stagedObjectCount,
            structureChanges: hasStagedStructure ? selectedStructureSession?.pendingChangeCount ?? 0 : 0,
            showsStructure: selectedTab?.display.resultsViewMode == .structure,
            hasUncountedSchemaEdits: toolbarState.hasTypeChanges || coordinator.selectedDiagramHasStagedEdits
        )
        // Compared before writing: this runs on every selection and edit, and three unconditional
        // `@Published` writes woke the toolbar even when the pending state had not moved.
        if PendingChangeKind.startsUnsavedRowEdits(
            from: toolbarState.pendingChange,
            to: kind,
            tabType: selectedTab?.tabType
        ), #available(macOS 14.0, *) {
            FeatureTipSignals.editStaged()
        }
        if toolbarState.pendingChange != kind { toolbarState.pendingChange = kind }
        if toolbarState.pendingChangeCount != count { toolbarState.pendingChangeCount = count }
        if toolbarState.hasPendingChanges != hasPending { toolbarState.hasPendingChanges = hasPending }
        if toolbarState.hasDataPendingChanges != hasDataPending {
            toolbarState.hasDataPendingChanges = hasDataPending
        }
    }

    var selectedStructureSession: StructureEditingSession? {
        tabManager.selectedTabId.flatMap { coordinator.structureSessions[$0] }
    }

    func updateWindowTitleAndFileState() {
        let selectedTab = tabManager.selectedTab
        let resolved = WindowTitleResolver.resolveWindow(
            pane: .content,
            connection: connection,
            databaseName: toolbarState.currentDatabase.isEmpty ? connection.database : toolbarState.currentDatabase,
            toolbarNamesDatabase: coordinator.splitViewController?.toolbarNamesDatabase(for: connection) ?? false,
            tab: selectedTab,
            hasTabs: !tabManager.visibleTabs.isEmpty,
            queryLanguageName: PluginManager.shared.queryLanguageName(for: connection.type),
            terminalPlace: coordinator.selectedTerminalPlace
        )
        windowTitle = resolved.title
        windowSubtitle = resolved.subtitle
        windowRepresentedURL = resolved.representedURL
        coordinator.splitViewController?.updateDetailMinimumThickness(
            for: selectedTab?.tabType,
            connectionId: connection.id
        )
        coordinator.contentWindow?.isDocumentEdited = selectedTab.map(coordinator.showsUnsavedIndicator) ?? false
    }

    // Called by WindowAccessor once the window exists.
    func configureWindow(_ window: NSWindow) {
        let start = Date()
        MainContentView.lifecycleLogger.info(
            "[open] configureWindow start windowId=\(windowId, privacy: .public) connId=\(connection.id, privacy: .public)"
        )
        let isPreview = tabManager.selectedTab?.isPreview ?? payload?.isPreview ?? false

        coordinator.windowId = windowId

        WindowLifecycleMonitor.shared.register(
            window: window,
            connectionId: connection.id,
            windowId: windowId
        )
        coordinator.contentWindow = window
        coordinator.isKeyWindow = window.isKeyWindow

        // Native proxy icon (Cmd+click shows path in Finder) and dirty dot
        windowRepresentedURL = tabManager.selectedTab?.content.sourceFileURL
        window.isDocumentEdited = tabManager.selectedTab.map(coordinator.showsUnsavedIndicator) ?? false

        commandActions?.window = window

        if let splitVC = window.contentViewController as? MainSplitViewController {
            splitVC.pointToolbar(at: coordinator)
        }

        MainContentView.lifecycleLogger.info(
            "[open] configureWindow done windowId=\(windowId, privacy: .public) isPreview=\(isPreview) elapsedMs=\(Int(Date().timeIntervalSince(start) * 1_000))"
        )
    }

    func setupCommandActions() {
        // `onAppear` refires on a connection switch; a second set of actions handled every broadcast twice and rebuilt both panes.
        guard commandActions == nil else { return }
        // Bound to the state object: a closure naming `coordinator` captures this view, whose @State holds these actions.
        let sidebarState = coordinator.windowSidebarState
        let actions = MainContentCommandActions(
            coordinator: coordinator,
            connection: connection,
            selectedTables: Binding(
                get: { sidebarState.selectedTables },
                set: { sidebarState.selectTables($0) }
            ),
            pendingTruncates: $pendingTruncates,
            pendingDeletes: $pendingDeletes,
            tableOperationOptions: $tableOperationOptions,
            trailingPaneState: trailingPaneState
        )
        actions.window = coordinator.contentWindow
        coordinator.commandActions = actions
        commandActions = actions
        coordinator.splitViewController?.rebuildTrailingPanes()
    }

    // MARK: - Database Switcher

    func switchDatabase(to database: String) {
        Task {
            await coordinator.switchDatabase(to: database)
        }
    }
}
