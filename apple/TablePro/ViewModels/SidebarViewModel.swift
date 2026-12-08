//
//  SidebarViewModel.swift
//  TablePro
//

import Combine
import os
import SwiftUI
import TableProPluginKit
import TableProUtilities

@MainActor
final class SidebarViewModel: ObservableObject {
    private var searchTextObservation: AnyCancellable?
    private static let logger = Logger(subsystem: "com.TablePro", category: "SidebarViewModel")
    private static var registry: [UUID: SidebarViewModel] = [:]

    static func shared(
        connectionId: UUID,
        databaseType: DatabaseType,
        pendingTruncates: Binding<Set<DatabaseTreeTableRef>>,
        pendingDeletes: Binding<Set<DatabaseTreeTableRef>>,
        tableOperationOptions: Binding<[DatabaseTreeTableRef: TableOperationOptions]>
    ) -> SidebarViewModel {
        if let existing = registry[connectionId] {
            existing.updateBindings(
                pendingTruncates: pendingTruncates,
                pendingDeletes: pendingDeletes,
                tableOperationOptions: tableOperationOptions
            )
            return existing
        }
        let viewModel = SidebarViewModel(
            pendingTruncates: pendingTruncates,
            pendingDeletes: pendingDeletes,
            tableOperationOptions: tableOperationOptions,
            databaseType: databaseType,
            connectionId: connectionId
        )
        registry[connectionId] = viewModel
        return viewModel
    }

    static func removeConnection(_ connectionId: UUID) {
        registry.removeValue(forKey: connectionId)
    }

    func updateBindings(
        pendingTruncates: Binding<Set<DatabaseTreeTableRef>>,
        pendingDeletes: Binding<Set<DatabaseTreeTableRef>>,
        tableOperationOptions: Binding<[DatabaseTreeTableRef: TableOperationOptions]>
    ) {
        pendingTruncatesBinding = pendingTruncates
        pendingDeletesBinding = pendingDeletes
        tableOperationOptionsBinding = tableOperationOptions
    }

    // MARK: - Expansion State

    struct ExpansionState: Sendable {
        var values: [SidebarObjectKind: Bool]

        init(values: [SidebarObjectKind: Bool] = [:]) {
            self.values = values
        }

        subscript(kind: SidebarObjectKind) -> Bool {
            get { values[kind] ?? Self.defaultValue(for: kind) }
            set { values[kind] = newValue }
        }

        static func defaultValue(for kind: SidebarObjectKind) -> Bool {
            kind.isExpandedByDefault
        }
    }

    // MARK: - Published State

    /// The text in the sidebar's filter field, which the field itself writes into
    /// `SharedSidebarState`. This is a window onto that one value rather than a second copy, so a
    /// write here is a write there.
    var searchText: String {
        get { sharedState.searchText }
        set {
            let oldValue = sharedState.searchText
            sharedState.searchText = newValue
            scheduleFilterQueryUpdate(oldValue: oldValue)
        }
    }

    /// Watches the shared state directly instead of being told by a view's `onChange`. The relay
    /// meant a keystroke reached the filter only while a SwiftUI body was evaluating, and the view
    /// that carried it also re-seeded the debounce on every rebuild.
    private func observeSearchText() {
        searchTextObservation = sharedState.onMainActorChange { [weak self] in
            guard let self else { return }
            self.scheduleFilterQueryUpdate(oldValue: self.filterQuery)
            self.noteFilterFieldFocus()
            // The field's focus and the schema filter live there too: focus starts a search, and a filter edit selects another listing.
            self.loadAllSchemaTablesForSearch()
        }
    }

    @Published private(set) var filterQuery = "" {
        didSet {
            invalidateFilterCaches()
            if filterQuery.isEmpty { listingMatchesMemo.removeAll() }
            // Once per search, not per keystroke: a failed or partly unlisted listing was read again on every refinement.
            if oldValue.isEmpty {
                if searchStartedAtFocus {
                    searchStartedAtFocus = false
                } else {
                    listingDemand.reset()
                }
            }
            loadAllSchemaTablesForSearch()
        }
    }

    private var wasFilterFieldFocused = false
    // A search starts at focus or at its first character, whichever comes first, and asks for a listing once.
    private var searchStartedAtFocus = false

    private func noteFilterFieldFocus() {
        let isFocused = sharedState.isFilterFieldFocused
        guard isFocused != wasFilterFieldFocused else { return }
        wasFilterFieldFocused = isFocused
        if isFocused, filterQuery.isEmpty {
            listingDemand.reset()
            searchStartedAtFocus = true
        } else if !isFocused {
            searchStartedAtFocus = false
        }
    }

    private var listingMatchesMemo = DatabaseTreeFilter.SchemaListingMatchesMemo()

    private var listingDemand = AllSchemaTablesDemand()
    private var listingDemandObservations: [AnyCancellable] = []

    private var filterDebounceTask: Task<Void, Never>?
    private var filterPacer = SidebarFilterPacer()
    private var refreshTiming: RefreshTiming?
    private var refreshTimingGeneration = 0

    /// One applied query, timed from its write to the end of the run loop turn that rebuilt the
    /// outline for it. Every window of the connection rebuilds in that same turn, so one timing
    /// covers them all.
    private struct RefreshTiming {
        enum Phase {
            case awaitingRebuild(inWriteTurn: Bool)
            case rebuiltInWriteTurn
            case rebuiltLater
        }

        let generation: Int
        let query: String
        var start: Duration
        var phase: Phase
    }

    @Published var expanded: ExpansionState {
        didSet { persistExpansion(oldValue: oldValue) }
    }
    @Published var isRedisKeysExpanded: Bool {
        didSet {
            defaults.set(
                isRedisKeysExpanded,
                forKey: SidebarPersistenceKey.redisKeysExpanded(connectionId: connectionId)
            )
        }
    }
    @Published var isRecentsExpanded: Bool {
        didSet {
            defaults.set(
                isRecentsExpanded,
                forKey: SidebarPersistenceKey.recentsExpanded(connectionId: connectionId)
            )
        }
    }
    @Published var isFavoritesExpanded: Bool {
        didSet {
            defaults.set(
                isFavoritesExpanded,
                forKey: SidebarPersistenceKey.favoritesExpanded(connectionId: connectionId)
            )
        }
    }
    @Published var isFoldersExpanded: Bool {
        didSet {
            defaults.set(
                isFoldersExpanded,
                forKey: SidebarPersistenceKey.foldersExpanded(connectionId: connectionId)
            )
        }
    }
    @Published var isTemporaryExpanded: Bool {
        didSet {
            defaults.set(
                isTemporaryExpanded,
                forKey: SidebarPersistenceKey.temporaryExpanded(connectionId: connectionId)
            )
        }
    }

    // MARK: - Binding Storage

    // Plumbing, not drawn state: `SidebarView.init` hands them over on every evaluation of its parent, and a publish
    // there would redraw the sidebar, and repeat its search, each time.
    private var pendingTruncatesBinding: Binding<Set<DatabaseTreeTableRef>>
    private var pendingDeletesBinding: Binding<Set<DatabaseTreeTableRef>>
    private var tableOperationOptionsBinding: Binding<[DatabaseTreeTableRef: TableOperationOptions]>
    let databaseType: DatabaseType

    // MARK: - Dependencies

    private let connectionId: UUID
    private let defaults: UserDefaults
    private let clock: any Clock<Duration>
    private let elapsed: @MainActor () -> Duration
    private let onTurnEnd: @MainActor (@escaping @MainActor () -> Void) -> Void

    /// The single connection-scoped state holder. Search text and the Redis key
    /// tree live here so this view model and the sidebar views share one source.
    let sharedState: SharedSidebarState

    // MARK: - Convenience Accessors

    var pendingTruncates: Set<DatabaseTreeTableRef> {
        get { pendingTruncatesBinding.wrappedValue }
        set { pendingTruncatesBinding.wrappedValue = newValue }
    }

    var pendingDeletes: Set<DatabaseTreeTableRef> {
        get { pendingDeletesBinding.wrappedValue }
        set { pendingDeletesBinding.wrappedValue = newValue }
    }

    var tableOperationOptions: [DatabaseTreeTableRef: TableOperationOptions] {
        get { tableOperationOptionsBinding.wrappedValue }
        set { tableOperationOptionsBinding.wrappedValue = newValue }
    }

    var isTablesExpanded: Bool {
        get { expanded[.table] }
        set { expanded[.table] = newValue }
    }

    // MARK: - Initialization

    init(
        pendingTruncates: Binding<Set<DatabaseTreeTableRef>>,
        pendingDeletes: Binding<Set<DatabaseTreeTableRef>>,
        tableOperationOptions: Binding<[DatabaseTreeTableRef: TableOperationOptions]>,
        databaseType: DatabaseType,
        connectionId: UUID,
        defaults: UserDefaults = AppStorageEnvironment.shared.defaults,
        clock: any Clock<Duration> = ContinuousClock(),
        onTurnEnd: @escaping @MainActor (@escaping @MainActor () -> Void) -> Void = RunLoopTurn.onEnd
    ) {
        self.pendingTruncatesBinding = pendingTruncates
        self.pendingDeletesBinding = pendingDeletes
        self.tableOperationOptionsBinding = tableOperationOptions
        self.databaseType = databaseType
        self.connectionId = connectionId
        self.defaults = defaults
        self.clock = clock
        self.elapsed = Self.timeline(on: clock)
        self.onTurnEnd = onTurnEnd
        self.sharedState = SharedSidebarState.forConnection(connectionId)
        self.expanded = Self.loadInitialExpansion(connectionId: connectionId, defaults: defaults)
        self.isRedisKeysExpanded = Self.loadExpansion(
            perConnectionKey: SidebarPersistenceKey.redisKeysExpanded(connectionId: connectionId),
            legacyKey: SidebarPersistenceKey.legacyRedisKeysExpanded,
            defaultValue: true,
            defaults: defaults
        )
        self.isRecentsExpanded = Self.loadExpansion(
            perConnectionKey: SidebarPersistenceKey.recentsExpanded(connectionId: connectionId),
            defaultValue: true,
            defaults: defaults
        )
        self.isFavoritesExpanded = Self.loadExpansion(
            perConnectionKey: SidebarPersistenceKey.favoritesExpanded(connectionId: connectionId),
            defaultValue: true,
            defaults: defaults
        )
        self.isFoldersExpanded = Self.loadExpansion(
            perConnectionKey: SidebarPersistenceKey.foldersExpanded(connectionId: connectionId),
            defaultValue: true,
            defaults: defaults
        )
        self.isTemporaryExpanded = Self.loadExpansion(
            perConnectionKey: SidebarPersistenceKey.temporaryExpanded(connectionId: connectionId),
            defaultValue: true,
            defaults: defaults
        )
        /// Seeded once, at creation, from whatever the field already holds. Doing it from a view's
        /// initializer instead ran on every view-graph pass.
        self.filterQuery = Self.appliedQuery(self.sharedState.searchText)
        observeSearchText()
        observeListingDemand()
    }

    private static func timeline<C: Clock>(on clock: C) -> @MainActor () -> Duration where C.Duration == Duration {
        let origin = clock.now
        return { origin.duration(to: clock.now) }
    }

    private func observeListingDemand() {
        listingDemandObservations = [
            DatabaseTreeMetadataService.shared.onMainActorChange { [weak self] in self?.loadAllSchemaTablesForSearch() },
            DatabaseManager.shared.onMainActorChange { [weak self] in self?.loadAllSchemaTablesForSearch() },
            SchemaService.shared.$attachedSchemasInOrder
                .removeDuplicates()
                .receive(on: RunLoop.main)
                .sink { [weak self] _ in self?.loadAllSchemaTablesForSearch() }
        ]
    }

    private static func loadInitialExpansion(connectionId: UUID, defaults: UserDefaults) -> ExpansionState {
        var values: [SidebarObjectKind: Bool] = [:]
        for kind in SidebarObjectKind.builtIn {
            values[kind] = loadKindExpansion(connectionId: connectionId, kind: kind, defaults: defaults)
        }
        let serverKey = SidebarPersistenceKey.serverKindsExpanded(connectionId: connectionId)
        for (id, expanded) in defaults.dictionary(forKey: serverKey) ?? [:] {
            guard let expanded = expanded as? Bool, !id.isEmpty else { continue }
            values[.server(SidebarServerObjectKind(id: id))] = expanded
        }
        return ExpansionState(values: values)
    }

    private static func loadKindExpansion(connectionId: UUID, kind: SidebarObjectKind, defaults: UserDefaults) -> Bool {
        let perKindKey = SidebarPersistenceKey.expanded(connectionId: connectionId, kind: kind)
        if defaults.object(forKey: perKindKey) != nil {
            return defaults.bool(forKey: perKindKey)
        }
        if kind == .table {
            let legacyPerConnection = SidebarPersistenceKey.tablesExpanded(connectionId: connectionId)
            if defaults.object(forKey: legacyPerConnection) != nil {
                let seeded = defaults.bool(forKey: legacyPerConnection)
                defaults.set(seeded, forKey: perKindKey)
                return seeded
            }
            if defaults.object(forKey: SidebarPersistenceKey.legacyTablesExpanded) != nil {
                let seeded = defaults.bool(forKey: SidebarPersistenceKey.legacyTablesExpanded)
                defaults.set(seeded, forKey: perKindKey)
                return seeded
            }
        }
        return ExpansionState.defaultValue(for: kind)
    }

    private static func loadExpansion(
        perConnectionKey: String,
        legacyKey: String? = nil,
        defaultValue: Bool,
        defaults: UserDefaults
    ) -> Bool {
        if defaults.object(forKey: perConnectionKey) != nil {
            return defaults.bool(forKey: perConnectionKey)
        }
        if let legacyKey, defaults.object(forKey: legacyKey) != nil {
            let seeded = defaults.bool(forKey: legacyKey)
            defaults.set(seeded, forKey: perConnectionKey)
            return seeded
        }
        return defaultValue
    }

    private func persistExpansion(oldValue: ExpansionState) {
        for kind in SidebarObjectKind.builtIn where oldValue[kind] != expanded[kind] {
            defaults.set(
                expanded[kind],
                forKey: SidebarPersistenceKey.expanded(connectionId: connectionId, kind: kind)
            )
        }
        let serverKinds = Set(oldValue.values.keys).union(expanded.values.keys).compactMap(\.serverKind)
        guard serverKinds.contains(where: { oldValue[.server($0)] != expanded[.server($0)] }) else { return }
        var stored: [String: Bool] = [:]
        for (kind, isExpanded) in expanded.values {
            guard let serverKind = kind.serverKind else { continue }
            stored[serverKind.id] = isExpanded
        }
        defaults.set(stored, forKey: SidebarPersistenceKey.serverKindsExpanded(connectionId: connectionId))
    }

    // MARK: - Batch Operations

    // Refs, not names: the queue outlives a database switch, so a name would resolve at Save time against whatever tab is in front.
    func batchToggleTruncate(refs targets: [DatabaseTreeTableRef], from window: WindowSidebarState) {
        guard !targets.isEmpty else { return }
        // Unstaging comes first, so a queued truncate stays removable after a Redis SELECT leaves the engine unable to express it.
        guard !targets.allSatisfy({ pendingTruncates.contains($0) }) else {
            unstage(targets, from: &pendingTruncatesBinding.wrappedValue)
            return
        }

        // The whole batch is refused, as both menus do, rather than truncating the part that qualifies.
        guard TableOperationEligibility.canTruncate(targets) else {
            Self.logger.warning("Refused to stage a truncate against an object that holds no rows of its own")
            return
        }
        if let eligibility = tableOperationEligibility(for: targets),
           !TableOperationEligibility.canTruncate(targets, context: eligibility) {
            Self.logger.warning("Refused to stage a truncate the engine has no statement for")
            return
        }
        window.requestTableOperation(.truncate, on: targets)
    }

    func batchToggleDelete(refs targets: [DatabaseTreeTableRef], from window: WindowSidebarState) {
        guard !targets.isEmpty else { return }
        guard !targets.allSatisfy({ pendingDeletes.contains($0) }) else {
            unstage(targets, from: &pendingDeletesBinding.wrappedValue)
            return
        }

        // Without this gate a drop the engine cannot express reached Save and failed there, after the prompt promised it.
        if let eligibility = tableOperationEligibility(for: targets),
           !TableOperationEligibility.canDrop(targets, context: eligibility) {
            Self.logger.warning("Refused to stage a drop the engine has no statement for")
            return
        }
        window.requestTableOperation(.drop, on: targets)
    }

    /// Nil when there is no driver to ask, which is not the same as "refused": with no session
    /// nothing can run anyway, and answering `.unavailable` there would make the view model
    /// untestable and silently refuse every staging call.
    private func tableOperationEligibility(
        for targets: [DatabaseTreeTableRef]
    ) -> TableOperationEligibility.Context? {
        guard let driver = DatabaseManager.shared.driver(for: connectionId) else { return nil }
        return driver.tableOperationEligibility(for: targets, isReadOnly: false)
    }

    private func unstage(_ targets: [DatabaseTreeTableRef], from queue: inout Set<DatabaseTreeTableRef>) {
        var options = tableOperationOptions
        for ref in targets {
            queue.remove(ref)
            options.removeValue(forKey: ref)
        }
        tableOperationOptions = options
    }

    func confirmOperation(_ request: PendingTableOperation, options: TableOperationOptions) {
        var updatedTruncates = pendingTruncates
        var updatedDeletes = pendingDeletes
        var updatedOptions = tableOperationOptions

        for ref in request.tables {
            if request.operation == .truncate {
                updatedDeletes.remove(ref)
                updatedTruncates.insert(ref)
            } else {
                updatedTruncates.remove(ref)
                updatedDeletes.insert(ref)
            }
            updatedOptions[ref] = options
        }

        pendingTruncates = updatedTruncates
        pendingDeletes = updatedDeletes
        tableOperationOptions = updatedOptions
    }

    // MARK: - Clipboard

    static func copyTableNames(of tables: Set<DatabaseTreeTableRef>) {
        guard !tables.isEmpty else { return }
        let names = tables.map { $0.table.name }.sorted()
        ClipboardService.shared.writeText(names.joined(separator: ","))
    }

    // MARK: - Filtering

    // The bodies around the outline ask for the same container verdicts on every evaluation; each filters a container
    // once per query and catalog buffer. Plain storage, since a verdict is derived and never drawn by itself. Emptied
    // when the query changes, so a container read under an earlier query does not keep its rows alive.
    private var containerBucketMemo = DatabaseTreeBucketMemo<DatabaseTreeContainerSlot>()
    private var containerBucketQuery = ""

    func containerBuckets(database: String, schema: String?, source: DatabaseTreeBucketSource) -> DatabaseTreeObjectBuckets {
        if source.searchText != containerBucketQuery {
            containerBucketMemo = DatabaseTreeBucketMemo()
            containerBucketQuery = source.searchText
        }
        return containerBucketMemo.buckets(for: DatabaseTreeContainerSlot(database: database, schema: schema), source: source)
    }

    // Keyed by the rows themselves: a catalog commits its side lists before the generation moves.
    private struct FilterKey<Element>: Equatable {
        let rows: SameRows<Element>
        let query: String
        let database: String?
    }

    private var cachedKindBuckets: [SidebarObjectKind: [TableInfo]] = [:]
    private var cachedKindRows: SameRows<TableInfo>?

    private var cachedFilteredByKind: [SidebarObjectKind: [TableInfo]] = [:]
    private var cachedFilteredByKindKey: FilterKey<TableInfo>?

    private var cachedFilteredRoutines: [SidebarObjectKind: [RoutineInfo]] = [:]
    private var cachedFilteredRoutinesKey: FilterKey<RoutineInfo>?
    private var cachedFilteredTriggers: [TriggerInfo] = []
    private var cachedFilteredTriggersKey: FilterKey<TriggerInfo>?
    private var cachedFilteredUserTypes: [UserDefinedTypeInfo] = []
    private var cachedFilteredUserTypesKey: FilterKey<UserDefinedTypeInfo>?
    private var cachedFilteredServerObjects: [String: (key: FilterKey<ServerObjectInfo>, objects: [ServerObjectInfo])] = [:]

    private func filterKey<Element>(_ rows: [Element]) -> FilterKey<Element> {
        FilterKey(rows: SameRows(rows: rows), query: filterQuery, database: browsedDatabase)
    }

    func tables(of kind: SidebarObjectKind, from tables: [TableInfo]) -> [TableInfo] {
        guard kind.category == .table else { return [] }
        let rows = SameRows(rows: tables)
        if cachedKindRows != rows {
            rebuildKindBuckets(from: tables)
            cachedKindRows = rows
        }
        return cachedKindBuckets[kind] ?? []
    }

    func filteredTables(of kind: SidebarObjectKind, from tables: [TableInfo]) -> [TableInfo] {
        let key = filterKey(tables)
        if cachedFilteredByKindKey != key {
            for tableKind in SidebarObjectKind.builtIn where tableKind.category == .table {
                cachedFilteredByKind[tableKind] = applyQuery(key.query, to: self.tables(of: tableKind, from: tables))
            }
            cachedFilteredByKindKey = key
        }
        return cachedFilteredByKind[kind] ?? []
    }

    func filteredRoutines(of kind: SidebarObjectKind, from routines: [RoutineInfo]) -> [RoutineInfo] {
        let key = filterKey(routines)
        if cachedFilteredRoutinesKey != key {
            let procs = routines.filter { $0.kind == .procedure }
            let funcs = routines.filter { $0.kind == .function }
            cachedFilteredRoutines[.procedure] = applyRoutineQuery(key.query, to: procs)
            cachedFilteredRoutines[.function] = applyRoutineQuery(key.query, to: funcs)
            cachedFilteredRoutinesKey = key
        }
        return cachedFilteredRoutines[kind] ?? []
    }

    func filteredTriggers(from triggers: [TriggerInfo]) -> [TriggerInfo] {
        let key = filterKey(triggers)
        if cachedFilteredTriggersKey != key {
            cachedFilteredTriggers = DatabaseTreeFilter.filteredTriggers(triggers, searchText: key.query, database: key.database)
            cachedFilteredTriggersKey = key
        }
        return cachedFilteredTriggers
    }

    func filteredUserTypes(from types: [UserDefinedTypeInfo]) -> [UserDefinedTypeInfo] {
        let key = filterKey(types)
        if cachedFilteredUserTypesKey != key {
            cachedFilteredUserTypes = DatabaseTreeFilter.filteredUserTypes(types, searchText: key.query, database: key.database)
            cachedFilteredUserTypesKey = key
        }
        return cachedFilteredUserTypes
    }

    func filteredServerObjects(kindId: String, from objects: [ServerObjectInfo]) -> [ServerObjectInfo] {
        let key = filterKey(objects)
        if let cached = cachedFilteredServerObjects[kindId], cached.key == key {
            return cached.objects
        }
        let filtered = DatabaseTreeFilter.filteredServerObjects(objects, searchText: key.query, database: key.database)
        cachedFilteredServerObjects[kindId] = (key, filtered)
        return filtered
    }

    func effectiveExpanded(kind: SidebarObjectKind, hasMatches: Bool) -> Bool {
        if !filterQuery.isEmpty && hasMatches { return true }
        return expanded[kind]
    }

    // A qualified search reaches this list only when it names the browsed schema; other schemas are listed below it.
    private func applyQuery(_ query: String, to tables: [TableInfo]) -> [TableInfo] {
        SidebarSearch(query).ranked(
            tables, name: { $0.name }, comment: { $0.comment }, database: browsedDatabase, schema: { $0.schema }
        )
    }

    // The outline, the sidebar's body and the hierarchical tree all judge schemas against this one scan.
    func schemaListingMatches(database: String, searchText: String) -> DatabaseTreeFilter.SchemaListingMatches? {
        let service = DatabaseTreeMetadataService.shared
        guard let listing = service.allSchemaTablesLoadState(connectionId: connectionId, database: database).value else {
            return nil
        }
        return listingMatchesMemo.matches(
            listing: listing,
            database: database,
            searchText: searchText,
            covered: DatabaseTreeFilter.coveredSchemas(
                service.allSchemaTablesSelection(connectionId: connectionId, database: database)
            )
        )
    }

    /// Goes through DatabaseTreeFilter so the flat root and the tree share one dedup owner. The
    /// flat root used to rank without deduplicating, so a driver that returned one routine twice
    /// handed NSOutlineView the same node object at several row indices and selection snapped back
    /// to the first of them.
    private func applyRoutineQuery(_ query: String, to routines: [RoutineInfo]) -> [RoutineInfo] {
        DatabaseTreeFilter.filteredRoutines(routines, searchText: query, database: browsedDatabase)
    }

    /// Every object the flat list holds lives in this database, which a qualified search can name.
    private var browsedDatabase: String? {
        DatabaseManager.shared.browseScope(for: connectionId)?.database
    }

    /// A search has to judge schemas nobody has opened, and the all-schema listing is what answers
    /// for them. It is asked for here rather than by the outline, because a flat list with no local
    /// match shows "No Results" in place of the outline, which then never sees the search at all.
    private func loadAllSchemaTablesForSearch() {
        // A focused field is a search about to start, and its first keystroke would otherwise wait out the read.
        guard !filterQuery.isEmpty || sharedState.isFilterFieldFocused else { return }
        let service = DatabaseTreeMetadataService.shared
        let connectionId = connectionId
        loadAttachedSchemaObjectsForSearch(service: service)
        let databases = Self.databasesListedForSearch(
            grouping: PluginManager.shared.databaseGroupingStrategy(for: databaseType),
            browsedDatabase: browsedDatabase,
            databasesWithSchemaLists: Set(
                service.schemaList.compactMap { key, state in
                    key.connectionId == connectionId && state.value != nil ? key.database : nil
                }
            ),
            layout: sharedState.sidebarLayout
        )
        let isConnected = DatabaseManager.shared.session(for: connectionId)?.reportedStatus == .connected
        let schemaFilter = SidebarSchemaFilter()
        for database in databases {
            listingDemand.requestIfNeeded(
                connectionId: connectionId,
                database: database,
                selection: schemaFilter.selection(connectionId: connectionId, database: database),
                isConnected: isConnected,
                service: service
            )
        }
    }

    /// An attached database lists nothing until its row is opened, so a search reads every one the
    /// connection holds, once, to judge it.
    private func loadAttachedSchemaObjectsForSearch(service: DatabaseTreeMetadataService) {
        guard PluginManager.shared.listsAttachedDatabases(for: databaseType),
              let database = browsedDatabase,
              DatabaseManager.shared.session(for: connectionId)?.reportedStatus == .connected
        else { return }
        let connectionId = connectionId
        for schema in SchemaService.shared.attachedSchemas(for: connectionId)
            where service.objectsNeedFetch(connectionId: connectionId, database: database, schema: schema) {
            Task { await service.loadObjects(connectionId: connectionId, database: database, schema: schema) }
        }
    }

    /// A schema-grouped tree asks for the browsed database and every database whose schemas it
    /// already shows, never one the user has not opened. A hierarchical tree shows the schemas of
    /// the browsed database alone, and an engine connected with no database name still has one.
    nonisolated static func databasesListedForSearch(
        grouping: GroupingStrategy,
        browsedDatabase: String?,
        databasesWithSchemaLists: Set<String>,
        layout: SidebarLayout = .tree
    ) -> Set<String> {
        switch grouping {
        case .bySchema:
            let browsed = browsedDatabase.flatMap { $0.isEmpty ? nil : $0 }
            // The flat list never shows another database.
            if layout == .flat { return Set([browsed].compactMap { $0 }) }
            guard let browsed else { return databasesWithSchemaLists }
            return databasesWithSchemaLists.union([browsed])
        case .hierarchicalSchema:
            return Set([browsedDatabase].compactMap { $0 })
        case .flat, .byDatabase:
            return []
        }
    }

    private func rebuildKindBuckets(from tables: [TableInfo]) {
        var buckets: [SidebarObjectKind: [TableInfo]] = [:]
        for kind in SidebarObjectKind.builtIn {
            buckets[kind] = []
        }
        for table in tables {
            let kind = SidebarObjectKind.resolve(tableType: table.type)
            buckets[kind, default: []].append(table)
        }
        cachedKindBuckets = buckets
    }

    private func invalidateFilterCaches() {
        cachedFilteredByKind = [:]
        cachedFilteredByKindKey = nil
        cachedFilteredRoutines = [:]
        cachedFilteredRoutinesKey = nil
        cachedFilteredServerObjects = [:]
        // Here and not only at the next lookup: once the search is cleared no container asks again, and the memo would
        // keep the last search's catalog buffers alive.
        containerBucketMemo = DatabaseTreeBucketMemo()
        containerBucketQuery = filterQuery
    }

    /// Clearing the field, or typing the first character into an empty one, changes what the list
    /// shows wholesale, so it applies at once. Any other key applies at once too unless the last
    /// refresh's own cost has not passed since it ended; then it waits that long and applies the
    /// text the field holds by then. A write to the shared state while a key waits, a recent table
    /// or the field's focus, leaves the wait as it is.
    private func scheduleFilterQueryUpdate(oldValue: String) {
        let query = Self.appliedQuery(searchText)
        guard filterQuery != query else {
            // Typed back to what the list shows, so nothing is left to apply.
            filterDebounceTask?.cancel()
            filterDebounceTask = nil
            return
        }
        if query.isEmpty || Self.appliedQuery(oldValue).isEmpty {
            applyFilterQuery()
            return
        }
        guard filterDebounceTask == nil else { return }
        let delay = filterPacer.delay(at: elapsed())
        guard delay > .zero else {
            applyFilterQuery()
            return
        }
        let clock = clock
        filterDebounceTask = Task { @MainActor [weak self] in
            try? await clock.sleep(for: delay)
            guard !Task.isCancelled, let self else { return }
            self.filterDebounceTask = nil
            guard self.filterQuery != Self.appliedQuery(self.searchText) else { return }
            self.applyFilterQuery()
        }
    }

    // A blank field is no search, or one space would open every database as if it matched.
    private static func appliedQuery(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespaces)
    }

    private func applyFilterQuery() {
        filterDebounceTask?.cancel()
        filterDebounceTask = nil
        let query = Self.appliedQuery(searchText)
        refreshTimingGeneration += 1
        let generation = refreshTimingGeneration
        refreshTiming = RefreshTiming(
            generation: generation,
            query: query,
            start: elapsed(),
            phase: .awaitingRebuild(inWriteTurn: true)
        )
        onTurnEnd { [weak self] in self?.endWriteTurn(generation: generation) }
        filterQuery = query
    }

    /// Called by each outline as it starts the rebuild a new `filterQuery` asked for. The first
    /// call for a query times it; the other windows of the connection rebuild in the same turn.
    func noteSearchRebuild(for query: String) {
        guard var timing = refreshTiming, timing.query == query else { return }
        switch timing.phase {
        case .awaitingRebuild(inWriteTurn: true):
            timing.phase = .rebuiltInWriteTurn
        case .awaitingRebuild(inWriteTurn: false):
            // Idle time between the write's turn and this one is not the refresh's cost.
            timing.start = elapsed()
            timing.phase = .rebuiltLater
            let generation = timing.generation
            onTurnEnd { [weak self] in self?.endRebuildTurn(generation: generation) }
        case .rebuiltInWriteTurn, .rebuiltLater:
            return
        }
        refreshTiming = timing
    }

    private func endWriteTurn(generation: Int) {
        guard var timing = refreshTiming, timing.generation == generation else { return }
        filterPacer.recordRefresh(start: timing.start, end: elapsed())
        switch timing.phase {
        case .rebuiltInWriteTurn:
            refreshTiming = nil
        case .awaitingRebuild:
            // No outline rebuilt in this turn, as when "No Results" replaces it. The turn's cost
            // stands until an outline that rebuilds later reports.
            timing.phase = .awaitingRebuild(inWriteTurn: false)
            refreshTiming = timing
        case .rebuiltLater:
            return
        }
    }

    private func endRebuildTurn(generation: Int) {
        guard let timing = refreshTiming, timing.generation == generation else { return }
        filterPacer.recordRefresh(start: timing.start, end: elapsed())
        refreshTiming = nil
    }

    deinit {
        filterDebounceTask?.cancel()
    }
}
