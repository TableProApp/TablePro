import SwiftUI
import TableProFFI
import TableProPluginKit
import TableProUtilities

struct SidebarView: View {
    @ObservedObject private var featureAccess = FeatureAccess.shared
    @StateObject private var viewModel: SidebarViewModel
    @ObservedObject private var sidebarDisplay = SidebarDisplayPreferences.shared
    @State private var showsSchemaProgress = false
    @State private var showsLoadedCatalog = false

    @ObservedObject private var catalog: ConnectionSidebarCatalog

    private var databaseManager: DatabaseManager { .shared }
    private var schemaService: SchemaService { .shared }
    private var treeMetadata: DatabaseTreeMetadataService { .shared }
    private var temporaryTables: TemporaryTableStore { .shared }

    @ObservedObject var sidebarState: SharedSidebarState
    @ObservedObject var windowState: WindowSidebarState
    @Binding var pendingTruncates: Set<DatabaseTreeTableRef>
    @Binding var pendingDeletes: Set<DatabaseTreeTableRef>

    var connectionId: UUID
    private weak var coordinator: MainContentCoordinator?

    private var tables: [TableInfo] {
        schemaService.tables(for: connectionId)
    }

    private var routines: [RoutineInfo] {
        schemaService.routines(for: connectionId)
    }

    private var triggers: [TriggerInfo] {
        schemaService.triggers(for: connectionId)
    }

    private var userDefinedTypes: [UserDefinedTypeInfo] {
        schemaService.userDefinedTypes(for: connectionId)
    }

    private var hasAnyMatch: Bool {
        if sidebarState.showsOnlyRecentTables { return hasRecentMatch }
        let declared = SidebarServerObjectKind.declared(by: DatabaseManager.shared.driver(for: connectionId))
        return SidebarObjectKind.ordered(declared: declared).contains { kind in
            countFor(kind: kind) > 0
        } || !otherSchemaMatches.isEmpty || !attachedSchemaMatches.isEmpty || hasTemporaryMatch
    }

    // The Recent filter lists only recent tables, so they are the only rows a match can come from.
    private var hasRecentMatch: Bool {
        !DatabaseTreeFilter.filteredRecentEntries(
            sidebarState.recentEntries(inDatabase: activeDatabase),
            searchText: viewModel.filterQuery,
            database: activeDatabase
        ).isEmpty
    }

    private var hasActiveFilter: Bool {
        !viewModel.filterQuery.isEmpty || sidebarState.showsOnlyRecentTables
    }

    // Asked only once no kind has a row: settled in every kind, with no folder the user made.
    private var holdsNoObjects: Bool {
        guard rootShape == .flat, sidebarState.redisKeyTreeViewModel == nil, !hasTableFolders else { return false }
        let declared = SidebarServerObjectKind.declared(by: DatabaseManager.shared.driver(for: connectionId))
        return DatabaseTreeSidePhases.flatRoot(
            connectionId: connectionId,
            declared: viewModel.databaseType.declaredObjectKinds.union(declared.map { SidebarObjectKind.server($0) }),
            serverKinds: groupingStrategy == .hierarchicalSchema ? [] : declared
        ).isSettledEmpty
    }

    private var hasTableFolders: Bool {
        guard let scope = CatalogEditAdoption().containerScope(
            database: activeDatabase, schema: coordinator?.toolbarState.currentSchema, connectionId: connectionId
        ) else { return false }
        return !TableFolderStorage.shared.layout(in: scope).isEmpty
    }

    private var attachedSchemaMatches: [String] {
        guard rootShape == .flat, !viewModel.filterQuery.isEmpty, let database = activeDatabase,
              PluginManager.shared.listsAttachedDatabases(for: viewModel.databaseType) else { return [] }
        let searchText = viewModel.filterQuery
        return SidebarAttachedSchemas.visible(
            attached: schemaService.attachedSchemas(for: connectionId),
            database: database,
            searchText: searchText,
            loadedContent: { schema in
                DatabaseTreeFilter.loadedObjectBuckets(
                    in: treeMetadata,
                    connectionId: connectionId,
                    database: database,
                    schema: schema,
                    searchText: searchText,
                    filter: { viewModel.containerBuckets(database: database, schema: schema, source: $0) }
                )
            }
        )
    }

    private var hasTemporaryMatch: Bool {
        let search = SidebarSearch(viewModel.filterQuery)
        let database = activeDatabase
        return temporaryTables.tables(connectionId: connectionId, database: database ?? "").contains {
            search.matchesObject(named: $0.name, comment: $0.comment, database: database, schema: $0.schema)
        }
    }

    // Counted too, or a search matching only another schema shows No Results and never draws the outline.
    private var otherSchemaMatches: [String] {
        guard rootShape == .flat, !viewModel.filterQuery.isEmpty, let database = activeDatabase,
              DatabaseTreeMetadataService.listsTablesPerSchema(groupingStrategy) else { return [] }
        let searchText = viewModel.filterQuery
        let systemSchemas = Set(PluginManager.shared.systemSchemaNames(for: viewModel.databaseType))
        let pending = Set(pendingTruncates.union(pendingDeletes).compactMap { ref -> String? in
            (ref.database ?? database) == database ? ref.qualifyingSchema : nil
        })
        return DatabaseTreeFilter.otherSchemaMatches(
            database: database,
            browsedSchema: coordinator?.toolbarState.currentSchema,
            searchText: searchText,
            hiddenSchemas: sidebarDisplay.options.showSystemContainers ? [] : systemSchemas,
            listingMatches: viewModel.schemaListingMatches(database: database, searchText: searchText),
            keptSchemas: SidebarSchemaFilter().keptSchemas(connectionId: connectionId, database: database)?
                .union(pending),
            loadedContent: { schema, listingMatches in
                DatabaseTreeFilter.loadedObjectBuckets(
                    in: treeMetadata,
                    connectionId: connectionId,
                    database: database,
                    schema: schema,
                    searchText: searchText,
                    listingMatches: listingMatches,
                    filter: { viewModel.containerBuckets(database: database, schema: schema, source: $0) }
                )
            }
        )
    }

    private var groupingStrategy: GroupingStrategy {
        PluginManager.shared.databaseGroupingStrategy(for: viewModel.databaseType)
    }

    // The outline's coordinator calls the same resolver, so the wrapper and the root never describe different sidebars.
    private var rootShape: SidebarRootShape {
        SidebarRootShapeResolver.resolve(
            groupingStrategy: groupingStrategy,
            showsAllContainers: sidebarState.showsAllContainers(groupingStrategy: groupingStrategy),
            supportsDatabaseTree: PluginManager.shared.supportsDatabaseTree(for: viewModel.databaseType)
        )
    }

    init(
        sidebarState: SharedSidebarState,
        windowState: WindowSidebarState,
        pendingTruncates: Binding<Set<DatabaseTreeTableRef>>,
        pendingDeletes: Binding<Set<DatabaseTreeTableRef>>,
        tableOperationOptions: Binding<[DatabaseTreeTableRef: TableOperationOptions]>,
        databaseType: DatabaseType,
        connectionId: UUID,
        coordinator: MainContentCoordinator? = nil
    ) {
        self.sidebarState = sidebarState
        self.windowState = windowState
        _pendingTruncates = pendingTruncates
        _pendingDeletes = pendingDeletes
        let vm = SidebarViewModel.shared(
            connectionId: connectionId,
            databaseType: databaseType,
            pendingTruncates: pendingTruncates,
            pendingDeletes: pendingDeletes,
            tableOperationOptions: tableOperationOptions
        )
        // Nothing observable is written here: this runs on every evaluation of the parent's body.
        _viewModel = StateObject(wrappedValue: vm)
        self.connectionId = connectionId
        self.coordinator = coordinator
        _catalog = ObservedObject(
            wrappedValue: coordinator?.sidebarCatalog ?? ConnectionSidebarCatalog(connectionId: connectionId, toolbarState: nil)
        )
    }

    var body: some View {
        VStack(spacing: 0) {
            switch sidebarState.selectedNavigator {
            case .objects:
                if #available(macOS 14.0, *) {
                    FeatureTipInline(tip: OpenQuicklyTip(shortcut: FeatureTipShortcut.display(for: .quickSwitcher)))
                }
                tablesContent
            case .queries:
                if let coordinator {
                    QueriesNavigatorView(
                        connectionId: connectionId,
                        sharedSidebarState: sidebarState,
                        coordinator: coordinator
                    )
                } else {
                    Color.clear
                }
            case .history, .search:
                Color.clear
            }
            if featureAccess.supportAudience == .prospect {
                SupportPromptLink(referrer: .sidebar)
                    .font(.caption)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
            }
        }
        // A new session, or a database whose session is another connection, holds its own temporary tables.
        .task(id: TemporaryTableReadKey(connectionId: connectionId, database: activeDatabase, isConnected: isConnected)) {
            guard isConnected else { return }
            TemporaryTableStore.shared.refresh(connectionId: connectionId)
        }
        .onAppear {
            coordinator?.sidebarViewModel = viewModel
            // A pane put back on screen shows the list it already had.
            showsLoadedCatalog = isCatalogLoaded
        }
        .onChange(of: isCatalogLoaded) { isLoaded in
            guard isLoaded else {
                showsLoadedCatalog = false
                return
            }
            // A refresh can put the catalog back to loading before the frame, and a stale true skips the next hold.
            CommittedTurn.after(in: coordinator?.contentWindow) { showsLoadedCatalog = isCatalogLoaded }
        }
        .onChange(of: windowState.pendingTableOperation?.id) { _ in
            guard let request = windowState.pendingTableOperation else { return }
            presentOperationAlert(for: request)
        }
    }

    private func presentOperationAlert(for request: PendingTableOperation) {
        let windowState = windowState
        guard let firstTable = request.tables.first else {
            windowState.resolveTableOperation(request)
            return
        }
        let prompt = TableOperationPrompt(
            operationType: request.operation,
            tableName: firstTable.table.name,
            tableCount: request.tables.count,
            cascadeSupported: PluginManager.shared.supportsCascadeDrop(for: viewModel.databaseType),
            foreignKeyDisableSupported: PluginManager.shared.supportsForeignKeyDisable(for: viewModel.databaseType)
        )
        let model = viewModel
        TableOperationAlert.present(prompt: prompt, window: coordinator?.contentWindow) { options in
            windowState.resolveTableOperation(request)
            guard let options else { return }
            model.confirmOperation(request, options: options)
        }
    }

    @ViewBuilder
    private var tablesContent: some View {
        switch rootShape {
        case .hierarchicalSchema: hierarchicalContent
        case .databaseTree: databaseTreeContent
        case .flat: flatContent
        }
    }

    @ViewBuilder
    private var databaseTreeContent: some View {
        if let coordinator {
            DatabaseTreeView(
                connectionId: connectionId,
                databaseType: viewModel.databaseType,
                viewModel: viewModel,
                windowState: windowState,
                pendingTruncates: $pendingTruncates,
                pendingDeletes: $pendingDeletes,
                coordinator: coordinator,
                toolbarState: coordinator.toolbarState,
                sidebarState: sidebarState,
                catalog: catalog
            )
        }
    }

    @ViewBuilder
    private var hierarchicalContent: some View {
        let presentation = SidebarContentState.resolveDeferringEmptyStates(
            state: presentedSchemaState,
            hasOutlastedGrace: showsSchemaProgress
        )
        Group {
            switch presentation {
            case .preparing:
                Color.clear
            case .failed(let message):
                errorState(message: message)
            case .loading:
                loadingState
            case .noDatabaseSelected:
                noDatabaseSelectedState
            case .filteredEmpty, .empty, .list:
                SidebarTreeView(
                    connectionId: connectionId,
                    viewModel: viewModel,
                    windowState: windowState,
                    sidebarState: sidebarState,
                    pendingTruncates: $pendingTruncates,
                    pendingDeletes: $pendingDeletes,
                    coordinator: coordinator,
                    catalog: catalog
                )
            }
        }
        .loadingRevealGate(
            isActive: presentation == .preparing || presentation == .loading,
            isRevealed: $showsSchemaProgress
        )
    }

    private var isCatalogLoaded: Bool {
        if case .loaded = schemaService.state(for: connectionId) { return true }
        return false
    }

    // A connection's first catalog can land in the turn that commits the restored tab's frame, and building the
    // outline there made one stall of both. The outline goes up in a later turn, the loading state held till then.
    private var presentedSchemaState: SchemaState {
        SidebarContentState.presentedState(schemaService.state(for: connectionId), showsLoaded: showsLoadedCatalog)
    }

    private func objectListPresentation(keys: RedisKeyTreeRows.SearchAnswer) -> SidebarContentState {
        let isFiltering = hasActiveFilter
        let anyMatch = keys == .match || hasAnyMatch
        return SidebarContentState.resolve(
            state: presentedSchemaState,
            hasActiveFilter: isFiltering,
            hasAnyMatch: anyMatch,
            hasOutlastedGrace: showsSchemaProgress,
            needsDatabaseSelection: needsDatabaseSelection,
            awaitsSearchListing: keys == .pending || awaitsSearchListing,
            holdsNoObjects: !isFiltering && !anyMatch && holdsNoObjects
        )
    }

    private var awaitsSearchListing: Bool {
        guard rootShape == .flat, !viewModel.filterQuery.isEmpty, let database = activeDatabase,
              DatabaseTreeMetadataService.listsTablesPerSchema(groupingStrategy) else { return false }
        switch treeMetadata.allSchemaTablesLoadState(connectionId: connectionId, database: database) {
        case .loading: return true
        // A search asks for it at once, but never while disconnected.
        case .idle: return databaseManager.session(for: connectionId)?.reportedStatus.isConnected == true
        case .loaded, .failed: return false
        }
    }

    private var needsDatabaseSelection: Bool {
        viewModel.databaseType.browsingRequiresSelectedDatabase && activeDatabase == nil
    }

    // A Redis key tree loads on its own, so its answer reaches the gate through a view that observes it.
    @ViewBuilder
    private var flatContent: some View {
        if let keyTree = sidebarState.redisKeyTreeViewModel {
            RedisKeySearchReader(keyTree: keyTree, searchText: viewModel.filterQuery) { keys in
                flatContent(keys: keys)
            }
        } else {
            flatContent(keys: .noMatch)
        }
    }

    // Resolved above the switch, so the pure, tested resolver decides every branch.
    @ViewBuilder
    private func flatContent(keys: RedisKeyTreeRows.SearchAnswer) -> some View {
        let presentation = objectListPresentation(keys: keys)
        Group {
            switch presentation {
            case .preparing:
                Color.clear
            case .loading:
                loadingState
            case .failed(let message):
                errorState(message: message)
            case .noDatabaseSelected:
                noDatabaseSelectedState
            case .filteredEmpty:
                filteredEmptyState
            case .empty:
                emptyState
            case .list:
                tableList
            }
        }
        .loadingRevealGate(
            isActive: presentation == .preparing || presentation == .loading,
            isRevealed: $showsSchemaProgress
        )
    }

    private var loadingState: some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text("Loading objects")
                .foregroundStyle(.secondary)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private func errorState(message: String) -> some View {
        UnavailableStateView {
            Label(String(localized: "Couldn't Load Objects"), systemImage: "exclamationmark.triangle")
        } description: {
            RevealedTextView(message)
        } actions: {
            Button(String(localized: "Retry")) {
                Task { await schemaService.refresh(connectionId: connectionId) }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var noDatabaseSelectedState: some View {
        UnavailableStateView {
            Label(String(localized: "No Database Selected"), systemImage: "cylinder")
        } description: {
            Text("Choose a database to browse its objects.")
        } actions: {
            Button(String(localized: "Choose a Database…")) {
                coordinator?.commandActions?.openDatabaseSwitcher()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var emptyState: some View {
        UnavailableStateView {
            Label(String(localized: "No Tables"), systemImage: "tablecells")
        } description: {
            if let activeDatabase {
                Text(String(format: String(localized: "The database %@ has no tables."), activeDatabase))
            } else {
                Text("This database has no tables.")
            }
        } actions: {
            if SidebarCreationFacts.resolve(
                connectionId: connectionId,
                databaseType: viewModel.databaseType,
                offersBrowsedFolders: false,
                activeDatabase: activeDatabase
            ).canCreateTable {
                Button(String(localized: "New Table…")) {
                    coordinator?.commandActions?.createNewTable()
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var filteredEmptyState: some View {
        UnavailableStateView {
            Label(filteredEmptyTitle, systemImage: "line.3.horizontal.decrease.circle")
        } actions: {
            Button(String(localized: "Clear Filter")) {
                sidebarState.searchText = ""
                sidebarState.showsOnlyRecentTables = false
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var filteredEmptyTitle: String {
        let text = viewModel.filterQuery
        guard !text.isEmpty else { return String(localized: "No Recent Tables") }
        return String(format: String(localized: "No Objects Match \u{201C}%@\u{201D}"), text)
    }

    private var activeDatabase: String? {
        let name = coordinator?.browseDatabaseName ?? ""
        return name.isEmpty ? nil : name
    }

    private var isConnected: Bool {
        databaseManager.session(for: connectionId)?.reportedStatus == .connected
    }

    private var tableList: some View {
        DatabaseTreeOutlineView(
            connectionId: connectionId,
            databaseType: viewModel.databaseType,
            coordinator: coordinator,
            windowState: windowState,
            sidebarState: sidebarState,
            viewModel: viewModel,
            pendingTruncates: pendingTruncates,
            pendingDeletes: pendingDeletes,
            searchText: viewModel.filterQuery,
            isConnected: isConnected,
            activeDatabase: activeDatabase,
            activeSchema: coordinator?.toolbarState.currentSchema,
            selectedTables: windowState.selectedTables,
            showsRowCounts: sidebarDisplay.options.showRowCounts,
            showSystemContainers: sidebarDisplay.options.showSystemContainers,
            showsPartitions: sidebarDisplay.options.showPartitions,
            rowSizePreference: sidebarDisplay.options.rowSize
        )
    }

    private func countFor(kind: SidebarObjectKind) -> Int {
        switch kind.category {
        case .table:   return viewModel.filteredTables(of: kind, from: tables).count
        case .routine: return viewModel.filteredRoutines(of: kind, from: routines).count
        case .trigger: return viewModel.filteredTriggers(from: triggers).count
        case .type:    return viewModel.filteredUserTypes(from: userDefinedTypes).count
        case .server:
            guard let serverKind = kind.serverKind else { return 0 }
            return viewModel.filteredServerObjects(
                kindId: serverKind.id,
                from: schemaService.serverObjects(for: connectionId, kindId: serverKind.id)
            ).count
        }
    }
}

private struct TemporaryTableReadKey: Hashable {
    let connectionId: UUID
    let database: String?
    let isConnected: Bool
}

#Preview {
    SidebarView(
        sidebarState: SharedSidebarState(),
        windowState: WindowSidebarState(),
        pendingTruncates: .constant([]),
        pendingDeletes: .constant([]),
        tableOperationOptions: .constant([:]),
        databaseType: .mysql,
        connectionId: UUID()
    )
    .frame(width: 250, height: 400)
}

private struct RedisKeySearchReader<Content: View>: View {
    @ObservedObject var keyTree: RedisKeyTreeViewModel
    let searchText: String
    @ViewBuilder let content: (RedisKeyTreeRows.SearchAnswer) -> Content

    var body: some View {
        content(RedisKeyTreeRows.searchAnswer(for: keyTree.state, searchText: searchText))
    }
}
