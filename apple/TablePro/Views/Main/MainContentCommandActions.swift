//
//  MainContentCommandActions.swift
//  TablePro
//

import AppKit
import Combine
import Foundation
import os
import SwiftUI
import TableProPluginKit
import TableProSQLGrammar
import TableProUIModels
import TableProUtilities

// Menu and toolbar commands call methods directly; NotificationCenter stays only for multi-listener broadcasts.
@MainActor
final class MainContentCommandActions: ObservableObject {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "MainContentCommandActions")

    enum WindowCloseOutcome {
        case closed
        case cancelled
    }

    // MARK: - Dependencies

    internal weak var coordinator: MainContentCoordinator?
    private let connection: DatabaseConnection
    internal var chooseSaveURL: @MainActor (String) async -> URL? = { suggestedName in
        await SQLFileService.showSavePanel(suggestedName: suggestedName)
    }

    // MARK: - Bindings

    private let selectedTables: Binding<Set<DatabaseTreeTableRef>>
    private let pendingTruncates: Binding<Set<DatabaseTreeTableRef>>
    private let pendingDeletes: Binding<Set<DatabaseTreeTableRef>>
    private let tableOperationOptions: Binding<[DatabaseTreeTableRef: TableOperationOptions]>
    let trailingPaneState: TrailingPaneState

    weak var window: NSWindow? {
        didSet {
            guard window !== oldValue else { return }
            updateTextInputFocusTracking()
        }
    }

    // MARK: - State

    // Stored, not computed: NSWindow.firstResponder publishes no change, so Observation could not wake the menu.
    @Published var focusOwnsTextInput = false

    let textInputFocusObserver = OSAllocatedUnfairLock<(any NSObjectProtocol)?>(uncheckedState: nil)

    var isTextInputFocusCheckScheduled = false

    // A var so a test can script the answer instead of showing the alert.
    var confirmSaveChanges: (String, NSWindow?) async -> AlertHelper.SaveConfirmationResult = { message, window in
        await AlertHelper.confirmSaveChanges(message: message, window: window)
    }

    // The query's name, why its save failed, and the button; true when the person wants a copy of their own.
    var offerQueryCopy: (String, String, String, NSWindow?) async -> Bool = { name, reason, button, window in
        await MainContentCommandActions.askToKeepCopy(of: name, reason: reason, button: button, in: window)
    }

    var teamQuerySaves: [UUID: Task<Bool, Never>] = [:]

    var runningWork: (RunningWorkScope) -> [RunningWork] = { RunningWorkRegistry.shared.items(in: $0) }

    var confirmStoppingWork: (RunningWorkPrompt, NSWindow?) async -> Bool = { prompt, window in
        await RunningWorkApproval.confirm(prompt, window: window)
    }

    // What a window close waits on while another connection's pane mounts.
    var paneWaitClock: any Clock<Duration> = ContinuousClock()

    private var notificationTasks: [Task<Void, Never>] = []

    private var eventCancellables: Set<AnyCancellable> = []

    // MARK: - Initialization

    init(
        coordinator: MainContentCoordinator,
        connection: DatabaseConnection,
        selectedTables: Binding<Set<DatabaseTreeTableRef>>,
        pendingTruncates: Binding<Set<DatabaseTreeTableRef>>,
        pendingDeletes: Binding<Set<DatabaseTreeTableRef>>,
        tableOperationOptions: Binding<[DatabaseTreeTableRef: TableOperationOptions]>,
        trailingPaneState: TrailingPaneState
    ) {
        self.coordinator = coordinator
        self.connection = connection
        self.selectedTables = selectedTables
        self.pendingTruncates = pendingTruncates
        self.pendingDeletes = pendingDeletes
        self.tableOperationOptions = tableOperationOptions
        self.trailingPaneState = trailingPaneState

        setupObservers()
    }

    deinit {
        for task in notificationTasks {
            task.cancel()
        }
        if let observer = textInputFocusObserver.withLockUnchecked({ $0 }) {
            NotificationCenter.default.removeObserver(observer)
        }
    }

    // MARK: - Async Notification Helper

    private func observe(
        _ name: Notification.Name,
        handler: @escaping @MainActor (Notification) -> Void
    ) {
        let task = Task { @MainActor [weak self] in
            for await notification in NotificationCenter.default.notifications(named: name) {
                guard self != nil else { break }
                handler(notification)
            }
        }
        notificationTasks.append(task)
    }

    // Key window alone is not enough: every connection shares it, so a broadcast opened a file in all of them.
    private func isVisibleInKeyWindow() -> Bool {
        guard let window = self.window, window.isKeyWindow else { return false }
        guard let host = window.contentViewController as? MainSplitViewController else { return true }
        return host.workspaces.selected?.sessionState?.coordinator === coordinator
    }

    private func observeKeyWindowOnly<Payload>(
        _ publisher: PassthroughSubject<Payload, Never>,
        handler: @escaping @MainActor (Payload) -> Void
    ) {
        KeyWindowCommandSubscription
            .sink(publisher, when: { [weak self] in self?.isVisibleInKeyWindow() == true }, perform: handler)
            .store(in: &eventCancellables)
    }

    // MARK: - Save Action

    // A close waits on this: started and left, the write could land after the window it reports to closed.
    @discardableResult
    func saveInspectorEditsAwaiting() async -> Bool {
        let editState = trailingPaneState.inspector.editState
        do {
            try await coordinator?.saveSidebarEdits(editState: editState)
            return true
        } catch {
            AlertHelper.showError(
                error,
                title: String(localized: "Couldn't Save Changes"),
                window: window
            )
            return false
        }
    }

    // MARK: - Observer Setup

    private func setupObservers() {
        setupDataBroadcastObservers()
        setupDatabaseBroadcastObservers()
        setupWindowObservers()
        setupFileOpenObservers()
    }

    // MARK: - Row Operations (Group A: Called Directly)

    func addNewRow() {
        switch selectionOwner {
        case .schemaGrid: addSchemaRow()
        case .dataGrid: coordinator?.addNewRow()
        case .none: break
        }
    }

    // The rows the data grid's model has selected, in display order; empty when another grid owns the selection.
    private var selectedDataRowIDs: [RowID] {
        guard dataGridOwnsSelection else { return [] }
        return coordinator?.activeGridModel?.selectedRowIDs ?? []
    }

    // A structure grid with no session or draft behind it takes no commands; claiming it would shadow sidebar delete.
    var selectionOwner: GridSelectionOwner {
        let owner = GridSelectionOwner.resolve(
            tabType: coordinator?.tabManager.selectedTab?.tabType,
            resultsViewMode: coordinator?.tabManager.selectedTab?.display.resultsViewMode
        )
        guard owner == .schemaGrid, coordinator?.activeStructureEditor == nil else { return owner }
        return .none
    }

    private var dataGridOwnsSelection: Bool { selectionOwner == .dataGrid }

    // The one data-grid row a single-row command acts on, or nil when the selection holds other than one row.
    var singleSelectedDataGridRowID: RowID? {
        let rowIDs = selectedDataRowIDs
        guard rowIDs.count == 1 else { return nil }
        return rowIDs.first
    }

    func deleteSelectedRows() {
        guard coordinator?.admitsSheetCommand() == true else { return }
        // A selected definition that cannot be removed refuses here; Delete never reaches the sidebar's tables.
        if selectsSchemaDefinition {
            removeSchemaRows()
            return
        }

        let rowIDs = selectedDataRowIDs
        if !rowIDs.isEmpty {
            coordinator?.deleteRows(rowIDs)
        } else if canDropSelectedPrincipals {
            coordinator?.usersRolesActions?.dropSelected()
        } else if !selectedTables.wrappedValue.isEmpty, let coordinator {
            // Through the sidebar's own path, which asks this window before it queues a drop.
            coordinator.sidebarViewModel?.batchToggleDelete(
                refs: Array(selectedTables.wrappedValue),
                from: coordinator.windowSidebarState
            )
        }
    }

    func deleteSelectedDataGridRows() {
        guard coordinator?.admitsSheetCommand() == true else { return }
        let rowIDs = selectedDataRowIDs
        guard !rowIDs.isEmpty else { return }
        coordinator?.deleteRows(rowIDs)
    }

    func duplicateRow() {
        if selectionOwner == .schemaGrid {
            duplicateSchemaRows()
            return
        }
        guard let rowID = singleSelectedDataGridRowID else { return }
        coordinator?.duplicateRow(rowID)
    }

    func copySelectedRows() {
        switch selectionOwner {
        case .schemaGrid: copySchemaRows()
        case .dataGrid: coordinator?.copyRowsToClipboard(selectedDataRowIDs)
        case .none: break
        }
    }

    func copySelectedRowsWithHeaders() {
        guard dataGridOwnsSelection else { return }
        coordinator?.copyRowsToClipboard(selectedDataRowIDs, includeHeaders: true)
    }

    func copySelectedRowsAsJson() {
        guard dataGridOwnsSelection else { return }
        coordinator?.copyRowsAsJson(selectedDataRowIDs)
    }

    func pasteRows() {
        switch selectionOwner {
        case .schemaGrid: pasteSchemaRows()
        case .dataGrid: coordinator?.pasteRows()
        case .none: break
        }
    }

    // MARK: - Per-Window State (replaces AppState.shared for menu enablement)

    // Only the window's ConnectionWindowPhase knows; this object outlives a lost session so a reconnect can restore tabs.
    var isConnected: Bool { coordinator?.splitViewController?.isConnected ?? false }
    var isQueryExecuting: Bool { coordinator?.isSelectedTabBusy ?? false }
    // Not isQueryExecuting: Cmd+. has to dim while a batch commits, which nothing can interrupt.
    var isQueryStoppable: Bool { coordinator?.isSelectedTabStoppable ?? false }

    var safeModeLevel: SafeModeLevel { coordinator?.toolbarState.safeModeLevel ?? connection.safeModeLevel }

    var isReadOnly: Bool { safeModeLevel.blocksAllWrites }

    // A query tab has no pages: a page reload rebuilds the table query over the user's SQL.
    var canNavigatePages: Bool {
        coordinator?.tabManager.selectedTab?.tabType == .table
            && PluginManager.shared.paginationCapability(for: connection.type).allowsSeeking
    }

    var editorLanguage: EditorLanguage {
        PluginManager.shared.editorLanguage(for: connection.type)
    }

    var currentDatabaseType: DatabaseType { connection.type }

    var connectionId: UUID { connection.id }

    // With no tab, Close ends the connection, and the menu has to say so.
    var hasOpenTab: Bool { coordinator?.tabManager.selectedTab != nil }

    var browseDatabaseName: String { coordinator?.browseDatabaseName ?? "" }

    var openTabCount: Int { coordinator?.tabManager.visibleTabs.count ?? 0 }

    var supportsContainerSwitching: Bool {
        PluginManager.shared.supportsContainerSwitching(for: connection.type)
    }

    var canFavoriteActiveDatabase: Bool {
        PluginManager.shared.containerSwitchTarget(for: connection.type) == .database
            && !browseDatabaseName.isEmpty
    }

    var activeDatabaseFavoriteEnvironment: FavoriteDatabaseEnvironment? {
        guard canFavoriteActiveDatabase else { return nil }
        return FavoriteDatabasesStorage.shared
            .favorites(for: connection.id)
            .first { $0.database == browseDatabaseName }?
            .environment
    }

    func setActiveDatabaseFavorite(environment: FavoriteDatabaseEnvironment) {
        guard canFavoriteActiveDatabase else { return }
        FavoriteDatabasesStorage.shared.setFavorite(
            database: browseDatabaseName,
            environment: environment,
            connectionId: connection.id
        )
    }

    func removeActiveDatabaseFavorite() {
        guard canFavoriteActiveDatabase else { return }
        FavoriteDatabasesStorage.shared.removeFavorite(
            database: browseDatabaseName,
            connectionId: connection.id
        )
    }

    // Whole localized titles, not a format: System Settings binds an App Shortcut to a menu item's exact title.
    func containerSwitchTitle(schema: String, database: String) -> String {
        switch PluginManager.shared.containerSwitchTarget(for: currentDatabaseType) {
        case .schema: return schema
        case .database, .none: return database
        }
    }

    var openContainerSwitcherTitle: String {
        containerSwitchTitle(
            schema: String(localized: "Switch Schema…"),
            database: String(localized: "Switch Database…")
        )
    }

    // Reads what loadSessionContexts fetched: Snowflake (the only one today) pays two round trips for the list.
    var hasSessionContexts: Bool {
        !(coordinator?.sessionContexts.isEmpty ?? true)
    }

    var supportsSchemaSwitching: Bool {
        PluginManager.shared.supportsSchemaSwitching(for: connection.type)
    }

    var supportsDatabaseSwitching: Bool {
        PluginManager.shared.connectionMode(for: connection.type) != .fileBased
            && PluginManager.shared.switchableContainers(for: connection.type).contains(.database)
    }

    // Same rule the tree layout is gated on.
    var canFilterDatabases: Bool {
        PluginManager.shared.supportsDatabaseTree(for: connection.type)
            && sidebarLayout == .tree
    }

    // Same check as the sidebar banner: no Show All Databases for a filter naming only hidden system databases.
    var hasDatabaseFilter: Bool {
        DatabaseTreeVisibility.isFiltering(
            selected: SharedSidebarState.forConnection(connection.id).databaseFilterSelected,
            databases: DatabaseTreeMetadataService.shared.databases(for: connection.id),
            showsSystem: AppSettingsManager.shared.general.showSystemContainers
        )
    }

    // Not gated on layout: search, Open Quickly and the pickers follow the filter even where the sidebar shows one schema.
    var canFilterSchemas: Bool {
        DatabaseTreeMetadataService.listsTablesPerSchema(PluginManager.shared.databaseGroupingStrategy(for: connection.type))
    }

    var hasSchemaFilter: Bool {
        SidebarSchemaFilter().keptSchemas(connectionId: connection.id, database: browseDatabaseName) != nil
    }

    private var sidebarLayout: SidebarLayout {
        SharedSidebarState.forConnection(connection.id).sidebarLayout
    }

    // Not the data tab's state in Structure: Add Row there used to light from the rows' editability.
    var isCurrentTabEditable: Bool {
        guard let coordinator, coordinator.tabManager.selectedTab != nil else { return false }
        switch selectionOwner {
        case .schemaGrid: return canAddSchemaRow || canRemoveSchemaRows
        case .dataGrid: return coordinator.canEditActiveResult
        case .none: return false
        }
    }

    // A view can take updates while the server refuses inserts or deletes through it.
    func currentTabAllows(_ operation: PluginViewWriteOperations) -> Bool {
        guard let coordinator, coordinator.tabManager.selectedTab != nil else { return false }
        switch selectionOwner {
        case .schemaGrid: return isCurrentTabEditable
        case .dataGrid: return coordinator.canEditActiveResult(operation)
        case .none: return false
        }
    }

    // Add and Duplicate Row gate on this; a structure grid adds only where its section allows it.
    var isCurrentTabSchemaResolved: Bool {
        guard let coordinator, let tabId = coordinator.tabManager.selectedTabId else { return false }
        if selectionOwner == .schemaGrid { return canAddSchemaRow }
        return coordinator.tabSessionRegistry.tableRows(for: tabId).hasAuthoritativeSchema
    }

    var canRestorePreviousValues: Bool {
        coordinator?.canRewindSelectedTab ?? false
    }


    // Chart mode has no result grid, and Structure's grid has its own commands.
    var canUseTableResultCommands: Bool {
        guard coordinator?.toolbarState.isTableTab == true,
              let viewMode = coordinator?.tabManager.selectedTab?.display.resultsViewMode
        else {
            return false
        }
        return viewMode.showsRowFilters
    }

    // A query result's grid finds as a table's does; only a mounted grid has a bar to show.
    var canUseGridFindCommands: Bool {
        guard let coordinator, let tab = coordinator.tabManager.selectedTab,
              tab.tabType == .table || tab.tabType == .query,
              tab.display.resultsViewMode.showsFindBar else { return false }
        return coordinator.hasMountedDataGrid
    }

    var hasActiveGridFind: Bool {
        canUseGridFindCommands && coordinator?.findCoordinator.hasActiveFind == true
    }

    var canJumpToColumn: Bool {
        guard dataGridOwnsSelection,
              let coordinator,
              coordinator.hasMountedDataGrid,
              let tab = coordinator.tabManager.selectedTab,
              tab.display.resultsViewMode == .data else { return false }
        let resultColumns = coordinator.tabSessionRegistry.existingTableRows(for: tab.id)?.columns ?? []
        return !coordinator.columnsForVisibilityPicker(for: tab, resultColumns: resultColumns).isEmpty
    }

    // Mirrors pasteRows(): an item enabled over a handler that bails at its first guard swallows Command+V silently.
    var canPasteRows: Bool {
        guard !safeModeLevel.blocksAllWrites, let tab = coordinator?.tabManager.selectedTab else {
            return false
        }
        switch selectionOwner {
        case .schemaGrid:
            return canPasteSchemaRows
        case .dataGrid:
            return tab.tabType == .table && currentTabAllows(.insert) && isCurrentTabSchemaResolved
                && ClipboardService.shared.hasText
        case .none:
            return false
        }
    }

    // Save As gates on this, not isConnected, which left it lit over a handler that did nothing.
    var isQueryTab: Bool {
        coordinator?.tabManager.selectedTab?.tabType == .query
    }

    var shownCode: ShownCode? {
        guard let coordinator else { return nil }
        return ShownCodeRegistry.shared.code(forTab: coordinator.tabManager.selectedTabId)
    }

    var hasShownCode: Bool {
        shownCode != nil
    }

    func openShownCodeInNewQueryTab() {
        guard let coordinator, let code = shownCode else { return }
        WindowManager.shared.openTab(payload: EditorTabPayload(
            connectionId: coordinator.connectionId,
            tabType: .query,
            databaseName: code.database ?? coordinator.browseDatabaseName,
            schemaName: code.schema,
            initialQuery: code.queryText ?? code.text,
            skipAutoExecute: true,
            tabTitle: code.queryTabTitle
        ))
    }

    var hasResultRows: Bool {
        guard let coordinator, let tab = coordinator.tabManager.selectedTab else { return false }
        return !coordinator.tabSessionRegistry.tableRows(for: tab.id).rows.isEmpty
    }

    // Export Results on a Table Health tab exports its findings, which are not a result set.
    var hasTableHealthFindings: Bool {
        guard let coordinator, let tab = coordinator.tabManager.selectedTab, tab.tabType == .tableHealth else { return false }
        return coordinator.tableHealthModels[tab.id]?.hasExportableRows == true
    }

    var hasRowSelection: Bool {
        selectionOwner != .none && coordinator?.activeGridModel?.selection.isEmpty == false
    }

    // Structure grid indices are not result rows; copy with headers or as JSON would read the wrong rows.
    var hasDataGridRowSelection: Bool {
        !selectedDataRowIDs.isEmpty
    }

    var hasTableSelection: Bool {
        !selectedTables.wrappedValue.isEmpty
    }

    var canBuildJoinQuery: Bool {
        isConnected && coordinator?.canBuildJoinQuery == true
    }

    func buildJoinQuery() {
        guard coordinator?.admitsSheetCommand() == true else { return }
        coordinator?.openJoinBuilder(seededWith: selectedTables.wrappedValue)
    }

    // Not hasTableSelection, which let the menu bar stage a TRUNCATE on a view.
    var canTruncateSelectedTables: Bool {
        TableOperationEligibility.canTruncate(
            selectedTables.wrappedValue, context: tableOperationEligibility
        )
    }

    // Same check as the sidebar's Delete item, which the menu bar used to skip on engines with no statement for it.
    var canDropSelectedTables: Bool {
        guard !selectsSchemaDefinition else { return false }
        return TableOperationEligibility.canDrop(selectedTables.wrappedValue, context: tableOperationEligibility)
    }

    private var selectsSchemaDefinition: Bool {
        selectionOwner == .schemaGrid && coordinator?.activeStructureEditor?.focusedSection != nil
    }

    private var tableOperationEligibility: TableOperationEligibility.Context {
        guard let coordinator,
              let driver = DatabaseManager.shared.driver(for: coordinator.connectionId)
        else { return .unavailable }
        return driver.tableOperationEligibility(
            for: selectedTables.wrappedValue,
            isReadOnly: coordinator.safeModeLevel.blocksAllWrites
        )
    }

    // Use over TableInfo, which names no database, so commands reach the selection while the browser points elsewhere.
    var selectedObjectRef: DatabaseTreeTableRef? {
        let selection = selectedTables.wrappedValue
        guard selection.count == 1 else { return nil }
        return selection.first
    }

    var selectedObject: TableInfo? {
        selectedObjectRef?.table
    }

    var hasQueryText: Bool {
        coordinator?.tabManager.selectedTab?.hasQueryText ?? false
    }

    // What Review Changes can show, so Cmd+Shift+P never opens an empty review.
    var hasDataPendingChanges: Bool {
        coordinator?.toolbarState.hasDataPendingChanges ?? false
    }

    // Mirrors the toolbar Save Changes button's enabled condition.
    var hasPendingChanges: Bool {
        coordinator?.toolbarState.hasPendingChanges ?? false
    }

    var hasOpenGridEdit: Bool {
        coordinator?.isEditingActiveGrid == true
    }

    // MARK: - Unsaved Changes Check

    // Every connection in the window: closing it closes them all, and skipping a background one is silent data loss.
    internal var hasUnsavedWorkInWindow: Bool {
        coordinatorsInWindow.contains { $0.hasAnyUnsavedWork() }
    }

    // This connection only: closing its tabs leaves another connection's pending work alone.
    internal var hasUnsavedWorkInConnection: Bool {
        coordinator?.hasAnyUnsavedWork() ?? false
    }

    internal var isUsersRolesTab: Bool {
        coordinator?.tabManager.selectedTab?.tabType == .usersRoles
    }

    var undoMenuTitle: String {
        guard isUsersRolesTab, let actions = coordinator?.usersRolesActions, actions.canUndo() else {
            return String(localized: "Undo")
        }
        return actions.undoMenuTitle()
    }

    var redoMenuTitle: String {
        guard isUsersRolesTab, let actions = coordinator?.usersRolesActions, actions.canRedo() else {
            return String(localized: "Redo")
        }
        return actions.redoMenuTitle()
    }

    // MARK: - Editor Query Loading (Group A: Called Directly)

    func loadQueryIntoEditor(_ query: String) {
        coordinator?.loadQueryIntoEditor(query)
    }

    func insertQueryFromAI(_ query: String) {
        coordinator?.insertQueryFromAI(query)
    }

    func applyAISuggestion(_ afterSQL: String, replacing beforeSQL: String, source: QueryEditorAnchor?) {
        coordinator?.applyAISuggestion(afterSQL, replacing: beforeSQL, source: source)
    }

    // MARK: - Tab Operations (Group A: Called Directly)

    func newTab(initialQuery: String? = nil) {
        guard let coordinator else { return }
        coordinator.tabManager.addTab(
            initialQuery: initialQuery,
            databaseName: coordinator.newTabDatabaseName,
            claimFocus: true
        )
    }

    // The last tab leaves the connection on its empty state; closing the window would take other connections' tabs too.
    func closeTab(id: UUID) {
        Task { await closeTabAwaiting(id: id) }
    }

    func closeTab() {
        guard let coordinator else {
            Task { await closeWindowAwaiting() }
            return
        }
        if let selected = coordinator.tabManager.selectedTab {
            closeTab(id: selected.id)
            return
        }
        closeWorkspace()
    }

    // asBatchSurvivor: nil for a lone close (the window decides), true for the window a batch keeps blank, false otherwise.
    @discardableResult
    func closeWindowAwaiting(asBatchSurvivor: Bool? = nil) async -> WindowCloseOutcome {
        let seq = MainContentCoordinator.nextSwitchSeq()
        let hasUnsavedWork = commitsEditsThenHasUnsavedWorkInWindow()
        Self.logger.info("[close] closeWindowAwaiting seq=\(seq) hasUnsavedWork=\(hasUnsavedWork)")

        let work = workInWindow
        guard !work.isEmpty || hasUnsavedWorkInWindow else {
            finish(asBatchSurvivor: asBatchSurvivor)
            return .closed
        }

        guard hasUnsavedWorkInWindow else {
            guard await confirmsStoppingWork(work) else { return .cancelled }
            stop(work)
            finish(asBatchSurvivor: asBatchSurvivor)
            return .closed
        }
        // Work is stopped only once the close is certain: a cancelled or failed save keeps it running.
        let keepsTabsOpen = coordinatorsInWindow.contains { hosted in
            hosted.tabManager.tabs.contains { hosted.savability(of: $0) == .mountedOnly }
        }
        let result = await confirmSaveChanges(
            RunningWorkPrompt.saveMessage(
                Self.unsavedWorkMessage(keepsTabsOpen: keepsTabsOpen),
                action: .close,
                alsoStopping: work
            ),
            closeAnchorWindow
        )

        switch result {
        case .save:
            guard await saveAndClose(asBatchSurvivor: asBatchSurvivor) else { return .cancelled }
            stop(work)
            return .closed
        case .dontSave:
            stop(work)
            discardAndClose(asBatchSurvivor: asBatchSurvivor)
            return .closed
        case .cancel:
            return .cancelled
        }
    }

    var closeAnchorWindow: NSWindow? {
        coordinator?.contentWindow ?? window ?? NSApp.keyWindow
    }

    // Called before the close dispatch: two of its three branches tear the window down with no later chance to capture.
    private func captureClosingTabsForRecovery() {
        guard let coordinator else { return }
        for tab in coordinator.tabsForRecoveryCapture() {
            RecentlyClosedTabStore.shared.push(tab: tab, connection: connection)
        }
    }

    private func finish(asBatchSurvivor: Bool?) {
        let t0 = Date()
        guard let window = coordinator?.contentWindow ?? NSApp.keyWindow else { return }
        captureClosingTabsForRecovery()

        if let asBatchSurvivor {
            Self.logger.info("[close] finish batch survivor=\(asBatchSurvivor)")
            if asBatchSurvivor {
                clearTabsInPlace()
            } else {
                window.close()
            }
            return
        }

        Self.logger.info("[close] finish tabManagerTabs=\(self.coordinator?.tabManager.tabs.count ?? 0)")

        if coordinator?.tabManager.tabs.isEmpty == true {
            window.close()
        } else {
            clearTabsInPlace()
        }
        Self.logger.info("[close] finish done ms=\(Int(Date().timeIntervalSince(t0) * 1_000))")
    }

    // Empties instead of closing, so the last tab lands on the no-tabs state with its connection still live.
    private func clearTabsInPlace() {
        guard let coordinator else { return }
        for tab in coordinator.tabManager.tabs {
            coordinator.tabSessionRegistry.removeTableRows(for: tab.id)
        }
        coordinator.tabManager.tabs.removeAll()
        coordinator.tabManager.selectedTabId = nil
        coordinator.toolbarState.isTableTab = false
    }

    // The prompt asked about every connection in the window, so Save reaches every tab of each; one it cannot save keeps the window.
    private func saveAndClose(asBatchSurvivor: Bool?) async -> Bool {
        let host = window?.contentViewController as? MainSplitViewController
        let shown = host?.workspaces.selectedConnectionId
        for hosted in coordinatorsInWindow where hosted === coordinator || hosted.hasAnyUnsavedWork() {
            // A save can raise a sheet, which has to sit over the connection it is about.
            host?.workspaces.select(hosted.connectionId)
            guard let actions = await shownActions(of: hosted) else { return false }
            guard await actions.saveEveryTabsWork() else { return false }
        }
        if let shown { host?.workspaces.select(shown) }
        finish(asBatchSurvivor: asBatchSurvivor)
        return true
    }

    // Reaches every tab the window or batch prompt asked about; the one on screen is left to saveWork(onTab:).
    func applyStagedStructureEdits(in tabs: [QueryTab], besides onScreenId: UUID?) async -> Bool {
        guard let coordinator else { return true }
        let victims = tabs.filter { tab in
            tab.id != onScreenId && coordinator.hasStagedStructureEdits(in: tab)
        }
        for tab in victims {
            guard await applyStagedSchemaWork(of: tab, in: coordinator) else { return false }
        }
        return await applyBackgroundTypeChanges(in: tabs, besides: onScreenId)
    }


    // Discard Changes in the Review Changes alert: the window closes as Don't Save closes it.
    func discardWorkAndCloseWindow() {
        stop(workInWindow)
        discardAndClose(asBatchSurvivor: false)
    }

    private func discardAndClose(asBatchSurvivor: Bool?) {
        coordinator?.changeManager.clearChangesAndUndoHistory()
        pendingTruncates.wrappedValue.removeAll()
        pendingDeletes.wrappedValue.removeAll()
        coordinator?.unstageObjectOperations()
        trailingPaneState.inspector.editState.clearEdits()
        finish(asBatchSurvivor: asBatchSurvivor)
    }

    func copyTableNames() {
        SidebarViewModel.copyTableNames(of: selectedTables.wrappedValue)
    }

    func truncateTables() {
        guard coordinator?.admitsSheetCommand() == true else { return }
        guard canTruncateSelectedTables, let coordinator else { return }
        coordinator.sidebarViewModel?.batchToggleTruncate(
            refs: Array(selectedTables.wrappedValue),
            from: coordinator.windowSidebarState
        )
    }

    // MARK: - Filter Operations (Group A: Called Directly)

    func toggleFilterPanel() {
        guard canUseTableResultCommands, let coordinator else { return }
        coordinator.toggleFilterPanel()
    }

    var canPresentHighlightRules: Bool {
        coordinator?.canPresentHighlightRules ?? false
    }

    func showHighlightRules() {
        guard canPresentHighlightRules, let coordinator else { return }
        coordinator.presentHighlightRules()
    }

    var canToggleWrapText: Bool {
        coordinator?.canToggleWrapText ?? false
    }

    var wrapsGridText: Bool {
        coordinator?.wrapsGridText ?? false
    }

    // View > Changes lays out the diff of the Version History tab on screen.
    var showsVersionHistory: Bool {
        coordinator?.tabManager.selectedTab?.tabType == .versionHistory
    }

    // View > Include Owner and Privileges reaches every table DDL this connection shows or copies.
    var offersTableDDLAccess: Bool {
        guard let connectionId = coordinator?.connectionId,
              let plugin = DatabaseManager.shared.driver(for: connectionId)?.plugin else { return false }
        return plugin is any PluginTableAccess
    }

    func toggleWrapText() {
        guard canToggleWrapText, let coordinator else { return }
        coordinator.toggleWrapText()
    }

    func showFindBar(replace: Bool = false) {
        guard canUseGridFindCommands else { return }
        coordinator?.findCoordinator.showFind(replace: replace)
    }

    func useGridSelectionForFind() {
        guard canUseGridFindCommands else { return }
        coordinator?.findCoordinator.useSelectionForFind()
    }

    func stepFindForward() {
        coordinator?.findCoordinator.findNext()
    }

    func stepFindBackward() {
        coordinator?.findCoordinator.findPrevious()
    }

    // MARK: - Data Operations (Group A: Called Directly)

    func restorePreviousValues() {
        guard coordinator?.admitsSheetCommand() == true else { return }
        coordinator?.rewindLastSave()
    }

    func saveChanges() {
        guard coordinator?.admitsSheetCommand() == true else { return }
        coordinator?.commitActiveGridEdit()
        if isUsersRolesTab {
            coordinator?.usersRolesActions?.reviewAndApply()
            return
        }
        if coordinator?.tabManager.selectedTab?.tabType == .createTable {
            guard let coordinator, let draft = coordinator.activeCreateTableDraft else { return }
            draft.create(coordinator: coordinator)
            return
        }
        if saveSelectedDiagram() {
            return
        }
        if saveSelectedTypeChanges() { return }
        let selectedTab = coordinator?.tabManager.selectedTab
        if let session = stagedStructureSession, let coordinator {
            Task { _ = await session.applyStagedChanges(coordinator: coordinator) }
        } else if hasDataWork || trailingPaneState.inspector.editState.hasEdits || selectedTab?.content.isDocumentDirty == true {
            let tabId = selectedTab?.id
            Task { await saveRowsThenFile(onTab: tabId) }
        } else if let selectedTab, selectedTab.tabType == .query, !selectedTab.content.hasDocument,
                  selectedTab.hasQueryText {
            saveFileAs()
        }
    }

    // Its path uses the plugin driver for statements, and writes the staged TRUNCATE and DROP too.
    func saveDataWork() {
        var truncates = pendingTruncates.wrappedValue
        var deletes = pendingDeletes.wrappedValue
        var options = tableOperationOptions.wrappedValue
        coordinator?.saveChanges(
            pendingTruncates: &truncates,
            pendingDeletes: &deletes,
            tableOperationOptions: &options
        )
        pendingTruncates.wrappedValue = truncates
        pendingDeletes.wrappedValue = deletes
        tableOperationOptions.wrappedValue = options
    }

    func saveFileAs() {
        guard let coordinator, coordinator.admitsSheetCommand() else { return }
        if !isQueryTab, let code = shownCode {
            Task { await ShownCodeExport.export(code, window: coordinator.contentWindow) }
            return
        }
        let tabId = coordinator.tabManager.selectedTab?.id
        Task { await saveFileAsAwaiting(forTab: tabId) }
    }

    // A failed write passes its own tab: by the time it falls back here another tab can be in front.
    @discardableResult
    func saveFileAsAwaiting(forTab requestedTabId: UUID? = nil) async -> Bool {
        guard let tabId = requestedTabId ?? coordinator?.tabManager.selectedTab?.id else { return false }
        coordinator?.flushEditorText(forTab: tabId)
        guard let tab = coordinator?.tabManager.tabs.first(where: { $0.id == tabId }),
              tab.tabType == .query else { return false }
        let content = tab.content.query
        let suggestedName = tab.content.sourceFileURL?.lastPathComponent ?? QueryTab.suggestedSaveName(forTitle: tab.title)
        guard let url = await chooseSaveURL(suggestedName) else { return false }
        do {
            try await SQLFileService.writeFile(content: content, to: url, encoding: .utf8)
        } catch {
            Self.logger.error("Failed to save file: \(error.publicLogShape, privacy: .public)")
            reportFileSaveFailures([Self.saveFailureMessage(for: error, fileName: url.lastPathComponent)])
            return false
        }
        coordinator?.tabManager.mutate(tabId: tabId) { mutTab in
            mutTab.content.sourceFileURL = url
            mutTab.content.teamOrigin = nil
            FileTabBaseline.recordWrite(of: content, to: url, as: .utf8, in: &mutTab.content)
            // The file names the tab from now on, as Open would name it.
            mutTab.title = QueryTab.fileDisplayTitle(for: url)
            mutTab.automaticTitle = nil
        }
        coordinator?.tabManager.markTabRenamed(tabId)
        return true
    }

    var supportsExplain: Bool {
        !connection.type.explainVariants.isEmpty
    }

    var supportsFormatting: Bool {
        QueryFormatterFactory.supportsFormatting(connection.type)
    }

    var explainVariants: [ExplainVariant] {
        connection.type.explainVariants
    }

    func explainQuery() {
        guard let coordinator, let tabId = coordinator.tabManager.selectedTab?.id else { return }
        coordinator.runExplain(onTab: tabId)
    }

    func explainQuery(variantId: String) {
        guard let coordinator, let tabId = coordinator.tabManager.selectedTab?.id,
              let variant = explainVariants.first(where: { $0.id == variantId }) else { return }
        coordinator.runExplain(onTab: tabId, variant: variant)
    }

    var aiQueryActionAvailability: AIQueryActionAvailability {
        coordinator?.aiQueryActionAvailability ?? .hidden
    }

    func runAIQueryAction(_ action: AIQueryAction) {
        coordinator?.runAIQueryAction(action, target: .selectionOrStatementAtCursor)
    }

    func showRowAsJSON() {
        coordinator?.showRowAsJSON()
    }

    func followForeignKey(value: String, reference: JSONForeignKeyRef) {
        coordinator?.navigateToFKReference(value: value, reference: reference, intent: .follow)
    }

    func retryTableInfo() {
        guard let coordinator, let tab = coordinator.tabManager.selectedTab else { return }
        Task { await coordinator.loadTableMetadata(for: tab) }
    }

    func retryInspectorValues(_ failure: InspectorValueReadFailure) {
        guard let coordinator else { return }
        Task { await coordinator.loadInspectorRowValues(tabId: failure.tabId, rowID: failure.rowID) }
    }

    func exportTables() {
        guard coordinator?.admitsSheetCommand() == true else { return }
        coordinator?.openExportDialogForSelection()
    }

    func exportQueryResults() {
        exportQueryResults(selectedRowIDs: nil, preferSelected: false)
    }

    func exportQueryResults(selectedRowIDs: [RowID]?, preferSelected: Bool) {
        guard let coordinator, coordinator.admitsSheetCommand() else { return }
        if let tab = coordinator.tabManager.selectedTab, tab.tabType == .tableHealth {
            coordinator.openTableHealthExport(forTab: tab.id)
            return
        }
        coordinator.openExportQueryResultsDialog(
            selectedRowIDs: selectedRowIDs,
            preferSelected: preferSelected
        )
    }

    func shareQuery() {
        coordinator?.shareEditorQuery()
    }

    func shareQueryResult() {
        coordinator?.shareActiveResult()
    }

    func importData() {
        guard coordinator?.admitsSheetCommand() == true else { return }
        coordinator?.openImportPanel()
    }

    func importTables(formatId: String) {
        guard coordinator?.admitsSheetCommand() == true else { return }
        coordinator?.openImportDialog(formatId: formatId)
    }

    var availableImportFormats: [ImportFormatOption] {
        PluginManager.shared.importFormatOptions(for: currentDatabaseType)
    }

    func backupDatabase() {
        guard coordinator?.admitsSheetCommand() == true else { return }
        coordinator?.activeSheet = .backupDatabase(databases: [])
    }

    // Per connection: a remote libSQL (Turso) URL cannot go to sqlite3, and its backup wrote a 52-byte file.
    var supportsBackup: Bool {
        NativeDumpRegistry.supports(
            connection,
            localFilePath: NativeDumpService.localFilePath(for: connection)
        )
    }

    var supportsRestore: Bool { supportsBackup }

    func restoreDatabase() {
        guard coordinator?.admitsSheetCommand() == true else { return }
        Task { @MainActor [weak self] in
            await self?.presentRestoreSourcePicker()
        }
    }

    private func presentRestoreSourcePicker() async {
        guard coordinator?.admitsSheetCommand() == true else { return }
        guard let url = await RestoreSourcePanel.choose(for: connection.type, window: NSApp.keyWindow) else { return }
        coordinator?.activeSheet = .restoreDatabase(fileURL: url)
    }

    func saveAsFavorite() {
        guard coordinator?.admitsSheetCommand() == true else { return }
        coordinator?.saveCurrentQueryAsFavorite()
    }

    var canSaveAsFavorite: Bool {
        guard let tab = coordinator?.tabManager.selectedTab else { return false }
        return tab.tabType == .query && tab.hasQueryText
    }

    func previewSQL() {
        guard coordinator?.admitsSheetCommand() == true else { return }
        coordinator?.handlePreviewSQL(
            pendingTruncates: pendingTruncates.wrappedValue,
            pendingDeletes: pendingDeletes.wrappedValue,
            tableOperationOptions: tableOperationOptions.wrappedValue
        )
    }

    func runQuery() {
        guard let coordinator else { return }
        if let draft = coordinator.activeCreateTableDraft {
            draft.create(coordinator: coordinator)
            return
        }
        guard let tabId = coordinator.tabManager.selectedTab?.id else { return }
        coordinator.runQuery(onTab: tabId, viewport: .keepPlace)
    }

    var canCreateDraftTable: Bool {
        coordinator?.activeCreateTableDraft?.isReadyToCreate ?? false
    }

    func runQueryWithoutLimit() {
        guard let coordinator, let tabId = coordinator.tabManager.selectedTab?.id else { return }
        coordinator.runQuery(onTab: tabId, viewport: .keepPlace, bypassRowLimit: true)
    }

    func runAllStatements() {
        guard let coordinator, let tabId = coordinator.tabManager.selectedTab?.id else { return }
        coordinator.runAllStatements(onTab: tabId)
    }

    func cancelCurrentQuery() {
        coordinator?.cancelCurrentQuery()
    }

    func formatQuery() {
        EditorEventRouter.shared.performFormatSQLForKeyWindow()
    }

    func clearQuery() {
        coordinator?.clearSelectedQuery()
    }

    var canClearQuery: Bool {
        guard let tab = coordinator?.tabManager.selectedTab, tab.tabType == .query else { return false }
        return !tab.content.query.isEmpty
    }

    func clearResults() {
        coordinator?.clearActiveQueryResults()
    }

    var canClearResults: Bool {
        coordinator?.canClearActiveQueryResults ?? false
    }

    func removeInvisibleCharacters() {
        EditorEventRouter.shared.performRemoveInvisibleCharactersForKeyWindow()
    }

    func toggleFold() {
        EditorEventRouter.shared.performToggleFoldForKeyWindow()
    }

    func foldAll() {
        EditorEventRouter.shared.performFoldAllForKeyWindow()
    }

    func unfoldAll() {
        EditorEventRouter.shared.performUnfoldAllForKeyWindow()
    }

    func goToPreviousStatement() {
        EditorEventRouter.shared.moveCursorToStatementForKeyWindow(.previous)
    }

    func goToNextStatement() {
        EditorEventRouter.shared.moveCursorToStatementForKeyWindow(.next)
    }

    // Through the gutter's callback, so it only reaches its own connection; the caret moves first so a held key steps through.
    func runStatementAndAdvance() {
        EditorEventRouter.shared.runStatementAtCursorAndAdvanceForKeyWindow()
    }

    // MARK: - UI Operations (Group A: Called Directly)

    func goToPreviousPage() {
        coordinator?.goToPreviousPage()
    }

    func goToNextPage() {
        coordinator?.goToNextPage()
    }

    func goToFirstPage() {
        coordinator?.goToFirstPage()
    }

    func goToLastPage() {
        coordinator?.goToLastPage()
    }

    func focusSidebarSearch() {
        coordinator?.splitViewController?.focusSidebarSearch()
    }

    func toggleResults() {
        guard let coordinator,
              let (_, tabIndex) = coordinator.tabManager.selectedTabAndIndex else { return }
        coordinator.tabManager.mutate(at: tabIndex) { $0.display.isResultsCollapsed.toggle() }
        coordinator.toolbarState.isResultsCollapsed = coordinator.tabManager.tabs[tabIndex].display.isResultsCollapsed
    }

    func previousResultTab() {
        stepResultTab(by: -1)
    }

    func nextResultTab() {
        stepResultTab(by: 1)
    }

    var canShowPreviousResult: Bool {
        coordinator?.canStepActiveResultSet(by: -1) ?? false
    }

    var canShowNextResult: Bool {
        coordinator?.canStepActiveResultSet(by: 1) ?? false
    }

    private func stepResultTab(by offset: Int) {
        guard let coordinator, coordinator.canStepActiveResultSet(by: offset),
              let (tab, _) = coordinator.tabManager.selectedTabAndIndex,
              let activeId = tab.display.activeResultSet?.id,
              let index = tab.display.resultSets.firstIndex(where: { $0.id == activeId }) else { return }
        coordinator.switchActiveResultSet(to: tab.display.resultSets[index + offset].id, in: tab.id)
    }

    var canPinResultTab: Bool {
        coordinator?.canPinActiveResultSet ?? false
    }

    var isResultTabPinned: Bool {
        coordinator?.isActiveResultSetPinned ?? false
    }

    func pinResultTab() {
        guard let coordinator,
              let activeId = coordinator.tabManager.selectedTab?.display.activeResultSet?.id else { return }
        coordinator.togglePinResultSet(id: activeId)
    }

    var canCompareResult: Bool {
        coordinator?.canCompareActiveResult ?? false
    }

    func compareResult() {
        coordinator?.compareActiveResult()
    }

    var canCloseResultTab: Bool {
        coordinator?.canCloseActiveResultSet ?? false
    }

    func closeResultTab() {
        guard let coordinator, let activeId = coordinator.tabManager.selectedTab?.display.activeResultSet?.id else { return }
        coordinator.closeResultSet(id: activeId)
    }

    // MARK: - Group B Broadcast Subscribers

    // MARK: Data Broadcasts

    func refresh() {
        guard let coordinator else { return }
        coordinator.requestRefresh(
            hasPendingTableOps: hasPendingTableOps,
            onDiscard: { [weak self] in self?.clearPendingTableOps() }
        )
    }

    func retryTableLoad() {
        guard let coordinator, !coordinator.reselectRefusedRedisDatabase() else { return }
        coordinator.reloadActiveTableData(
            hasPendingTableOps: hasPendingTableOps,
            onDiscard: { [weak self] in self?.clearPendingTableOps() }
        )
    }

    // The bar shows only over Data and JSON.
    func editTableFilter() {
        guard let coordinator, let tab = coordinator.tabManager.selectedTab else { return }
        if !tab.display.resultsViewMode.showsRowFilters {
            setResultsViewMode(.data)
        }
        coordinator.showFilterPanel()
    }

    // Nil off a table tab, which the Database menu's Auto Refresh items dim for.
    var tableAutoRefreshInterval: TableAutoRefreshInterval? {
        guard let tab = coordinator?.tabManager.selectedTab,
              tab.tabType == .table,
              tab.tableContext.tableName != nil else { return nil }
        return tab.autoRefreshInterval
    }

    var tableAutoRefreshPauseNote: String? {
        coordinator?.tabManager.selectedTab?.autoRefreshPause?.help
    }

    func setTableAutoRefreshInterval(_ interval: TableAutoRefreshInterval) {
        guard let coordinator, let tabId = coordinator.tabManager.selectedTabId else { return }
        coordinator.setAutoRefreshInterval(interval, forTab: tabId)
    }

    private var hasPendingTableOps: Bool {
        !pendingTruncates.wrappedValue.isEmpty || !pendingDeletes.wrappedValue.isEmpty || coordinator?.stagedObjectOperations.isEmpty == false
    }

    private func clearPendingTableOps() {
        pendingTruncates.wrappedValue.removeAll()
        pendingDeletes.wrappedValue.removeAll()
        coordinator?.unstageObjectOperations()
    }

    private func setupDataBroadcastObservers() {
        AppCommands.shared.refreshData
            .receive(on: RunLoop.main)
            .sink { [weak self] request in
                guard let self, request.connectionId == self.connection.id else { return }
                self.coordinator?.applyDataRefresh(request)
            }
            .store(in: &eventCancellables)

        AppCommands.shared.objectChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] change in
                guard let self, change.connectionId == self.connection.id else { return }
                self.coordinator?.applyObjectChange(change)
            }
            .store(in: &eventCancellables)

        AppCommands.shared.containerChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] change in
                guard let self, change.connectionId == self.connection.id else { return }
                self.coordinator?.applyContainerChange(change)
            }
            .store(in: &eventCancellables)

        AppCommands.shared.catalogChanged
            .receive(on: RunLoop.main)
            .sink { [weak self] change in
                guard let self, change.connectionId == self.connection.id else { return }
                self.coordinator?.applyCatalogChange(change)
            }
            .store(in: &eventCancellables)
    }

    // MARK: Database Broadcasts

    private func setupDatabaseBroadcastObservers() {
        AppEvents.shared.databaseDidConnect
            .receive(on: RunLoop.main)
            .sink { [weak self] payload in
                guard let self, payload.connectionId == self.connection.id else { return }
                self.handleDatabaseDidConnect()
            }
            .store(in: &eventCancellables)
    }

    private func handleDatabaseDidConnect() {
        coordinator?.clearLostConnectionErrors()
        Task { [weak coordinator] in
            guard let coordinator, !coordinator.isTearingDown else { return }
            // A reconnect brings a new driver; the query builder would otherwise keep the disconnected one.
            coordinator.setupPluginDriver()
            // The first connect lands here during the initial load; refreshing on top sent every catalog query twice.
            if let inFlight = coordinator.schemaLoadTask,
               SchemaLoadPolicy.inFlightLoadCoversConnect(
                   loadDriver: coordinator.schemaLoadDriver,
                   connectedDriver: DatabaseManager.shared.driver(for: coordinator.connection.id)
               ) {
                await inFlight.value
                guard !coordinator.isTearingDown else { return }
                if case .loaded = SchemaService.shared.state(for: coordinator.connection.id) {
                    coordinator.initRedisKeyTreeIfNeeded()
                    return
                }
            }
            if case .loading = SchemaService.shared.state(for: coordinator.connection.id) {
                coordinator.initRedisKeyTreeIfNeeded()
                return
            }
            await coordinator.refreshTables()
            // Re-check after await: the user may have disconnected mid-fetch.
            guard !coordinator.isTearingDown else { return }
            coordinator.initRedisKeyTreeIfNeeded()
        }
    }

    // MARK: Window Broadcasts

    private func setupWindowObservers() {
        AppEvents.shared.mainWindowWillClose
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                guard let coordinator = self?.coordinator else { return }
                guard !MainContentCoordinator.isAppTerminating else { return }
                coordinator.persistence.saveAggregated()
            }
            .store(in: &eventCancellables)
    }

    // MARK: File Open Broadcasts

    private func setupFileOpenObservers() {
        observeKeyWindowOnly(AppCommands.shared.openSQLFiles) { [weak self] urls in
            self?.handleOpenSQLFiles(urls)
        }
    }

    private func handleOpenSQLFiles(_ urls: [URL]) {
        Task {
            for url in urls {
                do {
                    try await TabRouter.shared.route(.openSQLFile(url))
                } catch {
                    if let presentation = ErrorPresentationMapper.presentation(
                        for: error,
                        title: String(localized: "Couldn't Open the File")
                    ) {
                        coordinator?.presentError(presentation, closeAnchorWindow)
                    }
                }
            }
        }
    }
}

extension MainContentCommandActions {
    // This connection's first.
    var coordinatorsInWindow: [MainContentCoordinator] {
        guard let host = window?.contentViewController as? MainSplitViewController else {
            return [coordinator].compactMap { $0 }
        }
        let hosted = host.workspaces.workspaces.compactMap { $0.sessionState?.coordinator }
        guard let coordinator else { return hosted }
        return [coordinator] + hosted.filter { $0 !== coordinator }
    }

    // A connection never shown has no actions until its pane mounts, a few run loop turns after it is selected.
    private func shownActions(of hosted: MainContentCoordinator) async -> MainContentCommandActions? {
        if hosted === coordinator { return self }
        return await Self.actions(of: hosted, waitingOn: paneWaitClock)
    }

    // A cancelled close stops waiting at once rather than polling out the rest of the deadline.
    private static func actions<C: Clock<Duration>>(
        of hosted: MainContentCoordinator,
        waitingOn clock: C
    ) async -> MainContentCommandActions? {
        let deadline = clock.now.advanced(by: .seconds(2))
        while hosted.commandActions == nil, clock.now < deadline {
            do {
                try await clock.sleep(for: .milliseconds(20))
            } catch {
                return nil
            }
        }
        return hosted.commandActions
    }

    // Copy with the grid not focused takes the selected rows in the row copy format; a focused grid answers `copy:` itself.
    func copySelectedRowsInCopyFormat() {
        guard dataGridOwnsSelection, let model = coordinator?.activeGridModel else {
            copySelectedRows()
            return
        }
        let commands = DataGridCommands(model: model)
        commands.copyRows(
            DataGridCommandScope(selection: model.selection, focus: nil, isRowHeader: true),
            as: commands.rowCopyFormat
        )
    }
}

// Same file: these read the private staged truncates and drops.
extension MainContentCommandActions {
    var hasDataWork: Bool { hasRowOrTableWork || coordinator?.stagedObjectOperations.isEmpty == false }

    var hasRowOrTableWork: Bool {
        coordinator?.changeManager.hasChanges == true
            || !pendingTruncates.wrappedValue.isEmpty
            || !pendingDeletes.wrappedValue.isEmpty
    }

    // What Save would write for the grid: cell edits, the staged TRUNCATE and DROP, and the sidebar's object changes.
    func discardDataWork() {
        var truncates = pendingTruncates.wrappedValue
        var deletes = pendingDeletes.wrappedValue
        coordinator?.handleDiscard(pendingTruncates: &truncates, pendingDeletes: &deletes)
        pendingTruncates.wrappedValue = truncates
        pendingDeletes.wrappedValue = deletes
        coordinator?.unstageObjectOperations()
    }
}
