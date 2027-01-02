//
//  MainContentCoordinator.swift
//  TablePro
//
//  Coordinator managing business logic for MainContentView.
//  Separates view logic from presentation for better maintainability.
//

import Combine
import Foundation
import os
import SwiftUI
import TableProEditorKit
import TableProPluginKit
import TableProSQLGrammar
import TableProUIModels

enum DiscardAction {
    case refresh
    case sort
    case pagination
    case filter
    case resultSwitch
    case resultClose
    case clearResults
    case navigation
    case displayOrder
    case columnVisibility
    case run
    case containerChange
    case restore

    var consequence: String {
        switch self {
        case .refresh: String(localized: "Refresh reloads the rows.")
        case .sort: String(localized: "Sorting reloads the rows.")
        case .pagination: String(localized: "Another page replaces these rows.")
        case .filter: String(localized: "Filtering reloads the rows.")
        case .resultSwitch: String(localized: "Another result replaces this one.")
        case .resultClose: String(localized: "Closing this result removes its rows.")
        case .clearResults: String(localized: "Closing all results removes their rows.")
        // Back and Forward both reach this guard, so it names neither.
        case .navigation: String(localized: "Moving through this tab's history replaces what it shows.")
        case .displayOrder: String(localized: "Changing which rows show replaces them.")
        case .columnVisibility: String(localized: "Showing or hiding columns reloads the rows.")
        case .run: String(localized: "Running the query replaces this result.")
        case .containerChange: String(localized: "Moving this tab to another database or schema reloads it.")
        case .restore: String(localized: "Restoring previous values reloads the rows.")
        }
    }
}

struct DisplayFormatsCacheEntry {
    let schemaVersion: Int
    let resultSetId: UUID?
    let smartDetectionEnabled: Bool
    let overridesVersion: Int
    let formats: [ValueDisplayFormat?]

    func matches(
        schemaVersion: Int,
        resultSetId: UUID?,
        smartDetectionEnabled: Bool,
        overridesVersion: Int
    ) -> Bool {
        self.schemaVersion == schemaVersion
            && self.resultSetId == resultSetId
            && self.smartDetectionEnabled == smartDetectionEnabled
            && self.overridesVersion == overridesVersion
    }
}

// Drives one `.sheet(item:)` in MainContentView instead of several `.sheet(isPresented:)`.
enum ActiveSheet: Identifiable {
    case sqlPreview
    case exportDialog
    case importDialog(formatId: String)
    case rowImport(formatId: String)
    // The files are in `importBatch`, each imported into its own table.
    case rowImportBatch
    // Carries its rows: the tab can change behind the sheet.
    case exportQueryResults(QueryResultExportRequest)
    // Carries its rows: Table Health exports the findings it lists, not a result set.
    case exportDataSource(DataSourceExportRequest)
    // Carries the right-clicked databases, not the object browser's current one. Empty means the browse database.
    case backupDatabase(databases: Set<String>)
    case restoreDatabase(fileURL: URL)
    // Carries the object's own scope: the statement names only the table, so the browser's scope could hit a same-named one.
    case maintenance(
        operation: PluginMaintenanceOperation,
        tableName: String,
        database: String?,
        schema: String?,
        isTemporary: Bool = false
    )
    case createDatabase
    // The right-clicked database, not wherever the object browser points by the time Create is pressed.
    case createSchema(database: String?)
    case editSchema(DatabaseContainerRef)
    // Carries the object's scope so the comment lands on the right-clicked object, not a same-named one the browser points at.
    case setSequenceNextValue(DatabaseObjectTarget)
    case editSequence(DatabaseObjectTarget)
    case runRoutine(RoutineRunTarget)
    // Carries the source database, schema and objects: the object browser may point elsewhere by the time the sheet appears.
    case copyObjects(ObjectCopyLaunchRequest)
    case rewind
    case tableRebuildReview
    // Carries the collection and database so the document is saved where it was read, not where the browser points on Save.
    case documentEditor(DocumentEditorRequest)
    case createUserType(database: String?, schema: String?)
    case joinBuilder(JoinBuilderLaunchRequest)
    case generateRows(RowGenerationSession)
    case share(ShareRequest)
    // Carries the tab: the rules apply to the result it was opened over, whichever tab is selected later.
    case highlightRules(tabId: UUID)
    // Live Messages and Routine Debug ask from a task and await the answer (RoutineDebugSheet).
    case awaited(AwaitedSheet)

    var id: String {
        switch self {
        case .sqlPreview: "sqlPreview"
        case .exportDialog: "exportDialog"
        case .importDialog(let formatId): "importDialog-\(formatId)"
        case .rowImport(let formatId): "rowImport-\(formatId)"
        case .rowImportBatch: "rowImportBatch"
        case .exportQueryResults: "exportQueryResults"
        case .exportDataSource: "exportDataSource"
        case .backupDatabase: "backupDatabase"
        case .restoreDatabase(let fileURL): "restoreDatabase-\(fileURL.path)"
        case .maintenance(let operation, let tableName, let database, let schema, let isTemporary):
            "maintenance-\(operation.name)-\(database ?? "")-\(schema ?? "")-\(tableName)\(isTemporary ? "-temporary" : "")"
        case .createDatabase: "createDatabase"
        case .createSchema(let database): "createSchema-\(database ?? "")"
        case .editSchema(let container): "editSchema-\(container.id)"
        case .setSequenceNextValue(let target):
            "setSequenceNextValue-\(target.scope.database)-\(target.scope.schema ?? "")-\(target.name)"
        case .editSequence(let target):
            "editSequence-\(target.scope.database)-\(target.scope.schema ?? "")-\(target.name)"
        case .runRoutine(let target): "runRoutine-\(target.id.uuidString)"
        case .copyObjects(let launch): "copyObjects-\(launch.id)"
        case .rewind: "rewind"
        case .tableRebuildReview: "tableRebuildReview"
        case .documentEditor(let request): "documentEditor-\(request.id.uuidString)"
        case .createUserType(let database, let schema): "createUserType-\(database ?? "")-\(schema ?? "")"
        case .joinBuilder(let launch): "joinBuilder-\(launch.id.uuidString)"
        case .generateRows(let session): "generateRows-\(session.id.uuidString)"
        case .share(let request): "share-\(request.id.uuidString)"
        case .highlightRules(let tabId): "highlightRules-\(tabId.uuidString)"
        case .awaited(let sheet): "awaited-\(sheet.id.uuidString)"
        }
    }
}

@MainActor
final class MainContentCoordinator: ObservableObject {
    nonisolated static let logger = Logger(subsystem: "com.TablePro", category: "MainContentCoordinator")
    nonisolated static let lifecycleLogger = Logger(subsystem: "com.TablePro", category: "NativeTabLifecycle")

    // Correlates rapid tab-switch and tab-close log entries.
    static var switchSeq: Int = 0
    static func nextSwitchSeq() -> Int {
        switchSeq += 1
        return switchSeq
    }

    // MARK: - Dependencies

    let services: AppServices
    let connection: DatabaseConnection
    var connectionId: UUID { connection.id }
    var sqlDialect: SqlDialect { SqlDialect.from(databaseTypeId: connection.type.rawValue) }

    var lexicalGrammar: SQLLexicalGrammar {
        SQLLexicalResolver.executionGrammar(for: connection.type, connectionId: connectionId)
    }
    var lexicalReadings: SQLLexicalReadings {
        SQLLexicalResolver.readings(for: connection.type, session: SQLLexicalResolver.sessionState(for: connectionId))
    }
    var statementModel: QueryStatementModel { QueryStatementModel.forDatabaseType(connection.type) }
    // Only SQL: `:name` means something else in MongoDB, Elasticsearch (`?q=name:lamp`), Redis (`GET user:name`) and SurrealQL.
    var bindsNamedParameters: Bool { services.pluginManager.editorLanguage(for: connection.type) == .sql }
    var browseDatabaseName: String {
        services.databaseManager.browseDatabaseName(for: connection)
    }
    var newTabDatabaseName: String {
        tabManager.openingDatabase(browsing: browseDatabaseName)
    }
    var safeModeLevel: SafeModeLevel { toolbarState.safeModeLevel }
    // The floor includes the Assistant's; the Safe Mode list offers levels from it and the toolbar tooltip explains it.
    var safeModeStatus: SafeModeStatus {
        SafeModeStatus(level: safeModeLevel, floor: AgentModeSafeModeFloor.effectiveFloor(for: connection))
    }
    func setSafeModeLevel(_ level: SafeModeLevel) {
        services.databaseManager.chooseSafeModeLevel(level, for: connectionId)
        toolbarState.safeModeLevel = services.databaseManager.session(for: connectionId)?.safeModeLevel ?? level
    }
    let selectionSummary = SelectionSummaryState()
    var objectInspectors: [UUID: ObjectInspectorModel] = [:]
    // Edit Comment… opens the object first; the comment field it names takes focus when it appears.
    @Published var commentFocusRequest: CommentFocusRequest?
    let tabManager: QueryTabManager
    // This connection's catalog facts the main views read, so another connection's schema load wakes none of them.
    let catalogSnapshot: ConnectionCatalogSnapshot
    private(set) lazy var sidebarCatalog = ConnectionSidebarCatalog(connectionId: connection.id, toolbarState: toolbarState)
    // Each tab stages its edits in its own manager; this one answers while no tab is selected.
    let idleChangeManager = DataChangeManager()
    var tabEdits: [UUID: TabEdits] = [:]
    let selectedTabEdits: SelectedTabEdits
    // The driver a tab's edits are written through, kept for the managers tabs create later.
    var rowWriter: (any PluginDatabaseDriver)?
    let toolbarState: ConnectionToolbarState
    let tabSessionRegistry: TabSessionRegistry
    let queryExecutor: QueryExecutor
    internal var executionGate: any ExecutionGate = ExecutionGateProvider.shared
    let windowSidebarState: WindowSidebarState

    // MARK: - Services

    @Published internal var queryBuilder: TableQueryBuilder
    let persistence: TabPersistenceCoordinator
    private(set) var filterCoordinator: FilterCoordinator!
    private(set) var findCoordinator: FindCoordinator!
    private(set) var queryExecutionCoordinator: QueryExecutionCoordinator!
    private(set) var paginationCoordinator: PaginationCoordinator!
    private(set) var rowEditingCoordinator: RowEditingCoordinator!
    private(set) lazy var browseCursorCoordinator = BrowseCursorCoordinator(parent: self)

    // Set by MainContentView on appear.
    @Published var windowId: UUID?

    @Published var favoriteDialogQuery: FavoriteDialogQuery?
    @Published var showsTeamLibraryConflicts = false

    weak var sidebarViewModel: SidebarViewModel?

    // The Queries navigator's model while it is on screen, which its Add menu in the window chrome creates through.
    weak var queriesViewModel: FavoritesSidebarViewModel?

    // Held here, not in the navigator, which is rebuilt on every navigator switch and would lose its pages and selection.
    var historyNavigatorModelStorage: HistoryPanelViewModel?

    func historyNavigatorModel() -> HistoryPanelViewModel {
        if let historyNavigatorModelStorage { return historyNavigatorModelStorage }
        let model = HistoryPanelViewModel(connectionId: connectionId, services: services)
        historyNavigatorModelStorage = model
        return model
    }

    weak var usersRolesActions: UsersRolesActionHandler?

    // Not in the view: it dies on every tab and Data/Structure switch, and the close gate must see unseen tabs' staged work.
    @Published var structureSessions: [UUID: StructureEditingSession] = [:]
    var structureKindRechecks: [UUID: AnyCancellable] = [:]
    @Published var createTableDrafts: [UUID: CreateTableDraft] = [:]
    // Kept here for the same reasons as `structureSessions`.
    @Published var userTypeEditors: [UUID: UserTypeEditorModel] = [:]
    // Held here for the same reason: the diagram stages schema edits that Save and the close gate reach.
    @Published var erDiagramModels: [UUID: ERDiagramViewModel] = [:]
    // Held here so Refresh, File > Export and a tab close reach the model; a close cancels its report.
    @Published var tableHealthModels: [UUID: TableHealthViewModel] = [:]

    // The cached view model keeps staged work after `usersRolesActions` is nilled; without this a background tab closes silently.
    internal var tabsWithStagedPrincipals: Set<UUID> = []

    // A second close gesture on a tab whose save-then-close is still running is dropped.
    internal var tabClosesInFlight: Set<UUID> = []

    // Bumped when a published schema row changes, so the inspector re-reads it.
    @Published var inspectorRowSourceRevision: Int = 0

    // Never builds the view model: a command reveals the assistant first, and revealing is what activates it.
    var aiViewModel: AIChatViewModel? { trailingPaneState?.assistant.viewModelIfActivated }

    weak var trailingPaneState: TrailingPaneState?

    // Moves when a value filter or a display format changes, so views outside the grid re-read the order.
    @Published var gridDisplayRevision: Int = 0

    // Refreshes the inspector JSON without `gridDisplayRevision`'s full rebuild; a subject so observers don't redraw per keystroke.
    let inspectorRowContentChanged = PassthroughSubject<Void, Never>()

    // One grid model per data tab, outliving every mount of its grid.
    var dataGridEntries: [UUID: DataTabGridEntry] = [:]
    let gridCellsEdited = PassthroughSubject<Void, Never>()

    // Work the toolbar's pending flag misses, such as a Create Table draft not yet ready to create.
    let unsavedWorkChanged = PassthroughSubject<Void, Never>()

    // One-shot: set on an explicit open (Return, double-click), consumed by the grid to take focus. Never set on selection.
    var pendingGridFocusOnOpen = false

    weak var trailingPaneProxy: TrailingPaneProxy?

    weak var splitViewController: MainSplitViewController?

    // For alerts instead of NSApp.keyWindow, which may return a sheet window and leave dialogs stuck.
    weak var contentWindow: NSWindow?

    // Its own workspace's browse history: the window's answer follows the connection and mode on screen.
    var browseUndoManager: UndoManager? {
        let host = contentWindow?.contentViewController as? MainSplitViewController
        return host?.workspaces.workspace(for: connectionId)?.undoManager ?? contentWindow?.undoManager
    }

    // No SwiftUI `Scene` in the AppKit lifecycle, so a focused value can't resolve; this reaches AppKit and SwiftUI callers.
    weak var commandActions: MainContentCommandActions?

    // Owned by the window: the panel anchors on it, and each connection the window hosts would otherwise bring its own.
    var quickSwitcherPanel: QuickSwitcherPanelController? {
        splitViewController?.quickSwitcherPanel
    }

    // MARK: - Published State

    // Not published: the editor writes it on every caret move, and a publish re-rendered every view observing this
    // coordinator. Readers take it when they need it.
    var cursorPositions: [CursorPosition] = [] {
        didSet { tabManager.notePersistedStateChange() }
    }
    @Published var activeSheet: ActiveSheet? {
        didSet { releaseImportFileUnlessImporting() }
    }
    // Export and transfer started from these sheets stop with `teardown()`, never with the pane.
    private(set) lazy var sheetWork = SheetWorkScope { [weak self] in self?.windowId }
    // Commands present through this, not a flag: the toolbar view is gone when its item is in overflow or removed.
    var switcherPresenter: ToolbarSwitcherPresenter? {
        splitViewController?.switcherPresenter
    }
    @Published var sessionContexts: [PluginSessionContext] = []
    @Published var containerDropRequest: DatabaseDropRequest?
    @Published var importFile: ImportFileHandoff?
    @Published var importBatch: ImportBatchFiles.Resolution?
    @Published var exportPreselection: ExportPreselection?
    @Published var exportFormatId: String?
    // Kept after the sheet closes, so reopening Search Database after opening a result shows the results again.
    // The Search navigator observes this holder, so a scoped launch replaces the session it shows.
    let searchNavigator = SearchNavigatorModel()

    var databaseSearchSession: DatabaseSearchSession? {
        get { searchNavigator.session }
        set { searchNavigator.session = newValue }
    }
    var parkedTableLoad: ParkedTableLoad?
    var deferredRestoreLoadTabId: UUID?

    var displayFormatsCache: [UUID: DisplayFormatsCacheEntry] = [:]
    // One editor serves every query tab of the window, so each tab's undo history waits here while another is shown.
    let editorUndoHistories = EditorUndoHistories()
    lazy var liveQueries = makeLiveQueries()
    // Here rather than in the plan view: the inspector reads the selected step while the plan is on screen.
    let queryPlanViewStates = QueryPlanViewStateStore()
    // One per tab, so a chart's options outlive the view and the inspector edits the tab it shows.
    var chartOptions: [UUID: ResultChartOptionsModel] = [:]
    // Published because the inspector rebuilds its snapshot from it (load, comment refetch, rename).
    @Published var tableMetadataCache: [UUID: TableMetadataCacheEntry] = [:]
    @Published var tableMetadataFailures: [UUID: TableMetadataFailure] = [:]
    // Bumped per Table Info invalidation so an in-flight read can't mark the cache current; per window, as it can precede a tab entry.
    var tableMetadataGeneration = 0
    var displayStateClock = 0

    let schemaColumns = SchemaColumnStore()
    var columnScopeRequeryTask: Task<Void, Never>?
    var definitionReloadTask: Task<Void, Never>?

    var openTabInNewWindow: (EditorTabPayload) -> Void = {
        WindowManager.shared.openTab(payload: $0)
    }

    var connectionExists: (UUID) -> Bool = { id in
        ConnectionStorage.shared.loadConnections().contains { $0.id == id }
    }

    var hostedTabRouting = HostedTabRouting.live

    var importFormatLookup = ImportFormatLookup.live

    // Injectable: `AlertHelper.present` goes app-modal with no window, and a unit test host has none, hanging the main thread.
    var presentError: (ErrorPresentation, NSWindow?) -> Void = { presentation, window in
        AlertHelper.showError(presentation, window: window)
    }

    // MARK: - Internal State

    // Published on purpose: busy state is derived from membership here, and every claim, settle and invalidate is a write.
    @Published internal var tabExecution = TabExecutionRegistry()

    // Counts the times the filter bar was asked for, so one already on screen takes the keyboard again.
    @Published internal var filterFocusRequests = 0

    // Keyed by tab: the window hosts several tabs on one connection, and a shared handle made every start a Stop for its holder.
    internal var queryTasks = TabQueryTasks()
    internal var rowCountTasks: [UUID: (token: UUID, task: Task<Void, Never>)] = [:]

    // Tab id to the user-requested exact count that owns its counting indicator.
    internal var exactCountOwners: [UUID: UUID] = [:]
    internal var tableLoadTasks: [UUID: (token: UUID, task: Task<Void, Never>)] = [:]
    internal var phase2Works: [UUID: [Phase2Work]] = [:]
    internal var firstLoadColumnReads: [UUID: FirstLoadColumnRead] = [:]
    internal var catalogPageReloads: [UUID: (token: UUID, task: Task<Void, Never>)] = [:]

    // Not on `QueryTab`: that is the persisted shape, and staying out of its `Equatable` keeps a push from re-publishing tabs.
    internal var navigationHistories: [UUID: TabNavigationHistory] = [:]
    internal var redisDatabaseSwitchTask: Task<Void, Never>?
    // Where that switch is heading and the tab it reads for; nil once it lands.
    internal var redisDatabaseSwitchTarget: (databaseIndex: Int, tabId: UUID?)?
    // Tabs showing that the server refused their database, so opening one again asks it again.
    internal var redisRefusedTabIds: Set<UUID> = []
    var draftSaveTask: Task<Void, Never>?
    var draftSaveTabIds: Set<UUID> = []
    var draftSaveClock: any Clock<Duration> = ContinuousClock()
    var tabVersions = QueryTabVersionRecorder.live
    private var terminationObserver: NSObjectProtocol?
    internal var postConnectCancellable: AnyCancellable?
    // Owned here, not by the view: a connection switch cancels the view's `task`, and a cancelled first load never reran.
    internal var schemaLoadTask: Task<Void, Never>?
    // A reconnect installs a new driver, and a load on the old one says nothing about the new catalog.
    internal weak var schemaLoadDriver: (any DatabaseDriver)?
    // On the coordinator: a dropped session swaps the view, and restoring twice overwrote the live tabs' changes.
    internal var hasRestoredTabs = false
    // Set once restore ran or was not due. A moved tab waits for it so it merges into and saves with the saved set.
    internal var hasSettledTabRestore = false
    internal var movesAwaitingRestore: [PendingTabMove] = []
    // Counts every appearance, a switch back to this connection included.
    internal private(set) var activationCount = 0
    private var externalFileModCancellable: AnyCancellable?
    private var teamLibraryCancellable: AnyCancellable?
    // A var so a test can hand in a library of its own.
    lazy var teamLibrary = TeamLibrary.shared
    internal lazy var sourceFileDiskChangeMonitor = SourceFileDiskChangeMonitor(tabManager: tabManager)
    private var schemaSwitchCancellable: AnyCancellable?
    private var selectedTabEditsCancellable: AnyCancellable?
    var maskingRulesCancellable: AnyCancellable?
    // Sent once a saved rule has masked the rows on screen, so an open Share sheet reads them again.
    let maskingRulesApplied = PassthroughSubject<Void, Never>()
    private var browseContainerCancellable: AnyCancellable?
    private var catalogKindObservation: AnyCancellable?

    @Published var fileConflictRequest: FileConflictRequest?

    struct FileConflictRequest: Identifiable {
        let id = UUID()
        let tabId: UUID
        let url: URL
        let mineContent: String
        let diskContent: String
    }
    internal private(set) var fileWatcher: DatabaseFileWatcher?
    var schemaTokenGate = SchemaChangeTokenGate()

    // Set during handleTabChange to suppress redundant column-change reconfiguration.
    internal var isHandlingTabSwitch = false
    var isUpdatingColumnLayout = false

    // Guards re-entrant confirm dialogs (nested run loop during runModal).
    internal var isShowingConfirmAlert = false

    // Tests answer the unsaved-changes prompt and the save it can start; the app shows the alert and runs the window's Save.
    internal var answerDiscardPrompt: @MainActor (DiscardPrompt, NSWindow?) async -> DiscardDecision = { prompt, window in
        await DiscardDecision.ask(prompt, window: window)
    }
    internal var saveBeforeDiscardableAction: (@MainActor (UUID?) async -> Bool)?
    // Tests run staged object operations against a recorder; nil runs them on the server.
    internal var stagedObjectOperationPerformer: (@MainActor (StagedObjectOperation) async throws -> Void)?
    // A Save chosen inside a sheet runs once the sheet is gone: while it is attached the sheet gate refuses it.
    internal var afterSheetDismissal: (@MainActor () -> Void)?

    // Lowered by whichever run raised it, so a table load it turned away is retried whatever path asked.
    internal var isShowingSafeModePrompt = false {
        didSet { safeModePromptDidChange(wasShowing: oldValue) }
    }
    internal var safeModePromptLoweredWaiters: [CheckedContinuation<Void, Never>] = []

    var tableLoadTurnedAwayByPrompt: ParkedTableLoad?

    @Published internal var rewindPlan: RewindPlan?

    // The rebuild a column drag asked for, held while the user reviews it.
    @Published internal var tableRebuildRequest: TableRebuildReviewRequest?

    // A handoff for save-then-close callers: set right before `saveChanges`, which takes it and resumes it when that save ends.
    internal var saveCompletionContinuation: CheckedContinuation<Bool, Never>?

    // MARK: - Window Lifecycle (driven by TabWindowController NSWindowDelegate)

    // Updated by TabWindowController; read by event handlers such as the sidebar table-selection filter.
    var isKeyWindow = false

    // What the sidebar was last marked with, so becoming key re-marks only when the open tab now shows something else.
    var lastSidebarMark: Set<DatabaseTreeTableRef>?

    var refreshCoalesceTask: Task<Void, Never>?
    var refreshPendingTrailing = false
    let autoRefresh = TableAutoRefreshSchedule()

    // SwiftUI creates and discards coordinators during body re-evaluation; those never activate and need no teardown warning.
    private let _didActivate = OSAllocatedUnfairLock(initialState: false)

    // Read by deinit to log missed teardowns.
    private let _didTeardown = OSAllocatedUnfairLock(initialState: false)

    // So deinit doesn't warn if SwiftUI deallocates before the delayed teardown Task fires.
    private let _teardownScheduled = OSAllocatedUnfairLock(initialState: false)

    // Views skip persistence during window close teardown.
    var isTearingDown: Bool { _teardownScheduled.withLock { $0 } || _didTeardown.withLock { $0 } }

    // Suppresses the deinit warning: SwiftUI does not call onDisappear during app termination.
    nonisolated private static let _isAppTerminating = OSAllocatedUnfairLock(initialState: false)
    nonisolated static var isAppTerminating: Bool {
        get { _isAppTerminating.withLock { $0 } }
        set { _isAppTerminating.withLock { $0 = newValue } }
    }

    // Registry key: a recycled `ObjectIdentifier` could let a delayed cleanup Task remove another instance's entry.
    let instanceId = UUID()

    // For quit-time persistence. Keyed by `instanceId`, never `ObjectIdentifier`, which can be recycled.
    static var activeCoordinators: [UUID: MainContentCoordinator] = [:]

    func registerEagerly() {
        Self.activeCoordinators[instanceId] = self
    }

    private func registerForPersistence() {
        Self.activeCoordinators[instanceId] = self
        tabManager.onPersistedStateChange = { [weak self] in self?.scheduleDraftSave() }
    }

    private func unregisterFromPersistence() {
        Self.activeCoordinators.removeValue(forKey: instanceId)
    }

    var isActivated: Bool {
        _didActivate.withLock { $0 }
    }

    // Also for a workspace that closes while it has no session, and so no coordinator to tear down.
    // A workspace that lost its session has no coordinator and still reconnects into the tab set, so it holds the gate.
    static func endTabSessionIfUnhosted(
        for connectionId: UUID,
        closing: ConnectionWorkspace? = nil,
        hosted: [ConnectionWorkspace]? = nil
    ) {
        let workspaces = hosted ?? WindowManager.shared.workspaces(for: connectionId)
        guard !workspaces.contains(where: { $0 !== closing }), !hostsLiveSession(for: connectionId) else { return }
        TabPersistenceCoordinator.forConnection(connectionId).endSession()
    }

    // Leaves out the throwaway instances SwiftUI builds while re-evaluating a body.
    private static func hostsLiveSession(for connectionId: UUID) -> Bool {
        activeCoordinators.values.contains { coordinator in
            coordinator.connectionId == connectionId && !coordinator.isTearingDown
                && (coordinator.isActivated || coordinator.hasRestoredTabs)
        }
    }

    // Union across windows: saving one window's tabs erased torn-off ones. Deduped, since SwiftUI's throwaway coordinators repeat tabs.
    // The connection's saved tab set. A debug tab is never saved, so a window holding only debug tabs counts as empty.
    static func aggregatedTabs(for connectionId: UUID) -> [QueryTab] {
        var seen = Set<UUID>()
        return activeCoordinators.values
            .filter { $0.connectionId == connectionId }
            .flatMap { coordinator in
                coordinator.tabManager.tabs
                    .filter { !$0.tabType.isTransient }
                    .map(coordinator.enrichedForPersistence)
            }
            .filter { seen.insert($0.id).inserted }
    }

    // One generation per hosting window, the windows `aggregatedTabs` reads, so a window that joins or leaves counts too.
    static func persistenceGenerations(for connectionId: UUID) -> [UUID: UInt64] {
        activeCoordinators.filter { $0.value.connectionId == connectionId }.mapValues(\.tabManager.persistenceGeneration)
    }

    func enrichedForPersistence(_ tab: QueryTab) -> QueryTab {
        var enriched = tab
        if enriched.sortState.isSorting {
            let columns = columnsForPersistence(of: tab)
            enriched.sortState.columns = enriched.sortState.columns.map { column in
                guard column.columnName == nil,
                      column.columnIndex >= 0,
                      column.columnIndex < columns.count else { return column }
                var named = column
                named.columnName = columns[column.columnIndex]
                return named
            }
        }
        // Only with a live caret: a tab whose editor never took focus has no `cursorPositions`, and writing that erased its saved caret.
        if tab.tabType == .query, tab.id == tabManager.selectedTabId,
           let range = cursorPositions.first?.range {
            enriched.restoredCursorOffset = range.location
            enriched.restoredCursorLength = range.length
        }
        // The model keeps the selection; a tab moved to another window carries it in the tab.
        if let store = dataGridEntries[tab.id]?.store {
            enriched.selectionSnapshot = store.selectionSnapshot
        }
        return enriched
    }

    private func columnsForPersistence(of tab: QueryTab) -> [String] {
        let buffer = tabSessionRegistry.tableRows(for: tab.id)
        return buffer.columns.isEmpty ? effectiveResultColumns(for: tab) : buffer.columns
    }

    static func resolveRestoredSortColumns(
        _ persisted: [PersistedSortColumn],
        in columns: [String]
    ) -> [SortColumn] {
        persisted.compactMap { column in
            guard let columnIndex = columns.firstIndex(of: column.columnName) else { return nil }
            return SortColumn(columnIndex: columnIndex, direction: column.direction, columnName: column.columnName)
        }
    }

    // A plain read: the value stays on the tab until the editor reports it consumed, since `body` runs before the text view exists.
    func restoredCursorRange(for tabId: UUID) -> NSRange? {
        guard let index = tabManager.tabs.firstIndex(where: { $0.id == tabId }),
              tabManager.tabs[index].tabType == .query,
              let offset = tabManager.tabs[index].restoredCursorOffset else { return nil }
        let length = (tabManager.tabs[index].content.query as NSString).length
        let clamped = min(max(0, offset), length)
        let selectionLength = min(tabManager.tabs[index].restoredCursorLength ?? 0, length - clamped)
        return NSRange(location: clamped, length: max(0, selectionLength))
    }

    // Folds live on the tab, not the window, so a tab switch can't carry one tab's folds onto another.
    func foldRanges(for tabId: UUID) -> [Range<Int>]? {
        guard let index = tabManager.tabs.firstIndex(where: { $0.id == tabId }),
              tabManager.tabs[index].tabType == .query else { return nil }
        return tabManager.tabs[index].collapsedFoldRanges
    }

    func recordFoldRanges(_ ranges: [Range<Int>], for tabId: UUID) {
        let stored = ranges.isEmpty ? nil : ranges
        guard let index = tabManager.tabs.firstIndex(where: { $0.id == tabId }),
              tabManager.tabs[index].collapsedFoldRanges != stored else { return }
        tabManager.mutate(at: index) {
            $0.collapsedFoldRanges = stored
        }
    }

    func pendingStatementJump(for tabId: UUID) -> StatementJump? {
        guard let index = tabManager.tabs.firstIndex(where: { $0.id == tabId }),
              tabManager.tabs[index].tabType == .query else { return nil }
        return tabManager.tabs[index].pendingStatementJump
    }

    // Stored, not applied: the editor may not be mounted yet. Cleared on consume, so selecting the same result asks again.
    func requestStatementJump(_ jump: StatementJump, in tabId: UUID) {
        guard let index = tabManager.tabs.firstIndex(where: { $0.id == tabId }),
              tabManager.tabs[index].tabType == .query else { return }
        tabManager.mutate(at: index) { $0.pendingStatementJump = jump }
    }

    func clearPendingStatementJump(for tabId: UUID) {
        guard let index = tabManager.tabs.firstIndex(where: { $0.id == tabId }),
              tabManager.tabs[index].pendingStatementJump != nil else { return }
        tabManager.mutate(at: index) { $0.pendingStatementJump = nil }
    }

    func clearRestoredCursor(for tabId: UUID) {
        guard let index = tabManager.tabs.firstIndex(where: { $0.id == tabId }),
              tabManager.tabs[index].restoredCursorOffset != nil
                  || tabManager.tabs[index].restoredCursorLength != nil else { return }
        tabManager.mutate(at: index) {
            $0.restoredCursorOffset = nil
            $0.restoredCursorLength = nil
        }
    }

    private static let registerTerminationObserver: Void = {
        NotificationCenter.default.addObserver(
            forName: NSApplication.willTerminateNotification,
            object: nil,
            queue: .main
        ) { _ in
            MainContentCoordinator.isAppTerminating = true
        }
    }()

    // MARK: - Initialization

    init(
        connection: DatabaseConnection,
        tabManager: QueryTabManager,
        toolbarState: ConnectionToolbarState,
        tabSessionRegistry: TabSessionRegistry? = nil,
        queryExecutor: QueryExecutor? = nil,
        services: AppServices = .live
    ) {
        let initStart = Date()
        self.services = services
        self.connection = connection
        self.windowSidebarState = WindowSidebarState(connectionId: connection.id)
        self.tabManager = tabManager
        self.catalogSnapshot = ConnectionCatalogSnapshot(
            connectionId: connection.id,
            schemaService: services.schemaService,
            treeService: DatabaseTreeMetadataService.shared
        )
        idleChangeManager.databaseType = connection.type
        self.selectedTabEdits = SelectedTabEdits(idleChangeManager)
        self.toolbarState = toolbarState
        let resolvedRegistry = tabSessionRegistry ?? TabSessionRegistry()
        self.tabSessionRegistry = resolvedRegistry
        tabManager.bindTabSessionRegistry(resolvedRegistry)
        self.queryExecutor = queryExecutor ?? QueryExecutor(connection: connection)
        let dialect = services.pluginManager.sqlDialect(for: connection.type)
        self.queryBuilder = TableQueryBuilder(
            databaseType: connection.type,
            dialect: dialect,
            pagination: services.pluginManager.paginationCapability(for: connection.type),
            dialectQuote: dialect.map { quoteIdentifierFromDialect($0, databaseType: connection.type) } ?? { SQLEscaping.quoteIdentifier($0) }
        )
        self.persistence = TabPersistenceCoordinator.forConnection(connection.id)

        ConnectionDataCache.shared(for: connection.id).ensureLoaded()
        tabManager.onVisibleContainerReconciled = { [weak self] in
            self?.browseCursorCoordinator.followVisibleContainer()
        }
        browseContainerCancellable = services.appEvents.browseContainerChanged
            .filter { [connectionId = connection.id] changed in changed == connectionId }
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in
                self?.browseCursorCoordinator.browseContainerDidChange()
            }
        tabManager.onTabRetargeted = { [weak self] tabId in
            self?.retargetTab(tabId)
        }
        catalogKindObservation = services.schemaService.onMainActorChange { [weak self] in
            self?.adoptCatalogKinds()
        }

        // Synchronous: queue .main satisfies assumeIsolated, and the write finishes before exit, unlike Task-based saves.
        terminationObserver = NotificationCenter.default.addObserver(
            forName: NSApplication.willTerminateNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.flushColumnLayoutPersistence()
                // First coordinator saves every window's tabs (last-write-wins bug). No isTearingDown check: Cmd+Q marks it before willTerminate.
                let allTabs = Self.aggregatedTabs(for: self.connectionId)
                let selectedId = Self.aggregatedSelectedTabId(for: self.connectionId)
                self.persistence.saveNowSync(tabs: allTabs, selectedTabId: selectedId)
            }
        }

        _ = Self.registerTerminationObserver

        externalFileModCancellable = services.appEvents.linkedSQLFoldersDidUpdate
            .receive(on: RunLoop.main)
            .sink { [weak self] payload in
                guard let self else { return }
                guard payload == nil || payload == self.connectionId else { return }
                self.refreshSourceFileDiskChanges()
            }

        teamLibraryCancellable = services.appEvents.teamLibraryDidUpdate
            .receive(on: RunLoop.main)
            .sink { [weak self] in
                self?.followTeamQueries()
            }

        schemaSwitchCancellable = services.appEvents.currentSchemaChanged
            .sink { [weak self] changedConnectionId in
                guard let self, changedConnectionId == self.connectionId else { return }
                Task { @MainActor in
                    if let schema = self.services.databaseManager.session(for: self.connectionId)?.browseSchema {
                        self.toolbarState.currentSchema = schema
                    }
                    if self.keepsShownCatalog() {
                        self.pruneStaleSidebarState()
                    } else {
                        await self.refreshTables()
                    }
                }
            }

        self.filterCoordinator = FilterCoordinator(parent: self)
        self.findCoordinator = FindCoordinator(parent: self)
        self.queryExecutionCoordinator = QueryExecutionCoordinator(parent: self)
        self.paginationCoordinator = PaginationCoordinator(parent: self)
        self.rowEditingCoordinator = RowEditingCoordinator(parent: self)
        selectedTabEditsCancellable = followSelectedTabEdits()
        maskingRulesCancellable = observeMaskingRuleChanges()
        observeSelectionForAutoRefresh()

        Self.lifecycleLogger.info(
            "[open] MainContentCoordinator.init done connId=\(connection.id, privacy: .public) elapsedMs=\(Int(Date().timeIntervalSince(initStart) * 1_000))"
        )
    }

    func refreshSourceFileDiskChanges() {
        sourceFileDiskChangeMonitor.refresh()
    }

    func markActivated() {
        let start = Date()
        activationCount += 1
        let wasAlreadyActive = _didActivate.withLock { current -> Bool in
            let prior = current
            current = true
            return prior
        }
        // Runs on every appearance, a connection switch included; only the first starts coordinator-lifetime work.
        if !wasAlreadyActive {
            services.schemaProviderRegistry.setLiveScopeProvider(CoordinatorLiveScopeProvider.shared)
            services.schemaProviderRegistry.retain(for: connection.id)
            registerForPersistence()
            // Live coordinators change only here and in `teardown()`, so a switch has nothing new to write.
            SessionRecoveryTracker.sync()
            startFileWatcherIfNeeded()
        }
        setupPluginDriver()
        loadSchemaOnActivation()
        Self.lifecycleLogger.info(
            "[open] MainContentCoordinator.markActivated done connId=\(self.connection.id, privacy: .public) firstActivation=\(!wasAlreadyActive) elapsedMs=\(Int(Date().timeIntervalSince(start) * 1_000))"
        )
    }

    private func startFileWatcherIfNeeded() {
        guard fileWatcher == nil,
              services.pluginManager.connectionMode(for: connection.type) == .fileBased else { return }
        let filePath = connection.database
        guard !filePath.isEmpty else { return }

        let watcher = DatabaseFileWatcher()
        watcher.watch(filePath: filePath, connectionId: connectionId) { [weak self] in
            guard let self else { return }
            if case .loading = services.schemaService.state(for: self.connectionId) { return }
            Task { await self.refreshTablesIfSchemaChanged() }
        }
        fileWatcher = watcher
    }

    // Activates lazily so a window that never opens the assistant never reads the conversation history off disk.
    func showAssistant() {
        // Gate first: activating reads the stored conversations, and the pane would refuse to open anyway.
        guard AppSettingsManager.shared.ai.enabled else { return }
        trailingPaneState?.assistant.activate(connection: connection)
        trailingPaneProxy?.showAssistant()
    }

    func showRowAsJSON() {
        trailingPaneState?.inspector.viewMode = .json
        trailingPaneProxy?.showInspector()
    }

    internal func setupPluginDriver() {
        guard let driver = services.databaseManager.driver(for: connectionId) else { return }
        // Both are published: writing the same driver back on every appearance re-evaluates every view that reads them.
        let browseBuilder = driver.queryBuildingPluginDriver
        if !queryBuilder.usesPluginDriver(browseBuilder) {
            queryBuilder.setPluginDriver(browseBuilder)
        }
        if !queryBuilder.usesSessionDriver(driver) {
            queryBuilder.setSessionDriver(driver)
        }
        adoptRowWriter(driver.rowWritingPluginDriver)
    }

    func markTeardownScheduled() {
        _teardownScheduled.withLock { $0 = true }
    }

    func clearTeardownScheduled() {
        _teardownScheduled.withLock { $0 = false }
    }

    // The refresh is connection-scoped and shared by every window; the follow-up is window-local.
    func refreshTables(currentDatabaseOnly: Bool = false) async {
        schemaColumns.removeAll()
        await services.schemaRefreshService.refresh(
            connection: connection,
            database: currentDatabaseOnly ? browseDatabaseName : nil
        )
        pruneStaleSidebarState()
    }

    func refreshRoutines() async {
        let scope = services.databaseManager.browseScope(for: connectionId)
        try? await services.databaseManager.withBrowseMetadataDriver(connectionId: connectionId) { [services, connectionId] driver in
            _ = await services.schemaService.reloadRoutines(connectionId: connectionId, driver: driver, scope: scope)
        }
    }

    func refreshTriggers() async {
        guard connection.type.supportsDatabaseTriggerBrowse else { return }
        let scope = services.databaseManager.browseScope(for: connectionId)
        try? await services.databaseManager.withBrowseMetadataDriver(connectionId: connectionId) { [services, connectionId] driver in
            _ = await services.schemaService.reloadTriggers(connectionId: connectionId, driver: driver, scope: scope)
        }
    }

    func refreshUserDefinedTypes() async {
        guard connection.type.supportsUserDefinedTypeBrowse else { return }
        let scope = services.databaseManager.browseScope(for: connectionId)
        try? await services.databaseManager.withBrowseMetadataDriver(connectionId: connectionId) { [services, connectionId] driver in
            _ = await services.schemaService.reloadUserDefinedTypes(
                connectionId: connectionId,
                driver: driver,
                scope: scope
            )
        }
    }

    // Opens the viewer, not a query buffer: Cmd+Return would run the source, and the viewer refetches the current definition.
    func showObjectSource(_ objectRef: DatabaseObjectRef) {
        let resolved = objectRef.resolvingDatabase(browseDatabaseName)
        let payload = EditorTabPayload(
            connectionId: connectionId,
            tabType: .objectSource,
            databaseName: resolved.database,
            schemaName: resolved.schema,
            objectRef: resolved,
            tabTitle: QueryTabManager.objectSourceTitle(for: resolved)
        )
        WindowManager.shared.openTab(payload: payload)
    }

    // Never from `onDisappear`: a workspace switch unparents panes the connection comes back to. Releases synchronously, not via deinit.
    // `endsTabSession` is false when only the session went: the workspace stays and reconnects into the same tab set.
    func teardown(endsTabSession: Bool = true) {
        // A sheet awaited from a task may never have been shown; its task is answered as Cancel.
        if case .awaited(let sheet) = activeSheet {
            sheet.dismissed()
        }
        // Once: a window close tears the coordinator down and then its workspace, and the provider hold is refcounted.
        let alreadyTornDown = _didTeardown.withLock { done in
            defer { done = true }
            return done
        }
        guard !alreadyTornDown else { return }
        let start = Date()
        Self.lifecycleLogger.info(
            "[close] MainContentCoordinator.teardown start connId=\(self.connection.id, privacy: .public) tabs=\(self.tabManager.tabs.count) windowId=\(self.windowId?.uuidString ?? "nil", privacy: .public)"
        )

        sheetWork.stopAll()
        unregisterFromPersistence()
        if endsTabSession {
            Self.endTabSessionIfUnhosted(
                for: connectionId, closing: splitViewController?.workspaces.workspace(for: connectionId)
            )
        }
        dropMovesAwaitingRestore(reason: "coordinator torn down")
        SessionRecoveryTracker.sync()
        if let observer = terminationObserver {
            NotificationCenter.default.removeObserver(observer)
            terminationObserver = nil
        }
        postConnectCancellable = nil
        schemaLoadTask?.cancel()
        schemaLoadTask = nil
        externalFileModCancellable = nil
        teamLibraryCancellable = nil
        sourceFileDiskChangeMonitor.cancel()
        schemaSwitchCancellable = nil
        browseContainerCancellable = nil
        catalogKindObservation = nil
        fileWatcher?.stopWatching(connectionId: connectionId)
        fileWatcher = nil
        cancelAllQueryTasks()
        // `Task.cancel()` is cooperative: the driver call may still throw and report a failure when the window just closed.
        reportEndedExecutions(tabExecution.invalidateAll(reason: .sessionEnded))
        refreshCoalesceTask?.cancel()
        refreshCoalesceTask = nil
        stopAutoRefresh()
        for entry in tableLoadTasks.values { entry.task.cancel() }
        tableLoadTasks.removeAll()
        cancelAllRowCountTasks()
        cancelAllPhase2Work()
        // Only the activated owner set the hook; a throwaway instance sharing the manager must not take it away.
        if isActivated { tabManager.onPersistedStateChange = nil }
        draftSaveTask?.cancel()
        draftSaveTask = nil
        redisDatabaseSwitchTask?.cancel()
        redisDatabaseSwitchTask = nil
        historyNavigatorModelStorage?.deactivate()
        historyNavigatorModelStorage = nil
        databaseSearchSession?.stop()
        databaseSearchSession = nil

        releaseStateOfAllTabs()
        tabSessionRegistry.removeAll()
        schemaColumns.removeAll()
        columnScopeRequeryTask?.cancel()
        definitionReloadTask?.cancel()
        releaseImportFile()

        TerminalSessions.shared.withdrawLaunches(owner: instanceId)
        let debugTabIds = tabManager.tabs.filter { $0.tabType.isTransient }.map(\.id)
        if !debugTabIds.isEmpty {
            RoutineDebugSessions.shared.endSessions(forTabs: debugTabIds, window: contentWindow)
            LiveMessageSessions.shared.end(tabIds: debugTabIds)
            TerminalSessions.shared.end(tabIds: debugTabIds)
        }
        tabManager.tabs.removeAll()
        tabManager.selectedTabId = nil

        // pluginDriver strongly holds the whole database driver, which blocks deallocation.
        releaseAllTabEdits()

        services.schemaProviderRegistry.release(for: connection.id)
        services.schemaProviderRegistry.purgeUnused()
        Self.lifecycleLogger.info(
            "[close] MainContentCoordinator.teardown done connId=\(self.connection.id, privacy: .public) elapsedMs=\(Int(Date().timeIntervalSince(start) * 1_000))"
        )
    }

    deinit {
        saveCompletionContinuation?.resume(returning: false)
        saveCompletionContinuation = nil

        let connectionId = connection.id
        let alreadyHandled = _didTeardown.withLock { $0 } || _teardownScheduled.withLock { $0 }

        // Never-activated coordinators are SwiftUI throwaways that never retained the schema provider, so must not release it.
        guard _didActivate.withLock({ $0 }) else {
            let id = instanceId
            Task { @MainActor in
                Self.activeCoordinators.removeValue(forKey: id)
                SessionRecoveryTracker.sync()
            }
            return
        }

        if !alreadyHandled && !Self.isAppTerminating {
            let logger = Logger(subsystem: "com.TablePro", category: "MainContentCoordinator")
            logger.warning("teardown() was not called before deallocation for connection \(connectionId)")
        }

        if !alreadyHandled {
            let registry = services.schemaProviderRegistry
            Task { @MainActor in
                registry.release(for: connectionId)
                registry.purgeUnused()
            }
        }
    }

    // MARK: - Initialization Actions

    // No I/O, safe to call inline.
    func initializeToolbar() {
        toolbarState.update(from: connection)

        if let session = services.databaseManager.session(for: connectionId) {
            toolbarState.updateConnectionState(from: session.effectiveStatus)
        }
    }

    // A second window or a remount finds the schema loaded and leaves the shared autocomplete alone.
    func loadSchemaIfNeeded() async {
        loadSchemaOnActivation()
        await schemaLoadTask?.value
    }

    // Legacy, used by the first window.
    func initializeView() async {
        initializeToolbar()
        await loadSchemaIfNeeded()
    }

    // MARK: - Query Execution

    // A query tab runs only while it is the selected tab: the statement comes from the editor's caret.
    func runQuery(
        onTab tabId: UUID,
        viewport: GridReloadIntent, trigger: TableLoadTrigger = .userInitiated,
        bypassRowLimit: Bool = false, extraCapabilities: CallerCapabilities = [],
        target: AIQueryTarget = .selectionOrStatementAtCursor
    ) {
        guard let tab = tabManager.tabs.first(where: { $0.id == tabId }) else { return }
        // Refused during a tick's read, a sort, a filter or a page turn would change the query and leave the old rows under it.
        guard !tabExecution.isLocked(tabId) else {
            traceExecutionBlocked(tabId: tabId, site: "runQuery")
            return
        }

        if tab.tabType == .table {
            if tabManager.selectedTab?.id == tabId { commitActiveGridEdit() }
            executeTableTabQueryDirectly(onTab: tabId, trigger: trigger, viewport: viewport)
            return
        }

        guard tabManager.selectedTab?.id == tabId else { return }
        confirmRunDiscard(onTab: tabId) { [weak self] in
            guard let self else { return }
            // What the others typed goes on the screen first, so that what runs is what it shows.
            liveQueries.session(for: tabId)?.sync()
            flushEditorText(forTab: tabId)
            guard let tab = tabManager.tabs.first(where: { $0.id == tabId }) else { return }
            // The offset lets each result point back at its statement. Both paths pass untrimmed text and let the scanner trim.
            let resolved = editorText(for: target, in: tab.content.query)
            let range = NSRange(location: resolved.offset, length: (resolved.sql as NSString).length)
            confirmLiveRun(onTab: tabId, of: range) { [weak self] in
                self?.executeResolvedSQL(
                    resolved.sql, onTab: tabId, bypassRowLimit: bypassRowLimit,
                    sourceOffset: resolved.offset, extraCapabilities: extraCapabilities
                )
            }
        }
    }

    // Takes SQL, not a range: the editor text and the tab binding can briefly differ, and a range on the wrong one truncates silently.
    @discardableResult
    func runStatement(_ sql: String, sourceOffset: Int? = nil, onTab tabId: UUID) -> Bool {
        guard let tab = tabManager.tabs.first(where: { $0.id == tabId }), tab.tabType == .query,
              tabManager.selectedTab?.id == tabId else { return false }
        guard !tabExecution.isExecuting(tabId) else {
            traceExecutionBlocked(tabId: tabId, site: "runStatement")
            return false
        }

        // False when the discard prompt has to ask first: the run follows the answer, the caret stays.
        var started = false
        confirmRunDiscard(onTab: tabId) { [weak self] in
            guard let self else { return }
            let range = sourceOffset.map { NSRange(location: $0, length: (sql as NSString).length) }
            confirmLiveRun(onTab: tabId, of: range) { [weak self] in
                guard let self else { return }
                started = executeResolvedSQL(sql, onTab: tabId, bypassRowLimit: false, sourceOffset: sourceOffset)
            }
        }
        return started
    }

    func runAllStatements(onTab tabId: UUID, extraCapabilities: CallerCapabilities = []) {
        guard let tab = tabManager.tabs.first(where: { $0.id == tabId }), tab.tabType == .query,
              tabManager.selectedTab?.id == tabId, !tabExecution.isExecuting(tabId) else { return }
        confirmRunDiscard(onTab: tabId) { [weak self] in
            guard let self else { return }
            liveQueries.session(for: tabId)?.sync()
            flushEditorText(forTab: tabId)
            guard let tab = tabManager.tabs.first(where: { $0.id == tabId }) else { return }
            confirmLiveRun(onTab: tabId, of: nil) { [weak self] in
                self?.executeResolvedSQL(
                    tab.content.query, onTab: tabId, bypassRowLimit: false, extraCapabilities: extraCapabilities
                )
            }
        }
    }

    // Returns false when a parameter panel opens instead, so callers don't advance the caret on a run that didn't happen.
    @discardableResult
    private func executeResolvedSQL(
        _ sql: String,
        onTab tabId: UUID,
        bypassRowLimit: Bool,
        sourceOffset: Int? = nil,
        extraCapabilities: CallerCapabilities = []
    ) -> Bool {
        let batches = queryExecutionCoordinator.executionBatches(in: sql, sourceOffset: sourceOffset ?? 0)
        let statements = batches.flatMap(\.statements)
        guard !statements.isEmpty, let tab = tabManager.tabs.first(where: { $0.id == tabId }) else { return false }
        tabVersions.record(tab, connectionId: connectionId, reason: .run)

        var parameters: [QueryParameter]?
        // A tab showing the panel, as Run Routine opens one, binds its values whatever the setting says.
        let showsPanel = tab.content.isParameterPanelVisible && !tab.content.queryParameters.isEmpty
        if services.appSettings.editor.queryParametersEnabled || showsPanel, bindsNamedParameters {
            let combinedSQL = SQLParameterExtractor.parameterSource(of: statements)
            let detectedNames = SQLParameterExtractor.extractParameters(from: combinedSQL, grammar: lexicalGrammar)

            if !detectedNames.isEmpty {
                let reconciled = detectAndReconcileParameters(sql: combinedSQL, existing: tab.content.queryParameters)
                let shown = parametersShown(afterRunning: reconciled, in: tab)
                tabManager.mutate(tabId: tabId) { $0.content.queryParameters = shown }

                // Open the panel only when a value is still missing. A restored tab whose panel was closed
                // but whose parameters already carry values runs on the first press, not the second.
                guard tab.content.isParameterPanelVisible || !reconciled.contains(where: { $0.isAwaitingValue }) else {
                    tabManager.mutate(tabId: tabId) { $0.content.isParameterPanelVisible = true }
                    inferParameterTypes(tabId: tabId, sql: combinedSQL)
                    return false
                }
                parameters = reconciled
            }
        }

        tabManager.tabStructureVersion += 1
        queryExecutionCoordinator.dispatchBatches(
            batches,
            parameters: parameters,
            onTab: tabId,
            bypassRowLimit: bypassRowLimit,
            extraCapabilities: extraCapabilities
        )
        return true
    }

    // App-built SELECTs skip dangerous-query checks but keep safe mode. Returns the confirmation task when Safe Mode asks first.
    @discardableResult
    func executeTableTabQueryDirectly(
        onTab tabId: UUID,
        trigger: TableLoadTrigger = .userInitiated,
        viewport: GridReloadIntent
    ) -> Task<Void, Never>? {
        guard let tab = tabManager.tabs.first(where: { $0.id == tabId }) else { return nil }
        TableLoadTracer.shared.stage(.executeRequested, tabId: tabId)

        let keyedPage = keyedPageStatement(forTab: tabId)
        let sql = tab.content.query
        guard !sql.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            traceNavigationAbandoned(tabId: tabId, outcome: .emptyQuery)
            return nil
        }

        let level = safeModeLevel
        let asksBeforeFirstLoad = level.appliesToAllQueries && level.requiresConfirmation
            && tab.execution.lastExecutedAt == nil
        let gatesRawFilter = rawFilterNeedsReadOnlyGate(Self.browseFilters(tab.filterState))
        guard asksBeforeFirstLoad || gatesRawFilter else {
            executeQueryInternal(
                sql, onTab: tabId, isAutoLoad: true, trigger: trigger, viewport: viewport, source: .sameSource,
                keyedPage: keyedPage
            )
            return nil
        }
        guard !isShowingSafeModePrompt else {
            turnAwayTableLoad(tabId: tabId, trigger: trigger)
            return nil
        }
        isShowingSafeModePrompt = true
        let askedContext = tab.tableContext
        let askedScope = scope(for: tab)
        return Task {
            let decision = await executionGate.authorize(
                OperationRequest(
                    connectionId: connectionId,
                    databaseType: connection.type,
                    sql: sql,
                    kind: .readQuery,
                    caller: .userInterface,
                    capabilities: .interactiveUser,
                    operationDescription: OperationConfirmationPrompt.runTitle(statementCount: 1, changesData: false),
                    runsIn: askedScope
                )
            )
            isShowingSafeModePrompt = false
            // Only on the tab and table the sheet showed: elsewhere it put these rows under another name; SQL alone misses a Redis db switch.
            let asked = tabManager.tabs.first(where: { $0.id == tabId })
            guard tabManager.selectedTabId == tabId,
                  let asked,
                  asked.content.query == sql,
                  asked.tableContext.tableName == askedContext.tableName,
                  asked.tableContext.databaseName == askedContext.databaseName else {
                traceNavigationAbandoned(tabId: tabId, outcome: .superseded)
                if tabManager.selectedTabId != tabId {
                    declineTableLoad(for: tabId)
                }
                // Another tab's first load is no tick, whose rows may be dropped.
                lazyLoadCurrentTabIfNeeded(trigger: trigger == .autoRefresh ? .userInitiated : trigger)
                return
            }
            switch decision {
            case .authorized:
                executeQueryInternal(
                    sql, onTab: tabId, isAutoLoad: true, trigger: trigger, viewport: viewport, source: .sameSource,
                    keyedPage: keyedPage
                )
            case .denied(let reason, let cause):
                traceNavigationAbandoned(tabId: tabId, outcome: .safeModeDenied)
                // Cancel is the user's own answer: a table that has shown nothing yet says so and offers to load.
                if cause == .cancelledByUser, asked.execution.lastExecutedAt == nil {
                    tabManager.mutate(tabId: tabId) {
                        $0.execution.errorMessage = nil
                        $0.execution.isLoadDeclined = true
                        $0.pagination.isLoading = false
                    }
                    return
                }
                queryExecutionCoordinator.presentTabFailure(reason, announcing: reason, onTab: tabId) {
                    $0.execution.errorOrigin = .tableLoad
                }
            }
        }
    }

    internal func executeQueryInternal(
        _ sql: String,
        onTab tabId: UUID,
        isAutoLoad: Bool = false,
        trigger: TableLoadTrigger = .userInitiated,
        bypassRowLimit: Bool = false,
        anchor: StatementAnchor? = nil,
        viewport: GridReloadIntent = .firstRow,
        source: ResultSourceChange = .newSource,
        keyedPage: KeyedPageStatement? = nil
    ) {
        queryExecutionCoordinator.startSingleRun(
            SingleRunRequest(
                sql: sql,
                isAutoLoad: isAutoLoad,
                trigger: trigger,
                bypassRowLimit: bypassRowLimit,
                anchor: anchor,
                install: ResultInstall(viewport: viewport, source: source),
                keyedPage: keyedPage
            ),
            onTab: tabId
        )
    }

    internal func resolveTableEditability(tab: QueryTab, sql: String) -> (tableName: String?, isEditable: Bool) {
        if tab.tabType != .table, QueryClassifier.isExplainStatement(sql, grammar: lexicalGrammar) {
            return (nil, false)
        }
        let editorLanguage = services.pluginManager.editorLanguage(for: connection.type)
        let pluginBuildsBrowse = services.databaseManager.driver(for: connectionId)?.queryBuildingPluginDriver != nil
        // Plugin-built browse or non-SQL: no table from query text; a tab's stored name or a pipeline `_id` can name another collection.
        let usesNoSQLBrowsing = editorLanguage != .sql || pluginBuildsBrowse
        if tab.tabType != .table, usesNoSQLBrowsing {
            return (nil, false)
        }
        if usesNoSQLBrowsing {
            let name = tab.tableContext.tableName
            return (name, name != nil)
        } else if tab.tabType == .table, let existingName = tab.tableContext.tableName {
            return (existingName, true)
        } else {
            let name = extractTableName(from: sql)
            return (name, name != nil)
        }
    }

    func fetchEnumValues(
        columnInfo: [ColumnInfo],
        tableName: String,
        connectionType: DatabaseType,
        scope: DatabaseScope?
    ) async -> [String: [String]] {
        var result: [String: [String]] = [:]

        for col in columnInfo {
            if let values = col.allowedValues, !values.isEmpty {
                result[col.name] = values
            }
        }

        if result.isEmpty,
           services.pluginManager.readsCheckListsFromDDL(for: connectionType),
           let scope,
           let createSQL = try? await services.databaseManager.withMetadataDriver(scope: scope, { driver in
               try await driver.fetchTableDDL(table: tableName, schema: scope.schema)
           }) {
            for col in columnInfo {
                if let values = QuerySqlParser.parseSQLiteCheckConstraintValues(
                    createSQL: createSQL, columnName: col.name
                ) {
                    result[col.name] = values
                }
            }
        }

        return result
    }

    // MARK: - Sorting

    func handleSortStateChanged(_ newState: SortState) {
        guard let (tab, _) = tabManager.selectedTabAndIndex else { return }
        guard newState != tab.sortState else { return }

        if tab.tabType == .query {
            sortQueryResult(by: newState, tabId: tab.id)
            return
        }

        guard supportsColumnSort else { return }
        let tabId = tab.id
        let capturedSort = newState
        confirmDiscardChangesIfNeeded(forTab: tabId, action: .sort) { [weak self] confirmed in
            guard let self, confirmed else { return }
            guard self.tabManager.mutate(tabId: tabId, { tab in
                tab.sortState = capturedSort
                tab.hasUserInteraction = true
                tab.pagination.reset()
            }) else { return }
            guard let tabIndex = self.tabManager.tabs.firstIndex(where: { $0.id == tabId }) else { return }
            self.rebuildTableQuery(at: tabIndex)
            self.runQuery(onTab: tabId, viewport: .firstRow)
        }
    }
}
