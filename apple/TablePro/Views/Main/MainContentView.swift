//
//  MainContentView.swift
//  TablePro
//

import Combine
import os
import SwiftUI
import TableProPluginKit
import TableProUIModels

struct MainContentView: View {
    nonisolated static let lifecycleLogger = Logger(subsystem: "com.TablePro", category: "NativeTabLifecycle")

    // MARK: - Properties

    let connection: DatabaseConnection
    // nil means the default query tab.
    let payload: EditorTabPayload?

    // Shared state from parent
    @Binding var windowTitle: String
    @Binding var windowSubtitle: String
    @Binding var windowRepresentedURL: URL?
    @Binding var pendingTruncates: Set<DatabaseTreeTableRef>
    @Binding var pendingDeletes: Set<DatabaseTreeTableRef>
    @Binding var tableOperationOptions: [DatabaseTreeTableRef: TableOperationOptions]
    @ObservedObject var trailingPaneState: TrailingPaneState
    @ObservedObject var catalogSnapshot: ConnectionCatalogSnapshot

    var tables: [TableInfo] {
        catalogSnapshot.tables
    }

    // MARK: - State Objects

    @ObservedObject var tabManager: QueryTabManager
    // The selected tab's edits; each tab keeps its own, and this follows the selection.
    @ObservedObject var selectedEdits: SelectedTabEdits
    var changeManager: DataChangeManager { selectedEdits.manager }
    @ObservedObject var toolbarState: ConnectionToolbarState
    @ObservedObject var coordinator: MainContentCoordinator

    // MARK: - Local State

    @State var commandActions: MainContentCommandActions?
    @State var queryResultsSummaryCache: (tabId: UUID, version: Int, summary: String?)?
    @State var inspectorUpdateTask: Task<Void, Never>?
    @State var inspectorContextRefreshTask: Task<Void, Never>?
    @State var windowId = UUID()

    // MARK: - Environment


    // MARK: - Initialization

    init(
        connection: DatabaseConnection,
        payload: EditorTabPayload?,
        windowTitle: Binding<String>,
        windowSubtitle: Binding<String>,
        windowRepresentedURL: Binding<URL?>,
        pendingTruncates: Binding<Set<DatabaseTreeTableRef>>,
        pendingDeletes: Binding<Set<DatabaseTreeTableRef>>,
        tableOperationOptions: Binding<[DatabaseTreeTableRef: TableOperationOptions]>,
        trailingPaneState: TrailingPaneState,
        tabManager: QueryTabManager,
        toolbarState: ConnectionToolbarState,
        coordinator: MainContentCoordinator
    ) {
        self.connection = connection
        self.payload = payload
        self._windowTitle = windowTitle
        self._windowSubtitle = windowSubtitle
        self._windowRepresentedURL = windowRepresentedURL
        self._pendingTruncates = pendingTruncates
        self._pendingDeletes = pendingDeletes
        self._tableOperationOptions = tableOperationOptions
        self.trailingPaneState = trailingPaneState
        self.catalogSnapshot = coordinator.catalogSnapshot
        self.tabManager = tabManager
        self.selectedEdits = coordinator.selectedTabEdits
        self.toolbarState = toolbarState
        self.coordinator = coordinator
    }

    // MARK: - Body

    var body: some View {
        bodyContent
            .sheet(item: $coordinator.activeSheet, onDismiss: {
                let action = coordinator.afterSheetDismissal
                coordinator.afterSheetDismissal = nil
                action?()
            }, content: { sheet in
                sheetContent(for: sheet)
            })
            .confirmationDialog(
                coordinator.containerDropRequest?.title ?? "",
                isPresented: dropConfirmationBinding,
                titleVisibility: .visible,
                presenting: coordinator.containerDropRequest
            ) { request in
                Button(request.confirmButtonTitle, role: .destructive) {
                    coordinator.stageContainerDrop(request)
                    coordinator.containerDropRequest = nil
                }
                Button(String(localized: "Cancel"), role: .cancel) {
                    coordinator.containerDropRequest = nil
                }
            } message: { request in
                Text(request.message)
            }
    }

    private var dropConfirmationBinding: Binding<Bool> {
        Binding(
            get: { coordinator.containerDropRequest != nil },
            set: { newValue in
                if !newValue { coordinator.containerDropRequest = nil }
            }
        )
    }

    // MARK: - Sheet Content

    // Export and import dialogs need the database the user switched to, not the saved one.
    var connectionWithCurrentDatabase: DatabaseConnection {
        var conn = connection
        if let currentDB = DatabaseManager.shared.session(for: connection.id)?.browseDatabase {
            conn.database = currentDB
        }
        return conn
    }

    // Exporting another database's container has to name that database; the dialog scopes everything to this one.
    var exportConnection: DatabaseConnection {
        var conn = connectionWithCurrentDatabase
        if let scoped = coordinator.exportPreselection?.scopedDatabase, !scoped.isEmpty {
            conn.database = scoped
        }
        return conn
    }

    // Its own function: sheetContent(for:) switches over every sheet and is already at the function length limit.
    @ViewBuilder
    func transferSheet(launch: TableTransferLaunch, dismiss: Binding<Bool>) -> some View {
        TableTransferSheet(
            isPresented: dismiss,
            sourceConnection: transferSource(launch),
            launch: launch,
            sheetWork: coordinator.sheetWork
        )
    }

    // The object copy may have read another database than the one this window browses.
    private func transferSource(_ launch: TableTransferLaunch) -> DatabaseConnection {
        var source = connectionWithCurrentDatabase
        if let database = launch.sourceDatabase, !database.isEmpty { source.database = database }
        return source
    }

    // Copy Rows Instead closes this sheet first: one sheet at a time.
    @ViewBuilder
    func copyObjectsSheet(launch: ObjectCopyLaunchRequest) -> some View {
        CopyObjectsSheet(launch: launch, connection: connection) { transfer in
            coordinator.afterSheetDismissal = { [weak coordinator] in
                coordinator?.openTableTransferSheet(transfer)
            }
            coordinator.activeSheet = nil
        }
    }

    // Live: each edit reaches the grid behind the sheet. A rule left without a value is dropped when the sheet closes.
    @ViewBuilder
    func highlightRulesSheet(tabId: UUID) -> some View {
        if let tab = coordinator.tabManager.tabs.first(where: { $0.id == tabId }) {
            HighlightRulesSheet(
                columns: coordinator.tabSessionRegistry.existingTableRows(for: tabId)?.columns ?? [],
                rules: coordinator.highlightRules(for: tab),
                isPersisted: coordinator.highlightRuleScope(for: tab) != nil,
                onChange: { [coordinator] rules in coordinator.setHighlightRules(rules, forTab: tabId) },
                onDismiss: { [coordinator] in coordinator.discardIncompleteHighlightRules(forTab: tabId) }
            )
        }
    }

    @ViewBuilder
    private func sheetContent(for sheet: ActiveSheet) -> some View {
        let dismissBinding = Binding<Bool>(
            get: { coordinator.activeSheet != nil },
            set: {
                if !$0 {
                    coordinator.activeSheet = nil
                    coordinator.exportPreselection = nil
                    coordinator.exportFormatId = nil
                    // Cleared on every dismissal: the request's closure holds this coordinator, so a kept one leaks and offers a stale plan.
                    coordinator.tableRebuildRequest = nil
                }
            }
        )

        switch sheet {
        case .createDatabase:
            let viewModel = DatabaseSwitcherViewModel(
                connectionId: connection.id,
                currentDatabase: nil,
                databaseType: connection.type
            )
            CreateDatabaseSheet(
                databaseType: connection.type,
                viewModel: viewModel,
                onCreated: { newDatabaseName in
                    Task { await coordinator.switchContainer(to: newDatabaseName) }
                }
            )
        case .createSchema(let database):
            SchemaEditorSheet(
                model: SchemaEditorViewModel(
                    mode: .create,
                    connectionId: connection.id,
                    databaseType: connection.type,
                    database: database ?? coordinator.browseDatabaseName,
                    services: coordinator.services
                ),
                onCompleted: { newSchemaName in
                    Task { await coordinator.switchSchemaAfterCreate(in: database, to: newSchemaName) }
                }
            )
        case .editSchema(let container):
            SchemaEditorSheet(
                model: SchemaEditorViewModel(
                    mode: .edit(container.schema ?? container.name),
                    connectionId: connection.id,
                    databaseType: connection.type,
                    database: container.database ?? coordinator.browseDatabaseName,
                    services: coordinator.services
                ),
                onCompleted: { editedSchemaName in
                    Task { await coordinator.adoptSchemaEdit(container, renamedTo: editedSchemaName) }
                }
            )
        case .copyObjects(let launch):
            copyObjectsSheet(launch: launch)
        case .editObjectComment(let target):
            ObjectCommentSheet(
                target: target,
                connection: connection,
                stagedComment: coordinator.stagedComment(on: target)
            ) { draft in
                coordinator.stageComment(draft, on: target)
            }
        case .setSequenceNextValue(let target):
            SetSequenceValueSheet(target: target, connection: connection)
        case .editSequence(let target):
            EditSequenceSheet(target: target, connection: connection)
        case .documentEditor(let request):
            DocumentEditorSheet(request: request, databaseType: connection.type)
        case .createUserType(let database, let schema):
            CreateUserTypeSheet(
                connection: connection,
                database: database ?? coordinator.browseDatabaseName,
                schema: schema,
                onCreated: { definition in
                    coordinator.openCreatedUserType(definition, database: database ?? coordinator.browseDatabaseName)
                }
            )
        case .joinBuilder(let launch):
            JoinBuilderSheet(model: JoinBuilderViewModel(launch: launch, connection: connection)) { sql in
                coordinator.openJoinQuery(sql, database: launch.database)
            }
        case .generateRows(let session):
            GenerateRowsSheet(session: session)
        case .share(let request):
            ShareSheet(model: .live(request))
        case .highlightRules(let tabId):
            highlightRulesSheet(tabId: tabId)
        case .exportDialog, .exportQueryResults, .exportDataSource, .importDialog, .rowImport, .rowImportBatch,
             .transferTables, .backupDatabase, .restoreDatabase:
            transferSheetContent(for: sheet, dismiss: dismissBinding)
        case .maintenance(let operation, let tableName, let database, let schema):
            MaintenanceSheet(
                operation: operation,
                tableName: tableName,
                databaseName: database ?? coordinator.browseDatabaseName,
                databaseType: connection.type,
                preview: { options in
                    coordinator.maintenancePreview(
                        operation: operation,
                        tableName: tableName,
                        schema: schema,
                        options: options
                    )
                },
                onExecute: { options in
                    coordinator.executeMaintenance(
                        operation: operation,
                        tableName: tableName,
                        options: options,
                        database: database,
                        schema: schema
                    )
                }
            )
        case .sqlPreview:
            sqlPreviewSheet(dismiss: dismissBinding)
        case .rewind:
            if let plan = coordinator.rewindPlan {
                RewindReviewSheet(plan: plan) {
                    await coordinator.applyRewind()
                }
            }
        case .tableRebuildReview:
            if let request = coordinator.tableRebuildRequest {
                SQLReviewSheet(
                    isPresented: dismissBinding,
                    statements: request.scriptStatements,
                    databaseType: connection.type,
                    title: request.confirmationTitle,
                    subtitle: request.confirmationSubtitle(connectionName: connection.name),
                    showsStatementsVerbatim: request.showsStatementsVerbatim,
                    warning: request.warning,
                    primaryAction: request.runnableAction.map { action in
                        SQLReviewSheet.PrimaryAction(
                            title: action.title,
                            isDestructive: true,
                            perform: {
                                await action.perform()
                                coordinator.tableRebuildRequest = nil
                                coordinator.activeSheet = nil
                            }
                        )
                    },
                    onOpenInEditor: {
                        coordinator.openTableRebuildScriptInEditor(request)
                    }
                )
            }
        }
    }

    // A structure session's preview offers its Save; a grid preview only shows what Save would write.
    private func sqlPreviewSheet(dismiss: Binding<Bool>) -> SQLReviewSheet {
        SQLReviewSheet(
            isPresented: dismiss,
            statements: coordinator.toolbarState.previewStatements,
            databaseType: coordinator.toolbarState.databaseType,
            primaryAction: sqlPreviewPrimaryAction
        )
    }

    // The sheet saves what it shows: the staged structure, or else the grid's edits and the sidebar's table operations.
    private var sqlPreviewPrimaryAction: SQLReviewSheet.PrimaryAction? {
        if let session = coordinator.activeStructureSession, session.hasChanges {
            return SQLReviewSheet.PrimaryAction(
                title: String(localized: "Save Changes"),
                isDestructive: false,
                work: .immediate {
                    coordinator.activeSheet = nil
                    session.save()
                }
            )
        }
        guard let commandActions, commandActions.hasDataWork,
              coordinator.saveBlockingIssue(forTab: tabManager.selectedTabId) == nil else { return nil }
        return SQLReviewSheet.PrimaryAction(
            title: String(localized: "Save Changes"),
            isDestructive: false,
            work: .immediate {
                coordinator.afterSheetDismissal = { commandActions.saveChanges() }
                coordinator.activeSheet = nil
            }
        )
    }

    private var pendingChangeTrigger: PendingChangeTrigger {
        PendingChangeTrigger(
            hasDataChanges: changeManager.hasChanges,
            rowChangeCount: changeManager.changes.count,
            structureChangeCount: selectedStructureSession?.pendingChangeCount ?? 0,
            showsStructure: tabManager.selectedTab?.display.resultsViewMode == .structure,
            pendingTruncates: pendingTruncates,
            pendingDeletes: pendingDeletes,
            stagedObjectCount: coordinator.stagedObjectOperations.count,
            hasStructureChanges: selectedStructureSession?.hasChanges ?? false,
            diagramEditsRevision: toolbarState.diagramEditsRevision,
            selectedTabId: tabManager.selectedTabId,
            isFileDirty: tabManager.selectedTab?.content.isFileDirty ?? false,
            hasCreateTablePending: toolbarState.hasCreateTablePending,
            hasPrincipalChanges: toolbarState.hasPrincipalChanges,
            hasTypeChanges: toolbarState.hasTypeChanges
        )
    }

    // Split in two to help the Swift type checker with the long modifier chain.
    private var bodyContent: some View {
        bodyContentCore
            .background {
                WindowAccessor { window in
                    configureWindow(window)
                }
            }
            .modifier(TableInfoLoadModifier(
                inspector: trailingPaneState.inspector,
                tab: currentTab,
                table: currentTab.flatMap { coordinator.tableInfoIdentity(of: $0) }
            ) { [coordinator] tab in
                await coordinator.loadTableMetadata(for: tab)
            })
            .modifier(InspectorValueLoadModifier(
                inspector: trailingPaneState.inspector,
                model: gridSelectionOwner == .dataGrid ? coordinator.activeGridModel : nil,
                tabId: currentTab?.id,
                contentVersion: currentTab?.schemaVersion ?? 0
            ) { [coordinator] tabId, rowID in
                await coordinator.loadInspectorRowValues(tabId: tabId, rowID: rowID)
            })
            .background {
                if let editor = coordinator.activeStructureEditor {
                    StructureSelectionWatcher(
                        editor: editor,
                        onAttach: { scheduleInspectorUpdate() },
                        onChange: { rowsChanged in handleGridSelectionChange(rowsChanged: rowsChanged) }
                    )
                    .id(ObjectIdentifier(editor))
                } else if let model = coordinator.activeGridModel {
                    GridSelectionWatcher(
                        model: model,
                        onAttach: { scheduleInspectorUpdate() },
                        onChange: { rowsChanged in handleGridSelectionChange(rowsChanged: rowsChanged) }
                    )
                    .id(ObjectIdentifier(model))
                }
            }
            .background {
                if let session = selectedStructureSession {
                    StructureChangeWatcher(session: session) {
                        updateToolbarPendingState()
                        coordinator.refreshUnsavedIndicator()
                    }
                    .id(ObjectIdentifier(session))
                }
            }
            .onReceive(coordinator.gridCellsEdited) { _ in
                scheduleInspectorUpdate()
            }
            // Keyed on the connection alone: Snowflake, the only driver that answers, pays two round trips for it.
            .task(id: coordinator.toolbarState.connectionState) {
                await coordinator.loadSessionContexts()
            }
            .onChange(of: inspectorTrigger) { _ in
                scheduleInspectorUpdate()
            }
            // Only the snapshot: rebuilding the edit state would end a typed undo run.
            .onChange(of: tableMetadataForCurrentTab) { _ in
                updateInspectorContext()
            }
            .onChange(of: tableInfoFailureForCurrentTab) { _ in
                updateInspectorContext()
            }
            // An edit in the fields rendering moves nothing InspectorTrigger watches; the two renderings are never on screen together.
            .onValueChange(of: \.viewMode, in: trailingPaneState.inspector) { _, _ in
                updateInspectorContext()
            }
            // The edit state is left empty while the inspector is hidden; a reveal fills it once, now.
            .onValueChange(of: \.isOnScreen, in: trailingPaneState.inspector) { _, isOnScreen in
                guard isOnScreen else { return }
                inspectorUpdateTask?.cancel()
                updateSidebarEditState()
                updateInspectorContext()
            }
            // Debounced: a detached value window commits per keystroke, and rebuilding the JSON tree cancels the reader's fetches.
            .onReceive(coordinator.inspectorRowContentChanged) { _ in
                scheduleInspectorContextRefresh()
            }
            .onAppear {
                let start = Date()
                Self.lifecycleLogger.info(
                    "[open] MainContentView.onAppear start windowId=\(windowId, privacy: .public) connId=\(connection.id, privacy: .public) tabs=\(tabManager.tabs.count)"
                )
                coordinator.markActivated()
                setupCommandActions()
                updateToolbarPendingState()
                updateInspectorContext()
                coordinator.trailingPaneState = trailingPaneState
                trailingPaneState.assistant.editorSnapshot = { [weak coordinator = self.coordinator] in
                    coordinator?.assistantEditorSnapshot ?? .empty
                }

                Self.lifecycleLogger.info(
                    "[open] MainContentView.onAppear done windowId=\(windowId, privacy: .public) elapsedMs=\(Int(Date().timeIntervalSince(start) * 1_000))"
                )
            }
            .onChange(of: trailingPaneState.assistant.isActivated) { _ in
                updateAssistantContext()
            }
            .onChange(of: pendingChangeTrigger) { _ in
                updateToolbarPendingState()
            }
    }

    private var bodyContentCore: some View {
        mainContentView
            .task {
                let start = Date()
                Self.lifecycleLogger.info(
                    "[open] bodyContentCore.task initializeAndRestoreTabs start windowId=\(windowId, privacy: .public)"
                )
                await initializeAndRestoreTabs()
                Self.lifecycleLogger.info(
                    "[open] bodyContentCore.task initializeAndRestoreTabs done windowId=\(windowId, privacy: .public) elapsedMs=\(Int(Date().timeIntervalSince(start) * 1_000))"
                )
            }
            .onValueChange(of: tabManager.selectedTabId) { oldTabId, newTabId in
                guard !coordinator.isTearingDown else {
                    Self.lifecycleLogger.debug("[switch] selectedTabId SKIPPED (tearingDown) to=\(newTabId?.uuidString ?? "nil", privacy: .public) windowId=\(windowId, privacy: .public)")
                    return
                }
                guard oldTabId != nil || newTabId != nil else {
                    Self.lifecycleLogger.debug("[switch] selectedTabId SKIPPED (nil→nil) windowId=\(windowId, privacy: .public)")
                    return
                }
                trailingPaneState.inspector.historyInspection = nil
                let seq = MainContentCoordinator.nextSwitchSeq()
                Self.lifecycleLogger.debug(
                    "[switch] selectedTabId changed seq=\(seq) from=\(oldTabId?.uuidString ?? "nil", privacy: .public) to=\(newTabId?.uuidString ?? "nil", privacy: .public) windowId=\(windowId, privacy: .public)"
                )
                (coordinator.contentWindow?.windowController as? TabWindowController)?.refreshUserActivity()
                handleTabSelectionChange(from: oldTabId, to: newTabId)
            }
            .onChange(of: tabManager.tabStructureVersion) { _ in
                handleStructureChange()
            }
            .onValueChange(of: SidebarMarkSubject(tab: currentTab)) { old, new in
                guard old.tabId == new.tabId, !coordinator.isTearingDown else { return }
                coordinator.selectedTabDidRetarget()
            }
            .onChange(of: currentTab?.schemaVersion) { _ in
                let columns = currentTab.map { coordinator.tabSessionRegistry.tableRows(for: $0.id).columns }
                handleColumnsChange(newColumns: columns)
            }
            .task { handleConnectionStatusChange() }
            .onReceive(
                AppEvents.shared.connectionStatusChanged
                    .filter { $0.connectionId == connection.id }
            ) { _ in
                handleConnectionStatusChange()
            }

            .onValueChange(of: \.selectedTables, in: coordinator.windowSidebarState) { oldTables, newTables in
                guard !coordinator.isTearingDown else {
                    Self.lifecycleLogger.debug("[switch] windowSidebarState.selectedTables SKIPPED (tearingDown) windowId=\(windowId, privacy: .public)")
                    return
                }
                handleTableSelectionChange(from: oldTables, to: newTables)
            }
            // A background reload of the same container must not take the selection out from under the user.
            .onChange(of: tables) { _ in
                guard coordinator.windowSidebarState.acceptsObjectMarkRefresh else { return }
                coordinator.syncSidebarObjectSelection()
            }
    }

    // Any grid's selection counts, a query result's as much as a table's: the setting is "on row select", not on cursor moves.
    private func handleGridSelectionChange(rowsChanged: Bool) {
        // A row picked in the grid takes the inspector back from the History navigator's selection.
        if rowsChanged {
            trailingPaneState.inspector.historyInspection = nil
        }
        if rowsChanged,
           coordinator.activeGridModel?.selection.isEmpty == false,
           AppSettingsManager.shared.dataGrid.autoShowInspector {
            coordinator.trailingPaneProxy?.revealInspectorForSelection()
        }
        scheduleInspectorUpdate()
    }

    // MARK: - Main Content

    private var mainContentView: some View {
        VStack(spacing: 0) {
            if let warning = toolbarState.connectionWarning {
                ConnectionWarningBanner(message: warning) {
                    DatabaseManager.shared.dismissConnectionWarning(for: connection.id)
                }
                Divider()
            }
            ConnectionTransactionBar(
                connectionId: connection.id,
                transactions: DatabaseManager.shared.sessionTransactions,
                databaseManager: DatabaseManager.shared,
                safeModeLevel: toolbarState.safeModeLevel
            )
            editorContentView
        }
        .onChange(of: toolbarState.connectionWarning) { warning in
            announceConnectionWarning(warning)
        }
        .onChange(of: toolbarState.currentDatabase) { _ in
            updateWindowTitleAndFileState()
        }
    }

    @ViewBuilder
    private var editorContentView: some View {
        MainEditorContentView(
            tabManager: tabManager,
            coordinator: coordinator,
            selectedEdits: selectedEdits,
            catalogSnapshot: catalogSnapshot,
            connection: connection,
            windowId: windowId,
            connectionId: connection.id,
            onPreviousPage: {
                coordinator.goToPreviousPage()
            },
            onNextPage: {
                coordinator.goToNextPage()
            },
            onPageSizeChange: { newSize in
                coordinator.updatePageSize(newSize)
            },
            onShowAll: {
                coordinator.showAllRows()
            },
            onGoToPage: { page in
                coordinator.goToPage(page)
            },
            stagedObjects: StagedObjectNames(
                truncated: pendingTruncates.map(\.table.name),
                dropped: pendingDeletes.map(\.table.name),
                objectChanges: coordinator.stagedObjectOperations.map(\.summary)
            )
        )
    }
}

// No view of this window observes a session whose Structure view is not on screen, yet Discard and Save change it there.
// The selection moves between four grids, and the window reads only the one holding it.
private struct StructureSelectionWatcher: View {
    @ObservedObject var editor: StructureDefinitionEditor
    let onAttach: () -> Void
    let onChange: (_ rowsChanged: Bool) -> Void

    var body: some View {
        let model = editor.focusedModel ?? editor.adapter(for: .columns).model
        Color.clear
            .frame(width: 0, height: 0)
            .accessibilityHidden(true)
            .background {
                GridSelectionWatcher(model: model, onAttach: onAttach, onChange: onChange)
                    .id(ObjectIdentifier(model))
            }
            .onChange(of: editor.focusedSection) { _ in onChange(true) }
    }
}

private struct StructureChangeWatcher: View {
    @ObservedObject var session: StructureEditingSession
    let onChange: () -> Void

    var body: some View {
        Color.clear
            .frame(width: 0, height: 0)
            .accessibilityHidden(true)
            .onChange(of: StagedStructure(hasChanges: session.hasChanges, count: session.pendingChangeCount)) { _ in
                onChange()
            }
    }

    // The count too, so the commit title follows a second staged column; `hasChanges` alone flips only at the first.
    private struct StagedStructure: Equatable {
        let hasChanges: Bool
        let count: Int
    }
}

// What the sidebar mark is resolved from, for a tab that keeps its id while it shows another table.
struct SidebarMarkSubject: Equatable {
    let tabId: UUID?
    let tabType: TabType?
    let tableName: String?
    let databaseName: String?
    let schemaName: String?
    let isTemporary: Bool

    init(tab: QueryTab?) {
        tabId = tab?.id
        tabType = tab?.tabType
        tableName = tab?.tableContext.tableName
        databaseName = tab?.tableContext.databaseName
        schemaName = tab?.tableContext.schemaName
        isTemporary = tab?.tableContext.isTemporary ?? false
    }
}
