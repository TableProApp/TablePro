//
//  DatabaseTreeOutlineCoordinator+Expansion.swift
//  TablePro
//

import AppKit
import TableProPluginKit
import TableProUtilities

extension DatabaseTreeOutlineCoordinator {
    internal func applyDesiredExpansion() {
        guard let outlineView = self.outlineView else { return }
        seedExpansionFromSession()
        isApplyingExpansion = true
        defer { isApplyingExpansion = false }
        let searching = !searchText.isEmpty
        for rootNode in resolvedChildren(of: nil) {
            switch rootNode.kind {
            case .favoritesSection:
                setExpanded(rootNode, searching || (viewModel?.isFavoritesExpanded ?? true))
            // The filter's only section, so collapsing it would leave the list blank.
            case .recentSection:
                setExpanded(rootNode, true)
            case .temporarySection:
                setExpanded(rootNode, searching || (viewModel?.isTemporaryExpanded ?? true))
            default:
                break
            }
        }
        for sectionNode in resolvedChildren(of: nil) {
            switch sectionNode.kind {
            case .objectKindSection(let kind):
                let hasMatches = flatItemCount(for: kind) > 0
                setExpanded(sectionNode, viewModel?.effectiveExpanded(kind: kind, hasMatches: hasMatches) ?? true)
                if outlineView.isItemExpanded(sectionNode) { restorePartitionExpansion(under: sectionNode) }
            case .foldersSection:
                setExpanded(sectionNode, searching || (viewModel?.isFoldersExpanded ?? true))
                if outlineView.isItemExpanded(sectionNode) { restoreFolderExpansion(under: sectionNode) }
            case .redisKeysSection:
                setExpanded(sectionNode, searching || (viewModel?.isRedisKeysExpanded ?? true))
            case .schema(let database, let schema) where listsAttachedSchemas:
                let want = searching
                    ? searchOpens(sectionNode, database: database, schema: schema)
                    : windowState?.expandedTreeDatabaseSchemas.contains(DatabaseSchemaKey(database: database, schema: schema)) ?? false
                setExpanded(sectionNode, want)
                if outlineView.isItemExpanded(sectionNode) {
                    triggerLoad(for: sectionNode)
                    restoreObjectGroupExpansion(under: sectionNode)
                }
            case .schema:
                setExpanded(sectionNode, true)
                if outlineView.isItemExpanded(sectionNode) {
                    triggerLoad(for: sectionNode)
                    restoreObjectGroupExpansion(under: sectionNode)
                }
            case .hierarchicalSchemaSection(let schema):
                let want = searching
                    ? hierarchicalSchemaVerdict(schema) == .match
                    : windowState?.expandedTreeSchemas.contains(schema) ?? false
                setExpanded(sectionNode, want)
                if outlineView.isItemExpanded(sectionNode) {
                    triggerLoad(for: sectionNode)
                    restoreObjectGroupExpansion(under: sectionNode)
                }
            default:
                break
            }
        }
        for databaseNode in resolvedChildren(of: nil) {
            guard case .database(let metadata) = databaseNode.kind else { continue }
            let want = searching
                ? databaseMatchesSearch(metadata)
                : windowState?.expandedTreeDatabases.contains(metadata.name) ?? false
            setExpanded(databaseNode, want)
            guard outlineView.isItemExpanded(databaseNode) else { continue }
            triggerLoad(for: databaseNode)
            guard supportsSchemaLevel else {
                restoreObjectGroupExpansion(under: databaseNode)
                continue
            }
            for schemaNode in resolvedChildren(of: databaseNode) {
                guard case .schema(let database, let schema) = schemaNode.kind else { continue }
                let wantSchema = searching
                    ? searchOpens(schemaNode, database: database, schema: schema)
                    : windowState?.expandedTreeDatabaseSchemas.contains(DatabaseSchemaKey(database: database, schema: schema)) ?? false
                setExpanded(schemaNode, wantSchema)
                if outlineView.isItemExpanded(schemaNode) {
                    triggerLoad(for: schemaNode)
                    restoreObjectGroupExpansion(under: schemaNode)
                }
            }
            restoreObjectGroupExpansion(under: databaseNode)
        }
    }

    private func searchOpens(_ node: DatabaseTreeNode, database: String, schema: String) -> Bool {
        guard schemaSearchVerdict(database: database, schema: schema) == .match else { return false }
        if outlineView?.isItemExpanded(node) == true { return true }
        return !objectBuckets(database: database, schema: schema).isEmpty
    }

    private var disclosureOrigin: DatabaseTreeFilter.DisclosureOrigin {
        guard isApplyingExpansion else { return .user }
        return searchText.isEmpty ? .restore : .search
    }

    private func seedExpansionFromSession() {
        guard let windowState, !windowState.didSeedExpansion else { return }
        let session = DatabaseManager.shared.session(for: connectionId)
        windowState.seedExpansionIfNeeded(
            database: session?.resolvedBrowseDatabase,
            schema: session?.browseSchema
        )
    }

    private func restorePartitionExpansion(under parent: DatabaseTreeNode) {
        guard showsPartitions, searchText.isEmpty, let outlineView = self.outlineView, let windowState
        else { return }
        for node in resolvedChildren(of: parent) {
            guard node.isExpandable, let ref = expandableTableRef(of: node) else { continue }
            let key = DatabaseTableKey(database: ref.database ?? "", schema: ref.schema, table: ref.table.name)
            guard windowState.expandedTreeTables.contains(key) else { continue }
            setExpanded(node, true)
            guard outlineView.isItemExpanded(node) else { continue }
            triggerLoad(for: node)
            restorePartitionExpansion(under: node)
        }
    }

    private func expandableTableRef(of node: DatabaseTreeNode) -> DatabaseTreeTableRef? {
        switch node.kind {
        case .table(let ref):
            return ref.table.type == .partitionedTable ? ref : nil
        case .partition(let ref):
            return ref.tableRef
        default:
            return nil
        }
    }

    private func recordTableExpansion(_ ref: DatabaseTreeTableRef, expanded: Bool) {
        let key = DatabaseTableKey(database: ref.database ?? "", schema: ref.schema, table: ref.table.name)
        if expanded {
            windowState?.expandedTreeTables.insert(key)
        } else {
            windowState?.expandedTreeTables.remove(key)
        }
    }

    private func restoreFolderExpansion(under parent: DatabaseTreeNode) {
        guard let outlineView = self.outlineView else { return }
        let searching = !searchText.isEmpty
        for folderNode in resolvedChildren(of: parent) {
            guard let ref = folderNode.folderRef else { continue }
            let collapsed = windowState?.collapsedTableFolders.contains(ref.folder.id) ?? false
            setExpanded(folderNode, searching || !collapsed)
            if outlineView.isItemExpanded(folderNode) { restorePartitionExpansion(under: folderNode) }
        }
    }

    private func restoreObjectGroupExpansion(under parent: DatabaseTreeNode) {
        guard let outlineView = self.outlineView else { return }
        let searching = !searchText.isEmpty
        restoreFolderExpansion(under: parent)
        for groupNode in resolvedChildren(of: parent) {
            guard case .containerObjectKindSection(let group) = groupNode.kind else { continue }
            let expanded = DatabaseTreeFilter.objectGroupIsExpanded(
                searching: searching,
                matchCount: searching ? matchCount(in: group) : 0,
                stored: windowState?.isTreeObjectGroupExpanded(group) ?? group.kind.isExpandedByDefault
            )
            setExpanded(groupNode, expanded)
            if outlineView.isItemExpanded(groupNode) { restorePartitionExpansion(under: groupNode) }
        }
    }

    // Behind the `applyDesiredExpansion` flag: recording each row rewrote the expansion snapshot and re-entered this.
    internal func restoreDescendantExpansion(afterExpanding node: DatabaseTreeNode) {
        let wasApplyingExpansion = isApplyingExpansion
        isApplyingExpansion = true
        defer { isApplyingExpansion = wasApplyingExpansion }
        switch node.kind {
        // A schema engine's database holds its `.database` kind groups beside the schemas.
        case .database, .schema, .hierarchicalSchemaSection:
            restoreObjectGroupExpansion(under: node)
        case .foldersSection:
            restoreFolderExpansion(under: node)
        case .objectKindSection, .containerObjectKindSection, .tableFolder, .table, .partition:
            restorePartitionExpansion(under: node)
        case .favoritesSection, .favoriteTable, .recentSection, .recentTable, .temporarySection, .temporaryTable,
             .routine, .trigger, .userType, .serverObject, .status, .redisKeysSection, .redisNode:
            break
        }
    }

    private func setExpanded(_ node: DatabaseTreeNode, _ expanded: Bool) {
        guard let outlineView = self.outlineView else { return }
        if expanded, !outlineView.isItemExpanded(node) {
            outlineView.expandItem(node)
        } else if !expanded, outlineView.isItemExpanded(node) {
            outlineView.collapseItem(node)
        }
    }

    internal func recordExpansion(_ node: DatabaseTreeNode, expanded: Bool) {
        switch node.kind {
        case .favoritesSection:
            viewModel?.isFavoritesExpanded = expanded
        case .recentSection:
            viewModel?.isRecentsExpanded = expanded
        case .temporarySection:
            viewModel?.isTemporaryExpanded = expanded
        case .foldersSection:
            viewModel?.isFoldersExpanded = expanded
        case .tableFolder(let ref):
            if expanded {
                windowState?.collapsedTableFolders.remove(ref.folder.id)
            } else {
                windowState?.collapsedTableFolders.insert(ref.folder.id)
            }
        case .objectKindSection(let kind):
            viewModel?.expanded[kind] = expanded
        case .containerObjectKindSection(let group):
            windowState?.setTreeObjectGroup(group, expanded: expanded)
        case .redisKeysSection:
            viewModel?.isRedisKeysExpanded = expanded
        case .hierarchicalSchemaSection(let schema):
            if expanded {
                windowState?.expandedTreeSchemas.insert(schema)
            } else {
                windowState?.expandedTreeSchemas.remove(schema)
            }
        case .database(let metadata):
            if expanded {
                windowState?.expandedTreeDatabases.insert(metadata.name)
            } else {
                windowState?.expandedTreeDatabases.remove(metadata.name)
            }
        case .schema(let database, let schema):
            let key = DatabaseSchemaKey(database: database, schema: schema)
            if expanded {
                windowState?.expandedTreeDatabaseSchemas.insert(key)
            } else {
                windowState?.expandedTreeDatabaseSchemas.remove(key)
            }
        case .table(let ref):
            recordTableExpansion(ref, expanded: expanded)
        case .partition(let ref):
            guard let tableRef = ref.tableRef else { break }
            recordTableExpansion(tableRef, expanded: expanded)
        case .favoriteTable, .recentTable, .temporaryTable, .routine, .trigger, .userType, .serverObject, .status,
             .redisNode:
            break
        }
    }

    internal func triggerLoad(for node: DatabaseTreeNode) {
        switch node.kind {
        case .database(let metadata):
            if supportsSchemaLevel {
                if service.schemaListNeedsFetch(connectionId: connectionId, database: metadata.name) {
                    Task { await service.loadSchemas(connectionId: connectionId, database: metadata.name) }
                }
                loadDatabaseServerObjects(database: metadata.name)
                loadExternalSchemaNames(database: metadata.name)
            } else {
                loadObjects(database: metadata.name, schema: nil)
            }
        case .schema(let database, let schema):
            guard DatabaseTreeFilter.readsOnDisclosure(origin: disclosureOrigin)
                || isOpenedByUser(database: database, schema: schema)
            else { return }
            loadObjects(database: database, schema: schema)
        case .table(let ref):
            loadPartitions(ref)
        case .partition(let ref):
            loadPartitions(ref.tableRef ?? ref.parent)
        case .hierarchicalSchemaSection(let schema):
            guard DatabaseTreeFilter.readsOnDisclosure(origin: disclosureOrigin)
                || !hierarchicalSearchSkipsRead(schema)
            else { return }
            loadHierarchicalSchemaObjects(schema)
        case .favoritesSection, .favoriteTable, .recentSection, .recentTable, .temporarySection, .temporaryTable,
             .foldersSection, .tableFolder, .routine, .trigger, .userType, .serverObject, .status, .objectKindSection,
             .containerObjectKindSection, .redisKeysSection, .redisNode:
            break
        }
    }

    private func loadDatabaseServerObjects(database: String) {
        guard service.serverObjectsNeedFetch(connectionId: connectionId, database: database, schema: nil) else { return }
        let connectionId = connectionId
        Task { await service.loadServerObjects(connectionId: connectionId, database: database, schema: nil) }
    }

    internal func isOpenedByUser(database: String, schema: String) -> Bool {
        let key = DatabaseSchemaKey(database: database, schema: schema)
        return windowState?.expandedTreeDatabaseSchemas.contains(key) == true || schemasOpenedDuringSearch.contains(key)
    }

    internal func hierarchicalSearchSkipsRead(_ schema: String) -> Bool {
        guard !searchText.isEmpty,
              !schemaService.hasLoadedContent(for: connectionId, schema: schema),
              !isHierarchicalSchemaOpenedByUser(schema)
        else { return false }
        if isSearchListingPending { return true }
        return !searchNamesSchema(schema) && hierarchicalListingMatchesTable(in: schema)
    }

    internal var searchListingDatabases: Set<String> {
        SidebarViewModel.databasesListedForSearch(
            grouping: PluginManager.shared.databaseGroupingStrategy(for: databaseType),
            browsedDatabase: DatabaseManager.shared.browseScope(for: connectionId)?.database,
            databasesWithSchemaLists: Set(
                service.schemaList.compactMap { key, state in
                    key.connectionId == connectionId && state.value != nil ? key.database : nil
                }
            ),
            layout: sidebarState?.sidebarLayout ?? .flat
        )
    }

    private var isSearchListingPending: Bool {
        guard DatabaseManager.shared.session(for: connectionId)?.reportedStatus == .connected else { return false }
        return searchListingDatabases.contains { database in
            switch service.allSchemaTablesLoadState(connectionId: connectionId, database: database) {
            case .idle, .loading: return true
            case .loaded, .failed: return false
            }
        }
    }

    private func searchNamesSchema(_ schema: String) -> Bool {
        let search = SidebarSearch(searchText)
        if search.matchesContainer(database: browsingDatabase, schema: schema) { return true }
        return search.qualified != nil && search.admits(database: browsingDatabase, schema: schema)
    }

    internal func isHierarchicalSchemaOpenedByUser(_ schema: String) -> Bool {
        windowState?.expandedTreeSchemas.contains(schema) == true
            || schemasOpenedDuringSearch.contains(Self.hierarchicalSearchKey(schema))
    }

    internal static func hierarchicalSearchKey(_ schema: String) -> DatabaseSchemaKey {
        DatabaseSchemaKey(database: "", schema: schema)
    }

    private func loadHierarchicalSchemaObjects(_ schema: String) {
        guard schemaService.schemaObjectsNeedFetch(for: connectionId, schema: schema) else { return }
        let connectionId = connectionId
        let database = browsingDatabase
        Task {
            await schemaService.loadSchemaObjects(connectionId: connectionId, schema: schema, database: database)
        }
    }

    private func loadExternalSchemaNames(database: String) {
        guard let session = DatabaseManager.shared.session(for: connectionId),
              DatabaseManager.shared.browseDatabaseName(for: session.connection) == database,
              let driver = DatabaseManager.shared.driver(for: connectionId)
        else { return }
        let connectionId = connectionId
        Task {
            await ExternalSchemaTracker.shared.load(
                connectionId: connectionId,
                database: database,
                driver: driver
            )
        }
    }

    private func loadPartitions(_ ref: DatabaseTreeTableRef) {
        guard showsPartitions, ref.table.type == .partitionedTable else { return }
        let database = ref.database ?? ""
        guard service.partitionsNeedFetch(
            connectionId: connectionId, database: database, schema: ref.schema, table: ref.table.name
        ) else { return }
        Task {
            await service.loadPartitions(
                connectionId: connectionId, database: database, schema: ref.schema, table: ref.table.name
            )
        }
    }

    private func loadObjects(database: String, schema: String?) {
        guard service.objectsNeedFetch(connectionId: connectionId, database: database, schema: schema) else { return }
        let connectionId = connectionId
        Task { await service.loadObjects(connectionId: connectionId, database: database, schema: schema) }
    }
}
