import AppKit
import SwiftUI
import TableProEditorKit
import TableProPluginKit

// Only a tab showing rows reruns: an error, a plan or a write's count is not a view of the new database's data.
@MainActor
internal enum ContainerChangeRerunPolicy {
    internal static func reruns(showing activeResult: ResultSet?) -> Bool {
        guard let activeResult else { return false }
        return activeResult.errorMessage == nil
            && !activeResult.isExplainResult
            && !activeResult.resultColumns.isEmpty
    }
}

struct MainEditorContentView: View {
    @ObservedObject private var featureAccess = FeatureAccess.shared
    @ObservedObject private var keyboard = AppSettingsManager.shared.keyboardSlice
    @ObservedObject var tabManager: QueryTabManager
    @ObservedObject var coordinator: MainContentCoordinator

    @ObservedObject var selectedEdits: SelectedTabEdits
    @ObservedObject var liveQueries: LiveQueries
    @ObservedObject var catalogSnapshot: ConnectionCatalogSnapshot
    private var changeManager: DataChangeManager { selectedEdits.manager }
    let connection: DatabaseConnection
    let windowId: UUID
    let connectionId: UUID

    let onPreviousPage: () -> Void
    let onNextPage: () -> Void
    let onPageSizeChange: (Int) -> Void
    let onShowAll: () -> Void
    let onGoToPage: (Int) -> Void
    var stagedObjects = StagedObjectNames()

    @State private var serverDashboardViewModels: [UUID: ServerDashboardViewModel] = [:]
    @State private var usersRolesViewModels: [UUID: UsersRolesViewModel] = [:]
    @State private var queryInsightsViewModels: [UUID: QueryInsightsViewModel] = [:]
    @State private var tableListingModels = TableListingModelStore()

    // Table highlight rules live here, not on the tab; unobserved, Add Rule on a table tab changed nothing on screen.
    @ObservedObject private var highlightRuleStorage = HighlightRuleStorage.shared

    // The tip is answered once the History navigator has been on screen.
    private var showsHistoryTip: Bool {
        !HistoryPanelState.forConnection(connectionId).isCapturePaused
    }

    var body: some View {
        EditorAreaHost(input: EditorAreaInput(content: editorAreaContent))
        .onAppear {
            if let tabId = selectedQueryTab?.id {
                coordinator.clearRestoredCursor(for: tabId)
            }
        }
        // The editor applies a tab's saved selection when the query tab appears; it is then spent.
        .onChange(of: selectedQueryTab?.id == nil) { isNotQuery in
            guard !isNotQuery, let tabId = selectedQueryTab?.id else { return }
            coordinator.clearRestoredCursor(for: tabId)
        }
        .task(id: selectedQueryScope) {
            guard let selectedQueryScope else { return }
            await SchemaProviderRegistry.shared.prepare(
                for: selectedQueryScope,
                connection: coordinator.connection
            )
        }
        .sheet(item: Binding(
            get: { coordinator.favoriteDialogQuery },
            set: { coordinator.favoriteDialogQuery = $0 }
        )) { item in
            FavoriteEditDialog(
                connectionId: connectionId,
                favorite: nil,
                initialQuery: item.query,
                folders: [],
                onSaved: item.onSaved
            )
        }
        .sheet(isPresented: Binding(
            get: { coordinator.showsTeamLibraryConflicts },
            set: { coordinator.showsTeamLibraryConflicts = $0 }
        )) {
            TeamLibraryFieldConflictSheet(model: TeamLibrary.shared.conflicts)
        }
        .sheet(item: Binding(
            get: { coordinator.fileConflictRequest },
            set: { coordinator.fileConflictRequest = $0 }
        )) { request in
            FileConflictDiffSheet(
                fileName: request.url.lastPathComponent,
                mineContent: request.mineContent,
                diskContent: request.diskContent,
                onKeepMine: {
                    coordinator.commandActions?.writeTabContent(
                        tabId: request.tabId,
                        content: request.mineContent,
                        to: request.url
                    )
                    coordinator.fileConflictRequest = nil
                },
                onReload: {
                    coordinator.commandActions?.reloadFileFromDisk(tabId: request.tabId, url: request.url)
                    coordinator.fileConflictRequest = nil
                },
                onCancel: {
                    coordinator.fileConflictRequest = nil
                }
            )
        }
        .onChange(of: tabManager.tabStructureVersion) { _ in
            let openTabIds = Set(tabManager.tabIds)
            coordinator.cleanupTabCaches(openTabIds: openTabIds)
            coordinator.queryPlanViewStates.retainTabs(openTabIds)
            serverDashboardViewModels = serverDashboardViewModels.filter { openTabIds.contains($0.key) }
            usersRolesViewModels = usersRolesViewModels.filter { openTabIds.contains($0.key) }
            queryInsightsViewModels = queryInsightsViewModels.filter { openTabIds.contains($0.key) }
            tableListingModels.retainTabs(openTabIds)
            SchemaProviderRegistry.shared.reclaimUnheldProviders(for: connectionId)
        }
        .onChange(of: tabManager.selectedTabId) { _ in
            updateHasQueryText()
        }
        .onAppear {
            updateHasQueryText()
        }
        .task(id: tabManager.selectedTabId) {
            coordinator.lazyLoadCurrentTabIfNeeded()
        }
    }

    private var selectedQueryTab: QueryTab? {
        guard let tab = tabManager.selectedTab, tab.tabType == .query else { return nil }
        return tab
    }

    private var selectedQueryScope: DatabaseScope? {
        selectedQueryTab.flatMap { coordinator.scope(for: $0) }
    }

    private var editorAreaContent: EditorAreaContent {
        guard let tab = tabManager.selectedTab else { return .view(AnyView(emptyStateView)) }
        if tab.tabType == .query {
            return .query(queryTabInput(tab: tab))
        }
        if tab.tabType == .table {
            return .tableTab(tableTabInput(tab: tab))
        }
        if tab.tabType == .terminal, let session = TerminalSessions.shared.session(forTab: tab.id) {
            let owner = coordinator
            let tabId = tab.id
            return .terminal(TerminalTabInput(
                session: session,
                onReopen: { owner.reopenTerminal(tabId: tabId) },
                onClose: { owner.closeTabsByUser(ids: [tabId]) }
            ))
        }
        return .view(AnyView(tabContent(for: tab)))
    }

    @ViewBuilder
    private func tabContent(for tab: QueryTab) -> some View {
        switch tab.tabType {
        case .query:
            EmptyView()
        case .table:
            tableTabContent(tab: tab)
        case .createTable:
            createTableContent(tab: tab)
        case .erDiagram:
            erDiagramContent(tab: tab)
        case .serverDashboard:
            serverDashboardContent(tab: tab)
        case .usersRoles:
            usersRolesContent(tab: tab)
        case .insights:
            queryInsightsContent(tab: tab)
        case .tableHealth:
            tableHealthContent(tab: tab)
        case .objectSource:
            objectSourceContent(tab: tab)
        case .versionHistory:
            versionHistoryContent(tab: tab)
        case .tableListing:
            tableListingContent(tab: tab)
        case .routineDebug:
            routineDebugContent(tab: tab)
        case .liveMessages:
            liveMessagesContent(tab: tab)
        case .terminal:
            terminalOpeningContent(tab: tab)
        }
    }

    // A terminal tab with no program yet. With no launch either, the module went off under the tab, which then closes.
    @ViewBuilder
    private func terminalOpeningContent(tab: QueryTab) -> some View {
        if let opening = TerminalSessions.shared.opening(forTab: tab.id) {
            let tabId = tab.id
            StatePane(.loading(PaneState.Loading(
                title: opening.title,
                cancel: PaneAction(String(localized: "Cancel"), identifier: "terminal.cancelOpening") {
                    TerminalSessions.shared.cancelLaunch(tabId: tabId)
                }
            )))
            .id(tabId)
        }
    }

    private func routineDebugContent(tab: QueryTab) -> some View {
        let owner = coordinator
        let tabId = tab.id
        return RoutineDebugTabContent(
            tabId: tabId,
            databaseType: connection.type,
            onDebugAgain: { owner.debugAgain(inTab: tabId) },
            onChooseRoutine: owner.canChooseRoutineToDebug() ? { @MainActor in owner.chooseRoutineToDebug() } : nil
        )
        .id(tabId)
    }

    private func liveMessagesContent(tab: QueryTab) -> some View {
        let owner = coordinator
        let tabId = tab.id
        let listenAgain: @MainActor @Sendable () -> Void = { owner.listenAgain(inTab: tabId) }
        return LiveMessageTabContent(tabId: tabId, onListenAgain: listenAgain)
            .id(tabId)
    }

    private func tableListingContent(tab: QueryTab) -> some View {
        let model = tableListingModels.model(forTab: tab.id) {
            TableListingViewModel(
                tabId: tab.id,
                scope: DatabaseScope(
                    connectionId: connection.id,
                    database: tab.tableContext.databaseName,
                    schema: tab.tableContext.schemaName
                ),
                loader: TableListingLoader(
                    databaseType: connection.type,
                    slot: EngineNamespaceSlot(databaseType: connection.type)
                )
            )
        }
        let canCreateTable = !coordinator.safeModeLevel.blocksAllWrites
            && CreateTableEligibility.canCreateTable(with: DatabaseManager.shared.driver(for: connection.id))
        let database = tab.tableContext.databaseName
        let schema = tab.tableContext.schemaName
        let owner = coordinator
        var newTable: (@MainActor @Sendable () -> Void)?
        if canCreateTable {
            newTable = { @MainActor @Sendable in owner.createNewTable(databaseName: database, schemaName: schema) }
        }
        return TableListingTabView(model: model, databaseType: connection.type, onNewTable: newTable)
            .id(tab.id)
    }

    @ViewBuilder
    private func versionHistoryContent(tab: QueryTab) -> some View {
        if let subject = tab.display.versionHistorySubject {
            VersionHistoryTabView(
                tabId: tab.id,
                subject: subject,
                databaseType: connection.type,
                exportFileName: Self.versionHistoryExportName(for: subject, title: tab.title)
            )
            .environment(\.shownCodeTabId, tab.id)
            .id(subject)
        } else {
            UnavailableStateView(
                String(localized: "No History"),
                systemImage: "clock.arrow.circlepath"
            )
        }
    }

    private static func versionHistoryExportName(for subject: VersionHistorySubject, title: String) -> String {
        switch subject {
        case .linkedFile(let url):
            return url.lastPathComponent
        case .savedQuery, .queryTab:
            return "query.sql"
        }
    }

    @ViewBuilder
    private func objectSourceContent(tab: QueryTab) -> some View {
        if let objectRef = tab.display.objectRef, objectRef.kind == .userType {
            userTypeContent(tab: tab, objectRef: objectRef)
        } else if let objectRef = tab.display.objectRef {
            ObjectSourceTabView(
                tabId: tab.id,
                connectionId: connection.id,
                databaseType: connection.type,
                objectRef: objectRef,
                coordinator: coordinator
            )
            .environment(\.shownCodeTabId, tab.id)
            .id(objectRef)
        } else {
            UnavailableStateView(
                String(localized: "No Object"),
                systemImage: "questionmark.square.dashed"
            )
        }
    }

    private func queryInsightsContent(tab: QueryTab) -> some View {
        Group {
            if let vm = queryInsightsViewModels[tab.id] {
                QueryInsightsView(viewModel: vm, coordinator: coordinator)
                    .onReceive(AppEvents.shared.tabRefreshRequested) { requestedTabId in
                        guard requestedTabId == tab.id,
                              featureAccess.isAvailable(.queryInsights) else { return }
                        Task { await vm.reload() }
                    }
            } else {
                ProgressView(String(localized: "Loading insights…"))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .onAppear {
                        guard queryInsightsViewModels[tab.id] == nil else { return }
                        queryInsightsViewModels[tab.id] = QueryInsightsViewModel(
                            connectionId: connection.id,
                            history: QueryHistoryManager.shared
                        )
                    }
            }
        }
        .id(tab.id)
    }

    private func tableHealthContent(tab: QueryTab) -> some View {
        Group {
            if let model = coordinator.tableHealthModels[tab.id] {
                TableHealthView(
                    viewModel: model,
                    databaseName: tab.tableContext.databaseName,
                    databaseType: connection.type,
                    actions: coordinator.tableHealthActions(for: model)
                )
            } else {
                ProgressView(String(localized: "Loading table health…"))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .onAppear { coordinator.tableHealthModel(for: tab.id) }
            }
        }
        .id(tab.id)
    }

    @ViewBuilder
    private func usersRolesContent(tab: QueryTab) -> some View {
        Group {
            if let vm = usersRolesViewModels[tab.id] {
                UsersRolesTabView(viewModel: vm, coordinator: coordinator, tabID: tab.id)
            } else {
                ProgressView(String(localized: "Loading users and roles…"))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .onAppear {
                        guard usersRolesViewModels[tab.id] == nil else { return }
                        let vm = UsersRolesViewModel(
                            connectionId: connection.id,
                            databaseType: connection.type
                        )
                        usersRolesViewModels[tab.id] = vm
                    }
            }
        }
        .id(tab.id)
    }

    @ViewBuilder
    private func serverDashboardContent(tab: QueryTab) -> some View {
        Group {
            if let vm = serverDashboardViewModels[tab.id] {
                ServerDashboardView(viewModel: vm)
                    .onReceive(AppEvents.shared.tabRefreshRequested) { requestedTabId in
                        guard requestedTabId == tab.id else { return }
                        Task { await vm.refreshNow() }
                    }
            } else {
                ProgressView(String(localized: "Loading dashboard…"))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .onAppear {
                        guard serverDashboardViewModels[tab.id] == nil else { return }
                        let vm = ServerDashboardViewModel(
                            connectionId: connection.id,
                            databaseType: connection.type
                        )
                        serverDashboardViewModels[tab.id] = vm
                    }
            }
        }
        .id(tab.id)
    }

    @ViewBuilder
    private func erDiagramContent(tab: QueryTab) -> some View {
        Group {
            if let vm = coordinator.erDiagramModels[tab.id] {
                ERDiagramView(viewModel: vm, onBuildJoinQuery: buildJoinQuery(from: vm))
            } else {
                ProgressView(String(localized: "Loading schema…"))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .onAppear {
                        guard coordinator.erDiagramModels[tab.id] == nil else { return }
                        let vm = ERDiagramViewModel(tab: tab, connection: connection)
                        vm.coordinator = coordinator
                        vm.tabId = tab.id
                        coordinator.erDiagramModels[tab.id] = vm
                    }
            }
        }
        .id(tab.id)
    }

    private func buildJoinQuery(from diagram: ERDiagramViewModel) -> (([String]) -> Void)? {
        guard coordinator.canBuildJoinQuery else { return nil }
        let coordinator = coordinator
        return { tables in
            coordinator.openJoinBuilder(
                database: diagram.scope?.database ?? diagram.databaseName,
                schema: diagram.scope?.schema ?? diagram.schemaName,
                tables: tables
            )
        }
    }

    private func dismissDiskChangeBanner(tabId: UUID) {
        coordinator.tabManager.mutate(tabId: tabId) { FileTabBaseline.dismissDiskChange(in: &$0.content) }
    }

    // Two facts, not one: the window's toolbar outlives every tab, so unlike the old in-view button it cannot assume a query tab.
    private func updateHasQueryText() {
        coordinator.syncQueryToolbarStateForSelectedTab()
    }

    private func queryTextBinding(for tab: QueryTab) -> Binding<String> {
        let tabId = tab.id
        let fallbackQuery = tab.content.query
        return Binding(
            get: {
                tabManager.tabs.first(where: { $0.id == tabId })?.content.query ?? fallbackQuery
            },
            set: { newValue in
                // By ID: mid-switch, flushTextUpdate() fires for the old tab while selectedTabIndex already points to the new one.
                guard tabManager.setEditorText(newValue, ofTab: tabId) else { return }

                coordinator.scheduleDraftSave(editedTab: tabId)

                // Scratch tabs dirty too. Only this tab's window: a background window tab's editor stays mounted and can fire here.
                guard tabId == tabManager.selectedTabId,
                      let tab = tabManager.tabs.first(where: { $0.id == tabId }),
                      let window = coordinator.contentWindow else { return }
                let showsIndicator = coordinator.showsUnsavedIndicator(for: tab)
                Task { @MainActor in
                    guard window.isDocumentEdited != showsIndicator else { return }
                    window.isDocumentEdited = showsIndicator
                }
            }
        )
    }

    // Reads the live tab: from the render-time copy, each write in a row started from the array as first drawn.
    static func parameterBinding(for tab: QueryTab, in tabManager: QueryTabManager) -> Binding<[QueryParameter]> {
        let tabId = tab.id
        let fallbackParameters = tab.content.queryParameters
        return Binding(
            get: {
                tabManager.tabs.first(where: { $0.id == tabId })?.content.queryParameters ?? fallbackParameters
            },
            set: { newValue in
                tabManager.mutate(tabId: tabId) { $0.content.queryParameters = newValue }
            }
        )
    }

    private func parameterVisibilityBinding(for tab: QueryTab) -> Binding<Bool> {
        let tabId = tab.id
        return Binding(
            get: { tab.content.isParameterPanelVisible },
            set: { newValue in
                tabManager.mutate(tabId: tabId) { $0.content.isParameterPanelVisible = newValue }
            }
        )
    }

    @ViewBuilder
    private func tableTabContent(tab: QueryTab) -> some View {
        VStack(spacing: 0) {
            if tab.isPreview, #available(macOS 14.0, *) {
                FeatureTipInline(tip: KeepTableOpenTip())
            }
            resultsSection(tab: tab)
        }
    }

    // One notice per cause: while the connection redials, the failure the outage caused is the recovery notice's.
    private func shownExecutionError(of tab: QueryTab) -> String? {
        guard let message = tab.execution.errorMessage else { return nil }
        let recovering = DatabaseManager.shared.session(for: connection.id)?.recovery != nil
        if recovering, tab.execution.lostConnectionError == message { return nil }
        return message
    }

    // Fix with AI is for the statement's own text, and only with somewhere to send it.
    private func offersFixWithAI(_ failure: QueryFailure, in tab: QueryTab) -> Bool {
        let availability = coordinator.aiQueryActionAvailability(for: tab)
        return failure.isStatementError && availability.isVisible && availability.isEnabled
    }

    private func failureSteps(_ failure: QueryFailure, error: QueryTabError?, in tab: QueryTab) -> QueryFailureSteps {
        var steps = QueryFailureSteps(showDetails: { showFailureDetails(failure) })
        switch tab.tabType {
        case .table:
            // Structure reads the definition, not the rows, so there is no load for it to try again.
            guard tab.execution.errorOrigin == .tableLoad, tab.display.resultsViewMode != .structure else { break }
            steps.tryAgain = { coordinator.commandActions?.retryTableLoad() }
            if tab.filterState.isFiltering {
                steps.editFilter = { coordinator.commandActions?.editTableFilter() }
            }
        case .query:
            if let error, offersFixWithAI(failure, in: tab) {
                steps.fixWithAI = { fixWithAI(error, inTab: tab) }
            }
            if let anchor = error?.anchor {
                steps.showInEditor = {
                    coordinator.requestStatementJump(StatementJump(anchor: anchor, selectsStatement: true), in: tab.id)
                }
            }
        default:
            break
        }
        return steps
    }

    @ViewBuilder
    private func executionErrorBanner(tab: QueryTab, keepsPreviousResult: Bool) -> some View {
        if let error = tab.shownError {
            let failure = QueryFailure(message: error.message)
            InlineErrorBanner(
                message: failure.primary,
                title: failure.title,
                steps: failureSteps(failure, error: error, in: tab),
                keepsPreviousResult: keepsPreviousResult,
                onDismiss: error.isDismissible
                    ? {
                        tabManager.mutate(tabId: tab.id) {
                            $0.execution.errorMessage = nil
                            $0.execution.errorQuery = nil
                        }
                    }
                    : nil
            )
            if let offer = tab.execution.settingOffer {
                settingOfferNotice(offer, tabId: tab.id)
            }
        }
    }

    private func settingOfferNotice(_ offer: ConnectionSettingOffer, tabId: UUID) -> some View {
        let label = coordinator.settingLabel(for: offer)
        return NoticeBar(
            severity: .info,
            message: String(format: String(localized: "Turning on %@ for this connection lets the statement run."), label),
            actions: [
                PaneAction(
                    String(format: String(localized: "Turn On %@…"), label),
                    identifier: "query-error-turn-on-setting"
                ) {
                    coordinator.turnOnConnectionSetting(offer)
                },
            ],
            onDismiss: {
                tabManager.mutate(tabId: tabId) { $0.execution.settingOffer = nil }
            }
        )
    }

    // With nothing loaded the failure is the pane: its kind as the title, the server's first line, and its fixes.
    private func failedResultPane(_ message: String, tab: QueryTab) -> some View {
        let failure = QueryFailure(message: message)
        return StatePane(QueryResultStates.failed(failure, steps: failureSteps(failure, error: tab.latestError, in: tab)))
    }

    private func showFailureDetails(_ failure: QueryFailure) {
        AlertHelper.showError(failure.presentation, window: coordinator.contentWindow, revealsDetails: failure.details != nil)
    }

    @ViewBuilder
    private func readOnlyRefusalNotice(_ refusal: ReadOnlyRefusal, tabId: UUID) -> some View {
        NoticeBar(
            severity: .warning,
            message: ReadOnlyRefusal.message(connectionName: connection.name),
            detail: refusal.detail,
            actions: [
                PaneAction(String(localized: "Change Safe Mode…"), identifier: "read-only-change-safe-mode") {
                    coordinator.showSafeModeLevels()
                },
                PaneAction(String(localized: "Copy Statement"), identifier: "read-only-copy-statement") {
                    ClipboardService.shared.writeText(refusal.statement)
                },
            ],
            onDismiss: {
                tabManager.mutate(tabId: tabId) { $0.execution.readOnlyRefusal = nil }
            }
        )
    }

    // Read at click time: typing does not rebuild this view, so the captured tab's text can be stale.
    private func fixWithAI(_ error: QueryTabError, inTab tab: QueryTab) {
        let current = tabManager.tabs.first(where: { $0.id == tab.id }) ?? tab
        coordinator.fixErrorWithAI(query: error.query ?? current.content.query, error: error.message)
    }

    private func structureScope(for tab: QueryTab) -> DatabaseScope? {
        coordinator.scope(for: tab)
    }

    // The draft is cached here because the view is destroyed as soon as the tab is deselected.
    @ViewBuilder
    private func createTableContent(tab: QueryTab) -> some View {
        Group {
            if let draft = coordinator.createTableDrafts[tab.id] {
                CreateTableView(draft: draft, coordinator: coordinator)
            } else {
                Color.clear
                    .onAppear {
                        coordinator.createTableDrafts[tab.id] = CreateTableDraft(
                            connection: connection,
                            scope: structureScope(for: tab)
                        )
                    }
            }
        }
        .id(tab.id)
    }

    // Session cached by tab.id (a table-name key let two tabs share @State); the identity check forces a remount on retarget.
    @ViewBuilder
    private func structureContent(tab: QueryTab, tableName: String) -> some View {
        let scope = structureScope(for: tab)
        let binding = scope?.isSessionBound == true ? "#session" : ""
        let identity = "\(scope?.qualifiedDescription ?? "").\(tableName)\(binding)"
        Group {
            if let session = coordinator.structureSessions[tab.id], session.identity == identity {
                TableStructureView(
                    session: session,
                    toolbarState: coordinator.toolbarState,
                    coordinator: coordinator
                )
                .environment(\.shownCodeTabId, tab.id)
            } else {
                Color.clear
                    .onAppear {
                        coordinator.structureSessions[tab.id] = StructureEditingSession(
                            identity: identity,
                            connection: connection,
                            databaseName: scope?.database ?? "",
                            schemaName: scope?.schema,
                            isSessionBound: scope?.isSessionBound ?? false,
                            tableName: tableName,
                            objectKind: tab.tableContext.resolvedObjectKind(),
                            serverSupport: StructureServerSupport.forConnection(connection.id)
                        )
                    }
            }
        }
        .id(tab.id)
        .frame(maxHeight: .infinity)
    }

    @ViewBuilder
    private func resultsSection(tab: QueryTab) -> some View {
        let rows = resolvedTableRows(for: tab)
        let presentation = resultPresentation(for: tab, rows: rows)

        VStack(spacing: 0) {
            if presentation.resultSetChooser == .tabRow {
                ResultSetTabBar(
                    model: resultSetMenuModel(for: tab, placedIn: .tabRow),
                    actions: resultSetActions(for: tab)
                )
            }

            // Nothing until the run outlasts the reveal grace, so a quick rerun moves no rows. Gone with the run, never
            // kept for a dwell: by then the result under it is the new one.
            if presentation.showsPreviousResultWhileRunning {
                LoadingReveal(isActive: true) {
                    NoticeBar(severity: .info, message: QueryResultStates.previousResult, showsProgress: true)
                }
                .id(tab.id)
            }

            if presentation.showsErrorBanner {
                executionErrorBanner(tab: tab, keepsPreviousResult: presentation.errorKeepsPreviousResult)
            }

            if let refusal = tab.execution.readOnlyRefusal {
                readOnlyRefusalNotice(refusal, tabId: tab.id)
            }

            if let notice = tab.shownOutdatedPageNotice {
                OutdatedPageNoticeBar(
                    tableName: notice.tableName,
                    onReload: { coordinator.reloadOutdatedPage(tabId: tab.id) },
                    onDismiss: { coordinator.dismissOutdatedPageNotice(tabId: tab.id) }
                )
            }

            if presentation.showsFilterChrome {
                rowFilterChrome(tab: tab, rows: rows)
            }

            resultContent(presentation.content, tab: tab, rows: rows)
                .gridStandInBackground(isActive: presentation.content.standsInForGrid)

            if showsPendingChangesBar(tab: tab) {
                pendingChangesBar
            }

            if presentation.showsStatusBar {
                if let model = coordinator.activeGridModel {
                    // The results section is reused across tabs so the grid controller can be (G4b); key the reader to
                    // the model so a tab switch resubscribes it to the new tab's revisions instead of the old tab's.
                    StatusBarModelReader(model: model) { selectedRowCount in
                        statusBar(tab: tab, selectedRowCount: selectedRowCount)
                    }
                    .id(ObjectIdentifier(model))
                } else {
                    statusBar(tab: tab, selectedRowCount: 0)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // Above the status bar while Save has rows or sidebar operations to write; a Structure view shows its own.
    private func showsPendingChangesBar(tab: QueryTab) -> Bool {
        guard tab.tabType == .table || tab.tabType == .query,
              tab.display.resultsViewMode != .structure else { return false }
        return changeManager.hasChanges || !stagedObjects.isEmpty
    }

    private var pendingChangesBar: some View {
        let summary = changeManager.pending.summary
        return PendingChangesBar(
            summary: summary,
            message: PendingChangesDescription.message(rows: summary, objects: stagedObjects),
            isCommitting: coordinator.isSavingSelectedTab,
            onReview: { coordinator.commandActions?.previewSQL() },
            onDiscard: { coordinator.commandActions?.discardChanges() },
            explainsUnsavedEdits: true,
            onCommit: { coordinator.commandActions?.saveChanges() }
        )
    }

    @ViewBuilder
    private func resultContent(
        _ content: QueryResultContent,
        tab: QueryTab,
        rows: TableRows
    ) -> some View {
        switch content {
        case .idle:
            if tab.tabType == .query {
                StatePane(QueryResultStates.beforeFirstRun(run: idleRunAction(tabId: tab.id)))
            } else {
                Color.clear
            }
        case .executing:
            ExecutingResultPane()
        case .notLoaded:
            StatePane(QueryResultStates.notLoaded(
                tableName: tab.tableContext.tableName,
                load: PaneAction(String(localized: "Load Table"), identifier: "table-load") {
                    coordinator.loadDeclinedTable(tabId: tab.id)
                }
            ))
        case let .structure(tableName):
            structureContent(tab: tab, tableName: tableName)
        case .queryPlan:
            if let explain = tab.display.activeExplainResult {
                queryPlanResultView(for: explain, in: tab)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        case .chart:
            if let resultSet = tab.display.activeResultSet {
                ResultChartView(
                    configuration: chartConfigurationBinding(for: tab),
                    tableRows: rows,
                    primaryKeyColumns: Set(tab.tableContext.primaryKeyColumns),
                    tabId: tab.id,
                    resultSetId: resultSet.id,
                    dataRevision: coordinator.tabSessionRegistry.session(for: tab.id)?.dataRevision ?? 0,
                    isUnlocked: featureAccess.isAvailable(.resultCharts),
                    options: coordinator.chartOptionsModel(forTab: tab.id),
                    onShowData: showData
                )
            }
        case .map:
            if let resultSet = tab.display.activeResultSet {
                DataGridModelReader(model: coordinator.gridModel(forTab: tab.id)) { model in
                    ResultMapView(
                        configuration: mapConfigurationBinding(for: tab),
                        columns: tab.display.spatialColumns,
                        tableRows: rows,
                        displayIDs: model.displayedRowIDs,
                        selectedRowIDs: Set(model.selectedRowIDs),
                        tabId: tab.id,
                        resultSetId: resultSet.id,
                        dataRevision: coordinator.tabSessionRegistry.session(for: tab.id)?.dataRevision ?? 0,
                        displayRevision: coordinator.gridDisplayRevision,
                        onSelectRow: { rowID in
                            if let rowID {
                                model.selectRows([rowID])
                            } else {
                                model.clearSelection()
                            }
                        },
                        onShowData: showData
                    )
                }
                .id(tab.id)
            }
        case .json:
            DataGridModelReader(model: coordinator.gridModel(forTab: tab.id)) { model in
                ResultsJsonView(
                    tableRows: rows,
                    selectedRowRuns: model.selectedRowRuns,
                    selectionRevision: model.selectionRevision,
                    displayIDs: model.displayedRowIDs,
                    deletedRowIDs: changeManager.deletedRowIDs,
                    defaultedCells: changeManager.defaultedCells(in: rows),
                    valueFilter: tab.valueFilter,
                    dataRevision: coordinator.tabSessionRegistry.session(for: tab.id)?.dataRevision ?? 0,
                    displayRevision: coordinator.gridDisplayRevision,
                    columnLayout: tab.columnLayout,
                    onShowData: showData
                )
            }
            .id(tab.id)
        case .grid:
            dataGridView(tab: tab)
        case let .noRows(executionTime):
            StatePane(QueryResultStates.noRows(executionTime: executionTime))
        case let .statementSucceeded(rowsAffected, executionTime, statusMessage, serverOutput):
            ResultSuccessView(
                rowsAffected: rowsAffected,
                executionTime: executionTime,
                statusMessage: statusMessage,
                serverOutput: serverOutput
            )
        case let .serverOutput(output):
            ServerOutputView(output: output)
        case let .unavailable(mode):
            unavailableModeView(mode)
        case let .failed(message):
            failedResultPane(message, tab: tab)
        }
    }

    // Without a session there is nothing Run could reach, so the pane only explains itself.
    private func idleRunAction(tabId: UUID) -> PaneAction? {
        guard MainWindowToolbar.hasLiveSession(coordinator.toolbarState.connectionState) else { return nil }
        let title = AppSettingsManager.shared.keyboard.shortcutHint(String(localized: "Run"), for: .executeQuery)
        return PaneAction(title, systemImage: "play.fill", identifier: "results-run") {
            coordinator.runQuery(onTab: tabId, viewport: .keepPlace)
        }
    }

    private func unavailableModeView(_ mode: ResultsViewMode) -> some View {
        StatePane(ResultViewState.noResult(mode).paneState(showData: nil))
    }

    // Every view of a result that cannot draw it offers the grid instead.
    private func showData() {
        coordinator.commandActions?.setResultsViewMode(.data)
    }

    // The one place tab state is read for this decision, so the conditions cannot drift apart again.
    private func resultPresentation(for tab: QueryTab, rows: TableRows) -> QueryResultPresentation {
        let activeResultSet = tab.display.activeResultSet
        var inputs = QueryResultInputs()
        inputs.tabType = tab.tabType
        inputs.viewMode = tab.display.resultsViewMode
        inputs.tableName = tab.tableContext.tableName
        inputs.isExecuting = coordinator.tabExecution.isExecuting(tab.id)
        inputs.hasExecuted = tab.execution.lastExecutedAt != nil
        inputs.isExplainResult = tab.display.activeExplainResult != nil
        inputs.hasActiveResultSet = activeResultSet != nil
        inputs.resultSetCount = tab.display.resultSets.count
        inputs.activeResultHasColumns = !(activeResultSet?.resultColumns.isEmpty ?? true)
        inputs.activeResultRowsAffected = activeResultSet?.rowsAffected ?? 0
        inputs.activeResultExecutionTime = activeResultSet?.executionTime
        inputs.activeResultStatusMessage = activeResultSet?.statusMessage
        inputs.activeResultServerOutput = activeResultSet?.serverOutput ?? .none
        inputs.activeResultErrorMessage = activeResultSet?.errorMessage
        inputs.loadedColumnCount = rows.columns.count
        inputs.loadedRowCount = rows.rows.count
        inputs.executionErrorMessage = shownExecutionError(of: tab)
        inputs.executionErrorIsFromRun = tab.execution.errorOrigin != nil
        inputs.isLoadDeclined = tab.execution.isLoadDeclined
        inputs.executionRowsAffected = tab.execution.rowsAffected
        inputs.executionTime = tab.execution.executionTime
        inputs.executionStatusMessage = tab.execution.statusMessage
        inputs.isFiltering = tab.filterState.isFiltering
        inputs.isFilterPanelVisible = tab.filterState.isVisible
        return QueryResultPresentation(inputs: inputs)
    }

    // Filtering rebuilds and reruns the query, so a mode showing this panel gets filtered rows without knowing.
    @ViewBuilder
    private func rowFilterChrome(tab: QueryTab, rows: TableRows) -> some View {
        if tab.filterState.isVisible && tab.tabType == .table
            && tab.display.resultsViewMode.showsRowFilters
        {
            TableFilterBar(
                coordinator: coordinator,
                tabManager: tabManager,
                // Hidden columns leave the SELECT, not the table, so a row can still filter on one.
                columns: coordinator.columnsForVisibilityPicker(for: tab, resultColumns: rows.columns),
                primaryKeyColumn: changeManager.primaryKeyColumn,
                textColumns: coordinator.textColumnNames(for: tab),
                databaseType: connection.type,
                enumValuesByColumn: rows.filterPickerValues
            )
            Divider()
        }
    }

    // Identified by its result set so one plan's selection, zoom and scroll never carry onto the next.
    private func queryPlanResultView(for resultSet: ResultSet, in tab: QueryTab) -> some View {
        QueryPlanResultView(
            rawText: resultSet.explainRawText ?? "",
            databaseType: connection.type,
            executionTime: resultSet.executionTime,
            plan: resultSet.queryPlan,
            planContext: resultSet.explainPlanContext,
            serverOutput: resultSet.serverOutput,
            analyze: coordinator.analyzeOption(for: resultSet.explainPlanContext, onTab: tab.id),
            onAnalyze: { [weak coordinator] _ in
                guard let context = resultSet.explainPlanContext else { return }
                coordinator?.analyzePlan(context, onTab: tab.id)
            },
            onSelectStep: { [weak coordinator] in
                coordinator?.trailingPaneProxy?.revealInspectorForSelection()
            },
            tabState: coordinator.queryPlanViewStates.tabState(forTab: tab.id),
            planState: coordinator.queryPlanViewStates.planState(
                forResultSet: resultSet.id,
                inTab: tab.id,
                liveResultSetIds: Set(tab.display.resultSets.map(\.id))
            )
        )
        .id(resultSet.id)
    }

    private func dataGridView(tab: QueryTab) -> some View {
        DataTabGrid(
            coordinator: coordinator,
            model: displayedGridModel(for: tab),
            presentation: coordinator.gridPresentation(for: tab)
        )
    }

    private func displayedGridModel(for tab: QueryTab) -> DataGridModel {
        let model = coordinator.gridModel(forTab: tab.id)
        coordinator.prepareGridModelForDisplay(forTab: tab.id)
        return model
    }

    private func resolvedTableRows(for tab: QueryTab) -> TableRows {
        coordinator.tabSessionRegistry.existingTableRows(for: tab.id) ?? TableRows()
    }

    // Owned by the tab: a page turn, sort or rerun builds a new `ResultSet`, and the axes must outlive it.
    private func chartConfigurationBinding(for tab: QueryTab) -> Binding<ResultChartConfiguration> {
        Binding(
            get: { tab.chartConfiguration },
            set: { newValue in
                if let index = tabManager.selectedTabIndex {
                    tabManager.mutate(at: index) { $0.chartConfiguration = newValue }
                }
            }
        )
    }

    // Owned by the tab like the chart's: a page turn, sort or rerun builds a new `ResultSet`, and the column must outlive it.
    private func mapConfigurationBinding(for tab: QueryTab) -> Binding<ResultMapConfiguration> {
        let tabId = tab.id
        return Binding(
            get: { tab.mapConfiguration },
            set: { newValue in
                tabManager.mutate(tabId: tabId) { $0.mapConfiguration = newValue }
            }
        )
    }

    private func statusBar(tab: QueryTab, selectedRowCount: Int) -> some View {
        let snapshot = coordinator.statusBarSnapshot(for: tab)
        return ResultStatusBar(
            model: ResultStatusModel(
                snapshot: snapshot,
                viewMode: tab.display.resultsViewMode,
                selectedRowCount: selectedRowCount
            ),
            snapshot: snapshot,
            paginationCallbacks: PaginationCallbacks(
                onPrevious: onPreviousPage,
                onNext: onNextPage,
                onPageSizeChange: onPageSizeChange,
                onShowAll: onShowAll,
                onGoToPage: onGoToPage
            ),
            readoutCallbacks: ResultReadoutCallbacks(
                onCountExactly: { coordinator.paginationCoordinator.requestExactRowCount() },
                onFetchAll: { coordinator.fetchAllRows() }
            ),
            execution: ExecutionReadout(
                tabId: tab.id,
                execution: coordinator.tabExecution,
                lastTiming: coordinator.toolbarState.queryTiming(forTab: tab.id),
                onCancel: { coordinator.stopExecution(for: tab.id) }
            ),
            selectionSummary: coordinator.selectionSummary,
            isRefreshingSchema: catalogSnapshot.isRefreshing,
            resultSetMenu: resultSetMenuModel(for: tab, placedIn: .statusBar),
            resultSetActions: resultSetActions(for: tab),
            onExport: { coordinator.commandActions?.exportQueryResults() }
        )
        .historyTipAnchor(isEnabled: tab.tabType == .query && showsHistoryTip)
    }

    private func resultSetActions(for tab: QueryTab) -> ResultSetActions {
        let tabId = tab.id
        return ResultSetActions(
            activate: { coordinator.switchActiveResultSet(to: $0, in: tabId) },
            togglePin: { coordinator.togglePinResultSet(id: $0) },
            compare: { coordinator.compareResultSet(id: $0) },
            close: { coordinator.closeResultSet(id: $0) },
            closeOthers: { coordinator.closeOtherResultSets(keeping: $0) },
            closeAll: { coordinator.clearActiveQueryResults() }
        )
    }

    // Only the three deciding fields, not a full `resultPresentation`, which would pull the whole row buffer for a row-free answer.
    private func resultSetChooser(for tab: QueryTab) -> ResultSetChooserPlacement {
        var selectorInputs = QueryResultInputs()
        selectorInputs.tabType = tab.tabType
        selectorInputs.viewMode = tab.display.resultsViewMode
        selectorInputs.resultSetCount = tab.display.resultSets.count
        return QueryResultPresentation(inputs: selectorInputs).resultSetChooser
    }

    private func resultSetMenuModel(for tab: QueryTab, placedIn placement: ResultSetChooserPlacement) -> ResultSetMenuModel {
        guard resultSetChooser(for: tab) == placement else {
            return ResultSetMenuModel(entries: [], activeOrdinal: 0, total: 0)
        }
        let activeId = tab.display.activeResultSet?.id
        let entries = tab.display.resultSets.enumerated().map { index, resultSet in
            ResultSetMenuEntry(
                id: resultSet.id,
                label: resultSet.label,
                isPinned: resultSet.isPinned,
                isActive: resultSet.id == activeId,
                ordinal: index + 1,
                isComparable: coordinator.isComparable(resultSet, in: tab, activeResultSetId: activeId)
            )
        }
        return ResultSetMenuModel(
            entries: entries,
            activeOrdinal: entries.first(where: \.isActive)?.ordinal ?? entries.count,
            total: entries.count
        )
    }

    private var emptyStateView: some View {
        NoTabsOpenView(
            newQueryTab: { coordinator.commandActions?.newTab() },
            openTable: { coordinator.commandActions?.openQuickSwitcher() }
        )
    }
}

fileprivate extension MainEditorContentView {
    // Keyed by tab id, not type name, so a rename that retitles the tab keeps its queue.
    @ViewBuilder
    func userTypeContent(tab: QueryTab, objectRef: DatabaseObjectRef) -> some View {
        Group {
            if let model = coordinator.userTypeEditors[tab.id] {
                UserTypeTabView(
                    model: model,
                    databaseType: connection.type,
                    isReadOnly: coordinator.safeModeLevel.blocksAllWrites,
                    onAttributes: { coordinator.objectInspectors[tab.id]?.adopt(attributes: $0) },
                    onChangeStateChanged: { hasChanges in
                        coordinator.publishUserTypeEditorState(tabId: tab.id, hasChanges: hasChanges)
                    },
                    onLeave: { coordinator.releaseUserTypeEditorState(tabId: tab.id) },
                    onPreviewSQL: { coordinator.previewUserTypeChanges(tabId: tab.id) },
                    onSave: { coordinator.saveUserTypeChanges(tabId: tab.id) }
                )
                .environment(\.shownCodeTabId, tab.id)
            } else {
                Color.clear
                    .onAppear {
                        guard coordinator.userTypeEditors[tab.id] == nil else { return }
                        coordinator.userTypeEditors[tab.id] = coordinator.makeUserTypeEditor(for: objectRef, tabId: tab.id)
                    }
            }
        }
        .id(tab.id)
    }
}

extension MainEditorContentView {
    private func queryTabInput(tab: QueryTab) -> QueryTabInput {
        let claimFocus = coordinator.tabManager.pendingFocusTabId == tab.id
        let queryScope = coordinator.scope(for: tab)
        let isExecuting = coordinator.tabExecution.isExecuting(tab.id)
        let parameters = Self.parameterBinding(for: tab, in: tabManager)
        let isParameterPanelVisible = parameterVisibilityBinding(for: tab)
        var header: AnyView?
        if let change = tab.content.diskChange, let url = tab.content.sourceFileURL {
            header = AnyView(VStack(alignment: .leading, spacing: 0) {
                SourceFileDiskChangeBanner(
                    fileName: url.lastPathComponent,
                    change: change,
                    onReload: { coordinator.commandActions?.reloadFileFromDisk(tabId: tab.id, url: url) },
                    onSaveAs: { coordinator.commandActions?.saveFileAs() },
                    onDismiss: { dismissDiskChangeBanner(tabId: tab.id) }
                )
                Divider()
            })
        } else {
            header = coordinator.liveHeader(forTab: tab)
        }
        let liveBar = coordinator.liveFooter(forTab: tab)
        var footer = liveBar
        if isParameterPanelVisible.wrappedValue && !parameters.wrappedValue.isEmpty {
            footer = AnyView(VStack(alignment: .leading, spacing: 0) {
                Divider()
                QueryParameterPanelView(
                    parameters: parameters,
                    onRun: { coordinator.runFromParameterFields(onTab: tab.id) },
                    onDismiss: { isParameterPanelVisible.wrappedValue = false }
                )
                liveBar
            })
        }
        let tabId = tab.id
        let explains = !coordinator.connection.type.explainVariants.isEmpty
        let editor = SQLEditorInput(
            text: queryTextBinding(for: tab),
            cursorPositions: $coordinator.cursorPositions,
            schemaProvider: queryScope.map { SchemaProviderRegistry.shared.getOrCreate(for: $0) },
            databaseType: coordinator.connection.type,
            databaseScope: queryScope,
            connectionId: coordinator.connection.id,
            tabID: tab.id,
            undoHistories: coordinator.editorUndoHistories,
            sourceFileURL: tab.content.sourceFileURL,
            claimFocusOnAppear: claimFocus,
            onFocusClaimed: {
                if coordinator.tabManager.pendingFocusTabId == tab.id {
                    coordinator.tabManager.pendingFocusTabId = nil
                }
            },
            restoredCursorRange: coordinator.restoredCursorRange(for: tab.id),
            pendingStatementJump: coordinator.pendingStatementJump(for: tab.id),
            onStatementJumpHandled: { coordinator.clearPendingStatementJump(for: tab.id) },
            restoredFoldRanges: coordinator.foldRanges(for: tab.id),
            onFoldRangesChanged: { ranges in
                coordinator.recordFoldRanges(ranges, for: tab.id)
            },
            onCloseTab: {
                coordinator.commandActions?.closeTab()
            },
            onExecuteQuery: { coordinator.runQuery(onTab: tab.id, viewport: .firstRow) },
            onSelectTab: { number in coordinator.commandActions?.selectTab(number: number) },
            onSelectAdjacentTab: { offset in coordinator.commandActions?.selectTab(offsetBy: offset) },
            tabCount: { coordinator.tabManager.visibleTabs.count },
            onRunStatement: { sql, offset in coordinator.runStatement(sql, sourceOffset: offset, onTab: tab.id) },
            isExecuting: isExecuting,
            canRunQuery: {
                MainWindowToolbar.hasLiveSession(coordinator.toolbarState.connectionState)
                    && !coordinator.tabExecution.isExecuting(tabId)
            },
            onRunTarget: { target in coordinator.runQuery(onTab: tabId, viewport: .firstRow, target: target) },
            onExplainTarget: explains ? { target in coordinator.runExplain(onTab: tabId, target: target) } : nil,
            currentAIAvailability: { coordinator.aiQueryActionAvailability },
            onAIAction: { action, target in coordinator.runAIQueryAction(action, target: target) },
            onSaveAsFavorite: { text in
                guard !text.isEmpty else { return }
                coordinator.favoriteDialogQuery = FavoriteDialogQuery(query: text)
            },
            onShareQuery: { text in
                coordinator.presentShareQuery(text, title: tab.title)
            },
            liveQueries: coordinator.liveQueries,
            livePersonName: { coordinator.livePersonName($0) }
        )
        return QueryTabInput(
            pane: QueryEditorPaneInput(header: header, footer: footer, editor: editor),
            results: AnyView(resultsSection(tab: tab).frame(maxWidth: .infinity, maxHeight: .infinity)),
            isResultsCollapsed: Binding(
                get: { tab.display.isResultsCollapsed },
                set: { collapsed in
                    _ = coordinator.tabManager.mutate(tabId: tab.id) { $0.display.isResultsCollapsed = collapsed }
                }
            ),
            resultsAutosaveName: SplitViewAutosaveName.querySplit(connectionId: connectionId)
        )
    }
}

// The table tab's content as sibling leaves for `TableTabController`, built from the same helpers the query
// tab's results pane uses, so each bar, the grid and the status bar host on its own instead of in one tree (#4528).
extension MainEditorContentView {
    private func tableTabInput(tab: QueryTab) -> TableTabInput {
        let rows = resolvedTableRows(for: tab)
        let presentation = resultPresentation(for: tab, rows: rows)

        var featureTip: AnyView?
        if tab.isPreview, #available(macOS 14.0, *) {
            featureTip = AnyView(FeatureTipInline(tip: KeepTableOpenTip()))
        }

        var resultSetBar: AnyView?
        if presentation.resultSetChooser == .tabRow {
            resultSetBar = AnyView(ResultSetTabBar(
                model: resultSetMenuModel(for: tab, placedIn: .tabRow),
                actions: resultSetActions(for: tab)
            ))
        }

        var errorBanner: AnyView?
        if presentation.showsErrorBanner {
            errorBanner = AnyView(VStack(spacing: 0) {
                executionErrorBanner(tab: tab, keepsPreviousResult: presentation.errorKeepsPreviousResult)
            })
        }

        var outdatedNotice: AnyView?
        if let notice = tab.shownOutdatedPageNotice {
            outdatedNotice = AnyView(VStack(spacing: 0) {
                OutdatedPageNoticeBar(
                    tableName: notice.tableName,
                    onReload: { coordinator.reloadOutdatedPage(tabId: tab.id) },
                    onDismiss: { coordinator.dismissOutdatedPageNotice(tabId: tab.id) }
                )
            })
        }

        var filterChrome: AnyView?
        if presentation.showsFilterChrome {
            filterChrome = AnyView(rowFilterChrome(tab: tab, rows: rows))
        }

        let content = AnyView(
            resultContent(presentation.content, tab: tab, rows: rows)
                .gridStandInBackground(isActive: presentation.content.standsInForGrid)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        )

        var statusBarView: AnyView?
        if presentation.showsStatusBar {
            if let model = coordinator.activeGridModel {
                // Keyed to the model so a tab switch resubscribes the reader to the new tab's revisions, and the
                // selected-row count stays live without `MainEditorContentView.body` re-running.
                statusBarView = AnyView(StatusBarModelReader(model: model) { selectedRowCount in
                    statusBar(tab: tab, selectedRowCount: selectedRowCount)
                }
                .id(ObjectIdentifier(model)))
            } else {
                statusBarView = AnyView(statusBar(tab: tab, selectedRowCount: 0))
            }
        }

        let token = TableTabContentToken(
            tabId: tab.id,
            content: presentation.content,
            gridPresentation: presentation.content == .grid ? coordinator.gridPresentation(for: tab) : nil,
            standsInForGrid: presentation.content.standsInForGrid
        )

        return TableTabInput(
            contentToken: token,
            featureTip: featureTip,
            resultSetBar: resultSetBar,
            errorBanner: errorBanner,
            outdatedNotice: outdatedNotice,
            filterChrome: filterChrome,
            content: content,
            pendingChanges: showsPendingChangesBar(tab: tab) ? AnyView(pendingChangesBar) : nil,
            statusBar: statusBarView
        )
    }
}
