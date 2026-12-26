//
//  SchemaService.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProPluginKit
import TableProSQLGrammar

@MainActor
final class SchemaService: ObservableObject {
    static let shared = SchemaService()

    /// The object kinds that are not tables, each behind its own load state so a list that is still
    /// coming, a list that failed and a list that came back empty stay three different answers.
    struct SideObjects: Sendable {
        var routines: MetadataLoadState<[RoutineInfo]> = .idle
        var triggers: MetadataLoadState<[TriggerInfo]> = .idle
        var userDefinedTypes: MetadataLoadState<[UserDefinedTypeInfo]> = .idle
        // Keyed by the declared kind's id.
        var serverObjects: [String: MetadataLoadState<[ServerObjectInfo]>] = [:]
    }

    @Published private(set) var states: [CatalogKey: SchemaState] = [:]
    @Published private(set) var sideObjects: [CatalogKey: SideObjects] = [:]
    @Published private(set) var schemasInOrder: [CatalogKey: [String]] = [:]
    /// Kept apart from `schemasInOrder`, which names the schemas a connection switches between. An
    /// attached database is reached by its qualifier and is never switched to.
    @Published private(set) var attachedSchemasInOrder: [CatalogKey: [String]] = [:]
    @Published private(set) var perSchemaStates: [SchemaKey: SchemaState] = [:]
    @Published private(set) var perSchemaSideObjects: [SchemaKey: SideObjects] = [:]
    @Published private(set) var generations: [UUID: Int] = [:]
    @Published private(set) var refreshingConnections: Set<UUID> = []
    @Published private var shownCatalogs: [UUID: ShownCatalog] = [:]

    /// Each database a connection browses keeps its own catalog, so switching back to one shows what
    /// it held instead of fetching it from nothing. An engine grouped by schema lists one schema's
    /// objects, so it keeps one per schema; a hierarchical engine names the schema of every per-schema
    /// list itself, so it keeps one per database like the rest.
    struct CatalogKey: Hashable, Sendable {
        let connectionId: UUID
        let database: String
        let schema: String?
    }

    private struct ShownCatalog: Equatable {
        let key: CatalogKey
        let scope: DatabaseScope
    }

    func bumpGeneration(_ connectionId: UUID) {
        generations[connectionId, default: 0] &+= 1
    }

    let loadDedup = OnceTask<LoadKey, [TableInfo]>()
    let routinesDedup = OnceTask<LoadKey, [RoutineInfo]>()
    let triggersDedup = OnceTask<LoadKey, [TriggerInfo]>()
    let typesDedup = OnceTask<LoadKey, [UserDefinedTypeInfo]>()
    let schemasDedup = OnceTask<LoadKey, [String]>()
    let sideObjectsDedup = OnceTask<LoadKey, CatalogSideObjects>()
    private let perSchemaDedup = OnceTask<SchemaFetchKey, [TableInfo]>()
    private let perSchemaRoutinesDedup = OnceTask<SchemaFetchKey, [RoutineInfo]>()
    private let perSchemaTriggersDedup = OnceTask<SchemaFetchKey, [TriggerInfo]>()
    private let perSchemaTypesDedup = OnceTask<SchemaFetchKey, [UserDefinedTypeInfo]>()
    let serverObjectsDedup = OnceTask<ServerObjectLoadKey, [ServerObjectInfo]>()
    private let perSchemaServerObjectsDedup = OnceTask<ServerObjectSchemaFetchKey, [ServerObjectInfo]>()

    struct ServerObjectLoadKey: Hashable, Sendable {
        let load: LoadKey
        let kindId: String
    }

    struct ServerObjectSchemaFetchKey: Hashable, Sendable {
        let fetch: SchemaFetchKey
        let kindId: String
    }

    /// A schema is named inside a database, and an engine that changes database on a live
    /// connection reaches a `PUBLIC` in every one of them.
    struct SchemaKey: Hashable, Sendable {
        let connectionId: UUID
        let database: String
        let schema: String
    }

    /// A read after a catalog change starts a fetch of its own rather than joining one that began
    /// before the change.
    struct SchemaFetchKey: Hashable, Sendable {
        let schemaKey: SchemaKey
        let revision: Int
    }

    /// Two windows browsing the same scope share one fetch; two windows browsing different
    /// scopes must not, or the second stamps the first's tables with its own scope. Every
    /// object kind is keyed this way, because a routine, trigger, type or schema list fetched
    /// from the database being left describes that database, not the one being entered.
    struct LoadKey: Hashable, Sendable {
        let connectionId: UUID
        let scope: DatabaseScope?
    }

    /// Which side kinds an engine browses at all. A kind it never fetches stays idle, and idle is
    /// not a load in progress.
    struct SideKinds: Sendable {
        let triggers: Bool
        let types: Bool
        let serverKinds: [SidebarServerObjectKind]

        init(_ type: DatabaseType, serverKinds: [SidebarServerObjectKind] = []) {
            triggers = type.supportsDatabaseTriggerBrowse
            types = type.supportsUserDefinedTypeBrowse
            self.serverKinds = serverKinds
        }

        var serverKindIds: [String] { serverKinds.map(\.id) }
    }

    private struct RefreshWaiter {
        let id: UUID
        let continuation: CheckedContinuation<Void, Never>
    }

    private var loadGenerations: [CatalogKey: Int] = [:]
    private var refreshGenerations: [UUID: Int] = [:]
    /// The newest switch, or load of the browsed scope, per connection: the only one that may move
    /// what the connection shows.
    private var shownClaims: [UUID: Int] = [:]
    /// Catalogs kept from an earlier visit and shown again, which no load has refreshed since.
    private var unrefreshedCatalogs: Set<CatalogKey> = []
    private var schemaLoadGenerations: [SchemaKey: Int] = [:]
    private var schemaFreshness = CatalogFreshness<SchemaKey>()
    private var refreshWaiters: [UUID: [RefreshWaiter]] = [:]
    private var nextLoadGeneration = 0
    // So completion can take a catalog's tables without leasing a connection to ask the driver again.
    private var driverFacts: [CatalogKey: CatalogDriverFacts] = [:]
    // staleSince holds the newest load generation at the mark: only a load started after it clears it.
    private var committedAt: [CatalogKey: ContinuousClock.Instant] = [:]
    private var staleSince: [CatalogKey: Int] = [:]
    private let now: @MainActor () -> ContinuousClock.Instant

    // Another client's change inside this window shows after Refresh.
    static let keptCatalogLifetime: Duration = .seconds(300)

    init(now: @escaping @MainActor () -> ContinuousClock.Instant = { ContinuousClock.now }) {
        self.now = now
    }
    nonisolated static let logger = Logger(subsystem: "com.TablePro", category: "SchemaService")

    func state(for connectionId: UUID) -> SchemaState {
        states[shownKey(connectionId)] ?? .idle
    }

    func catalogFacts(for connectionId: UUID) -> CatalogDriverFacts? {
        driverFacts[shownKey(connectionId)]
    }

    func isRefreshing(connectionId: UUID) -> Bool {
        refreshingConnections.contains(connectionId)
    }

    func loadedScope(for connectionId: UUID) -> DatabaseScope? {
        guard hasLoadedContent(for: connectionId) else { return nil }
        return shownCatalogs[connectionId]?.scope
    }

    /// False while the catalog on screen is one kept from an earlier visit that no load has refreshed
    /// since: it can still list an object dropped, or lack one created, while the connection was away.
    func isCatalogCurrent(for connectionId: UUID) -> Bool {
        !unrefreshedCatalogs.contains(shownKey(connectionId))
    }

    func shownKey(_ connectionId: UUID) -> CatalogKey {
        shownCatalogs[connectionId]?.key ?? CatalogKey(connectionId: connectionId, database: "", schema: nil)
    }

    private func catalogKey(for scope: DatabaseScope, type: DatabaseType?) -> CatalogKey {
        let keepsSchema = type.map { PluginManager.shared.databaseGroupingStrategy(for: $0) == .bySchema } ?? false
        // Redis lists the server's databases as its objects, and that list is the same from each of them.
        let listsDatabases = type?.pathFieldRole == .databaseIndex
        return CatalogKey(
            connectionId: scope.connectionId,
            database: listsDatabases ? "" : scope.database,
            schema: keepsSchema ? scope.schema : nil
        )
    }

    /// A connection with no session has no browse cursor to disagree with.
    private func isBrowsed(_ key: CatalogKey, type: DatabaseType?) -> Bool {
        guard let browseScope = DatabaseManager.shared.browseScope(for: key.connectionId) else { return true }
        return catalogKey(for: browseScope, type: type) == key
    }

    /// Shows the catalog kept for `scope`, in the turn the browse cursor moves there: a database browsed
    /// before shows what it held at once, and one never browsed shows nothing loaded rather than the
    /// previous database's objects under its name. A load still running for the scope left writes that
    /// scope's catalog and moves nothing.
    func show(scope: DatabaseScope, type: DatabaseType) {
        showCatalog(catalogKey(for: scope, type: type), scope: scope)
        bumpGeneration(scope.connectionId)
    }

    @discardableResult
    private func showCatalog(_ key: CatalogKey, scope: DatabaseScope) -> Bool {
        nextLoadGeneration += 1
        shownClaims[key.connectionId] = nextLoadGeneration
        return point(key.connectionId, at: key, scope: scope)
    }

    /// A kept catalog stays current while no change, reconnect or failed read reached it and it is
    /// younger than `keptCatalogLifetime`; otherwise it is not current until a load commits. The per-schema
    /// lists of the database left are kept as well, and nothing refreshes them while it is away, so
    /// the first reader after a return reads them again.
    @discardableResult
    private func point(_ connectionId: UUID, at key: CatalogKey, scope: DatabaseScope) -> Bool {
        let shown = ShownCatalog(key: key, scope: scope)
        let previous = shownCatalogs[connectionId]
        guard previous != shown else { return false }
        shownCatalogs[connectionId] = shown
        guard let previous, previous.key != key else { return true }
        if hasLoadedContent(key), !isKeptCatalogCurrent(key) {
            unrefreshedCatalogs.insert(key)
        }
        guard previous.key.database != key.database else { return true }
        for schemaKey in perSchemaStates.keys
        where schemaKey.connectionId == connectionId && schemaKey.database == previous.key.database
            && holdsOrIsLoading(schemaKey) {
            schemaFreshness.markChanged(schemaKey)
        }
        return true
    }

    private func isKeptCatalogCurrent(_ key: CatalogKey) -> Bool {
        guard staleSince[key] == nil, let committed = committedAt[key] else { return false }
        return committed.duration(to: now()) < Self.keptCatalogLifetime
    }

    private func markStale(_ key: CatalogKey) {
        staleSince[key] = nextLoadGeneration
    }

    func markKeptCatalogsStale(reachedBy change: CatalogChange) {
        for key in states.keys where key.connectionId == change.connectionId && change.reaches(database: key.database) {
            markStale(key)
        }
    }

    func markAllStale(connectionId: UUID) {
        markKeptCatalogsStale(reachedBy: CatalogChange(connectionId: connectionId, kinds: .everything))
    }

    private func noteTablesCommitted(_ key: CatalogKey, generation: Int) {
        committedAt[key] = now()
        if let mark = staleSince[key], generation > mark {
            staleSince.removeValue(forKey: key)
        }
    }

    /// A load of the scope the connection browses becomes what it shows: at once when nothing loaded
    /// is on screen, otherwise once it settles, so a refresh keeps the catalog it refreshes on screen.
    private func claimShown(_ key: CatalogKey, scope: DatabaseScope?, generation: Int, type: DatabaseType) {
        guard let scope, isBrowsed(key, type: type) else { return }
        shownClaims[key.connectionId] = generation
        if !hasLoadedContent(for: key.connectionId) {
            point(key.connectionId, at: key, scope: scope)
        }
    }

    /// A load that a switch or a newer load overtook, or one for a scope the connection has since left,
    /// writes its own catalog and moves nothing.
    @discardableResult
    private func adoptShown(_ key: CatalogKey, scope: DatabaseScope?, generation: Int, type: DatabaseType) -> Bool {
        guard let scope, shownClaims[key.connectionId] == generation, isBrowsed(key, type: type) else { return false }
        return point(key.connectionId, at: key, scope: scope)
    }

    /// Drops every catalog kept for `database`, whose entry closed or which the server dropped or
    /// renamed. A load still running for it finds its generation gone and commits nothing.
    func forget(database: String, connectionId: UUID) {
        let isForgotten: (CatalogKey) -> Bool = { $0.connectionId == connectionId && $0.database == database }
        let isForgottenSchema: (SchemaKey) -> Bool = { $0.connectionId == connectionId && $0.database == database }
        states = states.filter { !isForgotten($0.key) }
        sideObjects = sideObjects.filter { !isForgotten($0.key) }
        schemasInOrder = schemasInOrder.filter { !isForgotten($0.key) }
        attachedSchemasInOrder = attachedSchemasInOrder.filter { !isForgotten($0.key) }
        loadGenerations = loadGenerations.filter { !isForgotten($0.key) }
        driverFacts = driverFacts.filter { !isForgotten($0.key) }
        committedAt = committedAt.filter { !isForgotten($0.key) }
        staleSince = staleSince.filter { !isForgotten($0.key) }
        unrefreshedCatalogs = unrefreshedCatalogs.filter { !isForgotten($0) }
        perSchemaStates = perSchemaStates.filter { !isForgottenSchema($0.key) }
        perSchemaSideObjects = perSchemaSideObjects.filter { !isForgottenSchema($0.key) }
        schemaLoadGenerations = schemaLoadGenerations.filter { !isForgottenSchema($0.key) }
        schemaFreshness.removeAll(where: isForgottenSchema)
        bumpGeneration(connectionId)
    }

    /// Records that what is loaded already covers `scope`, without refetching it.
    ///
    /// Only for a scope change that cannot invalidate the catalog: on an engine that groups by
    /// hierarchical schema, moving the session's default schema leaves the schema list and every
    /// per-schema object list, each keyed by an explicit schema, exactly as they were. Without
    /// this the recorded scope keeps naming the schema the session left, and the next reader
    /// compares the two and runs the full reload the caller just avoided.
    func noteScopeCovered(_ scope: DatabaseScope, for connectionId: UUID) {
        guard case .loaded = state(for: connectionId),
              let shown = shownCatalogs[connectionId],
              shown.scope.database == scope.database else { return }
        shownCatalogs[connectionId] = ShownCatalog(key: shown.key, scope: scope)
        // The session moved to the new schema, so completion's unqualified names resolve there now.
        if let facts = driverFacts[shown.key] {
            driverFacts[shown.key] = facts.on(schema: scope.schema)
        }
    }

    func waitForRefresh(connectionId: UUID) async {
        while refreshingConnections.contains(connectionId), !Task.isCancelled {
            let waiterId = UUID()
            await withTaskCancellationHandler {
                await withCheckedContinuation { continuation in
                    guard refreshingConnections.contains(connectionId), !Task.isCancelled else {
                        continuation.resume()
                        return
                    }
                    refreshWaiters[connectionId, default: []]
                        .append(RefreshWaiter(id: waiterId, continuation: continuation))
                }
            } onCancel: {
                Task { @MainActor [weak self] in
                    self?.resumeRefreshWaiter(connectionId, id: waiterId)
                }
            }
        }
    }

    func hasLoadedContent(for connectionId: UUID) -> Bool {
        if case .loaded = state(for: connectionId) { return true }
        return false
    }

    func hasLoadedContent(for connectionId: UUID, schema: String) -> Bool {
        hasLoadedContent(catalogKey(connectionId, schema: schema))
    }

    private func hasLoadedContent(_ key: SchemaKey) -> Bool {
        if case .loaded = perSchemaStates[key] { return true }
        return false
    }

    private func hasLoadedContent(_ key: CatalogKey) -> Bool {
        if case .loaded = states[key] { return true }
        return false
    }

    func tables(for connectionId: UUID) -> [TableInfo] {
        if case .loaded(let tables) = state(for: connectionId) {
            return tables
        }
        return []
    }

    func routines(for connectionId: UUID) -> [RoutineInfo] {
        routinesLoadState(for: connectionId).value ?? []
    }

    func procedures(for connectionId: UUID) -> [RoutineInfo] {
        routines(for: connectionId).filter { $0.kind == .procedure }
    }

    func functions(for connectionId: UUID) -> [RoutineInfo] {
        routines(for: connectionId).filter { $0.kind == .function }
    }

    func triggers(for connectionId: UUID) -> [TriggerInfo] {
        triggersLoadState(for: connectionId).value ?? []
    }

    func userDefinedTypes(for connectionId: UUID) -> [UserDefinedTypeInfo] {
        userDefinedTypesLoadState(for: connectionId).value ?? []
    }

    func routinesLoadState(for connectionId: UUID) -> MetadataLoadState<[RoutineInfo]> {
        sideObjects[shownKey(connectionId)]?.routines ?? .idle
    }

    func triggersLoadState(for connectionId: UUID) -> MetadataLoadState<[TriggerInfo]> {
        sideObjects[shownKey(connectionId)]?.triggers ?? .idle
    }

    func userDefinedTypesLoadState(for connectionId: UUID) -> MetadataLoadState<[UserDefinedTypeInfo]> {
        sideObjects[shownKey(connectionId)]?.userDefinedTypes ?? .idle
    }

    func schemas(for connectionId: UUID) -> [String] {
        schemasInOrder[shownKey(connectionId)] ?? []
    }

    func attachedSchemas(for connectionId: UUID) -> [String] {
        attachedSchemasInOrder[shownKey(connectionId)] ?? []
    }

    func schemaState(for connectionId: UUID, schema: String) -> SchemaState {
        perSchemaStates[catalogKey(connectionId, schema: schema)] ?? .idle
    }

    /// Every per-schema read answers for the database `schemas(for:)` was listed from, so the
    /// schema rows and the objects under them describe one database even while a switch settles.
    func catalogKey(_ connectionId: UUID, schema: String) -> SchemaKey {
        SchemaKey(connectionId: connectionId, database: catalogDatabase(connectionId), schema: schema)
    }

    private func catalogDatabase(_ connectionId: UUID) -> String {
        shownKey(connectionId).database
    }

    private func catalogEntries<Value>(_ entries: [SchemaKey: Value], of connectionId: UUID) -> [String: Value] {
        let database = catalogDatabase(connectionId)
        var result: [String: Value] = [:]
        for (key, value) in entries where key.connectionId == connectionId && key.database == database {
            result[key.schema] = value
        }
        return result
    }

    func tables(for connectionId: UUID, schema: String) -> [TableInfo] {
        if case .loaded(let tables) = schemaState(for: connectionId, schema: schema) {
            return tables
        }
        return []
    }

    func routines(for connectionId: UUID, schema: String) -> [RoutineInfo] {
        routinesLoadState(for: connectionId, schema: schema).value ?? []
    }

    func triggers(for connectionId: UUID, schema: String) -> [TriggerInfo] {
        triggersLoadState(for: connectionId, schema: schema).value ?? []
    }

    func userDefinedTypes(for connectionId: UUID, schema: String) -> [UserDefinedTypeInfo] {
        userDefinedTypesLoadState(for: connectionId, schema: schema).value ?? []
    }

    /// Whether everything one schema holds has been answered for, which is what a search needs
    /// before it may drop the schema for matching nothing. A kind whose fetch failed has not
    /// answered: the object the search wants may be exactly the one it could not list.
    func isSchemaSettled(for connectionId: UUID, schema: String) -> Bool {
        let key = catalogKey(connectionId, schema: schema)
        guard hasLoadedContent(key) else { return false }
        let side = perSchemaSideObjects[key] ?? SideObjects()
        return ([side.routines.erased, side.triggers.erased, side.userDefinedTypes.erased]
            + side.serverObjects.values.map(\.erased))
            .allSatisfy { $0 == .loaded || $0 == .idle }
    }

    func routinesLoadState(for connectionId: UUID, schema: String) -> MetadataLoadState<[RoutineInfo]> {
        perSchemaSideObjects[catalogKey(connectionId, schema: schema)]?.routines ?? .idle
    }

    func triggersLoadState(for connectionId: UUID, schema: String) -> MetadataLoadState<[TriggerInfo]> {
        perSchemaSideObjects[catalogKey(connectionId, schema: schema)]?.triggers ?? .idle
    }

    func userDefinedTypesLoadState(
        for connectionId: UUID,
        schema: String
    ) -> MetadataLoadState<[UserDefinedTypeInfo]> {
        perSchemaSideObjects[catalogKey(connectionId, schema: schema)]?.userDefinedTypes ?? .idle
    }

    /// The schemas whose own table list is loaded, empty ones included, which is what a caller
    /// merging another source needs: an empty schema here is an answer, not a gap.
    func schemasWithLoadedTables(for connectionId: UUID) -> Set<String> {
        Set(catalogEntries(perSchemaStates, of: connectionId).compactMap { schema, state in
            guard case .loaded = state else { return nil }
            return schema
        })
    }

    /// The loaded schemas read since the last catalog change. A list read before it may still hold
    /// a table that was dropped or lack one that was created, so it cannot say whether one exists.
    func schemasWithCurrentTables(for connectionId: UUID) -> Set<String> {
        schemasWithLoadedTables(for: connectionId).filter { isSchemaCurrent(for: connectionId, schema: $0) }
    }

    func isSchemaCurrent(for connectionId: UUID, schema: String) -> Bool {
        schemaFreshness.isCurrent(catalogKey(connectionId, schema: schema))
    }

    /// Whether a reader showing this schema should fetch it: it was never read, or a catalog change
    /// has overtaken what was, and no fetch has started since.
    func schemaObjectsNeedFetch(for connectionId: UUID, schema: String) -> Bool {
        schemaFreshness.needsFetch(catalogKey(connectionId, schema: schema))
    }

    /// Flat tables plus the union of every loaded per-schema table list. For
    /// hierarchicalSchema plugins the flat list is empty and this is the only
    /// way to see tables across schemas (e.g. for autocomplete).
    func allLoadedTables(for connectionId: UUID) -> [TableInfo] {
        loadedTables(for: connectionId) { _ in true }
    }

    /// `allLoadedTables` without the lists a catalog change has overtaken, for a caller judging
    /// whether an object still exists.
    func currentTables(for connectionId: UUID) -> [TableInfo] {
        loadedTables(for: connectionId) { self.isSchemaCurrent(for: connectionId, schema: $0) }
    }

    private func loadedTables(for connectionId: UUID, inSchemas includes: (String) -> Bool) -> [TableInfo] {
        var result = tables(for: connectionId)
        var seen = Set(result.map(\.id))
        for (schema, state) in catalogEntries(perSchemaStates, of: connectionId) where includes(schema) {
            guard case .loaded(let schemaTables) = state else { continue }
            for table in schemaTables where seen.insert(table.id).inserted {
                result.append(table)
            }
        }
        return result
    }

    /// Per-schema reads go through the metadata route like every other catalog read, so a tab that
    /// moved the session to another database cannot answer for the schema being browsed. The route
    /// is the database's, not the schema's: every fetch names its schema, and a scope per schema
    /// opened a pooled connection per schema, one for every schema a sidebar search walked.
    func loadSchemaObjects(connectionId: UUID, schema: String, database: String?) async {
        guard let scope = schemaRouteScope(connectionId: connectionId, database: database) else { return }
        guard !schemaFreshness.isCurrent(SchemaKey(scope: scope, schema: schema)) else { return }
        await withSchemaMetadataDriver(scope: scope, schema: schema) { driver in
            await self.loadSchemaObjects(schema: schema, in: scope, driver: driver)
        }
    }

    func reloadSchemaObjects(connectionId: UUID, schema: String, database: String?) async {
        guard let scope = schemaRouteScope(connectionId: connectionId, database: database) else { return }
        await withSchemaMetadataDriver(scope: scope, schema: schema) { driver in
            await self.reloadSchemaObjects(schema: schema, in: scope, driver: driver)
        }
    }

    private func schemaRouteScope(connectionId: UUID, database: String?) -> DatabaseScope? {
        DatabaseManager.shared.resolvedScope(database: database, schema: nil, for: connectionId)
    }

    /// The fetch counts as started from the moment it asks for a driver, so a reader redrawing while
    /// the lease is pending does not ask for a second one.
    private func withSchemaMetadataDriver(
        scope: DatabaseScope,
        schema: String,
        _ body: @Sendable @escaping (DatabaseDriver) async -> Void
    ) async {
        let key = SchemaKey(scope: scope, schema: schema)
        let revision = schemaFreshness.revision(for: key)
        schemaFreshness.noteFetchStarted(revision, for: key)
        do {
            try await DatabaseManager.shared.withMetadataDriver(scope: scope, workload: .bulk, body)
        } catch is CancellationError {
            schemaFreshness.noteFetchAbandoned(revision, for: key)
        } catch {
            Self.logger.warning(
                "[schema] per-schema route failed connId=\(scope.connectionId, privacy: .public) schema=\(schema, privacy: .private(mask: .hash)) error=\(error.publicLogShape, privacy: .public)"
            )
            settleSchemaFailure(error.localizedDescription, key: key)
        }
    }

    /// `scope` names the database `driver` reads, which is the database the objects are kept under.
    /// A schema already read since the last catalog change is not read again.
    func loadSchemaObjects(schema: String, in scope: DatabaseScope, driver: DatabaseDriver) async {
        let key = SchemaKey(scope: scope, schema: schema)
        guard !schemaFreshness.isCurrent(key) else { return }
        await runSchemaLoad(key, driver: driver)
    }

    func reloadSchemaObjects(schema: String, in scope: DatabaseScope, driver: DatabaseDriver) async {
        let key = SchemaKey(scope: scope, schema: schema)
        schemaFreshness.markChanged(key)
        await runSchemaLoad(key, driver: driver)
    }

    /// Marks every schema the connection has loaded as overtaken by a catalog change, keeping what
    /// each one shows, and reads again now only `fetchingNow`, the schemas something is about to
    /// judge. Every other schema is read by its next reader: an expanded tree row, or a caller of
    /// `loadSchemaObjects`. Reading them all here re-ran two to four queries per schema on every
    /// COMMIT, for lists nobody was looking at.
    func refreshLoadedSchemaObjects(
        in scope: DatabaseScope,
        fetchingNow schemas: Set<String>,
        driver: DatabaseDriver
    ) async {
        markLoadedSchemaObjectsStale(connectionId: scope.connectionId)
        for schema in schemas.sorted() where holdsOrIsLoading(SchemaKey(scope: scope, schema: schema)) {
            await loadSchemaObjects(schema: schema, in: scope, driver: driver)
        }
    }

    /// A schema still loading is marked too: its fetch may have begun before the change, so what it
    /// brings back is shown but not taken as current.
    func markLoadedSchemaObjectsStale(connectionId: UUID) {
        let marked = perSchemaStates.keys.filter { $0.connectionId == connectionId && holdsOrIsLoading($0) }
        guard !marked.isEmpty else { return }
        for key in marked {
            schemaFreshness.markChanged(key)
        }
        bumpGeneration(connectionId)
    }

    private func holdsOrIsLoading(_ key: SchemaKey) -> Bool {
        switch perSchemaStates[key] {
        case .loaded, .loading: return true
        case .idle, .failed, nil: return false
        }
    }

    private func runSchemaLoad(_ key: SchemaKey, driver: DatabaseDriver) async {
        let connectionId = key.connectionId
        let schema = key.schema
        let revision = schemaFreshness.revision(for: key)
        let fetchKey = SchemaFetchKey(schemaKey: key, revision: revision)
        schemaFreshness.noteFetchStarted(revision, for: key)
        nextLoadGeneration += 1
        let generation = nextLoadGeneration
        schemaLoadGenerations[key] = generation
        let kinds = SideKinds(
            driver.connection.type,
            serverKinds: SidebarServerObjectKind.declared(by: driver).filter { $0.scope == .container }
        )

        if !hasLoadedContent(key) {
            setPerSchemaState(.loading, key: key)
        }
        updateSchemaSideObjects(key) { $0 = Self.enteringLoad($0, kinds: kinds) }
        bumpGeneration(connectionId)
        await cancelSchemaLoads { $0.schemaKey == key && $0.revision != revision }

        async let tablesTask: [TableInfo] = perSchemaDedup.execute(key: fetchKey) {
            try await driver.fetchTables(schema: schema)
        }
        async let routinesTask: MetadataFetchOutcome<[RoutineInfo]> = Self.fetchObjectsSafely(
            key: fetchKey,
            connectionId: connectionId,
            label: "schema routines",
            dedup: perSchemaRoutinesDedup,
            fetch: { try await driver.fetchRoutines(schema: schema) }
        )
        async let triggersTask: MetadataFetchOutcome<[TriggerInfo]>? = kinds.triggers
            ? Self.fetchObjectsSafely(
                key: fetchKey,
                connectionId: connectionId,
                label: "schema triggers",
                dedup: perSchemaTriggersDedup,
                fetch: { try await driver.fetchAllTriggers(schema: schema) }
            )
            : nil
        async let typesTask: MetadataFetchOutcome<[UserDefinedTypeInfo]>? = kinds.types
            ? Self.fetchObjectsSafely(
                key: fetchKey,
                connectionId: connectionId,
                label: "schema types",
                dedup: perSchemaTypesDedup,
                fetch: { try await driver.fetchUserDefinedTypes(schema: schema) }
            )
            : nil
        async let serverObjectsTask = fetchServerObjectsSafely(
            kinds: kinds.serverKindIds,
            keys: Dictionary(uniqueKeysWithValues: kinds.serverKindIds.map {
                ($0, ServerObjectSchemaFetchKey(fetch: fetchKey, kindId: $0))
            }),
            connectionId: connectionId,
            dedup: perSchemaServerObjectsDedup,
            schema: schema,
            driver: driver
        )

        let tablesOutcome: MetadataFetchOutcome<[TableInfo]>
        do {
            tablesOutcome = .fetched(try await tablesTask)
        } catch is CancellationError {
            tablesOutcome = .cancelled
        } catch {
            Self.logger.warning(
                "[schema] per-schema load failed connId=\(connectionId, privacy: .public) schema=\(schema, privacy: .private(mask: .hash)) error=\(error.publicLogShape, privacy: .public)"
            )
            tablesOutcome = .failed(error.localizedDescription)
        }
        guard schemaLoadGenerations[key] == generation else { return }
        commitSchemaTables(tablesOutcome, key: key, revision: revision)

        let routinesOutcome = await routinesTask
        let triggersOutcome = await triggersTask
        let typesOutcome = await typesTask
        let serverObjectsOutcomes = await serverObjectsTask
        guard schemaLoadGenerations[key] == generation else { return }
        schemaLoadGenerations.removeValue(forKey: key)
        updateSchemaSideObjects(key) { side in
            side = Self.settled(
                side, routines: routinesOutcome, triggers: triggersOutcome, types: typesOutcome,
                serverObjects: serverObjectsOutcomes
            )
        }
        bumpGeneration(connectionId)
    }

    private func commitSchemaTables(_ outcome: MetadataFetchOutcome<[TableInfo]>, key: SchemaKey, revision: Int) {
        switch outcome {
        case .fetched(let tables):
            setPerSchemaState(.loaded(tables), key: key)
            _ = schemaFreshness.commit(revision, for: key)
        case .failed(let message):
            settleSchemaFailure(message, key: key)
        case .cancelled:
            schemaFreshness.noteFetchAbandoned(revision, for: key)
            guard case .loading = perSchemaStates[key] else { return }
            setPerSchemaState(.idle, key: key)
        }
    }

    private func settleSchemaFailure(_ message: String, key: SchemaKey) {
        guard !hasLoadedContent(key) else { return }
        setPerSchemaState(.failed(message), key: key)
    }

    private func setPerSchemaState(_ state: SchemaState, key: SchemaKey) {
        perSchemaStates[key] = state
        bumpGeneration(key.connectionId)
    }

    private func cancelSchemaLoads(where shouldCancel: @escaping @Sendable (SchemaFetchKey) -> Bool) async {
        await perSchemaDedup.cancel(where: shouldCancel)
        await perSchemaRoutinesDedup.cancel(where: shouldCancel)
        await perSchemaTriggersDedup.cancel(where: shouldCancel)
        await perSchemaTypesDedup.cancel(where: shouldCancel)
        await perSchemaServerObjectsDedup.cancel { shouldCancel($0.fetch) }
    }

    func updateSideObjects(_ key: CatalogKey, _ change: (inout SideObjects) -> Void) {
        var side = sideObjects[key] ?? SideObjects()
        change(&side)
        sideObjects[key] = side
    }

    /// The catalog of the scope the reload reads, not of whatever is shown when it starts: a switch
    /// while it waits for a connection would file one database's objects under another.
    func reloadKey(_ connectionId: UUID, scope: DatabaseScope?, driver: DatabaseDriver) -> CatalogKey {
        guard let scope else { return shownKey(connectionId) }
        return catalogKey(for: scope, type: driver.connection.type)
    }

    /// A reload that lands after `forget` dropped its catalog writes nothing, rather than bringing
    /// back objects of a database whose entry closed.
    func updateKeptSideObjects(_ key: CatalogKey, _ change: (inout SideObjects) -> Void) {
        guard var side = sideObjects[key] else { return }
        change(&side)
        sideObjects[key] = side
    }

    private func updateSchemaSideObjects(_ key: SchemaKey, _ change: (inout SideObjects) -> Void) {
        var side = perSchemaSideObjects[key] ?? SideObjects()
        change(&side)
        perSchemaSideObjects[key] = side
    }

    private func commitSideObjects(
        _ key: CatalogKey,
        routines: MetadataFetchOutcome<[RoutineInfo]>,
        triggers: MetadataFetchOutcome<[TriggerInfo]>?,
        types: MetadataFetchOutcome<[UserDefinedTypeInfo]>?,
        serverObjects: [String: MetadataFetchOutcome<[ServerObjectInfo]>] = [:]
    ) {
        updateSideObjects(key) { side in
            side = Self.settled(side, routines: routines, triggers: triggers, types: types, serverObjects: serverObjects)
        }
    }

    /// A load cut short by cancellation settles the kinds it put on a spinner, unless a newer load
    /// already owns them. Left alone, a cancel with no reload behind it kept those sections waiting
    /// on a fetch nothing was running.
    private func abandonLoad(_ key: CatalogKey, generation: Int) {
        guard loadGenerations[key] == generation else { return }
        /// Nothing replaces a `.loading` that a cancelled load leaves behind: the object list shows a
        /// spinner with no Retry, and every caller that loads only what is not loaded or loading
        /// waits on it forever.
        if case .loading = states[key] {
            states[key] = .idle
        }
        updateSideObjects(key) { side in
            side.routines = side.routines.settled(by: .cancelled, discardingValue: false)
            side.triggers = side.triggers.settled(by: .cancelled, discardingValue: false)
            side.userDefinedTypes = side.userDefinedTypes.settled(by: .cancelled, discardingValue: false)
            side.serverObjects = side.serverObjects.mapValues { $0.settled(by: .cancelled, discardingValue: false) }
        }
        bumpGeneration(key.connectionId)
    }

    private static func enteringLoad(_ side: SideObjects, kinds: SideKinds) -> SideObjects {
        var next = side
        next.routines = side.routines.enteringLoad
        if kinds.triggers { next.triggers = side.triggers.enteringLoad }
        if kinds.types { next.userDefinedTypes = side.userDefinedTypes.enteringLoad }
        for id in kinds.serverKindIds {
            next.serverObjects[id] = (side.serverObjects[id] ?? .idle).enteringLoad
        }
        return next
    }

    /// A kind the engine was not asked for has no outcome and keeps its state.
    private static func settled(
        _ side: SideObjects,
        routines: MetadataFetchOutcome<[RoutineInfo]>,
        triggers: MetadataFetchOutcome<[TriggerInfo]>?,
        types: MetadataFetchOutcome<[UserDefinedTypeInfo]>?,
        serverObjects: [String: MetadataFetchOutcome<[ServerObjectInfo]>] = [:]
    ) -> SideObjects {
        var next = side
        next.routines = side.routines.settled(by: routines, discardingValue: false)
        if let triggers {
            next.triggers = side.triggers.settled(by: triggers, discardingValue: false)
        }
        if let types {
            next.userDefinedTypes = side.userDefinedTypes.settled(by: types, discardingValue: false)
        }
        for (id, outcome) in serverObjects {
            next.serverObjects[id] = (side.serverObjects[id] ?? .idle).settled(by: outcome, discardingValue: false)
        }
        return next
    }

    func load(
        connectionId: UUID,
        driver: DatabaseDriver,
        connection: DatabaseConnection,
        scope: DatabaseScope? = nil
    ) async {
        guard needsLoad(connectionId, scope: scope) else { return }
        _ = await runLoad(connectionId: connectionId, driver: driver, connection: connection, scope: scope)
    }

    // Returns whether a fresh tables list was committed, so a caller can tell a reload from a failed one.
    // A hierarchical engine loads its tables per schema later, so its reload always returns true.
    @discardableResult
    func reload(
        connectionId: UUID,
        driver: DatabaseDriver,
        connection: DatabaseConnection,
        scope: DatabaseScope? = nil
    ) async -> Bool {
        await runLoad(connectionId: connectionId, driver: driver, connection: connection, scope: scope)
    }

    /// Returns false when the stored list is still the one from before the call, so a caller that
    /// is about to record what its refresh covered can tell a real reload from a swallowed error.
    @discardableResult
    func reloadRoutines(connectionId: UUID, driver: DatabaseDriver, scope: DatabaseScope?) async -> Bool {
        let key = reloadKey(connectionId, scope: scope, driver: driver)
        updateSideObjects(key) { $0.routines = $0.routines.enteringLoad }
        bumpGeneration(connectionId)
        let outcome = await Self.fetchObjectsSafely(
            key: LoadKey(connectionId: connectionId, scope: scope),
            connectionId: connectionId,
            label: "routines",
            dedup: routinesDedup,
            fetch: { try await driver.fetchRoutines(schema: scope?.schema) }
        )
        updateKeptSideObjects(key) { $0.routines = $0.routines.settled(by: outcome, discardingValue: false) }
        bumpGeneration(connectionId)
        return outcome.didFetch
    }

    @discardableResult
    func reloadTriggers(connectionId: UUID, driver: DatabaseDriver, scope: DatabaseScope?) async -> Bool {
        let key = reloadKey(connectionId, scope: scope, driver: driver)
        updateSideObjects(key) { $0.triggers = $0.triggers.enteringLoad }
        bumpGeneration(connectionId)
        let outcome = await Self.fetchObjectsSafely(
            key: LoadKey(connectionId: connectionId, scope: scope),
            connectionId: connectionId,
            label: "triggers",
            dedup: triggersDedup,
            fetch: { try await driver.fetchAllTriggers(schema: scope?.schema) }
        )
        updateKeptSideObjects(key) { $0.triggers = $0.triggers.settled(by: outcome, discardingValue: false) }
        bumpGeneration(connectionId)
        return outcome.didFetch
    }

    @discardableResult
    func reloadUserDefinedTypes(connectionId: UUID, driver: DatabaseDriver, scope: DatabaseScope?) async -> Bool {
        let key = reloadKey(connectionId, scope: scope, driver: driver)
        updateSideObjects(key) { $0.userDefinedTypes = $0.userDefinedTypes.enteringLoad }
        bumpGeneration(connectionId)
        let outcome = await Self.fetchObjectsSafely(
            key: LoadKey(connectionId: connectionId, scope: scope),
            connectionId: connectionId,
            label: "types",
            dedup: typesDedup,
            fetch: { try await driver.fetchUserDefinedTypes(schema: scope?.schema) }
        )
        updateKeptSideObjects(key) {
            $0.userDefinedTypes = $0.userDefinedTypes.settled(by: outcome, discardingValue: false)
        }
        bumpGeneration(connectionId)
        return outcome.didFetch
    }

    /// Cancels in-flight fetches while keeping cached content on screen, so a
    /// refresh never blanks a sidebar that already has valid data.
    func prepareForReload(connectionId: UUID) async {
        await cancelInFlightLoads(connectionId: connectionId)
    }

    private func cancelInFlightLoads(connectionId: UUID) async {
        await loadDedup.cancel { $0.connectionId == connectionId }
        await routinesDedup.cancel { $0.connectionId == connectionId }
        await triggersDedup.cancel { $0.connectionId == connectionId }
        await typesDedup.cancel { $0.connectionId == connectionId }
        await serverObjectsDedup.cancel { $0.load.connectionId == connectionId }
        await schemasDedup.cancel { $0.connectionId == connectionId }
        await sideObjectsDedup.cancel { $0.connectionId == connectionId }
        await cancelSchemaLoads { $0.schemaKey.connectionId == connectionId }
    }

    func invalidate(connectionId: UUID) async {
        await cancelInFlightLoads(connectionId: connectionId)
        loadGenerations = loadGenerations.filter { $0.key.connectionId != connectionId }
        driverFacts = driverFacts.filter { $0.key.connectionId != connectionId }
        committedAt = committedAt.filter { $0.key.connectionId != connectionId }
        staleSince = staleSince.filter { $0.key.connectionId != connectionId }
        refreshGenerations.removeValue(forKey: connectionId)
        shownClaims.removeValue(forKey: connectionId)
        unrefreshedCatalogs = unrefreshedCatalogs.filter { $0.connectionId != connectionId }
        schemaLoadGenerations = schemaLoadGenerations.filter { $0.key.connectionId != connectionId }
        schemaFreshness.removeAll { $0.connectionId == connectionId }
        refreshingConnections.remove(connectionId)
        states = states.filter { $0.key.connectionId != connectionId }
        sideObjects = sideObjects.filter { $0.key.connectionId != connectionId }
        schemasInOrder = schemasInOrder.filter { $0.key.connectionId != connectionId }
        attachedSchemasInOrder = attachedSchemasInOrder.filter { $0.key.connectionId != connectionId }
        perSchemaStates = perSchemaStates.filter { $0.key.connectionId != connectionId }
        perSchemaSideObjects = perSchemaSideObjects.filter { $0.key.connectionId != connectionId }
        generations.removeValue(forKey: connectionId)
        shownCatalogs.removeValue(forKey: connectionId)
        resumeRefreshWaiters(connectionId)
    }

    /// Leased rather than handed the session driver, which is wherever a tab's execution last
    /// pinned it. The object list follows the browse cursor, so reading from the shared handle
    /// refreshed the sidebar with a container the user was not browsing.
    func refresh(connectionId: UUID) async {
        guard let session = DatabaseManager.shared.activeSessions[connectionId],
              let scope = DatabaseManager.shared.browseScope(for: connectionId) else {
            markLoadFailed(
                connectionId: connectionId,
                message: String(localized: "The connection is not available. Reconnect and try again."),
                scope: nil
            )
            return
        }
        await prepareForReload(connectionId: connectionId)
        let connection = session.connection
        do {
            _ = try await DatabaseManager.shared.withMetadataDriver(scope: scope, workload: .bulk) { [self] driver in
                await reload(
                    connectionId: connectionId,
                    driver: driver,
                    connection: connection,
                    scope: scope
                )
            }
        } catch {
            markLoadFailed(connectionId: connectionId, message: error.localizedDescription, scope: scope)
        }
    }

    /// For a load that failed before it could run, so no fetch is left to settle the other object
    /// kinds. When that leaves no tables, each kind the engine lists with nothing loaded reports the
    /// failure too, because an empty section that has not failed reads as one still loading.
    func markLoadFailed(connectionId: UUID, message: String, scope: DatabaseScope?) {
        let type = DatabaseManager.shared.session(for: connectionId)?.connection.type
        var key = shownKey(connectionId)
        var moved = false
        if let scope {
            key = catalogKey(for: scope, type: type)
            if isBrowsed(key, type: type) {
                moved = showCatalog(key, scope: scope)
            }
        }
        markStale(key)
        if settleTablesFailed(key, message: message) {
            let kinds = type.map { SideKinds($0) }
            let serverKindIds = SidebarServerObjectKind.declared(by: DatabaseManager.shared.driver(for: connectionId)).map(\.id)
            updateSideObjects(key) { side in
                side = Self.settled(
                    side,
                    routines: .failed(message),
                    triggers: kinds?.triggers == true ? .failed(message) : nil,
                    types: kinds?.types == true ? .failed(message) : nil,
                    serverObjects: Dictionary(uniqueKeysWithValues: serverKindIds.map {
                        ($0, MetadataFetchOutcome<[ServerObjectInfo]>.failed(message))
                    })
                )
            }
        } else if !moved {
            return
        }
        bumpGeneration(connectionId)
    }

    /// Returns false when nothing changed, so a refresh that failed over tables it keeps publishes nothing.
    private func settleTablesFailed(_ key: CatalogKey, message: String) -> Bool {
        let current = states[key] ?? .idle
        let next = current.settled(byFailure: message, discardingValue: false)
        guard next != current else { return false }
        states[key] = next
        return true
    }

    func runLoad(
        connectionId: UUID,
        driver: DatabaseDriver,
        connection: DatabaseConnection,
        scope: DatabaseScope?
    ) async -> Bool {
        let run = beginLoad(connectionId: connectionId, driver: driver, connection: connection, scope: scope)
        defer { endRefresh(connectionId, generation: run.generation) }

        if PluginManager.shared.databaseGroupingStrategy(for: run.type) == .hierarchicalSchema {
            await runHierarchicalLoad(
                key: run.key,
                loadKey: run.loadKey,
                driver: driver,
                kinds: run.kinds,
                generation: run.generation,
                type: run.type
            )
            return true
        }

        async let tablesTask: [TableInfo] = readTables(run, driver: driver)
        async let sideTask: SideReads = readSideKinds(run, driver: driver)

        /// Tables are committed the moment they arrive and the other kinds settle behind them, so a
        /// failed tables fetch still settles routines, triggers and types instead of leaving each
        /// section on a spinner no load is coming to replace.
        let tables: Result<[TableInfo], any Error>
        do {
            tables = .success(try await tablesTask)
        } catch {
            tables = .failure(error)
        }
        guard let committed = commitTables(tables, of: run, facts: CatalogDriverFacts(driver)) else {
            return false
        }
        commitSideReads(await sideTask, of: run)
        return committed
    }

    func beginLoad(
        connectionId: UUID,
        driver: DatabaseDriver,
        connection: DatabaseConnection,
        scope: DatabaseScope?
    ) -> LoadRun {
        let type = connection.type
        let key = scope.map { catalogKey(for: $0, type: type) } ?? shownKey(connectionId)
        let generation = beginLoadGeneration(for: key)
        beginRefresh(connectionId, generation: generation)
        claimShown(key, scope: scope, generation: generation, type: type)
        if !hasLoadedContent(key) {
            states[key] = .loading
        }
        let grouping = PluginManager.shared.databaseGroupingStrategy(for: type)
        // A hierarchical engine lists its declared kinds per schema, in `runSchemaLoad`.
        let kinds = SideKinds(
            type,
            serverKinds: grouping == .hierarchicalSchema ? [] : SidebarServerObjectKind.declared(by: driver)
        )
        updateSideObjects(key) { $0 = Self.enteringLoad($0, kinds: kinds) }
        bumpGeneration(connectionId)

        let supportsSchemas = PluginManager.shared.supportsSchemaSwitching(for: type)
        if !supportsSchemas {
            schemasInOrder.removeValue(forKey: key)
        }
        let listsAttached = !supportsSchemas && PluginManager.shared.listsAttachedDatabases(for: type)
        if !listsAttached {
            attachedSchemasInOrder.removeValue(forKey: key)
        }
        return LoadRun(
            connectionId: connectionId,
            key: key,
            loadKey: LoadKey(connectionId: connectionId, scope: scope),
            scope: scope,
            type: type,
            generation: generation,
            kinds: kinds,
            supportsSchemas: supportsSchemas,
            listsAttached: listsAttached
        )
    }

    // Nil when the load stops here: cancelled, or overtaken. Otherwise whether a fresh list was committed.
    func commitTables(
        _ tables: Result<[TableInfo], any Error>,
        of run: LoadRun,
        facts: CatalogDriverFacts
    ) -> Bool? {
        let key = run.key
        let connectionId = run.connectionId
        switch tables {
        case .success(let tables):
            guard isCurrentLoadGeneration(run.generation, for: key, phase: "tables-loaded") else {
                return nil
            }
            adoptShown(key, scope: run.scope, generation: run.generation, type: run.type)
            states[key] = .loaded(tables)
            driverFacts[key] = facts
            noteTablesCommitted(key, generation: run.generation)
            unrefreshedCatalogs.remove(key)
            bumpGeneration(connectionId)
            return true
        case .failure(let error) where error is CancellationError:
            abandonLoad(key, generation: run.generation)
            return nil
        case .failure(let error):
            guard isCurrentLoadGeneration(run.generation, for: key, phase: "tables-failed") else {
                if loadGenerations[key] == nil, case .loading = states[key] {
                    states[key] = .idle
                }
                return nil
            }
            Self.logger.warning(
                "[schema] load failed connId=\(connectionId, privacy: .public) error=\(error.publicLogShape, privacy: .public)"
            )
            markStale(key)
            let moved = adoptShown(key, scope: run.scope, generation: run.generation, type: run.type)
            if settleTablesFailed(key, message: error.localizedDescription) || moved {
                bumpGeneration(connectionId)
            }
            return false
        }
    }

    // False when a newer load owns the catalog, which also means nothing was written.
    @discardableResult
    func commitSideReads(_ reads: SideReads, of run: LoadRun) -> Bool {
        let key = run.key
        guard isCurrentLoadGeneration(run.generation, for: key, phase: "side-objects-loaded") else {
            return false
        }
        updateSideObjects(key) { side in
            if let routines = reads.routines {
                side.routines = side.routines.settled(by: routines, discardingValue: false)
            }
            if let triggers = reads.triggers {
                side.triggers = side.triggers.settled(by: triggers, discardingValue: false)
            }
            if let types = reads.types {
                side.userDefinedTypes = side.userDefinedTypes.settled(by: types, discardingValue: false)
            }
            for (id, outcome) in reads.serverObjects {
                side.serverObjects[id] = (side.serverObjects[id] ?? .idle).settled(by: outcome, discardingValue: false)
            }
        }
        if reads.failed {
            markStale(key)
        }
        if case .fetched(let loadedSchemas)? = reads.schemas {
            if run.listsAttached {
                attachedSchemasInOrder[key] = loadedSchemas
            } else {
                schemasInOrder[key] = loadedSchemas
            }
        }
        bumpGeneration(run.connectionId)
        return true
    }

    func settleUnreadKinds(_ unread: [SideKind], of run: LoadRun, after error: any Error) {
        guard isCurrentLoadGeneration(run.generation, for: run.key, phase: "side-lease-failed") else { return }
        let isUnread: (_ kind: SideKind) -> Bool = { unread.contains($0) }
        let cancelled = error is CancellationError
        func settled<Value: Sendable>(_ type: Value.Type) -> MetadataFetchOutcome<Value> {
            cancelled ? .cancelled : .failed(error.localizedDescription)
        }
        markStale(run.key)
        Self.logger.warning(
            "[schema] side kinds left unread connId=\(run.connectionId, privacy: .public) error=\(error.publicLogShape, privacy: .public)"
        )
        updateSideObjects(run.key) { side in
            if isUnread(.routines) {
                side.routines = side.routines.settled(by: settled([RoutineInfo].self), discardingValue: false)
            }
            if isUnread(.triggers), run.kinds.triggers {
                side.triggers = side.triggers.settled(by: settled([TriggerInfo].self), discardingValue: false)
            }
            if isUnread(.types), run.kinds.types {
                side.userDefinedTypes = side.userDefinedTypes.settled(
                    by: settled([UserDefinedTypeInfo].self), discardingValue: false
                )
            }
            if isUnread(.serverObjects) {
                for id in run.kinds.serverKindIds {
                    side.serverObjects[id] = (side.serverObjects[id] ?? .idle)
                        .settled(by: settled([ServerObjectInfo].self), discardingValue: false)
                }
            }
        }
        bumpGeneration(run.connectionId)
    }

    private func runHierarchicalLoad(
        key: CatalogKey,
        loadKey: LoadKey,
        driver: DatabaseDriver,
        kinds: SideKinds,
        generation: Int,
        type: DatabaseType
    ) async {
        let connectionId = loadKey.connectionId
        let scope = loadKey.scope
        async let routinesTask: MetadataFetchOutcome<[RoutineInfo]> = Self.fetchObjectsSafely(
            key: loadKey,
            connectionId: connectionId,
            label: "routines",
            dedup: routinesDedup,
            fetch: { try await driver.fetchRoutines(schema: nil) }
        )
        async let triggersTask: MetadataFetchOutcome<[TriggerInfo]>? = kinds.triggers
            ? Self.fetchObjectsSafely(
                key: loadKey,
                connectionId: connectionId,
                label: "triggers",
                dedup: triggersDedup,
                fetch: { try await driver.fetchAllTriggers(schema: nil) }
            )
            : nil
        async let typesTask: MetadataFetchOutcome<[UserDefinedTypeInfo]>? = kinds.types
            ? Self.fetchObjectsSafely(
                key: loadKey,
                connectionId: connectionId,
                label: "types",
                dedup: typesDedup,
                fetch: { try await driver.fetchUserDefinedTypes(schema: nil) }
            )
            : nil

        let routinesOutcome = await routinesTask
        let triggersOutcome = await triggersTask
        let typesOutcome = await typesTask

        let loadedSchemas: [String]
        do {
            loadedSchemas = try await schemasDedup.execute(key: loadKey) {
                try await driver.fetchSchemas()
            }
        } catch is CancellationError {
            abandonLoad(key, generation: generation)
            return
        } catch {
            guard isCurrentLoadGeneration(generation, for: key, phase: "hierarchical-failed") else {
                return
            }
            Self.logger.warning(
                "[schema] hierarchical schema list failed connId=\(connectionId, privacy: .public) error=\(error.publicLogShape, privacy: .public)"
            )
            markStale(key)
            let moved = adoptShown(key, scope: scope, generation: generation, type: type)
            commitSideObjects(key, routines: routinesOutcome, triggers: triggersOutcome, types: typesOutcome)
            if settleTablesFailed(key, message: error.localizedDescription) || moved {
                bumpGeneration(connectionId)
            }
            return
        }

        guard isCurrentLoadGeneration(generation, for: key, phase: "hierarchical-loaded") else {
            return
        }
        adoptShown(key, scope: scope, generation: generation, type: type)
        schemasInOrder[key] = loadedSchemas
        dropSchemaLists(of: key, outside: Set(loadedSchemas))
        commitSideObjects(key, routines: routinesOutcome, triggers: triggersOutcome, types: typesOutcome)
        states[key] = .loaded([])
        driverFacts[key] = CatalogDriverFacts(driver)
        noteTablesCommitted(key, generation: generation)
        if SideReads(routines: routinesOutcome, triggers: triggersOutcome, types: typesOutcome).failed {
            markStale(key)
        }
        unrefreshedCatalogs.remove(key)
        bumpGeneration(connectionId)
    }

    /// A schema the server no longer lists has no row left to fetch it again, so a list kept for it,
    /// from before the database was left, would go on feeding its tables to every catalog reader. A
    /// fetch still running for one finds its generation gone and commits nothing.
    private func dropSchemaLists(of key: CatalogKey, outside schemas: Set<String>) {
        let isGone: (SchemaKey) -> Bool = {
            $0.connectionId == key.connectionId && $0.database == key.database && !schemas.contains($0.schema)
        }
        perSchemaStates = perSchemaStates.filter { !isGone($0.key) }
        perSchemaSideObjects = perSchemaSideObjects.filter { !isGone($0.key) }
        schemaLoadGenerations = schemaLoadGenerations.filter { !isGone($0.key) }
        schemaFreshness.removeAll(where: isGone)
    }

    private func beginRefresh(_ connectionId: UUID, generation: Int) {
        refreshGenerations[connectionId] = generation
        refreshingConnections.insert(connectionId)
    }

    func endRefresh(_ connectionId: UUID, generation: Int) {
        guard refreshGenerations[connectionId] == generation else { return }
        refreshingConnections.remove(connectionId)
        resumeRefreshWaiters(connectionId)
    }

    private func resumeRefreshWaiters(_ connectionId: UUID) {
        let waiters = refreshWaiters.removeValue(forKey: connectionId) ?? []
        for waiter in waiters {
            waiter.continuation.resume()
        }
    }

    private func resumeRefreshWaiter(_ connectionId: UUID, id: UUID) {
        guard var waiters = refreshWaiters[connectionId],
              let index = waiters.firstIndex(where: { $0.id == id }) else { return }
        let waiter = waiters.remove(at: index)
        refreshWaiters[connectionId] = waiters.isEmpty ? nil : waiters
        waiter.continuation.resume()
    }

    private func beginLoadGeneration(for key: CatalogKey) -> Int {
        nextLoadGeneration += 1
        let generation = nextLoadGeneration
        if case .loading? = states[key] {
            let previousGeneration = loadGenerations[key] ?? 0
            Self.logger.debug(
                "[schema] superseding in-flight load connId=\(key.connectionId, privacy: .public) previousGeneration=\(previousGeneration) newGeneration=\(generation)"
            )
        }
        loadGenerations[key] = generation
        return generation
    }

    private func isCurrentLoadGeneration(
        _ generation: Int,
        for key: CatalogKey,
        phase: String
    ) -> Bool {
        guard loadGenerations[key] == generation else {
            let currentGeneration = loadGenerations[key] ?? 0
            Self.logger.debug(
                "[schema] stale load transition ignored connId=\(key.connectionId, privacy: .public) phase=\(phase, privacy: .public) generation=\(generation) currentGeneration=\(currentGeneration)"
            )
            return false
        }
        return true
    }
}

extension SchemaService {
    // One schema of the catalog a connection shows, as a reader comparing it by value needs it.
    struct ShownSchema {
        let tables: SchemaState
        let side: SideObjects
        let isCurrent: Bool
        let needsFetch: Bool
    }

    func shownSchemas(for connectionId: UUID) -> [String: ShownSchema] {
        let states = catalogEntries(perSchemaStates, of: connectionId)
        let sides = catalogEntries(perSchemaSideObjects, of: connectionId)
        var shown: [String: ShownSchema] = [:]
        for schema in Set(states.keys).union(sides.keys) {
            shown[schema] = ShownSchema(
                tables: states[schema] ?? .idle,
                side: sides[schema] ?? SideObjects(),
                isCurrent: isSchemaCurrent(for: connectionId, schema: schema),
                needsFetch: schemaObjectsNeedFetch(for: connectionId, schema: schema)
            )
        }
        return shown
    }
}

extension SchemaService.SchemaKey {
    init(scope: DatabaseScope, schema: String) {
        self.init(connectionId: scope.connectionId, database: scope.database, schema: schema)
    }
}

// The keys compare names by bytes: two databases or schemas Swift's String equates are two catalogs.
extension SchemaService.CatalogKey {
    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.connectionId == rhs.connectionId && CatalogName.same(lhs.database, rhs.database)
            && CatalogName.same(lhs.schema, rhs.schema)
    }

    func hash(into hasher: inout Hasher) {
        hasher.combine(connectionId)
        CatalogName.hash(database, into: &hasher)
        CatalogName.hash(schema, into: &hasher)
    }
}

extension SchemaService.SchemaKey {
    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.connectionId == rhs.connectionId && CatalogName.same(lhs.database, rhs.database)
            && CatalogName.same(lhs.schema, rhs.schema)
    }

    func hash(into hasher: inout Hasher) {
        hasher.combine(connectionId)
        CatalogName.hash(database, into: &hasher)
        CatalogName.hash(schema, into: &hasher)
    }
}

extension SchemaService.LoadKey {
    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.connectionId == rhs.connectionId && lhs.scope?.catalogKey == rhs.scope?.catalogKey
            && lhs.scope?.isSessionBound == rhs.scope?.isSessionBound
    }

    func hash(into hasher: inout Hasher) {
        hasher.combine(connectionId)
        hasher.combine(scope?.catalogKey)
        hasher.combine(scope?.isSessionBound)
    }
}

extension SchemaService {
    // A move back to a scope whose kept catalog is still current, with its completion loaded, reads nothing again.
    func keepsCurrentCatalog(for connectionId: UUID, browsing scope: DatabaseScope?, providers: SchemaProviderRegistry) -> Bool {
        guard hasLoadedContent(for: connectionId),
              isCatalogCurrent(for: connectionId),
              let scope,
              loadedScope(for: connectionId) == scope
        else { return false }
        return providers.isPopulated(scope)
    }
}
