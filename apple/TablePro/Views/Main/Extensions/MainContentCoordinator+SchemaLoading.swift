//
//  MainContentCoordinator+SchemaLoading.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProUIModels

// Stamped with the table and the run it was read against.
struct TableMetadataCacheEntry {
    var table: TableTabIdentity
    let lastExecutedAt: Date?
    // The coordinator's `tableMetadataGeneration` when the read started.
    let generation: Int
    let metadata: TableMetadata
    // Changed without a run, as a comment edit: the numbers stay on screen until a refetch replaces them.
    var isStale = false
}

// A read that failed, kept for the table it was read for, so the inspector says why and offers Try Again.
struct TableMetadataFailure: Equatable {
    let table: TableTabIdentity
    let presentation: ErrorPresentation
}

extension MainContentCoordinator {
    // The driver exists only once the connect succeeded; every load and failure decision reads this one predicate (#2294).
    private var hasLiveDriver: Bool {
        services.databaseManager.driver(for: connectionId) != nil
    }

    // The window exists before `ensureConnected`, and a local file can connect before this is armed, so arming is idempotent.
    internal func armPostConnectSchemaLoad() {
        guard !hasLiveDriver else {
            postConnectCancellable = nil
            loadSchemaForNewSession()
            return
        }
        guard postConnectCancellable == nil else { return }
        postConnectCancellable = services.appEvents.databaseDidConnect
            .receive(on: RunLoop.main)
            .sink { [weak self] payload in
                guard let self, payload.connectionId == self.connection.id else { return }
                self.postConnectCancellable = nil
                self.loadSchemaForNewSession()
            }
    }

    private func loadSchemaForNewSession() {
        setupPluginDriver()
        startSchemaLoad()
    }

    // Runs on every appearance, so a loaded catalog and autocomplete provider are left alone.
    func loadSchemaOnActivation() {
        let scope = services.databaseManager.browseScope(for: connectionId)
        let action = SchemaLoadPolicy.activationAction(
            hasLiveDriver: hasLiveDriver,
            catalog: services.schemaService.state(for: connectionId),
            autocompletePopulated: scope.map { services.schemaProviderRegistry.isPopulated($0) } ?? false,
            loadInFlight: schemaLoadTask != nil
        )
        Self.logger.info(
            "[schema] activation connId=\(self.connectionId, privacy: .public) action=\(String(describing: action), privacy: .public)"
        )
        switch action {
        case .none:
            return
        case .awaitConnection:
            armPostConnectSchemaLoad()
        case .load:
            startSchemaLoad()
        }
    }

    // One shared load, so restoring tabs and appearing do not fetch every column twice.
    @discardableResult
    func startSchemaLoad() -> Task<Void, Never> {
        if let schemaLoadTask { return schemaLoadTask }
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            await self.loadSchema()
            self.schemaLoadTask = nil
            self.schemaLoadDriver = nil
        }
        schemaLoadTask = task
        schemaLoadDriver = services.databaseManager.driver(for: connectionId)
        return task
    }

    func loadSchema() async {
        let connection = connection
        guard hasLiveDriver else {
            armPostConnectSchemaLoad()
            return
        }
        // Cannot happen with a live driver; arming here would re-enter this method.
        guard let scope = services.databaseManager.browseScope(for: connectionId) else {
            Self.logger.error(
                "[schema] no browse scope for a connected session connId=\(self.connectionId, privacy: .public)"
            )
            return
        }
        // Read beside the catalog rather than after it, so the database switcher and completion's namespaces do not
        // wait for every side kind first. It runs on, harmlessly, if the load fails.
        let databaseType = connection.type
        let databases = Task { [connectionId] in
            await DatabaseTreeMetadataService.shared.loadDatabases(connectionId: connectionId, databaseType: databaseType)
        }
        do {
            // Completion takes the table list as soon as it lands, so the column seed does not wait for the rest.
            try await services.schemaService.load(
                connectionId: connectionId,
                connection: connection,
                scope: scope,
                leasingFrom: services.databaseManager
            ) { [services, connectionId] in
                await services.schemaRefreshService.syncAutocompleteProvider(connectionId: connectionId)
            }
        } catch {
            switch SchemaLoadPolicy.disposition(for: error, hasLiveDriver: hasLiveDriver) {
            case .ignore:
                return
            case .awaitConnection:
                Self.logger.info(
                    "[schema] initial load deferred until connect connId=\(self.connectionId, privacy: .public)"
                )
                armPostConnectSchemaLoad()
            case .surface(let message):
                Self.logger.error(
                    "[schema] initial load failed connId=\(self.connectionId, privacy: .public) error=\(error.publicLogShape, privacy: .public) \(message, privacy: .private)"
                )
                services.schemaService.markLoadFailed(connectionId: connectionId, message: message, scope: scope)
            }
            return
        }
        await databases.value
        await services.schemaRefreshService.syncAutocompleteNamespaces(connectionId: connectionId)
        pruneStaleSidebarState()
    }

    // `.bulk` keeps the read off the metadata connection; the session driver says whether the engine takes it.
    func prefetchForeignKeys(scope: DatabaseScope) {
        guard services.databaseManager.driver(for: connectionId)?.providesBulkForeignKeyFetch == true else { return }
        SchemaForeignKeyStore.shared.prefetch(scope: scope) { [services] in
            do {
                return try await services.databaseManager.withMetadataDriver(
                    scope: scope,
                    workload: .bulk
                ) { driver in
                    try await driver.fetchAllForeignKeys(schema: scope.schema)
                }
            } catch {
                Self.logger.info(
                    "[fk] schema foreign key prefetch failed: \(error.publicLogShape, privacy: .public)"
                )
                return nil
            }
        }
    }

    // Beside a load's rows: the foreign key prefetch for any table, the schema read when the cache misses.
    func startSchemaFetch(
        _ tableName: String?,
        uncached: Bool,
        isView: Bool,
        scope: DatabaseScope,
        rereadsDefinition: Bool = false,
        knownColumns: [ColumnInfo]? = nil
    ) -> Task<FetchedTableSchema, Error>? {
        if let tableName, !tableName.isEmpty { prefetchForeignKeys(scope: scope) }
        guard uncached, let tableName else { return nil }
        return QueryExecutor.schemaFetch(
            tableName: tableName,
            isView: isView,
            isCataloged: catalogListsAsTable(tableName, in: scope),
            scope: scope,
            knownColumns: knownColumns,
            listedForeignKeys: rereadsDefinition ? nil : listedForeignKeys(of: tableName, in: scope)
        )
    }

    // The definition read takes the columns a catalog page's own read brings, instead of reading them again.
    func startSchemaFetch(
        _ tableName: String?,
        uncached: Bool,
        isView: Bool,
        scope: DatabaseScope,
        rereadsDefinition: Bool = false,
        columnsFrom confirmation: Task<FirstLoadColumnRead?, Never>
    ) -> Task<FetchedTableSchema, Error>? {
        guard uncached, let tableName, !tableName.isEmpty else {
            return startSchemaFetch(
                tableName, uncached: uncached, isView: isView, scope: scope, rereadsDefinition: rereadsDefinition
            )
        }
        prefetchForeignKeys(scope: scope)
        let isCataloged = catalogListsAsTable(tableName, in: scope)
        let listed = rereadsDefinition ? nil : listedForeignKeys(of: tableName, in: scope)
        return Task {
            let known = await confirmation.value?.columns
            return try await QueryExecutor.fetchTableSchema(
                scope: scope,
                tableName: tableName,
                isView: isView,
                isCataloged: isCataloged,
                knownColumns: known,
                listedForeignKeys: listed
            )
        }
    }

    // Asked when the read reaches its keys. A definition change still being applied may not have reached the store,
    // which a structure save invalidates only after it announces the table.
    func listedForeignKeys(of tableName: String, in scope: DatabaseScope) -> @MainActor @Sendable () -> [ForeignKeyInfo]? {
        { [weak self] in
            guard let self, !services.catalogChangeService.isApplyingChange(for: connectionId) else { return nil }
            return SchemaForeignKeyStore.shared.listedForeignKeys(
                of: tableName, in: scope, nameIsCataloged: catalogListsAsTable(tableName, in: scope)
            )
        }
    }

    // The live catalog only: a restored tab's kind is last session's, and the relation may have become a view since.
    // Names compare by bytes, as the server keeps them.
    func catalogListsAsTable(_ tableName: String, in scope: DatabaseScope) -> Bool {
        guard let tables = liveCatalogTables(in: scope) else { return false }
        let name = CatalogName(tableName)
        let schema = scope.schema.map { CatalogName($0) }
        return tables.contains { table in
            CatalogName(table.name) == name && table.type != .view && table.type != .materializedView
                && (table.schema == nil || schema == nil || table.schema.map { CatalogName($0) } == schema)
        }
    }

    // Nil while the catalog shows another scope, or one being refreshed or changed, which still lists the old objects.
    private func liveCatalogTables(in scope: DatabaseScope) -> [TableInfo]? {
        let schemaService = services.schemaService
        guard !scope.isSessionBound,
              let loaded = schemaService.loadedScope(for: connectionId),
              CatalogName(loaded.database) == CatalogName(scope.database),
              loaded.schema.map({ CatalogName($0) }) == scope.schema.map({ CatalogName($0) }),
              schemaService.isCatalogCurrent(for: connectionId),
              !schemaService.isRefreshing(connectionId: connectionId),
              !services.catalogChangeService.isApplyingChange(for: connectionId)
        else { return nil }
        return schemaService.tables(for: connectionId)
    }

    // A link or a script opens a table by name before the catalog says what it is; the sidebar hands the kind over.
    func adoptCatalogKinds() {
        for tab in tabManager.tabs where tab.tabType == .table && tab.tableContext.objectType == nil {
            adoptCatalogKind(tabId: tab.id)
        }
    }

    @discardableResult
    func adoptCatalogKind(tabId: UUID) -> Bool {
        guard let index = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else { return false }
        let tab = tabManager.tabs[index]
        guard tab.tabType == .table, tab.tableContext.objectType == nil,
              let scope = scope(for: tab), let tables = liveCatalogTables(in: scope) else { return false }
        var context = tab.tableContext
        guard context.adoptCatalogKind(from: tables, schema: scope.schema, tabType: tab.tabType) else { return false }
        tabManager.mutate(at: index) { tab in
            tab.tableContext.objectType = context.objectType
            tab.tableContext.isView = context.isView
            // The rows on screen were read as a table's, and their origin decides whether a cell takes an edit.
            tab.display.activeResultSet?.origin?.isView = context.isView
            tab.display.activeResultSet?.origin?.objectType = context.objectType
            tab.metadataVersion += 1
        }
        releaseStructureSessionBuiltForAnotherKind(ofTab: tabId)
        return true
    }

    // The task key, the load and the read all ask this, so they agree on which tabs have Table Info.
    func tableInfoIdentity(of tab: QueryTab) -> TableTabIdentity? {
        tab.tableIdentity(browsing: browseDatabaseName)
    }

    // Keyed by tab and stamped with its last run, so a switch reads nothing and a reload reads again (#2424).
    func hasCurrentTableMetadata(for tab: QueryTab) -> Bool {
        guard let entry = tableMetadataCache[tab.id], !entry.isStale else { return false }
        return entry.table == tableInfoIdentity(of: tab) && entry.lastExecutedAt == tab.execution.lastExecutedAt
    }

    // Matched on the whole identity, so a same-named table elsewhere never shows these.
    func currentTableMetadata(for tab: QueryTab) -> TableMetadata? {
        guard let entry = tableMetadataCache[tab.id], entry.table == tableInfoIdentity(of: tab) else { return nil }
        return entry.metadata
    }

    func currentTableMetadataFailure(for tab: QueryTab) -> ErrorPresentation? {
        guard let failure = tableMetadataFailures[tab.id], failure.table == tableInfoIdentity(of: tab) else { return nil }
        return failure.presentation
    }

    // While the inspector is on screen, once the rows arrived. Structure reads no rows, so there it carries no run stamp.
    func loadTableMetadata(for tab: QueryTab) async {
        guard let table = tableInfoIdentity(of: tab),
              tab.execution.lastExecutedAt != nil || tab.display.resultsViewMode == .structure,
              trailingPaneState?.inspector.isOnScreen == true,
              !hasCurrentTableMetadata(for: tab)
        else { return }
        guard let scope = scope(for: tab) else {
            Self.logger.error("Skipped table metadata load: no database bound to the tab")
            return
        }
        let executedAt = tab.execution.lastExecutedAt
        let generation = tableMetadataGeneration
        do {
            let metadata = try await services.databaseManager.withMetadataDriver(scope: scope) { driver in
                try await driver.fetchTableMetadata(tableName: table.table, schema: scope.schema)
            }
            // The read cannot be cancelled: one landing after a retarget or close is dropped, one after a rerun is kept, stamped.
            guard let live = tabManager.tabs.first(where: { $0.id == tab.id }),
                  tableInfoIdentity(of: live) == table
            else { return }
            if let existing = tableMetadataCache[tab.id], existing.table == table,
               (existing.lastExecutedAt ?? .distantPast, existing.generation)
                   > (executedAt ?? .distantPast, generation) {
                return
            }
            tableMetadataCache[tab.id] = TableMetadataCacheEntry(
                table: table,
                lastExecutedAt: executedAt,
                generation: generation,
                metadata: metadata,
                isStale: generation != tableMetadataGeneration
            )
            tableMetadataFailures.removeValue(forKey: tab.id)
        } catch {
            guard let presentation = ErrorPresentationMapper.presentation(
                for: error,
                title: String(localized: "Couldn't Load Table Info")
            ) else { return }
            Self.logger.error("Failed to load table metadata: \(error.publicLogShape, privacy: .public)")
            guard let live = tabManager.tabs.first(where: { $0.id == tab.id }),
                  tableInfoIdentity(of: live) == table
            else { return }
            tableMetadataFailures[tab.id] = TableMetadataFailure(table: table, presentation: presentation.offeringRetry())
        }
    }

    // The next load reads again while the panel keeps showing these.
    func markTableMetadataStale(forTabs tabIds: some Sequence<UUID>) {
        tableMetadataGeneration &+= 1
        for tabId in tabIds {
            tableMetadataCache[tabId]?.isStale = true
        }
    }

    // A rename keeps the same table, so the numbers move to the new identity with no read.
    func followRename(ofTableMetadataFor tab: QueryTab) {
        guard var entry = tableMetadataCache[tab.id], let table = tableInfoIdentity(of: tab) else { return }
        entry.table = table
        tableMetadataCache[tab.id] = entry
    }
}
