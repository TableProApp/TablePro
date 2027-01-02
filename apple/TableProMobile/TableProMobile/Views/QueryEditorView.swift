import os
import GameController
import SwiftUI
import TableProDatabase
import TableProModels
import TableProQuery
import TableProSQLGrammar
import TableProUIModels

// A query Safe Mode asked about, run as it was planned once the person confirms it.
private struct ConfirmedQuery {
    let sql: String
    // The line a write shows before it runs, nil for a read.
    let writeLine: String?

    var writes: Bool { writeLine != nil }
}

struct QueryEditorView: View {
    @Environment(ConnectionCoordinator.self) private var coordinator
    @Environment(AppState.self) private var appState
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.scenePhase) private var scenePhase
    @Environment(SceneMenuState.self) private var menuState: SceneMenuState?
    @Environment(ScenePresenter.self) private var presenter: ScenePresenter?

    private static let logger = Logger(subsystem: "com.TablePro", category: "QueryEditorView")

    @State private var query = ""
    @State private var fileAccessOffer: FileAccessOffer?
    @State private var fileAccessFailure: LibraryWriteFailure?
    @State private var editorFocused = false
    @State private var editorHandle = SQLEditorHandle()
    @State private var completion = QueryCompletionController()
    private var run: QueryEditorRun { coordinator.queryEditorRun }
    private var viewModel: QueryEditorViewModel { run.viewModel }
    private var isExecuting: Bool {
        get { run.isExecuting }
        nonmutating set { run.isExecuting = newValue }
    }
    private var executionTime: TimeInterval? {
        get { run.executionTime }
        nonmutating set { run.executionTime = newValue }
    }
    private var executeTask: Task<Void, Never>? {
        get { run.executeTask }
        nonmutating set { run.executeTask = newValue }
    }
    private var appError: AppError? {
        get { run.appError }
        nonmutating set { run.appError = newValue }
    }
    private var executionStartTime: Date? {
        get { run.executionStartTime }
        nonmutating set { run.executionStartTime = newValue }
    }

    private var resultRowCount: Int {
        viewModel.window.count
    }
    @State private var draft = QueryDraftSaver()
    @State private var deferredAdds: [String] = []
    @State private var isOnScreen = false
    @State private var menuOwner = UUID()
    // Each window keeps its own text, a cleared one included; the saved draft only seeds a window that never had any.
    @SceneStorage private var sceneQuery: String?

    init(connectionId: UUID) {
        _sceneQuery = SceneStorage("queryEditor.text.\(connectionId.uuidString)")
    }
    @State private var showQueryConfirmation = false
    @State private var showWriteBlockedAlert = false
    @State private var showFunctionBlockedAlert = false
    @State private var pendingQuery: ConfirmedQuery?
    @State private var showClearConfirmation = false
    @State private var sharedRow: SharedText?
    @State private var resultsExportError: (any Error)?
    @State private var isExportingResults = false
    @State private var hapticSuccess = false
    @State private var hapticError = false
    @State private var containerSize: CGSize = .zero
    @State private var savedQuerySQL: SavedQuerySQL?
    @State private var exportItem: MobileExportItem?
    // Compact width only: whether the results sheet is up. Regular width shows results below the editor.
    @State private var showsResults = false
    @State private var hasHardwareKeyboard = GCKeyboard.coalesced != nil
    @State private var resultColumnWidths: [String: CGFloat] = [:]
    @State private var rowInspector = RowInspectorModel()
    // A row opened from the results sheet covers the editor without taking it off screen.
    @State private var coversEditorWithRow = false
    @AppStorage(AppPreferences.rowLayoutKey) private var preferredLayout: RowLayout?

    private var session: ConnectionSession? { coordinator.session }
    private var tables: [TableInfo] { coordinator.tables }
    private var databaseType: DatabaseType { coordinator.connection.type }
    private var activeSchema: String? { coordinator.supportsSchemas ? coordinator.activeSchema : nil }
    private var safeModeLevel: SafeModeLevel { coordinator.connection.safeModeLevel }
    private var connectionId: UUID { coordinator.connection.id }
    private var isSelecting: Bool { viewModel.selection.isActive }

    private var canExport: Bool {
        session.map { ExportObjectListing.supportsExport($0.driver) } ?? false
    }

    private var completionScope: QueryCompletionScope {
        QueryCompletionScope(
            connectionId: connectionId,
            sessionID: session.map { ObjectIdentifier($0.driver) },
            database: coordinator.activeDatabase,
            schema: activeSchema ?? "",
            databaseType: databaseType,
            tables: tables,
            schemas: coordinator.supportsSchemas ? coordinator.schemas : [],
            databases: coordinator.supportsDatabaseSwitching ? coordinator.databases : [],
            temporaryTables: appState.catalogChanges.temporaryTables(
                for: connectionId, driver: session.map { ObjectIdentifier($0.driver) }
            ),
            catalogRevision: appState.catalogChanges.generation(for: connectionId),
            isRunning: isExecuting
        )
    }

    private var sessionColumnReader: QueryColumnReader {
        let transactions = appState.sessionTransactions
        let connectionId = connectionId
        return QueryCompletionController.columnReader(
            session: { coordinator.session },
            isBusy: { transactions.isBusy(connectionId) },
            tracked: { read in try await transactions.track(connectionId, reading: true) { try await read() } }
        )
    }

    private var sessionTableReader: QuerySchemaTableReader {
        let transactions = appState.sessionTransactions
        let connectionId = connectionId
        return QueryCompletionController.tableReader(
            session: { coordinator.session },
            isBusy: { transactions.isBusy(connectionId) },
            tracked: { read in try await transactions.track(connectionId, reading: true) { try await read() } }
        )
    }

    // The active schema is named on every read: the catalog connection never switches schema, the session may.
    private var catalogColumnReader: QueryColumnReader {
        let manager = appState.connectionManager
        let connectionId = connectionId
        let database = coordinator.supportsDatabaseSwitching ? coordinator.activeDatabase : ""
        let activeSchema = activeSchema
        let coordinator = coordinator
        return { table, schema in
            guard await coordinator.catalogMatchesSession else { return nil }
            return try await manager.readCatalog(for: connectionId, database: database) { driver in
                try await driver.fetchColumns(table: table, schema: schema ?? activeSchema)
            }
        }
    }

    private var catalogForeignKeyReader: QueryForeignKeyReader {
        let manager = appState.connectionManager
        let connectionId = connectionId
        let database = coordinator.supportsDatabaseSwitching ? coordinator.activeDatabase : ""
        let activeSchema = activeSchema
        let coordinator = coordinator
        return { table, schema in
            guard await coordinator.catalogMatchesSession else { return nil }
            let namespace = schema ?? activeSchema
            let keys = try await manager.readCatalog(for: connectionId, database: database) { driver in
                try await driver.fetchForeignKeys(table: table, schema: namespace)
            }
            // MySQL, which has no schemas, names a key's database there. A key into another namespace would pair with
            // a same-named table of this one.
            let home = namespace.flatMap { $0.isEmpty ? nil : $0 } ?? database
            return keys?.filter { key in
                guard let target = key.referencedSchema, !target.isEmpty else { return true }
                return target.caseInsensitiveCompare(home) == .orderedSame
            }
        }
    }

    private var catalogTableReader: QuerySchemaTableReader {
        let manager = appState.connectionManager
        let connectionId = connectionId
        let database = coordinator.supportsDatabaseSwitching ? coordinator.activeDatabase : ""
        let coordinator = coordinator
        return { schema in
            guard await coordinator.catalogMatchesSession else { return nil }
            return try await manager.readCatalog(for: connectionId, database: database) { driver in
                try await driver.fetchTables(schema: schema)
            }
        }
    }

    var body: some View {
        openingRows(editorPresentations(editorScreen, inResultsSheet: false))
    }

    private var editorScreen: some View {
        editorLayout
            .onGeometryChange(for: CGSize.self) { $0.size } action: { containerSize = $0 }
            .onChange(of: menuSignature, initial: true) {
                menuState?.publishQueryEditor(menuActions, from: menuOwner)
            }
            .onAppear {
                editorHandle.databaseType = databaseType
                isOnScreen = true
                if let pending = coordinator.pendingQuery {
                    coordinator.pendingQuery = nil
                    deferredAdds.append(pending)
                }
                let adds = deferredAdds
                deferredAdds = []
                guard query.isEmpty else {
                    // A turn later the text view sits in the window, so Undo can take the add back.
                    Task { @MainActor in
                        for text in adds {
                            applyAdd(text)
                        }
                    }
                    return
                }
                // The text view takes the restored text on the next update, so these go through the binding.
                var restored = sceneQuery ?? draft.restore(for: connectionId) ?? ""
                var selection: NSRange?
                for text in adds {
                    let edit = QueryTextInsertion.edit(
                        adding: text, to: restored, databaseType: databaseType, session: editorHandle.sessionFacts
                    )
                    restored = QueryTextInsertion.applying(edit, to: restored)
                    selection = edit.selection
                }
                query = restored
                if let selection { editorHandle.select(selection, onceTextIs: restored) }
            }
            .task(id: session.map { ObjectIdentifier($0.driver) }) {
                editorHandle.sessionFacts = await session?.driver.sessionLexicalFacts()
            }
            .onChange(of: editorFocused) { _, focused in
                if focused { presenter?.noteUse(of: .detail) }
            }
            .onChange(of: query) { _, newValue in
                sceneQuery = newValue
                draft.textChanged(newValue, for: connectionId)
            }
            .onDisappear {
                isOnScreen = false
                menuState?.withdrawQueryEditor(menuOwner)
                draft.flush()
            }
            .onChange(of: scenePhase) { _, phase in
                guard phase != .active else { return }
                draft.flush()
            }
            .onChange(of: coordinator.pendingQuery) { _, newQuery in
                guard let newQuery else { return }
                coordinator.pendingQuery = nil
                add(newQuery)
            }
            .onReceive(NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification)) { _ in
                Task { await viewModel.handlePressure(.warning) }
            }
            .onChange(of: MemoryPressureMonitor.shared.currentLevel) { _, level in
                Task { await viewModel.handlePressure(level) }
            }
            .onChange(of: completionScope, initial: true) { _, scope in
                completion.update(
                    scope: scope,
                    readColumns: sessionColumnReader,
                    readCatalogColumns: catalogColumnReader,
                    readSchemaTables: sessionTableReader,
                    readCatalogSchemaTables: catalogTableReader,
                    readCatalogForeignKeys: catalogForeignKeyReader
                )
            }
            .sensoryFeedback(.success, trigger: hapticSuccess)
            .sensoryFeedback(.error, trigger: hapticError)
            .navigationTitle(isSelecting && !placesResultsInSheet ? selectionTitle : Text("Query"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                if !isSelecting || placesResultsInSheet {
                    SafeModeToolbarItem(level: safeModeLevel)
                }
                if !placesResultsInSheet {
                    selectionToolbar
                }
            }
            .sheet(isPresented: resultsSheetBinding) {
                editorPresentations(resultsSheet, inResultsSheet: true)
            }
            .onChange(of: appError != nil) { _, failed in
                if failed { revealResults() }
            }
            .onReceive(NotificationCenter.default.publisher(for: .GCKeyboardDidConnect)) { _ in
                hasHardwareKeyboard = GCKeyboard.coalesced != nil
            }
            .onReceive(NotificationCenter.default.publisher(for: .GCKeyboardDidDisconnect)) { _ in
                hasHardwareKeyboard = GCKeyboard.coalesced != nil
            }
    }

    // A host already showing a sheet cannot present, so while the results sheet is up its content presents these.
    private func editorPresentations(_ content: some View, inResultsSheet: Bool) -> some View {
        content
            .alert(
                String(localized: "Turn On File Access?"),
                isPresented: gate(
                    Binding(get: { fileAccessOffer != nil }, set: { if !$0 { fileAccessOffer = nil } }), inResultsSheet
                ),
                presenting: fileAccessOffer
            ) { offer in
                Button("Turn On and Reconnect") {
                    let outcome = appState.mutateConnection(connectionId, refusingIf: { !offer.isForFile(of: $0) }) {
                        offer.turnOn(in: &$0)
                    }
                    fileAccessFailure = LibraryWriteFailure(outcome, kind: .connection)
                }
                Button("Cancel", role: .cancel) {}
            } message: { offer in
                Text("SQL on this connection, including the database's own views and macros, can then read and write files outside “\(offer.fileName)”. Turn it on only for a database you trust.")
            }
            .alert(
                fileAccessFailure?.title ?? "",
                isPresented: gate(
                    Binding(get: { fileAccessFailure != nil }, set: { if !$0 { fileAccessFailure = nil } }), inResultsSheet
                ),
                presenting: fileAccessFailure
            ) { _ in
                Button("OK", role: .cancel) {}
            } message: { failure in
                Text(failure.message)
            }
            .alert(String(localized: "Write Query Blocked"), isPresented: gate($showWriteBlockedAlert, inResultsSheet)) {
                Button("OK", role: .cancel) {}
            } message: {
                Text("This connection is in read-only mode. Write queries are not allowed.")
            }
            .alert(String(localized: "Query Blocked"), isPresented: gate($showFunctionBlockedAlert, inResultsSheet)) {
                Button("OK", role: .cancel) {}
            } message: {
                Text("This query calls a function that can change data, which Read-Only does not run. Switch Safe Mode to \(SafeModeTile.askFirst.title(proof: .current)) to run it.")
            }
            .confirmationDialog(
                pendingQuery?.writes == false
                    ? String(localized: "Run Query?")
                    : ConfirmationText.writeQueryTitle(coordinator.displayName),
                isPresented: gate($showQueryConfirmation, inResultsSheet),
                titleVisibility: .visible,
                presenting: pendingQuery
            ) { pending in
                if pending.writes {
                    Button(String(localized: "Run"), role: .destructive) { runConfirmed(pending) }
                } else {
                    Button(String(localized: "Run")) { runConfirmed(pending) }
                }
            } message: { pending in
                if let line = pending.writeLine {
                    Text(verbatim: line)
                } else {
                    Text("This connection's Safe Mode asks before every statement.")
                }
            }
            .sheet(item: gate($savedQuerySQL, inResultsSheet)) { item in
                SavedQueriesSheet(sql: item.sql, connectionId: connectionId)
            }
            .confirmationDialog(
                String(localized: "Clear Query"),
                isPresented: gate($showClearConfirmation, inResultsSheet),
                titleVisibility: .visible
            ) {
                Button(String(localized: "Clear"), role: .destructive) {
                    query = ""
                    viewModel.reset()
                    appError = nil
                    executionTime = nil
                }
            } message: {
                Text("Query text and results will be cleared.")
            }
    }

    private func gate(_ flag: Binding<Bool>, _ inResultsSheet: Bool) -> Binding<Bool> {
        Binding(
            get: { flag.wrappedValue && inResultsSheet == presentsResultsSheet },
            set: { flag.wrappedValue = $0 }
        )
    }

    private func gate<Item>(_ item: Binding<Item?>, _ inResultsSheet: Bool) -> Binding<Item?> {
        Binding(
            get: { inResultsSheet == presentsResultsSheet ? item.wrappedValue : nil },
            set: { item.wrappedValue = $0 }
        )
    }

    // MARK: - Layout

    private var placesResultsInSheet: Bool {
        duoWidthClass == .compact
    }

    private var presentsResultsSheet: Bool {
        placesResultsInSheet && showsResults
    }

    private func revealResults() {
        if placesResultsInSheet { showsResults = true }
    }

    private var resultsSheetBinding: Binding<Bool> {
        Binding(get: { presentsResultsSheet }, set: { showsResults = $0 })
    }

    // The editor keeps one place in the tree whatever the width, so a resize never rebuilds the text view and its Undo.
    // In compact width the run bar sits above the editor, where a results sheet at half height leaves it in reach.
    private var editorLayout: some View {
        VStack(spacing: 0) {
            if placesResultsInSheet {
                actionBar
                Divider()
            }
            editorSection
            if !placesResultsInSheet {
                actionBar
                Divider()
                resultsPane
            }
        }
    }

    private var resultsSheet: some View {
        NavigationStack {
            resultsPane
                .onAppear { coversEditorWithRow = false }
                .onDisappear { coversEditorWithRow = true }
                .navigationTitle(isSelecting ? selectionTitle : Text("Results"))
                .navigationBarTitleDisplayMode(.inline)
                .toolbar {
                    if isSelecting {
                        selectionToolbar
                    } else {
                        ToolbarItem(placement: .cancellationAction) {
                            CloseButton { showsResults = false }
                        }
                        if hasResultRows {
                            ToolbarItem(placement: .topBarTrailing) {
                                Menu {
                                    resultsMenuItems
                                } label: {
                                    Label("More", systemImage: ToolbarSymbols.more())
                                }
                            }
                        }
                    }
                }
        }
        .presentationDetents([.medium, .large])
        .presentationBackgroundInteraction(.enabled(upThrough: .medium))
        .presentationContentInteraction(.scrolls)
        .presentationDragIndicator(.visible)
    }

    private var selectionTitle: Text {
        Text("^[\(viewModel.selection.count) Row](inflect: true) Selected")
    }

    private var hasResultRows: Bool {
        !viewModel.window.isEmpty
    }

    // The results and what they present travel together, below the editor or in the sheet.
    private var resultsPane: some View {
        resultSection
            .shareSheet(for: $sharedRow)
            .sheet(item: $exportItem) { item in
                MobileExportSheet(
                    input: item.input,
                    environment: .live(connectionManager: appState.connectionManager, coordinator: coordinator)
                )
            }
            .alert(
                String(localized: "Cannot Export"),
                isPresented: Binding(
                    get: { resultsExportError != nil },
                    set: { if !$0 { resultsExportError = nil } }
                ),
                presenting: resultsExportError
            ) { _ in
                Button("OK", role: .cancel) {}
            } message: { error in
                Text(verbatim: error.localizedDescription)
            }
    }

    // MARK: - Editor

    private var duoWidthClass: DuoWidthClass {
        horizontalSizeClass == .regular ? .regular : .compact
    }

    private var editorMaxHeight: CGFloat {
        DuoLayoutResolver.editorMaxHeight(
            for: DuoLayoutContext(
                size: containerSize,
                widthClass: duoWidthClass,
                showsResult: viewModel.hasOutcome || appError != nil
            )
        )
    }

    private var editorSection: some View {
        SQLHighlightTextView(
            text: $query, isFocused: $editorFocused, handle: editorHandle, completion: completion,
            offersKeywordKeys: databaseType.speaksSQL, hidesKeyboardKeys: hasHardwareKeyboard
        )
        .frame(minHeight: 80, maxHeight: placesResultsInSheet ? .infinity : editorMaxHeight)
    }

    private var actionBar: some View {
        runActionBar
    }

    private var runActionBar: some View {
        Group {
            if dynamicTypeSize.isAccessibilitySize {
                VStack(alignment: .leading, spacing: 8) {
                    runBarLeading
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: 8) { runBarButtons(runShowsTitle: true) }
                        // A title without the room for it breaks into letters.
                        HStack(spacing: 8) { runBarButtons(runShowsTitle: false) }
                    }
                }
            } else {
                HStack(spacing: 8) {
                    runBarLeading
                    runBarButtons(runShowsTitle: true)
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }

    @ViewBuilder
    private var runBarLeading: some View {
        if showsInsertSelect {
            insertSelectMenu
        } else {
            runStatus
        }
    }

    @ViewBuilder
    private func runBarButtons(runShowsTitle: Bool) -> some View {
        Spacer(minLength: 0)

        if placesResultsInSheet, !showsResults, viewModel.hasOutcome || appError != nil || isExecuting {
            Button {
                showsResults = true
            } label: {
                Label("Show Results", systemImage: "tablecells")
            }
            .labelStyle(.iconOnly)
            .buttonStyle(.bordered)
        }

        queryMenu

        if isExecuting {
            Button {
                stop()
            } label: {
                Label(String(localized: "Stop"), systemImage: "stop.fill")
            }
            .labelStyle(.iconOnly)
            .buttonStyle(.bordered)
        }

        if runShowsTitle {
            runButton
        } else {
            runButton.labelStyle(.iconOnly)
        }
    }

    // Run runs the statement at the cursor; its menu holds Run All, the one other way to run.
    private var runButton: some View {
        Menu {
            Button {
                runAtCursor(dismissingKeyboard: true)
            } label: {
                Label(runAtCursorTitle, systemImage: "play")
            }
            Button {
                runAllStatements(dismissingKeyboard: true)
            } label: {
                Label("Run All Statements", systemImage: "play.square.stack")
            }
        } label: {
            Label(String(localized: "Run"), systemImage: "play.fill")
        } primaryAction: {
            runAtCursor(dismissingKeyboard: true)
        }
        .menuStyle(.button)
        .buttonStyle(.borderedProminent)
        .disabled(!canRun)
        .accessibilityHint(Text("Runs the statement at the cursor, or the selected text."))
    }

    @ViewBuilder
    private var runStatus: some View {
        Group {
            if let runNote = editorHandle.runNote {
                Text(verbatim: runNote)
            } else if isExecuting, let startTime = executionStartTime {
                TimelineView(.periodic(from: startTime, by: 0.1)) { context in
                    let elapsed = context.date.timeIntervalSince(startTime)
                    Text(verbatim: CountText.elapsed(elapsed))
                }
            } else if let time = executionTime {
                if resultRowCount > 0 {
                    Text(verbatim: CountText.rows(resultRowCount, took: time))
                } else {
                    Text(verbatim: CountText.duration(time))
                }
            }
        }
        .font(.footnote)
        .foregroundStyle(.secondary)
        .monospacedDigit()
        .lineLimit(dynamicTypeSize.isAccessibilitySize ? nil : 2)
    }

    // An empty buffer only: a template never lands over text the person wrote.
    private var showsInsertSelect: Bool {
        offersInsertSelect && !isExecuting && !query.contains { !$0.isWhitespace }
    }

    private var insertSelectMenu: some View {
        Menu {
            insertSelectItems
        } label: {
            Label("Insert SELECT", systemImage: "text.insert")
        }
        .menuStyle(.button)
        .buttonStyle(.bordered)
    }

    private var offersInsertSelect: Bool {
        databaseType.speaksSQL && !tables.isEmpty
    }

    private var insertSelectItems: some View {
        let oracleRelease = SQLBuilder.oracleRelease(of: session?.driver)
        return ForEach(tables) { table in
            if let template = QueryTemplate.selectAll(
                table: table.name, schema: activeSchema, type: databaseType, oracleRelease: oracleRelease
            ) {
                Button(table.name) {
                    add(template)
                }
            }
        }
    }

    // A template or history entry: Undo takes it back, so an editor not in the window yet takes it when it shows.
    private func add(_ text: String) {
        guard editorHandle.isInWindow else {
            deferredAdds.append(text)
            return
        }
        applyAdd(text)
    }

    private func applyAdd(_ text: String) {
        guard !editorHandle.add(text) else { return }
        let edit = QueryTextInsertion.edit(
            adding: text, to: query, databaseType: databaseType, session: editorHandle.sessionFacts
        )
        query = QueryTextInsertion.applying(edit, to: query)
    }

    private func stop() {
        executeTask?.cancel()
        viewModel.stop()
        Task { try? await session?.driver.cancelCurrentQuery() }
    }

    // The actions hold closures, so this is what decides when the menu needs them again.
    private var menuSignature: [String] {
        guard let menuActions else { return [] }
        return [menuActions.canRun, menuActions.isExecuting, menuActions.canSave, menuActions.isCovered].map { String($0) }
    }

    private var menuActions: QueryEditorActions? {
        let isShown = isOnScreen && !(presentsResultsSheet && coversEditorWithRow)
        guard QueryEditorActions.publishes(isOnScreen: isShown, detail: coordinator.detail) else {
            return nil
        }
        return QueryEditorActions(
            canRun: canRun,
            isExecuting: isExecuting,
            canSave: canSaveQuery,
            isCovered: presentsResultsSheet || savedQuerySQL != nil || sharedRow != nil || exportItem != nil,
            run: { runAtCursor(dismissingKeyboard: false) },
            runAll: { runAllStatements(dismissingKeyboard: false) },
            stop: { stop() },
            save: { saveQuery() },
            clear: { showClearConfirmation = true }
        )
    }

    private var canSaveQuery: Bool {
        query.contains { !$0.isWhitespace } && appState.savedQueries.status == .ready
    }

    private func saveQuery() {
        savedQuerySQL = SavedQueryDraft.savableSQL(from: query).map(SavedQuerySQL.init)
    }

    private var canRun: Bool {
        !isExecuting && session != nil && coordinator.runRefusal == nil && !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private var runAtCursorTitle: String {
        editorHandle.hasSelection ? String(localized: "Run Selection") : String(localized: "Run Statement")
    }

    // MARK: - Results

    private var resultSection: some View {
        Group {
            if isExecuting {
                VStack(spacing: 12) {
                    ProgressView()
                    Text(verbatim: viewModel.progressMessage)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let appError {
                errorView(appError)
            } else if !viewModel.hasOutcome {
                ContentUnavailableView {
                    Label("Run a Query", systemImage: "terminal")
                } description: {
                    if databaseType.speaksSQL {
                        Text("Write a statement, then choose Run. Results show here.")
                    } else {
                        Text("Write a query, then choose Run. Results show here.")
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if viewModel.columns.isEmpty || viewModel.window.isEmpty && !runCompleted {
                commandOutcomeView
            } else if viewModel.window.isEmpty {
                VStack(spacing: 0) {
                    resultNotices(includesTruncation: false)
                    ContentUnavailableView(
                        "No Results",
                        systemImage: "tray",
                        description: Text("The query returned no rows.")
                    )
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            } else {
                VStack(spacing: 0) {
                    resultNotices(includesTruncation: true)
                    resultRows
                }
            }
        }
    }

    private func errorView(_ appError: AppError) -> some View {
        let isScriptFailure = isScriptFailure
        return ScrollView {
            VStack(alignment: .leading, spacing: 6) {
                HStack(alignment: .top, spacing: 8) {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(.red)
                        .accessibilityHidden(true)
                    Text(verbatim: isScriptFailure ? viewModel.interruptionHeadline ?? appError.message : appError.message)
                        .font(.system(.footnote, design: .monospaced))
                        .foregroundStyle(.red)
                }
                if isScriptFailure, let note = viewModel.standingWorkNote {
                    Text(verbatim: note)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .padding(.leading, 28)
                }
                if isScriptFailure, let sql = viewModel.failedSQL {
                    Text(verbatim: sql)
                        .font(.system(.caption, design: .monospaced))
                        .foregroundStyle(.secondary)
                        .lineLimit(3)
                        .textSelection(.enabled)
                        .padding(.leading, 28)
                }
                if let recovery = appError.recovery {
                    Text(verbatim: recovery)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .padding(.leading, 28)
                }
                if let offer = FileAccessOffer(appError.underlying, openedBy: coordinator.connection) {
                    Button("Allow File Access…") {
                        fileAccessOffer = offer
                    }
                    .buttonStyle(.bordered)
                    .padding(.leading, 28)
                    .padding(.top, 4)
                }
                if let range = failedStatementRange(isScriptFailure: isScriptFailure) {
                    Button("Show in Editor") {
                        showInEditor(range)
                    }
                    .buttonStyle(.bordered)
                    .padding(.leading, 28)
                    .padding(.top, 4)
                }
            }
            .padding()
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    // The failed statement as it stands in the editor now; an edit since the run that changed it shows nothing.
    private func failedStatementRange(isScriptFailure: Bool) -> NSRange? {
        guard isScriptFailure, let sql = viewModel.failedSQL?.trimmingCharacters(in: .whitespacesAndNewlines),
              !sql.isEmpty else { return nil }
        let range = (query as NSString).range(of: sql)
        return range.location == NSNotFound ? nil : range
    }

    private func showInEditor(_ range: NSRange) {
        showsResults = false
        editorHandle.select(range, onceTextIs: query)
        editorFocused = true
    }

    /// The error on screen is the run's own only while the view model still holds the failure that produced it.
    private var isScriptFailure: Bool {
        guard case .error = viewModel.phase else { return false }
        return viewModel.interruption != nil
    }

    private var runCompleted: Bool {
        QueryExecutionOutcome(phase: viewModel.phase) == .completed
    }

    /// A statement that returns no rows still ran, so it gets an outcome of its own rather than the empty placeholder.
    private var commandOutcomeView: some View {
        let outcome = QueryExecutionOutcome(phase: viewModel.phase)
        let completed = outcome == .completed
        return VStack(spacing: 8) {
            Image(systemName: completed ? "checkmark.circle.fill" : "stop.circle.fill")
                .font(.largeTitle)
                .foregroundStyle(completed ? Color.green : Color.secondary)
                .accessibilityHidden(true)
            Text(verbatim: completed
                ? viewModel.commandMessage
                : viewModel.interruptionHeadline ?? outcome.historyMessage ?? viewModel.commandMessage)
                .font(.body)
                .multilineTextAlignment(.center)
            if let detail = completed ? viewModel.scriptSummary : viewModel.standingWorkNote {
                Text(verbatim: detail)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
        }
        .padding()
        .accessibilityElement(children: .combine)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    @ViewBuilder
    private func resultNotices(includesTruncation: Bool) -> some View {
        if let headline = viewModel.interruptionHeadline {
            noticeBanner(
                [headline, viewModel.standingWorkNote].compactMap { $0 }.joined(separator: " "),
                systemImage: "stop.circle.fill",
                tint: .secondary
            )
            Divider()
        } else if includesTruncation, let message = viewModel.truncationMessage {
            noticeBanner(message, systemImage: "exclamationmark.triangle.fill", tint: .orange)
            Divider()
        }
        if includesTruncation, let notice = viewModel.longValuesNotice {
            noticeBanner(notice, systemImage: "info.circle.fill", tint: .secondary)
            Divider()
        }
        if let summary = viewModel.scriptSummary {
            noticeBanner(summary, systemImage: "checkmark.circle.fill", tint: .green)
            Divider()
        }
    }

    private func noticeBanner(_ message: String, systemImage: String, tint: Color) -> some View {
        HStack(spacing: 8) {
            Image(systemName: systemImage)
                .foregroundStyle(tint)
                .accessibilityHidden(true)
            Text(verbatim: message)
                .font(.caption)
                .foregroundStyle(.secondary)
            Spacer()
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
    }

    private var rowLayout: RowLayout {
        RowLayout.resolved(preferred: preferredLayout, widthClass: horizontalSizeClass)
    }

    @ViewBuilder
    private var resultRows: some View {
        switch rowLayout {
        case .cards: resultList
        case .grid: resultGrid
        }
    }

    private var resultGrid: some View {
        let columns = viewModel.columns
        let window = viewModel.window
        let highlightedRow = highlightedRow
        return RowGrid(
            columns: columns,
            window: window,
            keyColumn: RowKey.columnIndex(columns: columns, primaryKeys: []),
            selectedRows: isSelecting ? viewModel.selection.rows : nil,
            openRow: highlightedRow,
            firstRowNumber: window.firstAbsoluteIndex + 1,
            columnWidths: $resultColumnWidths
        ) { index, column in
            resultCellMenu(columns: columns, rowIndex: index, column: column)
        } rowPreview: { index in
            let rows = window.rows
            resultRowCard(columns: columns, row: rows.indices.contains(index) ? rows[index].displayValues() : [])
                .padding()
                .frame(maxWidth: 360, alignment: .leading)
        } row: { index, line in
            if let isSelected = viewModel.selection.pick(of: index) {
                Button {
                    viewModel.selection.toggle(index)
                } label: {
                    line
                }
                .accessibilityAddTraits(isSelected ? .isSelected : [])
            } else {
                resultRowOpener(index: index, isOpen: index == highlightedRow) { line }
                    .hoverEffect()
                    .accessibilityActions { copyShareRowActions(columns: columns, rowIndex: index) }
            }
        }
    }

    private var resultList: some View {
        let columns = viewModel.columns
        let rows = viewModel.window.rows
        let highlightedRow = highlightedRow
        @Bindable var viewModel = viewModel
        return List(selection: RowSelectionBinding.rows($viewModel.selection)) {
            ForEach(rows.indices, id: \.self) { rowIndex in
                let card = resultRowCard(columns: columns, row: rows[rowIndex].displayValues())
                // In Select mode the row is the card alone, which edit mode picks; a disabled link would draw it dimmed.
                Group {
                    if viewModel.selection.opensRowDetail {
                        resultRowOpener(index: rowIndex, isOpen: rowIndex == highlightedRow) { card }
                    } else {
                        card
                    }
                }
                .listRowBackground(rowIndex == highlightedRow ? selectedRowFill : nil)
                .contextMenu {
                    resultRowContextMenu(columns: columns, rowIndex: rowIndex)
                }
            }
        }
        .listStyle(.plain)
        .environment(\.editMode, RowSelectionBinding.editMode($viewModel.selection))
    }

    // The table screen's selection chrome: Select All and Done above, Export and Copy below.
    @ToolbarContentBuilder
    private var selectionToolbar: some ToolbarContent {
        if isSelecting {
            ToolbarItem(placement: .topBarLeading) {
                let count = viewModel.window.count
                let selectsAll = viewModel.selection.selectsAll(of: count)
                Button(selectsAll ? String(localized: "Deselect All") : String(localized: "Select All")) {
                    if selectsAll {
                        viewModel.selection.clearRows()
                    } else {
                        viewModel.selection.selectAll(count: count)
                    }
                }
            }
            ToolbarItem(placement: .topBarTrailing) {
                Button {
                    viewModel.selection.end()
                } label: {
                    Label("Done", systemImage: "checkmark")
                }
            }
            ToolbarItemGroup(placement: .bottomBar) {
                let indices = viewModel.selection.indices(within: viewModel.window.count)
                Button {
                    presentSelectionExport(indices)
                } label: {
                    Label("Export", systemImage: "square.and.arrow.up")
                }
                .disabled(indices.isEmpty || !canExport)
                Spacer()
                Menu {
                    ForEach(ExportFormat.offered(for: databaseType)) { format in
                        Button(format.rawValue) { copySelection(indices, as: format) }
                    }
                } label: {
                    Label("Copy", systemImage: "doc.on.doc")
                }
                .disabled(indices.isEmpty || isExportingResults)
            }
        }
    }

    // No table, so nothing to edit; the engine's type and session decide how a copied row quotes and escapes.
    private func resultRowDetail(index: Int) -> RowDetailViewModel {
        RowDetailViewModel(
            columns: viewModel.columns,
            rows: viewModel.window.rows,
            initialIndex: index,
            session: session,
            databaseType: databaseType
        )
    }

    private func resultRowCard(columns: [ColumnInfo], row: [String?]) -> some View {
        RowCard(
            columns: columns,
            columnDetails: [],
            row: row,
            previewFieldCount: DuoLayoutResolver.previewFieldCount(for: duoWidthClass)
        )
    }

    @ViewBuilder
    private func resultCellMenu(columns: [ColumnInfo], rowIndex: Int, column: Int) -> some View {
        let rows = viewModel.window.rows
        let row = rows.indices.contains(rowIndex) ? rows[rowIndex] : Row(cells: [])
        let cells = row.cells
        RowGridCellCommands.buttons(columns: columns, cells: cells, column: column)
        Divider()
        copyShareRowMenu(columns: columns, row: row)
    }

    @ViewBuilder
    private func resultRowContextMenu(columns: [ColumnInfo], rowIndex: Int) -> some View {
        let rows = viewModel.window.rows
        let row = rows.indices.contains(rowIndex) ? rows[rowIndex] : Row(cells: [])
        let cells = row.cells
        // The value at the top of the card. A card has no value under the finger, so the command names the column.
        if case .text(let value)? = cells.first, let column = columns.first {
            Button(String(format: String(localized: "Copy %@"), column.name), systemImage: "doc.on.doc") {
                ClipboardExporter.copyToClipboard(value)
            }
        }
        copyShareRowMenu(columns: columns, row: row)
    }

    @ViewBuilder
    private func copyShareRowMenu(columns: [ColumnInfo], row: Row) -> some View {
        if ClipboardExporter.incompleteColumns(columns: columns, cells: row.cells).isEmpty {
            Section("Row") {
                CopyShareMenu(databaseType: databaseType, shared: $sharedRow) { format in
                    try rowText(columns: columns, row: row, as: format)
                }
            }
        }
    }

    // The same commands, flat: a list of actions has no submenus.
    @ViewBuilder
    private func copyShareRowActions(columns: [ColumnInfo], rowIndex: Int) -> some View {
        let rows = viewModel.window.rows
        let row = rows.indices.contains(rowIndex) ? rows[rowIndex] : Row(cells: [])
        let cells = row.cells
        if ClipboardExporter.incompleteColumns(columns: columns, cells: cells).isEmpty {
            let formats = ExportFormat.offered(for: databaseType)
            ForEach(formats) { format in
                Button(format.copyRowTitle) {
                    guard let text = try? rowText(columns: columns, row: row, as: format) else { return }
                    ClipboardExporter.copyToClipboard(text)
                }
            }
            ForEach(formats) { format in
                Button(format.shareRowTitle) {
                    sharedRow = (try? rowText(columns: columns, row: row, as: format)).map { SharedText(text: $0) }
                }
            }
        }
    }

    private func rowText(columns: [ColumnInfo], row: Row, as format: ExportFormat) throws -> String {
        try ClipboardExporter.exportRow(
            columns: columns, cells: row.cells, valueTypes: row.valueTypes,
            format: format,
            databaseType: databaseType, driver: coordinator.session?.driver
        )
    }

    // MARK: - Query Menu

    // Save Query and Clear Query; Run All lives in Run's menu, and the template in Insert SELECT and New Query from Table.
    private var queryMenu: some View {
        Menu {
            Button {
                saveQuery()
            } label: {
                Label("Save Query…", systemImage: "star")
            }
            .disabled(!canSaveQuery)

            Button(role: .destructive) {
                showClearConfirmation = true
            } label: {
                Label("Clear Query…", systemImage: "trash")
            }

            // The run bar offers it only on an empty editor; here it adds after the text already written.
            if offersInsertSelect {
                Menu {
                    insertSelectItems
                } label: {
                    Label("Insert SELECT", systemImage: "text.insert")
                }
                .disabled(isExecuting)
            }

            if !placesResultsInSheet, hasResultRows {
                Section("Results") {
                    resultsMenuItems
                }
            }
        } label: {
            Label("More", systemImage: "ellipsis")
        }
        .labelStyle(.iconOnly)
        .menuStyle(.button)
        .buttonStyle(.bordered)
    }

    @ViewBuilder
    private var resultsMenuItems: some View {
        Button {
            viewModel.selection.begin()
        } label: {
            Label("Select Rows", systemImage: "checklist")
        }
        .disabled(isExecuting)
        RowLayoutPicker(widthClass: horizontalSizeClass)
        if canExport {
            Button {
                presentResultsExport()
            } label: {
                Label("Export Results…", systemImage: "square.and.arrow.up.on.square")
            }
            .disabled(isExecuting)
        }
        CopyShareMenu(databaseType: databaseType, shared: $sharedRow) { format in
            try await exportedResults(as: format)
        }
        .disabled(isExportingResults)
    }

    // Shows why on the screen before it throws.
    private func exportedResults(as format: ExportFormat) async throws -> String {
        isExportingResults = true
        defer { isExportingResults = false }
        do {
            return try await viewModel.exportResults(
                as: format, databaseType: databaseType, driver: coordinator.session?.driver,
                availableBytes: MemoryPressureMonitor.shared.availableMemoryBytes()
            )
        } catch let error as CancellationError {
            throw error
        } catch {
            resultsExportError = error
            throw error
        }
    }

    // MARK: - Export and Selection

    private func exportInput(title: String, scope: ExportScopeOption) -> MobileExportInput {
        MobileExportInput(
            title: title,
            fileName: String(localized: "Query Results"),
            connectionId: connectionId,
            databaseType: databaseType,
            database: coordinator.activeDatabase.isEmpty ? nil : coordinator.activeDatabase,
            schema: activeSchema,
            safeModeLevel: safeModeLevel,
            scopes: [scope]
        )
    }

    private func presentResultsExport() {
        do {
            let scope = try QueryResultsExport.resultScope(viewModel, databaseType: databaseType, coordinator: coordinator)
            exportItem = MobileExportItem(input: exportInput(title: String(localized: "Export Results"), scope: scope))
        } catch {
            resultsExportError = error
        }
    }

    private func presentSelectionExport(_ indices: [Int]) {
        do {
            let scope = try QueryResultsExport.selectionScope(
                columns: viewModel.columns, rows: viewModel.window.rows, indices: indices
            )
            exportItem = MobileExportItem(input: exportInput(title: String(localized: "Export Rows"), scope: scope))
        } catch {
            resultsExportError = error
        }
    }

    private func copySelection(_ indices: [Int], as format: ExportFormat) {
        guard !isExportingResults else { return }
        let rows = viewModel.window.rows
        let picked = indices.filter(rows.indices.contains).map { rows[$0] }
        let columns = viewModel.columns
        let databaseType = databaseType
        let driver = coordinator.session?.driver
        isExportingResults = true
        Task {
            defer { isExportingResults = false }
            do {
                ClipboardExporter.copyToClipboard(try await QueryResultsExport.clipboardText(
                    picked, columns: columns, format: format, databaseType: databaseType, driver: driver
                ))
            } catch {
                resultsExportError = error
            }
        }
    }

    // MARK: - Execution

    private func runAtCursor(dismissingKeyboard: Bool) {
        let target = editorHandle.runTarget()
        if dismissingKeyboard { editorHandle.endEditing() }
        switch target {
        case .selection(let text), .statement(let text, _):
            executeTask = Task { await executeQuery(text) }
        case .nothing:
            editorHandle.noteNothingToRun()
            hapticError.toggle()
        }
    }

    private func runAllStatements(dismissingKeyboard: Bool) {
        if dismissingKeyboard { editorHandle.endEditing() }
        executeTask = Task { await executeQuery(query) }
    }

    private func executeQuery(_ text: String) async {
        guard !isExecuting else { return }
        let trimmed = QueryScript.trimmed(text, databaseType: databaseType)
        guard !trimmed.isEmpty else { return }
        guard let session else { return }
        // Text that is only comments plans to nothing under any session setting, so this needs no driver round trip.
        let outline = QueryScript.plan(
            trimmed, databaseType: databaseType, sendsBatchesWhole: session.driver.sendsBatchesWhole
        )
        guard !outline.isEmpty else {
            reportNothingToRun()
            return
        }

        let facts = await session.driver.sessionLexicalFacts()
        let writes = SQLWriteClassifier.isWriteQuery(trimmed, databaseType: databaseType, session: facts)
        let readOnlyMode = await ReadOnlyFunctionGuard.runsInReadOnlyMode(
            writes: writes, level: safeModeLevel, driver: session.driver
        )
        if writes {
            switch safeModeLevel.writePermission {
            case .blocked:
                showWriteBlockedAlert = true
                return
            case .requiresConfirmation:
                askToRun(ConfirmedQuery(
                    sql: trimmed,
                    writeLine: ConfirmationText.writeQueryLine(of: outline, databaseType: databaseType, session: facts)
                ))
                return
            case .proceed:
                break
            }
        } else if await refusesRead(trimmed, on: session, enforcesReadOnlyMode: readOnlyMode) {
            showFunctionBlockedAlert = true
            return
        } else if safeModeLevel.confirmsReads {
            askToRun(ConfirmedQuery(sql: trimmed, writeLine: nil))
            return
        }

        await executeQueryDirect(trimmed, enforcesReadOnly: readOnlyMode)
    }

    private func askToRun(_ query: ConfirmedQuery) {
        pendingQuery = query
        showQueryConfirmation = true
    }

    // Another window or a sync pull can make the connection Read-Only while the dialog or the proof is up, so the
    // level's guards run again once both are done.
    private func runConfirmed(_ query: ConfirmedQuery) {
        executeTask = Task {
            if query.writes, safeModeLevel.blocksWrites {
                showWriteBlockedAlert = true
                return
            }
            let proof = await SafeModeProof().check(under: safeModeLevel)
            guard proof == .passed else {
                if let error = proof.error { appError = error }
                return
            }
            guard let session else { return }
            if query.writes {
                guard !safeModeLevel.blocksWrites else {
                    showWriteBlockedAlert = true
                    return
                }
                await executeQueryDirect(query.sql, enforcesReadOnly: false)
                return
            }
            let readOnlyMode = await ReadOnlyFunctionGuard.runsInReadOnlyMode(
                writes: false, level: safeModeLevel, driver: session.driver
            )
            guard !(await refusesRead(query.sql, on: session, enforcesReadOnlyMode: readOnlyMode)) else {
                showFunctionBlockedAlert = true
                return
            }
            await executeQueryDirect(query.sql, enforcesReadOnly: readOnlyMode)
        }
    }

    // A function call can write, so Read-Only lets a read through only where the session refuses writes itself.
    private func refusesRead(_ sql: String, on session: ConnectionSession, enforcesReadOnlyMode: Bool) async -> Bool {
        if ReadOnlyFunctionGuard.refuses(
            sql, databaseType: databaseType, level: safeModeLevel, enforcesReadOnlyMode: enforcesReadOnlyMode,
            session: await session.driver.sessionLexicalFacts()
        ) {
            return true
        }
        return await refusesBareFunctionName(sql, on: session)
    }

    // Read on the session itself, whose current schema the query resolves its names in.
    private func refusesBareFunctionName(_ sql: String, on session: ConnectionSession) async -> Bool {
        let transactions = appState.sessionTransactions
        let connectionId = connectionId
        let driver = session.driver
        return await ReadOnlyFunctionGuard.refusesBareName(
            sql,
            databaseType: databaseType,
            level: safeModeLevel,
            connectionId: connectionId,
            schema: activeSchema
        ) { query in
            try await transactions.track(connectionId, reading: true) { try await driver.execute(query: query).rows }
        }
    }

    // Claimed before the first await, so a second Run while the session reports how it reads literals starts nothing.
    private func executeQueryDirect(_ trimmed: String, enforcesReadOnly: Bool) async {
        guard let session, !isExecuting else { return }
        // A run with a `USE` in any window holds the session until the picker follows it, and an import until it ends.
        if let refusal = coordinator.runRefusal {
            appError = refusal
            revealResults()
            return
        }

        isExecuting = true
        // Here rather than on a change of isExecuting: a fast run ends before any update sees it running.
        revealResults()
        let movesDatabase = coordinator.beginDatabaseMove(ifRunning: trimmed)
        let startedAt = Date()
        executionStartTime = startedAt
        appError = nil
        editorHandle.clearRunNote()

        await completion.finishColumnReads()
        let script = await plan(trimmed, on: session)
        guard !script.isEmpty else {
            if movesDatabase { coordinator.endDatabaseMove() }
            isExecuting = false
            completion.reopenColumnReads()
            executionStartTime = nil
            reportNothingToRun()
            return
        }

        let token = await appState.queryActivities.start(
            connectionId: connectionId,
            connectionName: coordinator.displayName,
            query: trimmed,
            startedAt: startedAt
        )

        // A write another window started before this run lands where it was aimed before the run can move the session.
        if movesDatabase { await appState.sessionTransactions.statementsFinished(for: connectionId) }
        let holdsCatalog = SessionLocalStatements.changesDatabases(trimmed, databaseType: databaseType)
        if holdsCatalog { await appState.connectionManager.holdCatalogConnections(for: connectionId) }
        // Waited on before the Stop check, and nothing suspends from here until `track` marks the session busy, which
        // keeps a new list reload off it.
        await appState.catalogChanges.sessionReadsFinished(for: connectionId)
        guard !Task.isCancelled else {
            if movesDatabase { coordinator.endDatabaseMove() }
            if holdsCatalog { appState.connectionManager.releaseCatalogConnections(for: connectionId) }
            recordHistory(query: trimmed, outcome: .stopped, errorMessage: QueryExecutionOutcome.stopped.historyMessage)
            isExecuting = false
            completion.reopenColumnReads()
            executionStartTime = nil
            await appState.queryActivities.end(token: token, outcome: .stopped)
            return
        }

        // Another window may have begun a run with a `USE` while this one planned; nothing suspends from here to `track`.
        guard movesDatabase || !coordinator.isDatabaseMoving else {
            if holdsCatalog { appState.connectionManager.releaseCatalogConnections(for: connectionId) }
            appError = ConnectionCoordinator.databaseMovingRefusal
            isExecuting = false
            completion.reopenColumnReads()
            executionStartTime = nil
            await appState.queryActivities.end(token: token, outcome: QueryExecutionOutcome.failed.activityOutcome)
            return
        }

        let progressUpdater = startActivityProgressUpdater(token: token)

        let placement = coordinator.tablePlacement
        do {
            try await coordinator.track(
                marksSession: false,
                failed: { _ in QueryExecutionOutcome(phase: viewModel.phase) == .failed },
                rolledBack: { _ in viewModel.ranTransactionRollBack }
            ) {
                await viewModel.run(driver: session.driver, script: script, enforcesReadOnly: enforcesReadOnly, placement: placement)
            }
        } catch {
            // An import took the session after the check above; nothing ran.
            progressUpdater.cancel()
            if movesDatabase { coordinator.endDatabaseMove() }
            if holdsCatalog { appState.connectionManager.releaseCatalogConnections(for: connectionId) }
            appError = ConnectionCoordinator.refusal(for: error)
            isExecuting = false
            completion.reopenColumnReads()
            executionStartTime = nil
            await appState.queryActivities.end(token: token, outcome: QueryExecutionOutcome.failed.activityOutcome)
            return
        }

        progressUpdater.cancel()
        // Released before the change posts, so the reload it starts can open a catalog connection again.
        if holdsCatalog { appState.connectionManager.releaseCatalogConnections(for: connectionId) }
        let move = postCatalogChanges(on: session)
        let follow = Task {
            await coordinator.followSessionPlacement(after: move)
            if movesDatabase { coordinator.endDatabaseMove() }
        }
        // The follow waits for a statement Stop ended to return, which the run's end must not; Run stays off until the
        // move lands. A plugin driver's read waits for its stopped request too.
        let stopped = QueryExecutionOutcome(phase: viewModel.phase) == .stopped
        if !stopped, !(session.driver is PluginBackedDriver) { await follow.value }
        let phase = viewModel.phase
        let outcome = QueryExecutionOutcome(phase: phase)

        // A stopped request may still hold the driver, and reading the session would wait for the statement Stop ends.
        if outcome == .completed || outcome == .failed, coordinator.session?.driver === session.driver {
            editorHandle.sessionFacts = await session.driver.sessionLexicalFacts()
        }

        if case .error(let err) = phase {
            appError = err
            hapticError.toggle()
            recordHistory(
                query: trimmed,
                outcome: outcome,
                errorMessage: viewModel.interruptionSummary ?? err.localizedDescription
            )
        } else {
            executionTime = viewModel.executionTime
            if outcome == .completed {
                hapticSuccess.toggle()
                Telemetry.shared.queryExecuted(databaseType: databaseType.rawValue)
            }
            recordHistory(
                query: trimmed,
                outcome: outcome,
                errorMessage: viewModel.interruptionSummary ?? outcome.historyMessage
            )
        }

        isExecuting = false
        completion.reopenColumnReads()
        executionStartTime = nil

        await appState.queryActivities.end(token: token, outcome: outcome.activityOutcome)
    }

    private func plan(_ text: String, on session: ConnectionSession) async -> QueryScript {
        QueryScript.plan(
            text,
            databaseType: databaseType,
            sendsBatchesWhole: session.driver.sendsBatchesWhole,
            session: await session.driver.sessionLexicalFacts()
        )
    }

    /// Text that holds only comments reaches no driver, so the tap still gets an answer.
    private func reportNothingToRun() {
        viewModel.reset()
        executionTime = nil
        appError = AppError(
            category: .query,
            title: String(localized: "Nothing to Run"),
            message: String(localized: "There is no statement to run."),
            recovery: nil,
            underlying: nil
        )
    }

    private func recordHistory(query: String, outcome: QueryExecutionOutcome, errorMessage: String?) {
        let item = QueryHistoryItem(
            query: query,
            connectionId: connectionId,
            wasSuccessful: outcome == .completed,
            errorMessage: errorMessage
        )
        Task { await coordinator.addHistoryItem(item) }
    }

    // MARK: - Live Activity

    private func startActivityProgressUpdater(token: QueryExecutionToken?) -> Task<Void, Never> {
        let controller = appState.queryActivities
        return Task { [weak viewModel] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                if Task.isCancelled { return }
                guard let count = viewModel?.window.count else { return }
                await controller.update(token: token, rowsStreamed: count)
            }
        }
    }
}

// Outside the struct's body, which is long enough already.
fileprivate extension QueryEditorView {
    // MARK: - Open Row

    // In Select mode the highlight is for the picked rows.
    var highlightedRow: Int? {
        isSelecting ? nil : rowInspector.openIndex(in: viewModel.window)
    }

    func openRow(_ index: Int) {
        // The column may already show another row, so its appearing does not say this.
        presenter?.noteUse(of: .detail)
        rowInspector.open(index, of: viewModel.window, makeDetail: resultRowDetail(index:))
    }

    // The results sheet of a compact window pushes the row on its own stack. Below the editor it opens beside both, or
    // over both where there is no room.
    func resultRowOpener(index: Int, isOpen: Bool, label: @escaping () -> some View) -> some View {
        RowOpener(
            isOpen: isOpen,
            openBeside: rowInspector.opensBeside ? { openRow(index) } : nil,
            destination: { PushedRowDetail(viewModel: resultRowDetail(index: index), coordinator: coordinator) },
            label: label
        )
    }

    // A result's row takes no edits, so a new result or a compact window, which shows results in a sheet, closes it.
    func openingRows(_ content: some View) -> some View {
        content
            .modifier(RowInspector(
                model: rowInspector, coordinator: coordinator, pushesWhenNarrow: !placesResultsInSheet
            ) {
                rowInspector.discardAndOpenRequested(in: viewModel.window, makeDetail: resultRowDetail(index:))
            })
            .onChange(of: viewModel.window.clears) { rowInspector.close() }
            .onChange(of: placesResultsInSheet) { _, inSheet in
                if inSheet { rowInspector.close() }
            }
    }

    // Every statement sent counts as run, a failed one's too: a missed reload leaves the lists naming what is gone.
    // They are read as sent, since a run splits the rest of its text again after a statement that changes how the
    // session reads literals.
    func postCatalogChanges(on session: ConnectionSession) -> ConnectionCoordinator.SessionMove {
        let statements = viewModel.sentStatements
        // A fresh connection would not repeat what these left on the session, so Export Results stops running again.
        if SessionLocalStatements.changesSession(
            statements, databaseType: databaseType, session: session.driver.settledLexicalFacts
        ) {
            coordinator.noteSessionChanged(on: session.driver)
        }
        // A key or a collection a write made or removed is on the lists too; only a proven read leaves them as they are.
        guard databaseType.speaksSQL else {
            if statements.contains(where: { SQLWriteClassifier.isWriteQuery($0, databaseType: databaseType) }) {
                coordinator.noteCatalogChanged([.tables, .databases])
            }
            return ConnectionCoordinator.SessionMove()
        }
        let sessionEffect = SessionLocalStatements.effect(of: statements, databaseType: databaseType)
        appState.catalogChanges.noteSessionEffect(
            sessionEffect,
            for: connectionId,
            driver: ObjectIdentifier(session.driver)
        )
        let grammar = SQLLexicalReadings.resolve(
            databaseTypeId: databaseType.rawValue, declared: nil, session: nil
        ).execution
        let effect = SQLCatalogEffectClassifier.effect(ofStatements: statements, grammar: grammar)
        var kinds = effect.kinds
        // A commit shows the transaction's DDL to the catalog connection, a rollback takes it back from the session.
        if effect.endsTransaction { kinds.formUnion([.tables, .schemas, .databases]) }
        coordinator.noteCatalogChanged(kinds)
        // A transaction's end takes back a `SET LOCAL` or a `SET` inside it, a function may set the search path, and a
        // typed ROLLBACK of a held transaction also reaches the Roll Back reload.
        return ConnectionCoordinator.SessionMove(
            database: sessionEffect.usesDatabase,
            schema: sessionEffect.leavesCatalog || effect.endsTransaction
        )
    }
}
