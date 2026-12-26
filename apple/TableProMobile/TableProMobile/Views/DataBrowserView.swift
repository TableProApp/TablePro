import SwiftUI
import TableProDatabase
import TableProModels
import TableProQuery

struct DataBrowserView: View {
    @Environment(AppState.self) private var appState
    @Environment(ConnectionCoordinator.self) private var coordinator
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(SceneMenuState.self) private var menuState: SceneMenuState?
    @Environment(ScenePresenter.self) private var presenter: ScenePresenter?
    let table: TableInfo
    private let reference: ForeignKeyReference?

    init(table: TableInfo, reference: ForeignKeyReference? = nil) {
        self.table = table
        self.reference = reference
    }

    private var connection: DatabaseConnection { coordinator.connection }
    private var session: ConnectionSession? { coordinator.session }

    @State private var viewModel = DataBrowserViewModel()
    // Not persisted. This search runs on the server and is applied on submit, so a value restored
    // into the field would name a filter the rows on screen were never fetched under.
    @State private var searchText = ""
    @State private var searchFocused = false
    @State private var showInsertSheet = false
    @State private var showFilterSheet = false
    @State private var showDeleteConfirmation = false
    @State private var page: TablePage = .data
    @State private var menuOwner = UUID()
    @State private var isOnScreen = false
    // Lives here, not in the grid, so a page turn, which rebuilds the grid, keeps the widths the person dragged.
    @State private var columnWidths: [String: CGFloat] = [:]
    @State private var showMatchedRow = false
    // Lives here, not in the column, so a resize keeps the open row and its edit.
    @State private var rowInspector = RowInspectorModel()
    // The width the rows are laid out for. A row pushed over them keeps the one it was opened at: swapping the layout
    // would take away the link that pushed it, and the edit with it.
    @State private var settledWidthClass: UserInterfaceSizeClass?
    @State private var showGoToPage = false
    @State private var deleteTarget: PendingRowDelete?
    @State private var fkPreviewItem: FKPreviewItem?
    @State private var sharedRow: SharedText?
    @State private var isCompletingCells = false
    @State private var hapticSuccess = false
    @State private var hapticError = false
    @State private var exportItem: MobileExportItem?
    @State private var showRowFilePicker = false
    @State private var importFile: IdentifiableURL?
    @State private var pendingSelectionDelete: PendingRowsDelete?
    // Set while a level that asks before every statement waits for the person to let the first page load, as the Mac
    // asks before a table tab's first load.
    @State private var holdsFirstLoad = false
    @State private var showFirstLoadConfirmation = false
    @State private var hasLoaded = false
    @AppStorage(AppPreferences.rowLayoutKey) private var preferredLayout: RowLayout?

    private var activeSchema: String? {
        coordinator.tableQualifier
    }

    private var browserSchema: String? {
        if let reference { return reference.schema }
        return activeSchema
    }

    // A SQL Server foreign key never leaves its database, so a referenced table is read where the key was.
    private var browserDatabase: String? {
        if let reference { return reference.database }
        return coordinator.tableDatabase
    }

    // Asked of the kind rather than compared against the two view cases, so a MariaDB sequence,
    // which refuses UPDATE and DELETE with ERROR 1031, is read-only here as it is on Mac.
    private var allowsRowEditing: Bool { table.type.allowsRowEditing }
    private var browseMode: TableBrowseMode { TableBrowseMode(driver: session?.driver, databaseType: connection.type) }
    private var browsesSQLRows: Bool { browseMode == .sql }
    // Over a lost session the rows already read stay, and nothing can read others in their place.
    private var canRead: Bool { !holdsFirstLoad && session != nil }

    // Both entry points ask this. A key's contents take no `INSERT`, and the form cannot be filled
    // in before the column list has arrived.
    private var canInsertRow: Bool {
        allowsRowEditing && browsesSQLRows && session != nil
            && !connection.safeModeLevel.blocksWrites && !viewModel.columnDetails.isEmpty
    }

    // A clause of the person's own runs inside the browse read, which no Safe Mode check reads, so only Off offers it.
    private var offersSQLClause: Bool {
        connection.type.speaksSQL && !(session?.driver is any DriverQueryBuilding) && connection.safeModeLevel == .off
    }

    private var canDeleteRows: Bool {
        allowsRowEditing && browsesSQLRows && session != nil && viewModel.canLocateRows
            && !connection.safeModeLevel.blocksWrites
    }

    private var columns: [ColumnInfo] { viewModel.columns }
    private var rows: [Row] { viewModel.window.rows }

    private var isSelecting: Bool { viewModel.selection.isActive }

    private var canExport: Bool {
        session.map { ExportObjectListing.supportsExport($0.driver) } ?? false
    }

    private var canExportTable: Bool {
        session.map { ExportObjectListing.supportsTableExport($0.driver) } ?? false
    }

    // Read-Only hides it, as it hides Add Row; Confirm Writes asks when the import starts.
    private var canImportRows: Bool {
        allowsRowEditing && browsesSQLRows && !connection.safeModeLevel.blocksWrites && canExport
            && !MobileImportFormats.rowFormats(for: connection.type).isEmpty
    }

    private var pageReads: DataBrowserViewModel.SessionReadTracker {
        let viewModel = viewModel
        return coordinator.trackPageRead { viewModel.loadError != nil }
    }

    private var sortColumnBinding: Binding<String?> {
        Binding(
            get: { viewModel.sortState.columns.first?.name },
            set: { newColumn in
                applySort(newColumn.map { RowGridSorting.sorting($0, ascending: true, in: viewModel.sortState) } ?? SortState())
            }
        )
    }

    private var sortDirectionBinding: Binding<Bool> {
        Binding(
            get: { viewModel.sortState.columns.first?.ascending ?? true },
            set: { ascending in
                guard let current = viewModel.sortState.columns.first else { return }
                applySort(RowGridSorting.adding(current.name, ascending: ascending, to: viewModel.sortState))
            }
        )
    }

    private func applySort(_ state: SortState) {
        viewModel.sortState = state
        Task { await viewModel.applySort() }
    }

    private var gridSort: RowGridSort? {
        guard browsesSQLRows, canRead else { return nil }
        return RowGridSort(state: viewModel.sortState) { applySort($0) }
    }

    // A referenced table pushed from a row has no query of its own to start.
    private var newQueryTemplate: String? {
        guard reference == nil else { return nil }
        return QueryTemplate.selectAll(
            table: table.name, schema: browserSchema, type: connection.type,
            oracleRelease: SQLBuilder.oracleRelease(of: session?.driver)
        )
    }

    var body: some View {
        openingRows(browser)
    }

    private var browser: some View {
        @Bindable var viewModel = viewModel
        return searchableContent
            // The root browser stays mounted under this one; SwiftUI leaves two advertisers of one type unspecified.
            .userActivity(SceneIntent.viewTableActivity, isActive: reference == nil && appState.offersHandoff(for: connection)) { activity in
                activity.title = table.name
                activity.isEligibleForHandoff = true
                activity.userInfo = [
                    "connectionId": connection.id.uuidString,
                    "tableName": table.name
                ]
            }
            .toolbar { topToolbar }
            .toolbar { selectionBar }
            .navigationBarBackButtonHidden(isSelecting || rowInspector.hasUnsavedEdits)
            .bottomSafeAreaBar {
                if page == .data, showsPaginationBar, !isSelecting {
                    paginationBar
                }
            }
            .task {
                // Coming back from a pushed row over a lost session keeps the rows it was pushed from.
                guard session != nil || !hasLoaded else { return }
                viewModel.attach(
                    session: session, table: table, databaseType: connection.type,
                    host: connection.host, schema: browserSchema, database: browserDatabase, trackRead: pageReads
                )
                if let filters = reference?.filters() {
                    viewModel.seedFilters(filters)
                }
                // Coming back from a pushed row reloads without asking again.
                if connection.safeModeLevel.confirmsReads, !hasLoaded {
                    holdsFirstLoad = true
                    showFirstLoadConfirmation = true
                    return
                }
                // Coming back keeps the rows on screen while they are read again.
                let isReturn = hasLoaded
                hasLoaded = true
                await viewModel.load(isInitial: true, keepsRows: isReturn)
            }
            .confirmationDialog(
                String(localized: "Run Query?"),
                isPresented: $showFirstLoadConfirmation,
                titleVisibility: .visible
            ) {
                Button(String(localized: "Run")) {
                    Task { await loadHeldFirstPage() }
                }
            } message: {
                Text("This connection's Safe Mode asks before every statement.")
            }
            // Opened when the one row lands, not after the key read and the count that follow it.
            .onChange(of: viewModel.hasSingleRowMatch) { _, found in
                guard found, reference != nil, viewModel.takeSingleRowMatch() else { return }
                if opensRowsBeside {
                    openRow(0)
                } else {
                    showMatchedRow = true
                }
            }
            // A redial or another window's switch hands this table a new session; a referenced table keeps its schema and database.
            .onChange(of: BrowseSource(session: session, schema: browserSchema, database: browserDatabase)) { _, source in
                // The confirmation names a row of the table this browser showed before.
                showDeleteConfirmation = false
                deleteTarget = nil
                pendingSelectionDelete = nil
                guard source.driver != nil else { return }
                viewModel.attach(
                    session: session, table: table, databaseType: connection.type,
                    host: connection.host, schema: source.schema, database: source.database, trackRead: pageReads
                )
                // A held first load waits for Run, which then reads the new source.
                guard !holdsFirstLoad else { return }
                Task { await viewModel.load(isInitial: true) }
            }
            .onChange(of: appState.sessionTransactions.rollBackCount(for: connection.id)) {
                guard !holdsFirstLoad else { return }
                Task { await viewModel.load() }
            }
            // A load an import refused runs once the import ends.
            .onChange(of: coordinator.isImportRunning) { _, running in
                guard !running, viewModel.waitsForImport, !holdsFirstLoad else { return }
                Task { await viewModel.load() }
            }
            .onDisappear { viewModel.cancel() }
            .sheet(isPresented: $showInsertSheet) { insertSheet }
            .sheet(item: $exportItem) { item in
                MobileExportSheet(
                    input: item.input,
                    environment: .live(connectionManager: appState.connectionManager, coordinator: coordinator)
                )
            }
            .fileImporter(
                isPresented: $showRowFilePicker,
                allowedContentTypes: ImportPickerTypes.contentTypes(for: MobileImportFormats.rowFormats(for: connection.type)),
                allowsMultipleSelection: false
            ) { result in
                guard case .success(let urls) = result, let url = urls.first else { return }
                importFile = IdentifiableURL(url: url)
            }
            .sheet(item: $importFile) { item in
                MobileImportSheet(fileURL: item.url, presetTable: table.name) {
                    Task { await viewModel.load() }
                }
                .environment(appState)
                .environment(coordinator)
            }
            .confirmationDialog(
                ConfirmationText.deleteRowsTitle(count: pendingSelectionDelete?.locators.count ?? 0, table: table.name),
                isPresented: Binding(
                    get: { pendingSelectionDelete != nil },
                    set: { if !$0 { pendingSelectionDelete = nil } }
                ),
                titleVisibility: .visible,
                presenting: pendingSelectionDelete
            ) { pending in
                Button(role: .destructive) {
                    Task { await performSelectionDelete(pending) }
                } label: {
                    Text("^[Delete \(pending.locators.count) Row](inflect: true)")
                }
            } message: { pending in
                Text(ConfirmationText.deleteRowMessage(key: pending.locators.count == 1 ? pending.locators[0].keyValues : nil))
            }
            .sheet(isPresented: $showFilterSheet) {
                FilterSheetView(
                    filters: $viewModel.filters,
                    logicMode: $viewModel.filterLogicMode,
                    columns: columns,
                    databaseType: connection.type,
                    operators: (session?.driver as? any DriverQueryBuilding)?.filterOperators ?? FilterOperator.allCases,
                    offersSQLClause: offersSQLClause,
                    onApply: {
                        // The sheet may have opened before Safe Mode changed in another window or over sync.
                        if !offersSQLClause {
                            viewModel.filters.removeAll { $0.columnName == TableFilter.rawSQLColumn }
                        }
                        Task { await viewModel.applyFilters() }
                    },
                    onClear: { Task { await viewModel.clearFilters() } }
                )
            }
            .onAppear {
                isOnScreen = true
                settledWidthClass = horizontalSizeClass
                publishTableMenu()
            }
            .onDisappear {
                isOnScreen = false
                menuState?.withdrawTable(menuOwner)
            }
            .onChange(of: tableMenuSignature) { publishTableMenu() }
            .onChange(of: isInUse) { _, isInUse in
                if isInUse { presenter?.noteUse(of: .detail) }
            }
            // A clause typed while Safe Mode was off stops running once a level that checks statements is set.
            .onChange(of: connection.safeModeLevel) { _, level in
                guard level != .off, viewModel.filters.contains(where: { $0.columnName == TableFilter.rawSQLColumn }) else {
                    return
                }
                viewModel.filters.removeAll { $0.columnName == TableFilter.rawSQLColumn }
                Task { await viewModel.applyFilters() }
            }
            .foreignKeyPreview(
                item: $fkPreviewItem,
                session: session,
                coordinator: coordinator,
                databaseType: connection.type,
                allowsOpen: !rowInspector.isEditing
            )
            .shareSheet(for: $sharedRow)
            .confirmationDialog(
                ConfirmationText.deleteRowTitle(table: table.name),
                isPresented: $showDeleteConfirmation,
                titleVisibility: .visible,
                presenting: deleteTarget
            ) { target in
                Button("Delete", role: .destructive) {
                    Task { await performDelete(target) }
                }
            } message: { target in
                Text(ConfirmationText.deleteRowMessage(key: target.locator.keyValues))
            }
            .alert(
                viewModel.operationError?.title ?? "",
                isPresented: Binding(
                    get: { viewModel.operationError != nil },
                    set: { if !$0 { viewModel.operationError = nil } }
                )
            ) {
                Button("OK", role: .cancel) {}
            } message: {
                Text(viewModel.operationError?.message ?? "")
            }
            .onReceive(NotificationCenter.default.publisher(for: UIApplication.didReceiveMemoryWarningNotification)) { _ in
                Task { await viewModel.handleSystemMemoryWarning() }
            }
            .onChange(of: MemoryPressureMonitor.shared.currentLevel) { _, level in
                Task { await viewModel.handlePressure(level) }
            }
            .overlay(alignment: .center) {
                if let message = viewModel.memoryWarning, rows.isEmpty, !viewModel.isLoading, viewModel.loadError == nil {
                    ContentUnavailableView {
                        Label("Results Cleared", systemImage: "exclamationmark.triangle")
                    } description: {
                        Text(message)
                    } actions: {
                        Button("Try Again") {
                            viewModel.dismissMemoryWarning()
                            Task { await viewModel.load() }
                        }
                        .mainActionButton()
                        .disabled(!canRead)
                    }
                }
            }
            .sensoryFeedback(.success, trigger: hapticSuccess)
            .sensoryFeedback(.error, trigger: hapticError)
            .navigationDestination(isPresented: $showMatchedRow) {
                pushedRow(index: 0)
            }
            .sheet(isPresented: $showGoToPage) {
                GoToPageSheet(range: viewModel.pageRange) { page in
                    Task { await viewModel.goToPage(page) }
                }
            }
    }

    @ViewBuilder
    private var searchableContent: some View {
        if !browsesSQLRows {
            titled(content)
                .navigationBarTitleDisplayMode(.inline)
        } else {
            titled(pageContent)
                .navigationBarTitleDisplayMode(.inline)
                .safeAreaInset(edge: .top, spacing: 0) {
                    VStack(spacing: 6) {
                        if !isSelecting {
                            Picker("View", selection: $page) {
                                ForEach(TablePage.allCases) { page in
                                    Text(page.title).tag(page)
                                }
                            }
                            .pickerStyle(.segmented)
                            .padding(.horizontal)
                            .padding(.top, 6)
                        }
                        if page == .data {
                            LiteralSearchField("Search All Columns", text: $searchText, isEditing: $searchFocused) {
                                Task { await viewModel.applySearch(searchText) }
                            }
                            .disabled(!canRead)
                            .padding(.horizontal, 8)
                        }
                    }
                    .background(.bar)
                }
                .onChange(of: searchText) { oldValue, newValue in
                    if newValue.isEmpty, !oldValue.isEmpty, viewModel.hasActiveSearch {
                        Task { await viewModel.clearSearch() }
                    }
                }
        }
    }

    @ViewBuilder
    private var content: some View {
        if holdsFirstLoad {
            ContentUnavailableView {
                Label("Rows Not Loaded", systemImage: "hand.raised")
            } description: {
                Text("This connection's Safe Mode asks before every statement.")
            } actions: {
                Button("Load Rows…") { showFirstLoadConfirmation = true }
                    .mainActionButton()
            }
        } else if viewModel.isLoading {
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if let appError = viewModel.loadError {
            // Over a lost session the banner has the way back.
            ErrorView(error: appError, onRetry: coordinator.isLost ? nil : { await viewModel.load() })
        } else if rows.isEmpty, viewModel.isPageLoading {
            ProgressView()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if viewModel.isPastTheEnd {
            ContentUnavailableView {
                Label("No Rows on This Page", systemImage: "tray")
            } description: {
                Text("This page is past the last row.")
            } actions: {
                Button("Go to First Page") {
                    Task { await viewModel.goToPage(1) }
                }
                .mainActionButton()
                .disabled(!canRead)
            }
        } else if rows.isEmpty {
            emptyRows
        } else {
            rowsView
        }
    }

    @ViewBuilder
    private var emptyRows: some View {
        switch viewModel.emptyRowsState {
        case .noSearchMatch(let search):
            ContentUnavailableView.search(text: search)
        case .noFilterMatch:
            noMatchingRows(Text("No row matches the filter."))
        case .noFilterOrSearchMatch(let search):
            noMatchingRows(Text("No row matches both the filter and “\(search)”."), clearsSearch: true)
        case .emptyTable:
            ContentUnavailableView {
                Label("No Data", systemImage: "tray")
            } description: {
                Text(verbatim: coordinator.objectNoun.emptyMessage)
            } actions: {
                if canInsertRow {
                    Button("Add Row…") { showInsertSheet = true }
                        .mainActionButton()
                }
            }
        }
    }

    private func noMatchingRows(_ message: Text, clearsSearch: Bool = false) -> some View {
        ContentUnavailableView {
            Label("No Matching Rows", systemImage: "line.3.horizontal.decrease.circle")
        } description: {
            message
        } actions: {
            Button("Clear Filter") {
                Task { await viewModel.clearFilters() }
            }
            .mainActionButton()
            if clearsSearch {
                // The field's own clear button does the same: emptying the text ends the search.
                Button("Clear Search") { searchText = "" }
            }
            Button("Edit Filter…") { showFilterSheet = true }
        }
        .disabled(!canRead)
    }

    @ViewBuilder
    private var pageContent: some View {
        switch page {
        case .data:
            content
        case .structure:
            StructureView(
                table: table, databaseType: connection.type, schema: viewModel.schema, database: viewModel.database
            )
        }
    }

    private func titled(_ view: some View) -> some View {
        view.navigationTitle(
            isSelecting ? Text("^[\(viewModel.selection.count) Row](inflect: true) Selected") : Text(verbatim: table.name)
        )
    }

    private var rowLayout: RowLayout {
        RowLayout.resolved(preferred: preferredLayout, widthClass: rowsWidthClass)
    }

    @ViewBuilder
    private var rowsView: some View {
        switch rowLayout {
        case .cards:
            pageContainer(rowList)
        case .grid:
            pageContainer(rowGrid)
        }
    }

    private var rowList: some View {
        let rows = rows
        let highlightedRow = highlightedRow
        @Bindable var viewModel = viewModel
        return List(selection: RowSelectionBinding.rows($viewModel.selection)) {
            ForEach(rows.indices, id: \.self) { index in
                rowLink(index: index, row: rows[index].displayValues(), isOpen: index == highlightedRow)
            }
        }
        .listStyle(.plain)
        .environment(\.editMode, RowSelectionBinding.editMode($viewModel.selection))
    }

    private var rowGrid: some View {
        let primaryKeys = primaryKeyNames
        let highlightedRow = highlightedRow
        return RowGrid(
            columns: columns,
            window: viewModel.window,
            keyColumn: RowKey.columnIndex(columns: columns, primaryKeys: primaryKeys),
            selectedRows: isSelecting ? viewModel.selection.rows : nil,
            openRow: highlightedRow,
            sort: gridSort,
            firstRowNumber: viewModel.firstRowNumber,
            columnWidths: $columnWidths
        ) { index, column in
            cellMenu(row: index, column: column)
        } rowPreview: { index in
            // The row itself can be thousands of points wide; the lift preview shows its card.
            RowCard(
                columns: columns,
                columnDetails: viewModel.columnDetails,
                row: rows.indices.contains(index) ? rows[index].displayValues() : [],
                previewFieldCount: DuoLayoutResolver.regularPreviewFieldCount
            )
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
                RowOpener(isOpen: index == highlightedRow, openBeside: opensRowsBeside ? { openRow(index) } : nil) {
                    pushedRow(index: index)
                } label: {
                    line
                }
                .hoverEffect()
                .accessibilityActions { rowAccessibilityActions(index: index) }
            }
        }
    }

    private var primaryKeyNames: Set<String> {
        Set(viewModel.columnDetails.filter(\.isPrimaryKey).map(\.name))
    }

    private func pageContainer(_ rows: some View) -> some View {
        rows
            .id(viewModel.pagination.currentPage)
            .opacity(viewModel.isPageLoading ? 0.5 : 1)
            .allowsHitTesting(!viewModel.isPageLoading)
            .overlay { if viewModel.isPageLoading { ProgressView() } }
            .motionAnimation(.default, value: viewModel.isPageLoading)
            .refreshable { await refresh() }
    }

    // In Select mode the row is the card alone, which the list's edit mode picks; a disabled link would draw it dimmed.
    private func rowLink(index: Int, row: [String?], isOpen: Bool) -> some View {
        let deleteKeys = deletableRow(at: index)
        let card = RowCard(
            columns: columns,
            columnDetails: viewModel.columnDetails,
            row: row,
            previewFieldCount: DuoLayoutResolver.previewFieldCount(for: duoWidthClass)
        )
        return Group {
            if viewModel.selection.opensRowDetail {
                RowOpener(isOpen: isOpen, openBeside: opensRowsBeside ? { openRow(index) } : nil) {
                    pushedRow(index: index)
                } label: {
                    card
                }
            } else {
                card
            }
        }
        .listRowBackground(isOpen ? selectedRowFill : nil)
        .hoverEffect()
        .contextMenu { rowContextMenu(index: index) }
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            if !isSelecting, let deleteKeys {
                Button {
                    confirmDelete(deleteKeys)
                } label: {
                    Label("Delete", systemImage: "trash")
                }
                .tint(.red)
            }
        }
        .accessibilityActions { deleteAccessibilityAction(index: index) }
    }

    private func deletableRow(at index: Int) -> RowLocator? {
        canDeleteRows ? viewModel.rowLocator(forRowAt: index) : nil
    }

    @ViewBuilder
    private func deleteAccessibilityAction(index: Int) -> some View {
        if let locator = deletableRow(at: index) {
            Button("Delete Row") { confirmDelete(locator) }
        }
    }

    private func confirmDelete(_ locator: RowLocator) {
        deleteTarget = PendingRowDelete(locator: locator, source: viewModel.rowSource)
        showDeleteConfirmation = true
    }

    // A long press or a secondary click on a cell: that cell's value first, then the row's commands.
    @ViewBuilder
    private func cellMenu(row index: Int, column: Int) -> some View {
        RowGridCellCommands.buttons(columns: columns, cells: viewModel.cells(at: index), column: column)
        Divider()
        rowContextMenu(index: index)
    }

    @ViewBuilder
    private func rowContextMenu(index: Int) -> some View {
        let row = viewModel.row(at: index)
        let cells = row.cells
        if DataBrowserViewModel.canComplete(cells) {
            Section("Row") {
                CopyShareMenu(databaseType: connection.type, shared: $sharedRow) { format in
                    try await exportedText([row], asOneRow: true, format: format)
                }
                .disabled(isCompletingCells)
            }
        }
        let references = referencedRows(from: cells)
        if !references.isEmpty {
            Divider()
            referencedRowButtons(references)
        }
        if let locator = deletableRow(at: index) {
            Divider()
            Button("Delete Row…", systemImage: "trash", role: .destructive) { confirmDelete(locator) }
        }
    }

    // The commands of the row's menu, flat: a list of actions has no submenus.
    @ViewBuilder
    private func rowAccessibilityActions(index: Int) -> some View {
        let row = viewModel.row(at: index)
        let cells = row.cells
        if !isCompletingCells, DataBrowserViewModel.canComplete(cells) {
            let formats = ExportFormat.offered(for: connection.type)
            ForEach(formats) { format in
                Button(format.copyRowTitle) { copyRows([row], asOneRow: true, format: format) }
            }
            ForEach(formats) { format in
                Button(format.shareRowTitle) { shareRow(row, as: format) }
            }
        }
        referencedRowButtons(referencedRows(from: cells))
        deleteAccessibilityAction(index: index)
    }

    private typealias ReferencedRow = (name: String, column: String, reference: ForeignKeyReference)

    private func referencedRows(from cells: [Cell]) -> [ReferencedRow] {
        ForeignKeyReference.all(
            foreignKeys: viewModel.foreignKeys, columns: columns,
            cells: cells, sourceSchema: viewModel.schema, sourceDatabase: viewModel.database
        )
    }

    private func referencedRowButtons(_ references: [ReferencedRow]) -> some View {
        ForEach(references, id: \.name) { entry in
            Button {
                fkPreviewItem = FKPreviewItem(reference: entry.reference)
            } label: {
                Label("\(entry.column) → \(entry.reference.table)", systemImage: "arrow.right.circle")
            }
        }
    }

    private func shareRow(_ row: Row, as format: ExportFormat) {
        guard !isCompletingCells else { return }
        Task {
            guard let text = try? await exportedText([row], asOneRow: true, format: format) else { return }
            sharedRow = SharedText(text: text)
        }
    }

    @ToolbarContentBuilder
    private var topToolbar: some ToolbarContent {
        if isSelecting {
            ToolbarItem(placement: .topBarLeading) {
                let selectsAll = viewModel.selection.selectsAll(of: rows.count)
                Button(selectsAll ? String(localized: "Deselect All") : String(localized: "Select All")) {
                    if selectsAll {
                        viewModel.selection.clearRows()
                    } else {
                        viewModel.selection.selectAll(count: rows.count)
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
        } else {
            browsingToolbar
        }
    }

    @ToolbarContentBuilder
    private var browsingToolbar: some ToolbarContent {
        if browsesSQLRows {
            sortAndFilterItems
        }
        ToolbarItem(placement: .topBarTrailing) {
            Menu {
                if canInsertRow, !addRowHasOwnButton {
                    addRowButton
                    Divider()
                }
                if let newQueryTemplate {
                    Button {
                        coordinator.openQueryEditor(with: newQueryTemplate)
                    } label: {
                        Label("New Query from Table", systemImage: "square.and.pencil")
                    }
                    // The editor takes this screen's place, and an unsaved edit beside the grid would go with it.
                    .disabled(rowInspector.hasUnsavedEdits)
                    Divider()
                }
                if browsesSQLRows, page == .data {
                    Picker(selection: sortColumnBinding) {
                        Text("Default").tag(String?.none)
                        ForEach(columns, id: \.name) { col in
                            Text(col.name).tag(Optional(col.name))
                        }
                    } label: {
                        Label("Sort By", systemImage: ToolbarSymbols.sort(isActive: viewModel.sortState.isSorting))
                    }
                    .pickerStyle(.menu)
                    .disabled(columns.isEmpty || !canRead)
                    if viewModel.sortState.isSorting {
                        Picker(selection: sortDirectionBinding) {
                            Label("Ascending", systemImage: "chevron.up").tag(true)
                            Label("Descending", systemImage: "chevron.down").tag(false)
                        } label: {
                            Label("Order", systemImage: "arrow.up.arrow.down")
                        }
                        .pickerStyle(.menu)
                        .disabled(!canRead)
                    }
                    Divider()
                }
                Button {
                    viewModel.selection.begin()
                } label: {
                    Label("Select Rows", systemImage: "checklist")
                }
                .disabled(rows.isEmpty || page != .data)
                RowLayoutPicker(widthClass: rowsWidthClass)
                Divider()
                if canExportTable || canImportRows {
                    Section {
                        if canExportTable {
                            Button { presentTableExport() } label: {
                                Label("Export…", systemImage: "square.and.arrow.up")
                            }
                        }
                        if canImportRows {
                            Button { showRowFilePicker = true } label: {
                                Label("Import Rows…", systemImage: "square.and.arrow.down")
                            }
                        }
                    }
                }
                Section("Page") {
                    CopyShareMenu(databaseType: connection.type, shared: $sharedRow) { format in
                        try await exportedText(viewModel.window.rows, asOneRow: false, format: format)
                    }
                    .disabled(isCompletingCells)
                }
            } label: {
                Label("More", systemImage: ToolbarSymbols.more())
            }
        }
        if canInsertRow, addRowHasOwnButton {
            ToolbarItem(placement: .primaryAction) { addRowButton }
        }
    }

    private var addRowButton: some View {
        Button { showInsertSheet = true } label: {
            Label("Add Row…", systemImage: "plus")
        }
    }

    private var addRowHasOwnButton: Bool {
        Self.addRowHasOwnButton(widthClass: horizontalSizeClass, idiom: UIDevice.current.userInterfaceIdiom)
    }

    // A narrow iPad window keeps its own controls at the start of the bar, and three buttons at the end leave no room for
    // the table's name.
    static func addRowHasOwnButton(widthClass: UserInterfaceSizeClass?, idiom: UIUserInterfaceIdiom) -> Bool {
        idiom != .pad || widthClass != .compact
    }

    @ToolbarContentBuilder
    private var selectionBar: some ToolbarContent {
        if isSelecting {
            ToolbarItemGroup(placement: .bottomBar) {
                let indices = viewModel.selection.indices(within: rows.count)
                Button {
                    presentSelectionExport(indices)
                } label: {
                    Label("Export", systemImage: "square.and.arrow.up")
                }
                .disabled(indices.isEmpty || !canExport)
                Spacer()
                Menu {
                    ForEach(ExportFormat.offered(for: connection.type)) { format in
                        Button(format.rawValue) {
                            copyRows(indices.map(viewModel.row(at:)), asOneRow: false, format: format)
                        }
                    }
                } label: {
                    Label("Copy", systemImage: "doc.on.doc")
                }
                .disabled(indices.isEmpty || isCompletingCells)
                if canDeleteRows {
                    Spacer()
                    Button(role: .destructive) {
                        confirmSelectionDelete(indices)
                    } label: {
                        Label("Delete", systemImage: "trash")
                    }
                    .disabled(indices.isEmpty || viewModel.rowLocators(at: indices) == nil)
                }
            }
        }
    }

    @ToolbarContentBuilder
    private var sortAndFilterItems: some ToolbarContent {
        ToolbarItem(placement: .topBarTrailing) {
            Button { showFilterSheet = true } label: {
                Label("Filter", systemImage: ToolbarSymbols.filter(isActive: viewModel.hasActiveFilters))
            }
            .badge(viewModel.activeFilterCount)
            .disabled(!canRead || page != .data)
        }
    }

    private var duoWidthClass: DuoWidthClass {
        horizontalSizeClass == .regular ? .regular : .compact
    }

    private var showsPaginationBar: Bool {
        viewModel.showsPaginationBar && !searchFocused
    }

    private var paginationBar: some View {
        PagingBar(
            previousTitle: "Previous Page",
            nextTitle: "Next Page",
            canGoPrevious: canRead && viewModel.canGoToPreviousPage,
            canGoNext: canRead && viewModel.canGoToNextPage,
            onPrevious: { Task { await viewModel.goToPreviousPage() } },
            onNext: { Task { await viewModel.goToNextPage() } }
        ) {
            pageMenu
        }
    }

    private var pageMenu: some View {
        Menu {
            Section("Rows per Page") {
                ForEach(AppPreferences.pageSizeOptions, id: \.self) { size in
                    Button {
                        Task { await viewModel.changePageSize(size) }
                    } label: {
                        HStack {
                            Text("\(size) rows")
                            if viewModel.pagination.pageSize == size {
                                Image(systemName: "checkmark")
                            }
                        }
                    }
                }
            }
            Section {
                Button {
                    showGoToPage = true
                } label: {
                    Label("Go to Page…", systemImage: "arrow.right.to.line")
                }
            }
        } label: {
            Text(viewModel.paginationLabel)
                .font(.footnote)
                .monospacedDigit()
                .lineLimit(1)
                .minimumScaleFactor(0.5)
                // At the largest sizes the range is wider than the bar, and would push the rows off the screen.
                .fixedSize(horizontal: !dynamicTypeSize.isAccessibilitySize, vertical: true)
        }
        .disabled(!canRead)
    }

    private var insertSheet: some View {
        InsertRowView(
            table: table,
            columnDetails: viewModel.columnDetails,
            session: session,
            databaseType: connection.type,
            schema: viewModel.schema,
            database: viewModel.database,
            safeModeLevel: { [coordinator] in coordinator.connection.safeModeLevel },
            onInserted: { Task { await viewModel.load() } }
        )
    }

    private func copyRows(_ rows: [Row], asOneRow: Bool, format: ExportFormat) {
        guard !isCompletingCells else { return }
        Task {
            guard let text = try? await exportedText(rows, asOneRow: asOneRow, format: format) else { return }
            ClipboardExporter.copyToClipboard(text)
        }
    }

    // Shows why on the screen before it throws. Rows that cannot all be completed skip the reads: the exporter refuses
    // them anyway.
    private func exportedText(_ pageRows: [Row], asOneRow: Bool, format: ExportFormat) async throws -> String {
        let exportColumns = columns
        let driver = session?.driver
        let tableName = table.name
        let databaseType = connection.type
        let columnDetails = viewModel.columnDetails
        isCompletingCells = true
        defer { isCompletingCells = false }
        do {
            var completed = pageRows.map(\.cells)
            if let driver, completed.allSatisfy(DataBrowserViewModel.canComplete) {
                completed = try await viewModel.completeRows(completed, driver: driver)
            }
            return try await Self.exportText(
                completed, valueTypes: pageRows.map(\.valueTypes), columns: exportColumns, asOneRow: asOneRow, format: format,
                tableName: tableName, databaseType: databaseType, driver: driver, columnDetails: columnDetails
            )
        } catch let error as CancellationError {
            throw error
        } catch let error where error is ClipboardExporter.IncompleteValues || error is ClipboardExporter.TooLarge
                    || error is CellLookupError {
            viewModel.operationError = AppError(
                category: .query,
                title: String(localized: "Cannot Export"),
                message: error.localizedDescription,
                recovery: nil,
                underlying: error
            )
            hapticError.toggle()
            throw error
        } catch {
            viewModel.operationError = ErrorClassifier.classify(
                error,
                context: ErrorContext(operation: "exportRows", databaseType: connection.type, host: connection.host)
            )
            hapticError.toggle()
            throw error
        }
    }

    // Off the main actor, so a page of 500 rows formats without holding up the screen.
    @concurrent
    nonisolated private static func exportText(
        _ rows: [[Cell]],
        valueTypes: [[Int: String]],
        columns: [ColumnInfo],
        asOneRow: Bool,
        format: ExportFormat,
        tableName: String,
        databaseType: DatabaseType,
        driver: (any DatabaseDriver)?,
        columnDetails: [ColumnInfo]
    ) async throws -> String {
        if asOneRow, let cells = rows.first {
            return try ClipboardExporter.exportRow(
                columns: columns, cells: cells, valueTypes: valueTypes.first ?? [:], format: format, tableName: tableName,
                databaseType: databaseType, driver: driver, columnDetails: columnDetails
            )
        }
        return try ClipboardExporter.exportRows(
            columns: columns, rows: rows, valueTypes: valueTypes, format: format, tableName: tableName,
            databaseType: databaseType, driver: driver, columnDetails: columnDetails
        )
    }

    // MARK: - Export and Selection

    private var exportDatabase: String? {
        viewModel.database ?? (coordinator.activeDatabase.isEmpty ? nil : coordinator.activeDatabase)
    }

    private var exportSchema: String? {
        coordinator.supportsSchemas ? viewModel.schema : nil
    }

    private func exportInput(title: String, scopes: [ExportScopeOption]) -> MobileExportInput {
        MobileExportInput(
            title: title,
            fileName: table.name,
            connectionId: connection.id,
            databaseType: connection.type,
            database: exportDatabase,
            schema: exportSchema,
            safeModeLevel: connection.safeModeLevel,
            scopes: scopes
        )
    }

    private func presentTableExport() {
        var scopes: [ExportScopeOption] = []
        if viewModel.narrowsRows, let query = viewModel.exportSelect() {
            scopes.append(ExportScopeOption(
                kind: .currentView,
                source: .query(query),
                detail: String(localized: "Every row that matches the search, filter and sort, not only this page.")
            ))
        }
        scopes.append(ExportScopeOption(kind: .wholeTable, source: .table(table.name)))
        exportItem = MobileExportItem(input: exportInput(title: String(localized: "Export Table"), scopes: scopes))
    }

    private func presentSelectionExport(_ indices: [Int]) {
        do {
            let source = try viewModel.selectedRowsExportSource(indices, readsAgain: coordinator.transactionHold == nil)
            let detail = String(AttributedString(localized: "^[\(indices.count) row](inflect: true) selected.").characters)
            exportItem = MobileExportItem(input: exportInput(
                title: String(localized: "Export Rows"),
                scopes: [ExportScopeOption(kind: .selectedRows, source: source, detail: detail)]
            ))
        } catch {
            viewModel.operationError = AppError(
                category: .query,
                title: String(localized: "Cannot Export"),
                message: error.localizedDescription,
                recovery: nil,
                underlying: error
            )
            hapticError.toggle()
        }
    }

    // A lost session dials again, and the browser reloads on the one that lands.
    private func refresh() async {
        guard !coordinator.isLost else {
            await coordinator.reconnect()
            return
        }
        await viewModel.load()
    }

    // MARK: - Menu Bar

    // The actions hold closures, so this is what decides when the menu needs them again.
    private var tableMenuSignature: [Bool] {
        [canInsertRow, canDeleteSelection, canRefreshPage, canGoToPreviousPage, canGoToNextPage, canFind]
    }

    // Under a level that asks before reads, the first page waits for Load Rows, which asks and proves the owner.
    private var canRefreshPage: Bool {
        page == .data && canRead
    }

    private var canFind: Bool {
        browsesSQLRows && canRead
    }

    // Beside the Objects list, what says the person moved on to the rows.
    private var isInUse: Bool {
        searchFocused || isSelecting || showFilterSheet || showInsertSheet
    }

    // The picked rows, or the row open beside the grid.
    private var canDeleteSelection: Bool {
        guard isSelecting else { return openRowLocator != nil }
        return canDeleteRows && !viewModel.selection.indices(within: rows.count).isEmpty
    }

    private var openRowLocator: RowLocator? {
        guard page == .data else { return nil }
        return rowInspector.deletableIndex(in: viewModel.window).flatMap { deletableRow(at: $0) }
    }

    private func deleteSelection() {
        if isSelecting {
            confirmSelectionDelete(viewModel.selection.indices(within: rows.count))
        } else if let openRowLocator {
            confirmDelete(openRowLocator)
        }
    }

    private var canGoToPreviousPage: Bool {
        canRefreshPage && viewModel.canGoToPreviousPage
    }

    private var canGoToNextPage: Bool {
        canRefreshPage && viewModel.canGoToNextPage
    }

    // A pushed referenced table takes the menu while it shows, and gives it back to this one when it goes.
    private func publishTableMenu() {
        guard isOnScreen else { return }
        menuState?.publishTable(TableMenuActions(
            canAddRow: canInsertRow,
            canDeleteSelection: canDeleteSelection,
            canRefresh: canRefreshPage,
            canGoToPreviousPage: canGoToPreviousPage,
            canGoToNextPage: canGoToNextPage,
            canFind: canFind,
            addRow: { showInsertSheet = true },
            deleteSelection: { deleteSelection() },
            refresh: {
                guard canRefreshPage else { return }
                Task { await viewModel.load() }
            },
            previousPage: { Task { await viewModel.goToPreviousPage() } },
            nextPage: { Task { await viewModel.goToNextPage() } },
            find: {
                guard canFind else { return }
                page = .data
                searchFocused = true
            }
        ), from: menuOwner)
    }

    private func confirmSelectionDelete(_ indices: [Int]) {
        guard let locators = viewModel.rowLocators(at: indices), !locators.isEmpty else { return }
        pendingSelectionDelete = PendingRowsDelete(locators: locators, source: viewModel.rowSource)
    }

    private func loadHeldFirstPage() async {
        guard await provedOwner() else { return }
        holdsFirstLoad = false
        hasLoaded = true
        await viewModel.load(isInitial: true)
    }

    // The proof levels check it's you once the person confirmed, before the statement runs.
    private func provedOwner() async -> Bool {
        let outcome = await SafeModeProof().check(under: connection.safeModeLevel)
        if let error = outcome.error { viewModel.operationError = error }
        return outcome == .passed
    }

    // The prompt can stay up a while, so a delete also needs the level and the browsed source unchanged once it is in.
    private func provedDelete(raisedOn source: DataBrowserViewModel.RowSource) async -> Bool {
        let outcome = await SafeModeProof().checkWrite { connection.safeModeLevel }
        if let error = outcome.error { viewModel.operationError = error }
        return outcome == .passed && !viewModel.refusesDelete(raisedOn: source)
    }

    private func performSelectionDelete(_ pending: PendingRowsDelete) async {
        guard !viewModel.refusesDelete(raisedOn: pending.source) else {
            hapticError.toggle()
            return
        }
        guard await provedDelete(raisedOn: pending.source) else {
            hapticError.toggle()
            return
        }
        let total = pending.locators.count
        let deleted: Int
        do {
            deleted = try await coordinator.track(failed: { $0 < total }) { await viewModel.deleteRows(pending.locators) }
        } catch {
            viewModel.operationError = ConnectionCoordinator.refusal(for: error)
            hapticError.toggle()
            return
        }
        if deleted == total {
            hapticSuccess.toggle()
        } else {
            hapticError.toggle()
        }
    }

    private func performDelete(_ pending: PendingRowDelete) async {
        guard !viewModel.refusesDelete(raisedOn: pending.source) else {
            hapticError.toggle()
            return
        }
        guard await provedDelete(raisedOn: pending.source) else {
            hapticError.toggle()
            return
        }
        let locator = pending.locator
        let success: Bool
        do {
            success = try await coordinator.track(failed: { !$0 }) { await viewModel.deleteRow(locator) }
        } catch {
            viewModel.operationError = ConnectionCoordinator.refusal(for: error)
            hapticError.toggle()
            return
        }
        if success {
            hapticSuccess.toggle()
        } else {
            hapticError.toggle()
        }
    }
}

// Outside the struct's body, which is long enough already.
fileprivate extension DataBrowserView {
    // MARK: - Open Row

    var rowsWidthClass: UserInterfaceSizeClass? { settledWidthClass ?? horizontalSizeClass }

    var opensRowsBeside: Bool { rowInspector.opensBeside }

    // In Select mode the highlight is for the picked rows.
    var highlightedRow: Int? {
        isSelecting ? nil : rowInspector.openIndex(in: viewModel.window)
    }

    func pushedRow(index: Int) -> some View {
        PushedRowDetail(viewModel: rowDetail(index: index), coordinator: coordinator)
    }

    func rowDetail(index: Int) -> RowDetailViewModel {
        let viewModel = viewModel
        let coordinator = coordinator
        return RowDetailViewModel(
            columns: columns,
            rows: viewModel.window.rows,
            initialIndex: index,
            table: table,
            session: session,
            columnDetails: viewModel.columnDetails,
            databaseType: connection.type,
            schema: viewModel.schema,
            database: viewModel.database,
            safeModeLevel: { coordinator.connection.safeModeLevel },
            foreignKeys: viewModel.foreignKeys,
            onSaved: { Task { await viewModel.load(keepsRows: true) } },
            loadFullValue: { [schema = viewModel.schema, database = viewModel.database] ref in
                guard let session else { return nil }
                // With autocommit off, a MySQL read opens a transaction; a failed read refreshes too, and never redials.
                do {
                    let value = try await viewModel.loadFullValue(
                        driver: session.driver, ref: ref, databaseType: connection.type, schema: schema,
                        database: database
                    )
                    await coordinator.refreshTransaction()
                    return value
                } catch {
                    await coordinator.refreshTransaction()
                    throw error
                }
            },
            liveSession: { coordinator.writableSession }
        )
    }

    func openRow(_ index: Int) {
        // The column may already show another row, so its appearing does not say this.
        presenter?.noteUse(of: .detail)
        rowInspector.open(index, of: viewModel.window, makeDetail: rowDetail(index:))
    }

    // A page that failed to load keeps the row, which the next page can still hold. Off screen, a cancelled load can
    // leave part of a page; the browser loads again when it comes back.
    func followPage() {
        guard isOnScreen, viewModel.settledPage != nil else { return }
        rowInspector.follow(viewModel.window, indexOfRow: viewModel.index(ofRowIn:), makeDetail: rowDetail(index:))
    }

    func openingRows(_ content: some View) -> some View {
        content
            .modifier(RowInspector(
                model: rowInspector, coordinator: coordinator,
                previewReference: { fkPreviewItem = FKPreviewItem(reference: $0) }
            ) {
                rowInspector.discardAndOpenRequested(in: viewModel.window, makeDetail: rowDetail(index:))
            })
            .onChange(of: horizontalSizeClass) { _, widthClass in
                guard isOnScreen else { return }
                settledWidthClass = widthClass
            }
            .onChange(of: viewModel.settledPage) { followPage() }
            // A saved row waits for the reload its save starts: until then the page holds its old values.
            .onChange(of: rowInspector.isEditing) { _, isEditing in
                guard !isEditing, rowInspector.detail?.showSaveSuccess != true else { return }
                followPage()
            }
            .onChange(of: page) { _, page in
                if page == .structure { rowInspector.close() }
            }
    }
}

private struct PendingRowDelete {
    let locator: RowLocator
    let source: DataBrowserViewModel.RowSource
}

private struct PendingRowsDelete {
    let locators: [RowLocator]
    let source: DataBrowserViewModel.RowSource
}

private struct BrowseSource: Equatable {
    let driver: ObjectIdentifier?
    let schema: String?
    let database: String?

    init(session: ConnectionSession?, schema: String?, database: String?) {
        driver = session.map { ObjectIdentifier($0.driver) }
        self.schema = schema
        self.database = database
    }
}

private enum TablePage: String, CaseIterable, Identifiable {
    case data
    case structure

    var id: String { rawValue }

    var title: LocalizedStringResource {
        switch self {
        case .data: "Data"
        case .structure: "Structure"
        }
    }
}
