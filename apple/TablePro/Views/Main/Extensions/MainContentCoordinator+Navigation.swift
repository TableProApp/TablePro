//
//  MainContentCoordinator+Navigation.swift
//  TablePro
//
//  Table tab opening and database switching operations for MainContentCoordinator
//

import AppKit
import Combine
import Foundation
import os
import TableProPluginKit

private let navigationLogger = Logger(subsystem: "com.TablePro", category: "MainContentCoordinator+Navigation")

internal enum WindowTabOpenDisposition: Equatable {
    case currentCoordinator
    case focusedElsewhere
}

extension MainContentCoordinator {
    // MARK: - Table Tab Opening

    @discardableResult
    func openTableTab(
        _ table: TableInfo,
        schema: String? = nil,
        showStructure: Bool = false,
        forceNonPreview: Bool = false,
        activateGridFocus: Bool = false,
        forceNewTab: Bool = false
    ) -> WindowTabOpenDisposition? {
        openTableTab(
            table.name,
            schema: schema ?? table.schema,
            showStructure: showStructure,
            isView: !table.type.allowsRowEditing,
            objectType: table.type,
            isTemporary: table.isTemporary,
            forceNonPreview: forceNonPreview,
            activateGridFocus: activateGridFocus,
            forceNewTab: forceNewTab
        )
    }

    /// The selected row need not be in the browsed database, so the window goes there first.
    @discardableResult
    func showStructure(of ref: DatabaseTreeTableRef) -> Task<Void, Never> {
        Task { @MainActor in
            guard await switchContainers(database: ref.database, schema: ref.schema) else { return }
            openTableTab(
                ref.table,
                schema: ref.schema,
                showStructure: true,
                forceNonPreview: true,
                activateGridFocus: true
            )
        }
    }

    /// `database` names the target when the caller knows it, which a foreign key does and the
    /// sidebar does not: a reference can point into another database, and taking the browse cursor
    /// there opens a tab on whichever one the sidebar happens to be showing.
    @discardableResult
    func openTableTab(
        _ tableName: String,
        schema: String? = nil,
        database: String? = nil,
        showStructure: Bool = false,
        isView: Bool = false,
        objectType: TableInfo.TableType? = nil,
        isTemporary: Bool = false,
        forceNonPreview: Bool = false,
        activateGridFocus: Bool = false,
        forceNewTab: Bool = false
    ) -> WindowTabOpenDisposition? {
        let navigationModel = PluginMetadataRegistry.shared.snapshot(
            for: connection.type
        )?.navigationModel ?? .standard

        let currentDatabase: String
        if navigationModel == .inPlace {
            guard tableName.hasPrefix("db"), Int(String(tableName.dropFirst(2))) != nil else {
                return nil
            }
            currentDatabase = String(tableName.dropFirst(2))
        } else {
            currentDatabase = database?.nilIfEmpty ?? browseDatabaseName
        }

        let resolvedSchema = DatabaseManager.shared.resolvedSchemaName(
            schema, inDatabase: currentDatabase, for: connectionId
        )
        let createAsPreview = !forceNonPreview && !forceNewTab
            && AppSettingsManager.shared.tabs.tableClickAction == .openInPreviewTab

        if !forceNewTab, let disposition = activateIfAlreadyOpen(
            tableName: tableName,
            databaseName: currentDatabase,
            schemaName: resolvedSchema,
            isTemporary: isTemporary,
            showStructure: showStructure,
            activateGridFocus: activateGridFocus,
            forceNonPreview: forceNonPreview,
            includeSiblings: navigationModel != .inPlace
        ) {
            navigationLogger.debug(
                "[tableload] activateExistingTab table=\(tableName, privacy: .private(mask: .hash))"
            )
            if navigationModel == .inPlace, let dbIndex = Int(currentDatabase) {
                followRedisDatabase(dbIndex)
            }
            return disposition
        }

        /// Not a bare flag. `pendingGridFocusOnOpen` is consumed only when the grid view moves into
        /// a window, which happens for the first table tab and never again, because every later tab
        /// reuses that same view. Setting it directly left the request pending forever and focus in
        /// the sidebar from the second table on.
        if activateGridFocus {
            requestGridFocus()
        }

        // In-place navigation retargets the selected tab, so it takes only one a click may reuse.
        let keepsSelectedTab = navigationModel == .inPlace
            && (forceNewTab || !isActiveTabReusable || tabManager.selectedTab?.isNamedByUser == true)
        if tabManager.tabs.isEmpty || keepsSelectedTab {
            let didOpen = addFirstTableTab(
                tableName: tableName,
                currentDatabase: currentDatabase,
                resolvedSchema: resolvedSchema,
                isView: isView,
                objectType: objectType,
                isTemporary: isTemporary,
                showStructure: showStructure,
                createAsPreview: createAsPreview,
                allowsDuplicate: forceNewTab,
                isInPlace: navigationModel == .inPlace
            )
            return didOpen ? .currentCoordinator : nil
        }

        // In-place navigation: replace current tab content rather than
        // opening new native window tabs (e.g. Redis database switching).
        /// Deliberately records no history entry. This retarget also moves the driver's selected
        /// database (`selectRedisDatabase`), which a restore does not do, so a Back would
        /// put the table back while leaving the connection on another database index.
        if navigationModel == .inPlace {
            if let oldTab = tabManager.selectedTab {
                saveLastFilters(of: oldTab)
            }
            if let tabId = tabManager.selectedTabId {
                let token = TableLoadTracer.shared.begin(
                    tabId: tabId,
                    table: tableName,
                    origin: .inPlace,
                    environment: tableLoadEnvironment
                )
                TableLoadTracer.shared.stage(.openTableTab, token: token, detail: "path=inPlace")
            }
            do {
                let replaced = try tabManager.replaceTabContent(
                    tableName: tableName,
                    databaseType: connection.type,
                    databaseName: currentDatabase,
                    schemaName: resolvedSchema,
                    isPreview: createAsPreview
                )
                if replaced, let tabId = tabManager.selectedTabId {
                    clearFilterState()
                    discardRowsForRetarget(ofTab: tabId)
                    restoreLastHiddenColumnsForTable()
                    restoreFiltersForSelectedTab()
                    applyStructureMode(showStructure, toTab: tabId, in: tabManager)
                    if let dbIndex = Int(currentDatabase) {
                        selectRedisDatabase(dbIndex, readsTab: !showStructure)
                    }
                }
                return replaced ? .currentCoordinator : nil
            } catch {
                navigationLogger.error("openTableTab replaceTabContent failed: \(error.publicLogShape, privacy: .public)")
                return nil
            }
        }

        if isActiveTabReusable, !forceNewTab {
            let didOpen = reuseActiveTab(
                for: tableName,
                currentDatabase: currentDatabase,
                resolvedSchema: resolvedSchema,
                isView: isView,
                objectType: objectType,
                isTemporary: isTemporary,
                showStructure: showStructure,
                createAsPreview: createAsPreview
            )
            return didOpen ? .currentCoordinator : nil
        }

        promotePreviewTab()
        navigationLogger.debug(
            "[tableload] handoffToNewWindowTab table=\(tableName, privacy: .private(mask: .hash))"
        )
        TableLoadTracer.shared.noteWindowTabHandoff(connectionId: connection.id, table: tableName)
        let payload = EditorTabPayload(
            connectionId: connection.id,
            tabType: .table,
            tableName: tableName,
            databaseName: currentDatabase,
            schemaName: resolvedSchema,
            isView: isView,
            objectType: objectType,
            isTemporary: isTemporary,
            showStructure: showStructure,
            isPreview: createAsPreview,
            forcesNewTab: forceNewTab
        )
        openTabInNewWindow(payload)
        return .focusedElsewhere
    }

    func activateIfAlreadyOpen(
        tableName: String,
        databaseName: String,
        schemaName: String?,
        isTemporary: Bool = false,
        showStructure: Bool,
        activateGridFocus: Bool,
        forceNonPreview: Bool = false,
        includeSiblings: Bool
    ) -> WindowTabOpenDisposition? {
        func match(in tabManager: QueryTabManager) -> QueryTab? {
            tabManager.tabShowingTable(
                named: tableName, databaseName: databaseName, schemaName: schemaName, isTemporary: isTemporary
            )
        }

        if let match = match(in: tabManager) {
            if tabManager.selectedTabId != match.id {
                tabManager.selectedTabId = match.id
            }
            /// The gesture that says "keep this one" has to reach a tab that is already open, or
            /// double-clicking a table the sidebar just previewed would leave it disposable.
            if forceNonPreview {
                promotePreviewTab()
            }
            applyStructureMode(showStructure, toTab: match.id, in: tabManager)
            if activateGridFocus {
                requestGridFocus()
            }
            return .currentCoordinator
        }

        guard includeSiblings else { return nil }

        for sibling in MainContentCoordinator.allActiveCoordinators()
            where sibling !== self && sibling.connectionId == connectionId {
            guard let match = match(in: sibling.tabManager) else { continue }
            applyStructureMode(showStructure, toTab: match.id, in: sibling.tabManager)
            sibling.selectTabAndFocusWindow(match.id)
            if forceNonPreview {
                sibling.promotePreviewTab()
            }
            if activateGridFocus {
                sibling.requestGridFocus()
            }
            return .focusedElsewhere
        }
        return nil
    }

    private func applyStructureMode(_ showStructure: Bool, toTab tabId: UUID, in tabManager: QueryTabManager) {
        guard showStructure, let index = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else { return }
        tabManager.mutate(at: index) { $0.display.resultsViewMode = .structure }
    }

    private func addFirstTableTab(
        tableName: String,
        currentDatabase: String,
        resolvedSchema: String?,
        isView: Bool,
        objectType: TableInfo.TableType?,
        isTemporary: Bool,
        showStructure: Bool,
        createAsPreview: Bool,
        allowsDuplicate: Bool,
        isInPlace: Bool
    ) -> Bool {
        do {
            try tabManager.addTableTab(
                tableName: tableName,
                databaseType: connection.type,
                databaseName: currentDatabase,
                schemaName: resolvedSchema,
                isView: isView,
                objectType: objectType,
                isTemporary: isTemporary,
                isPreview: createAsPreview,
                allowsDuplicate: allowsDuplicate
            )
        } catch {
            navigationLogger.error("openTableTab tab creation failed: \(error.publicLogShape, privacy: .public)")
            return false
        }
        if let (tab, tabIndex) = tabManager.selectedTabAndIndex {
            let token = TableLoadTracer.shared.begin(
                tabId: tab.id,
                table: tableName,
                origin: .sidebar,
                environment: tableLoadEnvironment
            )
            TableLoadTracer.shared.stage(.openTableTab, token: token, detail: "path=addFirstTab")
            TableLoadTracer.shared.stage(.addFirstTab, token: token)
            tabManager.mutate(at: tabIndex) { tab in
                tab.tableContext.isView = isView
                tab.tableContext.objectType = objectType
                tab.tableContext.isTemporary = isTemporary
                tab.tableContext.isEditable = !isView
                tab.tableContext.schemaName = resolvedSchema
                if showStructure { tab.display.resultsViewMode = .structure }
                tab.pagination.reset()
            }
            toolbarState.isTableTab = true
        }
        restoreLastHiddenColumnsForTable()
        restoreFiltersForSelectedTab()
        if isInPlace, let dbIndex = Int(currentDatabase) {
            selectRedisDatabase(dbIndex, readsTab: !showStructure)
        } else {
            lazyLoadCurrentTabIfNeeded()
        }
        return true
    }

    private func reuseActiveTab(
        for tableName: String,
        currentDatabase: String,
        resolvedSchema: String?,
        isView: Bool,
        objectType: TableInfo.TableType?,
        isTemporary: Bool,
        showStructure: Bool,
        createAsPreview: Bool
    ) -> Bool {
        let previousTableName = tabManager.selectedTab?.tableContext.tableName
        let replacesPreviewTab = tabManager.selectedTab?.isPreview == true
        let departing = captureNavigationEntry()
        if let departingTab = tabManager.selectedTab {
            saveLastFilters(of: departingTab)
        }

        var token: TableLoadTraceToken?
        if let tabId = tabManager.selectedTabId {
            let wasExecuting = tabExecution.isExecuting(tabId)
            let started = TableLoadTracer.shared.begin(
                tabId: tabId,
                table: tableName,
                origin: .sidebar,
                environment: tableLoadEnvironment
            )
            token = started
            TableLoadTracer.shared.stage(
                .openTableTab,
                token: started,
                detail: """
                    path=reuseActiveTab from=\(previousTableName ?? "none") \
                    wasExecuting=\(wasExecuting) hasInFlightQuery=\(queryTasks.hasTask(for: tabId))
                    """
            )
        }

        do {
            try tabManager.replaceTabContent(
                tableName: tableName,
                databaseType: connection.type,
                isView: isView,
                objectType: objectType,
                isTemporary: isTemporary,
                databaseName: currentDatabase,
                schemaName: resolvedSchema,
                isPreview: createAsPreview
            )
        } catch {
            navigationLogger.error("openTableTab replaceTabContent failed: \(error.publicLogShape, privacy: .public)")
            if let token { TableLoadTracer.shared.finish(token: token, outcome: .replaceFailed) }
            return false
        }
        if let token { TableLoadTracer.shared.stage(.replaceTabContent, token: token) }
        if let tabId = tabManager.selectedTabId {
            commitNavigationEntry(departing, inTab: tabId)
            clearFilterState()
            discardRowsForRetarget(ofTab: tabId, resultsViewMode: showStructure ? .structure : .data)
        }
        restoreLastHiddenColumnsForTable()
        restoreFiltersForSelectedTab()
        if let tabId = tabManager.selectedTab?.id {
            if let token { TableLoadTracer.shared.stage(.cancelPreviousLoad, token: token) }
            cancelTableLoad(for: tabId)
        }
        lazyLoadCurrentTabIfNeeded()
        if replacesPreviewTab, createAsPreview {
            if #available(macOS 14.0, *) {
                FeatureTipSignals.previewTabReplaced()
            }
        }
        return true
    }

    // Marks the load in the same step: a cleared buffer with no load is "no result" to the status bar, which collapses until the fetch lands.
    func discardRowsForRetarget(ofTab tabId: UUID, resultsViewMode: ResultsViewMode? = nil) {
        guard tabManager.tabs.contains(where: { $0.id == tabId }) else { return }
        cancelPhase2Work(forTab: tabId)
        forgetCatalogPage(ofTab: tabId)
        setActiveTableRows(TableRows(), for: tabId)
        tabManager.mutate(tabId: tabId) { tab in
            if let resultsViewMode {
                tab.display.resultsViewMode = resultsViewMode
            }
            tab.pagination.reset()
            tab.pagination.isLoading = true
        }
        toolbarState.isTableTab = true
    }

    // MARK: - Preview Tabs

    /// Content the user authored that lives nowhere else, so replacing the tab in place would
    /// destroy it. Any navigation that reuses the selected tab must consult this first.
    var selectedTabHoldsProtectedContent: Bool {
        guard let tab = tabManager.selectedTab else { return false }
        if changeManager.hasChanges { return true }
        if tab.holdsQueryWork { return true }
        if hasStagedStructureEdits(in: tab) { return true }
        /// The draft is consulted alongside the toolbar flag because the two answer different
        /// questions: the flag says the draft is complete enough to run, `hasTableDraftWork` says
        /// the user has typed something. A retarget now deletes the draft, so a half-written table
        /// would go with it. `hasUnsavedWork` has always asked the second question.
        if tab.tabType == .createTable {
            return toolbarState.hasCreateTablePending || hasTableDraftWork(in: tab)
        }
        return false
    }

    /// Whether browsing the object list may take the selected tab over.
    ///
    /// Only browsing asks. Following a foreign key never takes a tab over, because a reference can
    /// only be followed from a grid and the row the reader clicked is in that grid.
    var isActiveTabReusable: Bool {
        guard let tab = tabManager.selectedTab, !tab.isPinned else { return false }
        if selectedTabResistsRetarget(tab) { return false }
        if tab.tabType == .createTable { return true }
        if tab.isPreview { return true }
        if tab.tabType == .query { return true }
        return false
    }

    // Retargeting drops the tab's work, filters, sort and pinned results, so both reuse paths ask this first.
    // A transient tab holds a live session (a debugger, a subscription, a terminal's program) that a retarget would
    // leave running under a table tab.
    func selectedTabResistsRetarget(_ tab: QueryTab) -> Bool {
        tab.tabType.isTransient
            || selectedTabHoldsProtectedContent
            || selectedTabFilterState.isFiltering
            || selectedTabFilterState.hasActiveBrowseSearch
            || tab.hasUserActiveSort
            || tab.display.hasPinnedResults
    }

    func promotePreviewTab() {
        guard let selectedTabId = tabManager.selectedTabId else { return }
        tabManager.promotePreviewTab(id: selectedTabId)
    }

    func showAllTablesMetadata() {
        guard allTablesListing() != nil else { return }
        openTableListing()
    }

    /// A read-only grid of the browsed container's tables, never an editor holding the statement that
    /// lists them: the tab builds its statement from the plugin each time it loads.
    func openTableListing() {
        let schemaName = EngineNamespaceSlot(databaseType: connection.type) == .schema ? browseSchemaName : nil
        let kindTitle = SidebarObjectKind.table.title(
            tableEntityName: PluginManager.shared.tableEntityName(for: connection.type)
        )
        let tabId = tabManager.addTableListingTab(
            title: QueryTabManager.tableListingTitle(kindTitle: kindTitle, schemaName: schemaName),
            databaseName: browseDatabaseName,
            schemaName: schemaName
        )
        /// Asking again for a listing already open brings it up to date, the way Refresh would. A tab
        /// opened just now loads when its view first appears, and nothing is listening for this yet.
        AppEvents.shared.tabRefreshRequested.send(tabId)
    }

    /// The schema the sidebar lists, which a cross-database tab can leave the shared driver off.
    var browseSchemaName: String? {
        DatabaseManager.shared.session(for: connectionId)?.browseSchema
            ?? (DatabaseManager.shared.driver(for: connectionId) as? SchemaSwitchable)?.currentSchema
    }

    /// Nil when the engine has no listing, which is when the sidebar leaves the command out.
    func allTablesListing() -> String? {
        let pluginListing = DatabaseManager.shared.driver(for: connectionId).flatMap { driver in
            driver.plugin?.allTablesMetadataSQL(schema: allTablesContainer(driver))
        }
        return AllTablesListing.statement(databaseType: connection.type, pluginListing: pluginListing)
    }

    /// The container this listing is about, named rather than left to the driver.
    ///
    /// A schema-less engine answers an unnamed container with whatever database the shared driver
    /// was last pinned to, which a cross-database tab moves and nothing restores, so the listing
    /// described a database the user was not browsing.
    private func allTablesContainer(_ driver: DatabaseDriver) -> String? {
        switch EngineNamespaceSlot(databaseType: connection.type) {
        case .schema:
            return (driver as? SchemaSwitchable)?.escapedSchema
        case .database:
            return browseDatabaseName.nilIfEmpty
        case .unqualified:
            return nil
        }
    }

    // MARK: - Database Switching

    func keepsShownCatalog() -> Bool {
        services.schemaService.keepsCurrentCatalog(
            for: connectionId,
            browsing: services.databaseManager.browseScope(for: connectionId),
            providers: SchemaProviderRegistry.shared
        )
    }

    /// Moves the browse cursor: what the sidebar lists and which database a new tab
    /// opens in. It never retargets an open tab. Once it lands, the window shows that database's
    /// entry, unless a newer move from this window has been asked for since.
    /// `persist` records the database as the connection's saved default.
    @discardableResult
    func switchDatabase(to database: String, persist: Bool = true) async -> Bool {
        let request = browseCursorCoordinator.beginRequest()
        do {
            try await DatabaseManager.shared.switchDatabase(to: database, for: connectionId, persist: persist)
            if browseCursorCoordinator.endRequest(request) {
                browseCursorCoordinator.showBrowsedContainer()
            }
            toolbarState.currentDatabase = database
            toolbarState.currentSchema = DatabaseManager.shared.session(for: connectionId)?.browseSchema

            await SchemaService.shared.prepareForReload(connectionId: connectionId)

            if keepsShownCatalog() {
                pruneStaleSidebarState()
            } else {
                await refreshTables(currentDatabaseOnly: true)
            }
            syncSidebarObjectSelection()
            return true
        } catch {
            _ = browseCursorCoordinator.endRequest(request)
            navigationLogger.error("Failed to switch database: \(error.publicLogShape, privacy: .public)")
            /// A user who dismissed the password prompt already knows why nothing happened, and
            /// telling them their own decision failed is noise, not news.
            guard !DatabaseCancellationDiagnosis.isCancellation(error) else { return false }
            AlertHelper.showError(
                error,
                title: String(
                    format: String(localized: "Couldn't Switch %@"),
                    PluginManager.shared.containerEntityName(for: connection.type)
                ),
                window: contentWindow,
                connection: connection
            )
            return false
        }
    }

    /// Switch the active container (database, or schema for schema-switching-only
    /// engines like BigQuery), routing by the plugin's container switch target.
    /// `target` names the dimension the caller opened, because an engine can switch both and the
    /// engine's primary target cannot tell the two presentations apart.
    func switchContainer(to container: String, target: ContainerSwitchTarget? = nil, persist: Bool = true) async {
        switch target ?? PluginManager.shared.containerSwitchTarget(for: connection.type) {
        case .schema:
            await switchSchema(to: container)
        case .database, nil:
            await switchDatabase(to: container, persist: persist)
        }
    }

    /// Applies both dimensions a caller named, in the order this engine can take them.
    ///
    /// The one entry point for anything that names a database and a schema together: a link, a
    /// sidebar row, a restored tab. Naming two dimensions and picking one is what sent a database
    /// name to `switchSchema` on every engine that has schemas, and what asked a schema-only
    /// engine to switch a database it does not have, which surfaced the driver's own
    /// "does not support database switching" as an alert on every table click (#2262).
    /// `switchContainer` cannot express this because it carries one container.
    ///
    /// A step already satisfied is skipped, and that is decided when the step runs rather than
    /// from a snapshot taken up front, because an earlier step moves what the next one compares
    /// against: on an engine that groups by schema, switching database resets the session to the
    /// engine's default schema. Reading both values before either switch drops the schema step as
    /// redundant and then leaves the session on `dbo`.
    ///
    /// Each value comes from the live session, never from `toolbarState`: a database switch moves
    /// the session schema without touching the toolbar, so comparing against the toolbar skips
    /// the switch exactly when the session needs it.
    ///
    /// False when a step failed or was cancelled: the session is still wherever it was.
    @discardableResult
    func switchContainers(database: String?, schema: String?) async -> Bool {
        let steps = ContainerSwitchPlanner.plan(
            database: database,
            schema: schema,
            switchable: PluginManager.shared.switchableContainers(for: connection.type)
        )

        var didSwitch = false
        for step in steps {
            let session = services.databaseManager.session(for: connectionId)
            /// A switch of this window's own still on its way to somewhere else would land after this
            /// one and take the window there, so being on the target already is not enough.
            let isSettled = browseCursorCoordinator.pendingRequest == nil
            switch step {
            case .database(let name):
                guard name != session?.resolvedBrowseDatabase || !isSettled else { continue }
                didSwitch = true
                /// A schema belongs to a database, so a failed database switch stops the plan
                /// rather than applying the schema against whatever is still open.
                guard await switchDatabase(to: name) else { return false }
                // A newer move can land while this one reloads the catalog, and what the caller opens next would open there.
                guard services.databaseManager.session(for: connectionId)?.resolvedBrowseDatabase == name else {
                    return false
                }
            case .schema(let name):
                guard name != session?.browseSchema || !isSettled else { continue }
                didSwitch = true
                await switchSchema(to: name)
                guard services.databaseManager.session(for: connectionId)?.browseSchema == name else { return false }
            }
        }
        /// Already there is still a request to be there: the window may be showing another entry.
        if !didSwitch {
            browseCursorCoordinator.showBrowsedContainer()
        }
        return true
    }

    private var schemaEntityName: String {
        guard PluginManager.shared.containerSwitchTarget(for: connection.type) == .schema else {
            return String(localized: "Schema")
        }
        return PluginManager.shared.containerEntityName(for: connection.type)
    }

    func switchSchema(to schema: String) async {
        guard PluginManager.shared.supportsSchemaSwitching(for: connection.type) else {
            navigationLogger.warning(
                "switchSchema(to: \(schema, privacy: .private(mask: .hash))) ignored: \(self.connection.type.rawValue, privacy: .public) does not support schema switching"
            )
            AlertHelper.showError(
                title: String(localized: "Schema Switching Not Supported"),
                message: String(
                    format: String(localized: "%@ does not support switching schemas in TablePro."),
                    connection.type.rawValue
                ),
                window: contentWindow
            )
            return
        }

        let previousSchema = toolbarState.currentSchema
        toolbarState.currentSchema = schema

        let request = browseCursorCoordinator.beginRequest()
        do {
            try await DatabaseManager.shared.switchSchema(to: schema, for: connectionId)
            if browseCursorCoordinator.endRequest(request) {
                browseCursorCoordinator.showBrowsedContainer()
            }
            syncSidebarObjectSelection()
        } catch {
            _ = browseCursorCoordinator.endRequest(request)
            /// A switch that waited for the driver is dropped when the connection was closed and
            /// opened again before its turn. The toolbar now belongs to that new session, so it is
            /// read back from it rather than restored to what the old one showed, and nothing failed
            /// that the user needs telling about.
            guard !DatabaseCancellationDiagnosis.isCancellation(error) else {
                toolbarState.currentSchema = DatabaseManager.shared.session(for: connectionId)?.browseSchema
                return
            }
            toolbarState.currentSchema = previousSchema

            navigationLogger.error("Failed to switch schema: \(error.publicLogShape, privacy: .public)")
            AlertHelper.showError(
                error,
                title: String(format: String(localized: "Couldn't Switch %@"), schemaEntityName),
                window: contentWindow,
                connection: connection
            )
        }
    }

    func requestContainerDrop(_ targets: [DatabaseContainerRef]) {
        guard !targets.isEmpty else { return }
        let isSchema = targets.contains { $0.kind == .schema }
        containerDropRequest = DatabaseDropRequest(
            targets: targets,
            entityName: isSchema
                ? PluginManager.shared.schemaEntityName(for: connection.type)
                : PluginManager.shared.containerEntityName(for: connection.type),
            entityNamePlural: isSchema
                ? PluginManager.shared.schemaEntityNamePlural(for: connection.type)
                : PluginManager.shared.containerEntityNamePlural(for: connection.type),
            dropsDependentObjects: isSchema
                && PluginManager.shared.supportsCascadeDrop(for: connection.type)
        )
    }

    func stageContainerDrop(_ request: DatabaseDropRequest) {
        for target in request.targets {
            stageObjectOperation(.dropContainer(target, dropsDependentObjects: request.dropsDependentObjects))
        }
    }

    // Through the container DDL path, so Safe Mode, Touch ID and the audit record apply. The driver runs the drop
    // itself, so there is no statement to show and the description is what the gate presents.
    func dropContainer(_ target: DatabaseContainerRef) async throws {
        guard let scope = DatabaseManager.shared.resolvedScope(
            database: target.kind == .database ? nil : target.database, schema: nil, for: connectionId
        ) else {
            throw DatabaseError.notConnected
        }
        let entity = target.kind == .schema
            ? PluginManager.shared.schemaEntityName(for: connection.type)
            : PluginManager.shared.containerEntityName(for: connection.type)
        let name = target.name
        let kind = target.kind
        let connectionId = connectionId
        try await DatabaseManager.shared.runContainerOperation(
            description: String(format: String(localized: "Drop %1$@ “%2$@”"), entity, name),
            kind: .destructiveQuery,
            scope: scope,
            databaseType: connection.type,
            event: nil,
            // The sidebar confirmed when the drop was staged, once for the whole batch, and Save ran it.
            // Without this the gate asks again per target. Touch ID and the audit record still apply.
            isConfirmationPreCleared: true
        ) { driver in
            switch kind {
            case .database:
                // PostgreSQL refuses to drop a database a backend is attached to, pooled ones included. Closed only
                // once the drop is authorized: a refused drop must not end the session on it.
                await MainActor.run {
                    MetadataConnectionPool.shared.closeAll(connectionId: connectionId, database: name)
                    DatabaseManager.shared.sessionLanes.close(database: name, for: connectionId)
                }
                try await driver.dropDatabase(name: name)
            case .schema: try await driver.dropSchema(name: name)
            }
        }
    }

    // MARK: - Redis Database Selection

    /// Select a Redis database index and then run the query.
    /// Redis sidebar clicks go through openTableTab (sync), so we need a Task
    /// to call the async selectDatabase before executing the query.
    /// Cancels any previous in-flight switch to prevent race conditions
    /// from rapid sidebar clicks.
    private func selectRedisDatabase(_ dbIndex: Int, readsTab: Bool) {
        let tabId = tabManager.selectedTabId
        // The superseded switch would have read for its own tab, which now loads when it is opened again.
        if let waiting = redisDatabaseSwitchTarget?.tabId, waiting != tabId {
            declineTableLoad(for: waiting)
        }
        cancelRedisDatabaseSwitchTask()

        let connId = connectionId
        let database = String(dbIndex)
        redisDatabaseSwitchTarget = (dbIndex, tabId)
        redisDatabaseSwitchTask = Task { [weak self] in
            guard let self else { return }
            do {
                try await DatabaseManager.shared.switchDatabase(to: database, for: connId, persist: false)
            } catch {
                guard !Task.isCancelled else { return }
                redisDatabaseSwitchTarget = nil
                navigationLogger.error("Failed to SELECT Redis db\(dbIndex): \(error.publicLogShape, privacy: .public)")
                if let tabId {
                    reportRedisSelectionFailure(error, onTab: tabId)
                }
                return
            }
            guard !Task.isCancelled else { return }
            redisDatabaseSwitchTarget = nil
            toolbarState.currentDatabase = database
            if let tabId {
                if redisRefusedTabIds.remove(tabId) != nil {
                    tabManager.mutate(tabId: tabId) { $0.execution.errorMessage = nil }
                }
                if tabManager.selectedTabId != tabId {
                    declineTableLoad(for: tabId)
                } else if readsTab {
                    executeTableTabQueryDirectly(onTab: tabId, viewport: .firstRow)
                } else {
                    lazyLoadCurrentTabIfNeeded()
                }
            }

            loadRedisKeyTree(databaseIndex: dbIndex)
        }
    }

    // A database tab opened again keeps its rows and edits; only the session and the key tree move to its database.
    private func followRedisDatabase(_ dbIndex: Int) {
        guard let session = DatabaseManager.shared.session(for: connectionId) else { return }
        let wasRefused = tabManager.selectedTabId.map(redisRefusedTabIds.contains) == true
        // Unknown after a refused selection at connect, which leaves nothing to say the session is there already.
        let heading = redisDatabaseSwitchTarget?.databaseIndex ?? session.browseDatabase.flatMap { Int($0) }
        guard wasRefused || heading != dbIndex else { return }
        selectRedisDatabase(dbIndex, readsTab: false)
    }

    // Reading the tab again would read whatever database the session is still on, so the refused one is asked for first.
    func reselectRefusedRedisDatabase() -> Bool {
        guard let tab = tabManager.selectedTab, redisRefusedTabIds.contains(tab.id),
              let dbIndex = Int(tab.tableContext.databaseName) else { return false }
        followRedisDatabase(dbIndex)
        return true
    }

    /// The session's own database rather than the connection's saved index: a Cluster serves
    /// database 0 only and records no other, and neither does a server that refused the saved one.
    func initRedisKeyTreeIfNeeded() {
        guard connection.type == .redis else { return }
        guard SharedSidebarState.forConnection(connectionId).redisKeyTreeViewModel == nil else { return }
        let browsed = DatabaseManager.shared.session(for: connectionId)?.browseDatabase
        loadRedisKeyTree(databaseIndex: browsed.flatMap { Int($0) } ?? 0)
    }

    /// The tree belongs to the connection's shared sidebar state rather than to this window's sidebar
    /// view model, which may not exist yet, so the load never depends on which window asked for it.
    private func loadRedisKeyTree(databaseIndex: Int) {
        let sidebarState = SharedSidebarState.forConnection(connectionId)
        let keyTree = sidebarState.redisKeyTreeViewModel ?? makeRedisKeyTree(in: sidebarState)
        keyTree.loadKeys(
            connectionId: connectionId,
            databaseIndex: databaseIndex,
            separator: connection.additionalFields["redisSeparator"] ?? ":"
        )
    }

    private func makeRedisKeyTree(in sidebarState: SharedSidebarState) -> RedisKeyTreeViewModel {
        let keyTree = RedisKeyTreeViewModel()
        sidebarState.redisKeyTreeViewModel = keyTree
        return keyTree
    }

    // MARK: - Redis Key Tree Navigation

    // The pattern filters the database the tree lists, whose tab need not be the one in front.
    func browseRedisNamespace(_ prefix: String) {
        let search = BrowseSearchState(pattern: "\(prefix)*")
        guard let databaseIndex = shownRedisDatabaseIndex else { return }
        let front = tabManager.selectedTab
        if front?.tabType != .table || front?.tableContext.databaseName != String(databaseIndex) {
            let isOpen = tabManager.tabs.contains {
                $0.tabType == .table && $0.tableContext.databaseName == String(databaseIndex)
            }
            openTableTab("db\(databaseIndex)")
            if !isOpen {
                // The new tab reads once its database is selected, so that read carries the pattern.
                filterCoordinator.installBrowseSearch(search)
                return
            }
        }
        if let front = tabManager.selectedTab, front.display.resultsViewMode == .structure {
            tabManager.mutate(tabId: front.id) { $0.display.resultsViewMode = .data }
        }
        applyBrowseSearch(search)
    }

    func openRedisKey(_ keyName: String, keyType: String?) {
        guard let databaseIndex = shownRedisDatabaseIndex else { return }
        openRedisKey(keyName, keyType: keyType, inDatabase: databaseIndex)
    }

    // The row's own open: a key whose command is still in a tab goes back to that tab. By bytes, as Redis tells keys apart.
    func showRedisKey(_ keyName: String, keyType: String?) {
        guard let databaseIndex = shownRedisDatabaseIndex else { return }
        showRedisKey(keyName, keyType: keyType, inDatabase: databaseIndex)
    }

    func showRedisKey(_ keyName: String, keyType: String?, inDatabase databaseIndex: Int) {
        let command = RedisKeyTreeCommand.openKey(keyName, keyType: keyType, inDatabase: databaseIndex)
        if let open = tabManager.tabs.first(where: { $0.tabType == .query && $0.content.query.utf8.elementsEqual(command.utf8) }) {
            tabManager.selectedTabId = open.id
            // Read again: a restored tab holds the command without its value, an edited one another key's.
            // The command itself, as the editor may hold a selection.
            runStatement(command, onTab: open.id)
            return
        }
        openRedisKey(keyName, keyType: keyType, inDatabase: databaseIndex)
    }

    var shownRedisDatabaseIndex: Int? {
        SharedSidebarState.forConnection(connectionId).redisKeyTreeViewModel?.shownDatabaseIndex
    }

    func openRedisKey(_ keyName: String, keyType: String?, inDatabase databaseIndex: Int) {
        tabManager.addTab(
            initialQuery: RedisKeyTreeCommand.openKey(keyName, keyType: keyType, inDatabase: databaseIndex),
            title: keyName
        )
        guard let tabId = tabManager.selectedTabId else { return }
        runQuery(onTab: tabId, viewport: .firstRow)
    }
}
