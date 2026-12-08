//
//  DatabaseTreeOutlineCoordinator+Nodes.swift
//  TablePro
//

import AppKit
import TableProPluginKit
import TableProUtilities

// The table rows one parent was last built with, so a reload over the same rows skips their ids.
struct DatabaseTreeTableRows {
    enum Schema: Equatable {
        case own
        case fixed(String?)

        static func == (lhs: Schema, rhs: Schema) -> Bool {
            switch (lhs, rhs) {
            case (.own, .own): true
            case let (.fixed(left), .fixed(right)): CatalogName.same(left, right)
            default: false
            }
        }
    }

    // How many rows at each end of a new list are the rows already built. A load usually changes a few of thousands,
    // and building a row's id is most of what a load costs here.
    struct KeptEnds: Equatable {
        let head: Int
        let tail: Int
    }

    let tables: SameRows<TableInfo>
    let database: String?
    let schema: Schema
    let nodes: [DatabaseTreeNode]

    func keptEnds(in new: [TableInfo]) -> KeptEnds {
        let old = tables.rows
        let limit = min(old.count, new.count)
        var head = 0
        while head < limit, old[head] == new[head] { head += 1 }
        var tail = 0
        while tail < limit - head, old[old.count - 1 - tail] == new[new.count - 1 - tail] { tail += 1 }
        return KeptEnds(head: head, tail: tail)
    }
}

/// Turning the connection's metadata into the rows the outline draws. The three sidebar shapes
/// differ only in what this builds at the root; everything below the root is shared.
extension DatabaseTreeOutlineCoordinator {
    internal func node(id: String, kind: DatabaseTreeNode.Kind) -> DatabaseTreeNode {
        if let existing = nodeCache[id] {
            let wasExpandable = existing.isExpandable
            let partitionTable = existing.partitionRef?.tableRef
            existing.kind = kind
            existing.lastBuiltPass = rebuildPass
            if partitionTable != existing.partitionRef?.tableRef { nodeCache.invalidateTableIndex() }
            // A row keeps its disclosure triangle as long as the object keeps its identity, so a flip takes a new row.
            guard existing.isExpandable != wasExpandable else { return existing }
        }
        let created = DatabaseTreeNode(id: id, kind: kind)
        created.lastBuiltPass = rebuildPass
        nodeCache[id] = created
        return created
    }

    internal func resolvedChildren(of item: Any?) -> [DatabaseTreeNode] {
        let key = CatalogName((item as? DatabaseTreeNode)?.id ?? "")
        if let cached = childrenCache[key] { return cached }
        let built = buildChildren(of: item as? DatabaseTreeNode)
        childrenCache[key] = built
        return built
    }

    private func buildChildren(of node: DatabaseTreeNode?) -> [DatabaseTreeNode] {
        guard let node else { return rootNodes() }
        switch node.kind {
        case .favoritesSection:
            return favoriteTableRefs().map {
                self.node(id: DatabaseTreeNode.favoriteTableId($0), kind: .favoriteTable($0))
            }
        case .recentSection:
            return recentTableRefs().map {
                self.node(id: DatabaseTreeNode.recentTableId($0), kind: .recentTable($0))
            }
        case .temporarySection:
            return temporaryTableRefs().map {
                self.node(id: DatabaseTreeNode.temporaryTableId($0), kind: .temporaryTable($0))
            }
        case .foldersSection:
            return flatFolderNodes()
        case .tableFolder(let ref):
            return folderMemberNodes(of: ref)
        case .database(let metadata):
            return supportsSchemaLevel
                ? databaseLevelNodes(database: metadata.name)
                : objectNodes(database: metadata.name, schema: nil)
        case .schema(let database, let schema):
            return objectNodes(database: database, schema: schema)
        case .table(let ref):
            guard showsPartitions, ref.table.type == .partitionedTable else { return [] }
            return partitionNodes(of: ref)
        case .partition(let ref):
            guard showsPartitions, ref.partition.isSubpartitioned else { return [] }
            return subpartitionNodes(of: ref)
        case .objectKindSection(let kind):
            return flatObjectNodes(for: kind)
        case .containerObjectKindSection(let group):
            return containerObjectNodes(for: group)
        case .hierarchicalSchemaSection(let schema):
            return hierarchicalSchemaNodes(schema: schema)
        case .redisKeysSection:
            return redisChildren(of: nil)
        case .redisNode(let redisNode):
            return redisChildren(of: redisNode)
        case .favoriteTable, .recentTable, .temporaryTable, .routine, .trigger, .userType, .serverObject, .status:
            return []
        }
    }

    /// Only the top-level partitions. A subpartition names the partition it subdivides and is
    /// nested under that row instead, because an engine that has them reports both in one list.
    private func partitionNodes(of ref: DatabaseTreeTableRef) -> [DatabaseTreeNode] {
        let parentId = DatabaseTreeNode.tableId(ref)
        let state = service.partitionsLoadState(
            connectionId: connectionId, database: ref.database ?? "", schema: ref.schema, table: ref.table.name
        )
        switch state {
        case .idle, .loading:
            return [statusNode(parentId: parentId, status: .loading)]
        case .failed(let message):
            return [statusNode(parentId: parentId, status: .error(message))]
        case .loaded(let partitions):
            let top = partitions.filter { $0.parentPartitionName == nil }
            if top.isEmpty { return [statusNode(parentId: parentId, status: .empty)] }
            return top.map { partitionNode(parent: ref, partition: $0) }
        }
    }

    /// Where a subpartitioned partition's children come from differs by engine. A PostgreSQL
    /// partition is a relation, so its own partitions are a fetch against it, the same one its
    /// parent ran. A MySQL or Oracle partition is not, so its subpartitions arrived in the parent's
    /// own list carrying its name.
    private func subpartitionNodes(of ref: DatabaseTreePartitionRef) -> [DatabaseTreeNode] {
        if let relation = ref.tableRef {
            return partitionNodes(of: relation)
        }
        let parent = ref.parent
        let state = service.partitionsLoadState(
            connectionId: connectionId,
            database: parent.database ?? "",
            schema: parent.schema,
            table: parent.table.name
        )
        guard case .loaded(let partitions) = state else { return [] }
        return partitions
            .filter { $0.parentPartitionName == ref.partition.name }
            .map { partitionNode(parent: parent, partition: $0) }
    }

    private func partitionNode(parent: DatabaseTreeTableRef, partition: PartitionInfo) -> DatabaseTreeNode {
        let ref = DatabaseTreePartitionRef(parent: parent, partition: partition)
        return node(id: DatabaseTreeNode.partitionId(ref), kind: .partition(ref))
    }

    /// Which shape the root takes. The three sidebar modes used to be three views; they are one
    /// outline now and this is the only thing that still differs between them.
    internal var rootShape: SidebarRootShape {
        let grouping = PluginManager.shared.databaseGroupingStrategy(for: databaseType)
        return SidebarRootShapeResolver.resolve(
            groupingStrategy: grouping,
            showsAllContainers: sidebarState?.showsAllContainers(groupingStrategy: grouping)
                ?? (grouping == .hierarchicalSchema),
            supportsDatabaseTree: PluginManager.shared.supportsDatabaseTree(for: databaseType)
        )
    }

    private func rootNodes() -> [DatabaseTreeNode] {
        // The Recent filter narrows every shape to the tables opened lately, as Xcode's recent-files filter does.
        if showsOnlyRecentTables {
            return recentTableRefs().isEmpty ? [] : [node(id: DatabaseTreeNode.recentSectionId, kind: .recentSection)]
        }
        switch rootShape {
        case .databaseTree: return databaseTreeRootNodes()
        case .flat: return flatRootNodes()
        case .hierarchicalSchema: return hierarchicalRootNodes()
        }
    }

    private func databaseTreeRootNodes() -> [DatabaseTreeNode] {
        var nodes: [DatabaseTreeNode] = []
        nodes += sessionSectionNodes()
        let visible = DatabaseTreeVisibility.visible(
            databases: service.databases(for: connectionId),
            selected: sidebarState?.databaseFilterSelected ?? [],
            activeDatabase: mainCoordinator?.browseDatabaseName ?? activeDatabase,
            showsSystem: showSystemContainers
        )
        let matched = searchText.isEmpty ? visible : visible.filter { databaseMatchesSearch($0) }
        var seen = Set<String>()
        nodes += matched
            .filter { seen.insert($0.id).inserted }
            .map { node(id: DatabaseTreeNode.databaseId($0.name), kind: .database($0)) }
        return nodes
    }

    internal var browsingDatabase: String? {
        let name = mainCoordinator?.browseDatabaseName ?? activeDatabase ?? ""
        return name.isEmpty ? nil : name
    }

    private func flatRootNodes() -> [DatabaseTreeNode] {
        var nodes: [DatabaseTreeNode] = []
        nodes += sessionSectionNodes()
        let folders = flatFoldersSectionNodes()
        let kinds = visibleObjectKinds()
        let attached = browsingDatabase.map { attachedSchemaNodes(database: $0) } ?? []
        nodes += folders
        nodes += kinds.map {
            node(id: DatabaseTreeNode.objectKindSectionId($0), kind: .objectKindSection($0))
        }
        if folders.isEmpty, kinds.isEmpty, attached.isEmpty, let status = flatEmptyRootStatus() {
            nodes.append(statusNode(parentId: DatabaseTreeNode.flatRootId, status: status))
        }
        nodes += attached
        if let database = browsingDatabase {
            nodes += flatOtherSchemaMatches(database: database).map {
                node(id: DatabaseTreeNode.schemaId(database: database, schema: $0), kind: .schema(database: database, schema: $0))
            }
        }
        if sidebarState?.redisKeyTreeViewModel != nil {
            nodes.append(node(id: DatabaseTreeNode.redisKeysSectionId, kind: .redisKeysSection))
        }
        return nodes
    }

    internal var listsAttachedSchemas: Bool {
        PluginManager.shared.listsAttachedDatabases(for: databaseType)
    }

    private func attachedSchemaNodes(database: String) -> [DatabaseTreeNode] {
        guard listsAttachedSchemas, viewModel != nil else { return [] }
        return SidebarAttachedSchemas.visible(
            attached: schemaService.attachedSchemas(for: connectionId),
            database: database,
            searchText: searchText,
            loadedContent: { self.loadedObjectBuckets(database: database, schema: $0) }
        )
        .map { node(id: DatabaseTreeNode.schemaId(database: database, schema: $0), kind: .schema(database: database, schema: $0)) }
    }

    // A torn-down sidebar has no view model and lists nothing, rather than a root of failed sections.
    private func visibleObjectKinds() -> [SidebarObjectKind] {
        guard viewModel != nil else { return [] }
        let declared = flatServerKinds
        let itemCounts = SidebarObjectKind.ordered(declared: declared).reduce(into: [SidebarObjectKind: Int]()) {
            $0[$1] = flatItemCount(for: $1)
        }
        return SidebarObjectKind.visible(
            itemCounts: itemCounts,
            keeping: flatPlan().filedKinds.union(flatSidePhases.failedKinds(among: declaredObjectKinds)),
            declared: declared
        )
    }

    /// The browsed schema answers for itself the way a tree container does once it lists no section:
    /// still loading, or holding nothing. A search that matches nothing has its own pane-wide state.
    private func flatEmptyRootStatus() -> DatabaseTreeNode.Status? {
        guard viewModel != nil, searchText.isEmpty else { return nil }
        return .emptyContainer(sideStates: flatSidePhases.all)
    }

    // Decides which fetches a container waits on and which failures keep a section; it never lists one on its own.
    internal var declaredObjectKinds: Set<SidebarObjectKind> {
        databaseType.declaredObjectKinds.union(declaredServerKinds.map { SidebarObjectKind.server($0) })
    }

    // Asked of the live driver, which answers per server flavor and version.
    internal var declaredServerKinds: [SidebarServerObjectKind] {
        SidebarServerObjectKind.declared(by: DatabaseManager.shared.driver(for: connectionId))
    }

    // A hierarchical engine lists its kinds per schema, never in the browsed catalog.
    internal var flatServerKinds: [SidebarServerObjectKind] {
        PluginManager.shared.databaseGroupingStrategy(for: databaseType) == .hierarchicalSchema ? [] : declaredServerKinds
    }

    private var containerServerKinds: [SidebarServerObjectKind] {
        declaredServerKinds.filter { $0.scope == .container }
    }

    // The tree reads the kinds of the container's own level; a schema-grouped shape lists `.container` kinds alone.
    private func serverKinds(database: String, schema: String?) -> [SidebarServerObjectKind] {
        if rootShape == .hierarchicalSchema { return containerServerKinds }
        return service.serverKinds(connectionId: connectionId, database: database, schema: schema)
    }

    internal func flatItemCount(for kind: SidebarObjectKind) -> Int {
        guard let viewModel else { return 0 }
        switch kind.category {
        case .table:
            return flatPlan().looseCount(of: kind)
        case .routine:
            return viewModel.filteredRoutines(of: kind, from: schemaService.routines(for: connectionId)).count
        case .trigger:
            return viewModel.filteredTriggers(from: schemaService.triggers(for: connectionId)).count
        case .type:
            return viewModel.filteredUserTypes(from: schemaService.userDefinedTypes(for: connectionId)).count
        case .server:
            guard let serverKind = kind.serverKind else { return 0 }
            return viewModel.filteredServerObjects(
                kindId: serverKind.id,
                from: schemaService.serverObjects(for: connectionId, kindId: serverKind.id)
            ).count
        }
    }

    /// A section listed without rows says why: its fetch failed. The other sections without rows,
    /// a table kind whose objects are all in folders, have nothing to add.
    private func flatObjectNodes(for kind: SidebarObjectKind) -> [DatabaseTreeNode] {
        let rows = flatObjectRows(for: kind)
        guard rows.isEmpty, viewModel != nil, let placeholder = flatSidePhases.placeholder(for: kind) else {
            return rows
        }
        return [statusNode(parentId: DatabaseTreeNode.objectKindSectionId(kind), status: placeholder)]
    }

    // Declared kinds only, as `sideLoadStates`, so a fetch the engine never runs cannot hold the root on a spinner.
    private var flatSidePhases: DatabaseTreeSidePhases {
        DatabaseTreeSidePhases.flatRoot(
            connectionId: connectionId,
            declared: declaredObjectKinds,
            serverKinds: flatServerKinds,
            schemaService: schemaService
        )
    }

    private func flatObjectRows(for kind: SidebarObjectKind) -> [DatabaseTreeNode] {
        guard let viewModel else { return [] }
        let database = browsingDatabase
        switch kind.category {
        case .table:
            return tableNodes(
                parentId: DatabaseTreeNode.objectKindSectionId(kind),
                tables: flatPlan().looseObjects(of: kind),
                database: database,
                schema: .own
            )
        case .routine:
            let routines = viewModel.filteredRoutines(of: kind, from: schemaService.routines(for: connectionId))
            return routineNodes(routines, database: database, schema: { $0.schema })
        case .trigger:
            return viewModel.filteredTriggers(from: schemaService.triggers(for: connectionId))
                .map { trigger in
                    let ref = DatabaseTreeTriggerRef(database: database, schema: trigger.schema, trigger: trigger)
                    return node(id: DatabaseTreeNode.triggerId(ref), kind: .trigger(ref))
                }
        case .type:
            return viewModel.filteredUserTypes(from: schemaService.userDefinedTypes(for: connectionId))
                .map { type in
                    let ref = DatabaseTreeUserTypeRef(database: database, schema: type.schema, type: type)
                    return node(id: DatabaseTreeNode.userTypeId(ref), kind: .userType(ref))
                }
        case .server:
            guard let serverKind = kind.serverKind else { return [] }
            let objects = viewModel.filteredServerObjects(
                kindId: serverKind.id,
                from: schemaService.serverObjects(for: connectionId, kindId: serverKind.id)
            )
            return serverObjectNodes(objects, kind: serverKind, database: database, schema: { $0.schema })
        }
    }

    private func hierarchicalRootNodes() -> [DatabaseTreeNode] {
        var nodes: [DatabaseTreeNode] = []
        nodes += sessionSectionNodes()
        let browsable = DatabaseTreeVisibility.visibleSchemas(
            schemaService.schemas(for: connectionId),
            systemSchemas: systemSchemas,
            activeSchema: activeSchema,
            showsSystem: showSystemContainers,
            selected: sidebarState?.schemaFilter(for: browsingDatabase) ?? [],
            pinned: schemasWithPendingOperations(database: browsingDatabase)
        )
        nodes += browsable
            .filter { searchText.isEmpty || hierarchicalSchemaVerdict($0).isVisible }
            .map {
                node(id: DatabaseTreeNode.hierarchicalSchemaSectionId($0), kind: .hierarchicalSchemaSection(schema: $0))
            }
        return nodes
    }

    internal func hierarchicalSchemaVerdict(_ schema: String) -> DatabaseTreeFilter.SchemaSearchVerdict {
        DatabaseTreeFilter.hierarchicalSchemaSearchVerdict(
            schema: schema,
            database: browsingDatabase,
            searchText: searchText,
            loadedContent: DatabaseTreeFilter.hierarchicalLoadedContent(
                in: schemaService,
                connectionId: connectionId,
                schema: schema,
                searchText: searchText,
                database: browsingDatabase,
                filter: { self.loadedContentMemo.buckets(for: CatalogName(schema), source: $0) }
            ),
            listingMatches: schemaService.loadedScope(for: connectionId).flatMap { listingMatches(database: $0.database) },
            listingCoversSchema: !systemSchemas.contains(schema)
        )
    }

    /// A schema lists its objects in the same kind groups a tree container uses, so a schema that
    /// holds only procedures shows a Procedures group instead of reading as empty.
    private func hierarchicalSchemaNodes(schema: String) -> [DatabaseTreeNode] {
        let parentId = DatabaseTreeNode.hierarchicalSchemaSectionId(schema)
        let database = hierarchicalGroupDatabase
        switch hierarchicalContentSource(schema: schema) {
        case .pending:
            return [statusNode(parentId: parentId, status: .loading)]
        case .failed(let message):
            return [statusNode(parentId: parentId, status: .error(message))]
        case .loaded:
            return groupedObjectNodes(
                buckets: objectBuckets(database: database, schema: schema),
                sidePhases: hierarchicalSideLoadStates(schema: schema),
                database: database,
                schema: schema,
                parentId: parentId
            )
        case .listing:
            return groupedObjectNodes(
                buckets: objectBuckets(database: database, schema: schema),
                sidePhases: DatabaseTreeSidePhases(routines: .loaded, triggers: nil, types: nil),
                database: database,
                schema: schema,
                parentId: parentId
            )
        }
    }

    /// The tree's rule for a schema the search opened: the all-schema listing answers for it, so a
    /// search over a hundred schemas reads only those it matched by something other than a table.
    private func hierarchicalContentSource(schema: String) -> DatabaseTreeFilter.SchemaContentSource {
        let tables: MetadataLoadPhase
        switch schemaService.schemaState(for: connectionId, schema: schema) {
        case .idle: tables = .idle
        case .loading: tables = .loading
        case .loaded: tables = .loaded
        case .failed(let message): tables = .failed(message)
        }
        return DatabaseTreeFilter.schemaContentSource(
            searching: !searchText.isEmpty,
            tables: tables,
            isTablesCurrent: schemaService.isSchemaCurrent(for: connectionId, schema: schema),
            listingRows: hierarchicalListingRows(schema: schema)
        )
    }

    private func hierarchicalListingRows(schema: String) -> [TableInfo]? {
        guard let matches = hierarchicalListing(answering: schema) else { return nil }
        return matches.rowsBySchema[CatalogName(schema)] ?? []
    }

    internal func hierarchicalListingMatchesTable(in schema: String) -> Bool {
        hierarchicalListing(answering: schema)?.matched.contains(CatalogName(schema)) ?? false
    }

    private func hierarchicalListing(answering schema: String) -> DatabaseTreeFilter.SchemaListingMatches? {
        guard !searchText.isEmpty, !systemSchemas.contains(schema),
              let database = schemaService.loadedScope(for: connectionId)?.database,
              let matches = listingMatches(database: database), matches.answers(for: schema)
        else { return nil }
        return matches
    }

    /// An engine grouped by hierarchical schema browses no database, so its groups are keyed by
    /// the browsed one when there is one and by nothing otherwise.
    private var hierarchicalGroupDatabase: String {
        browsingDatabase ?? ""
    }

    private func hierarchicalSideLoadStates(schema: String) -> DatabaseTreeSidePhases {
        let declared = declaredObjectKinds
        return DatabaseTreeSidePhases(
            routines: schemaService.routinesLoadState(for: connectionId, schema: schema).erased,
            triggers: declared.contains(.trigger)
                ? schemaService.triggersLoadState(for: connectionId, schema: schema).erased
                : nil,
            types: declared.contains(.type)
                ? schemaService.userDefinedTypesLoadState(for: connectionId, schema: schema).erased
                : nil,
            serverObjects: Dictionary(uniqueKeysWithValues: containerServerKinds.map { kind in
                (kind.id, schemaService.serverObjectsLoadState(for: connectionId, schema: schema, kindId: kind.id).erased)
            })
        )
    }

    private func hierarchicalBucketSource(schema: String) -> DatabaseTreeBucketSource {
        var tables = schemaService.tables(for: connectionId, schema: schema)
        if case .listing(let rows) = hierarchicalContentSource(schema: schema) {
            tables = rows
        }
        // A schema the search opened without reading keeps side lists a change overtook out of it.
        let showsOvertaken = !hierarchicalSearchSkipsRead(schema)
            || schemaService.isSchemaCurrent(for: connectionId, schema: schema)
        func shown<Item>(_ items: [Item]) -> [Item] {
            showsOvertaken ? items : []
        }
        return DatabaseTreeFilter.hierarchicalBucketSource(
            schema: schema,
            tables: tables,
            routines: shown(schemaService.routines(for: connectionId, schema: schema)),
            triggers: shown(schemaService.triggers(for: connectionId, schema: schema)),
            userTypes: shown(schemaService.userDefinedTypes(for: connectionId, schema: schema)),
            serverObjects: Dictionary(uniqueKeysWithValues: containerServerKinds.map { kind in
                (kind.id, shown(schemaService.serverObjects(for: connectionId, schema: schema, kindId: kind.id)))
            }),
            searchText: searchText,
            database: browsingDatabase
        )
    }

    private func redisChildren(of parent: RedisKeyNode?) -> [DatabaseTreeNode] {
        guard let keyTree = sidebarState?.redisKeyTreeViewModel else { return [] }
        if let parent {
            guard case .namespace(_, _, let children, _) = parent else { return [] }
            return children.map { node(id: DatabaseTreeNode.redisNodeId($0), kind: .redisNode($0)) }
        }
        return RedisKeyTreeRows.rows(for: keyTree.state, searchText: searchText).map { row in
            switch row {
            case .status(let status):
                return statusNode(parentId: DatabaseTreeNode.redisKeysSectionId, status: status)
            case .node(let keyNode):
                return node(id: DatabaseTreeNode.redisNodeId(keyNode), kind: .redisNode(keyNode))
            }
        }
    }

    private func sessionSectionNodes() -> [DatabaseTreeNode] {
        var nodes: [DatabaseTreeNode] = []
        if !favoriteTableRefs().isEmpty {
            nodes.append(node(id: DatabaseTreeNode.favoritesSectionId, kind: .favoritesSection))
        }
        if !temporaryTableRefs().isEmpty {
            nodes.append(node(id: DatabaseTreeNode.temporarySectionId, kind: .temporarySection))
        }
        return nodes
    }

    // The row's own schema stays nil: opening it must not move the browse cursor into `pg_temp_N`. The table carries
    // the schema a query names it by.
    internal func temporaryTableRefs() -> [DatabaseTreeTableRef] {
        guard viewModel != nil else { return [] }
        let database = browsingDatabase
        let search = SidebarSearch(searchText)
        return temporaryTables.tables(connectionId: connectionId, database: database ?? "").compactMap { table in
            if !search.isEmpty {
                guard search.matchesObject(named: table.name, comment: table.comment, database: database, schema: table.schema) else {
                    return nil
                }
            }
            return DatabaseTreeTableRef(database: database, schema: nil, table: table)
        }
    }

    internal var showsOnlyRecentTables: Bool {
        sidebarState?.showsOnlyRecentTables ?? false
    }

    // The browsed scope only, in the order the list shows them: another schema's favorite opens from there.
    internal func favoriteTableRefs() -> [DatabaseTreeTableRef] {
        guard viewModel != nil, hasFavoriteTables else { return [] }
        let database = browsingDatabase
        let search = SidebarSearch(searchText)
        return schemaService.tables(for: connectionId).compactMap { table in
            let ref = DatabaseTreeTableRef(database: database, schema: table.schema, table: table)
            guard isFavorite(ref) else { return nil }
            if !search.isEmpty {
                guard search.matchesObject(named: table.name, comment: table.comment, database: database, schema: table.schema) else {
                    return nil
                }
            }
            return ref
        }
    }

    internal func recentTableRefs() -> [DatabaseTreeTableRef] {
        guard let sidebarState else { return [] }
        let database = browsingDatabase
        return DatabaseTreeFilter.filteredRecentEntries(
            sidebarState.recentEntries(inDatabase: database),
            searchText: searchText,
            database: database
        ).map { entry in
            DatabaseTreeTableRef(database: database, schema: entry.schema, table: entry.tableInfo)
        }
    }

    /// The flat list shows the browsed schema's objects only, so a search also names the other
    /// schemas it found objects in. Each is the tree's own schema row, which expands, loads and
    /// offers its menus exactly as it does in the tree.
    private func flatOtherSchemaMatches(database: String) -> [String] {
        guard !searchText.isEmpty, listsTablesPerSchema else { return [] }
        return DatabaseTreeFilter.otherSchemaMatches(
            database: database,
            browsedSchema: activeSchema,
            searchText: searchText,
            hiddenSchemas: showSystemContainers ? [] : systemSchemas,
            listingMatches: listingMatches(database: database),
            keptSchemas: keptSchemas(database: database),
            loadedContent: { schema, _ in self.loadedObjectBuckets(database: database, schema: schema) }
        )
    }

    /// What the schema filter keeps of a database, nil for no filter, with every schema holding a
    /// staged drop or truncate kept as well.
    internal func keptSchemas(database: String) -> Set<String>? {
        guard let kept = SidebarSchemaFilter().keptSchemas(connectionId: connectionId, database: database) else {
            return nil
        }
        return kept.union(schemasWithPendingOperations(database: database))
    }

    /// A staged drop or truncate runs on Save whether or not its schema is on screen, so the filter
    /// never hides the row it was staged from.
    internal func schemasWithPendingOperations(database: String?) -> Set<String> {
        let browsed = browsingDatabase
        return Set(pendingTableOperations.compactMap { ref -> String? in
            guard (ref.database ?? browsed) == database else { return nil }
            return ref.qualifyingSchema
        })
    }

    internal var listsTablesPerSchema: Bool {
        DatabaseTreeMetadataService.listsTablesPerSchema(PluginManager.shared.databaseGroupingStrategy(for: databaseType))
    }

    // A schema engine's database lists its schemas, then the kinds it declares for the whole database.
    private func databaseLevelNodes(database: String) -> [DatabaseTreeNode] {
        let schemas = schemaNodes(database: database)
        let groups = databaseScopedGroupNodes(database: database)
        guard !groups.isEmpty else { return schemas }
        if schemas.count == 1, case .status(.empty) = schemas[0].kind { return groups }
        return schemas + groups
    }

    private func databaseScopedGroupNodes(database: String) -> [DatabaseTreeNode] {
        let kinds = serverKinds(database: database, schema: nil)
        guard !kinds.isEmpty else { return [] }
        let phases = sideLoadStates(database: database, schema: nil)
        return DatabaseTreeObjectGroupResolver.groups(
            database: database,
            schema: nil,
            itemCounts: objectBuckets(database: database, schema: nil).itemCounts,
            keeping: phases.failedKinds(among: Set(kinds.map { SidebarObjectKind.server($0) })),
            declared: kinds
        )
        .filter { $0.kind.category == .server }
        .map { node(id: DatabaseTreeNode.containerObjectKindSectionId($0), kind: .containerObjectKindSection($0)) }
    }

    private func schemaNodes(database: String) -> [DatabaseTreeNode] {
        let parentId = DatabaseTreeNode.databaseId(database)
        switch service.schemaListState(connectionId: connectionId, database: database) {
        case .idle, .loading:
            return [statusNode(parentId: parentId, status: .loading)]
        case .failed(let message):
            return [statusNode(parentId: parentId, status: .error(message))]
        case .loaded(let schemas):
            let visible = DatabaseTreeFilter.visibleSchemas(
                schemas,
                systemSchemas: systemSchemas,
                activeSchema: database == browsingDatabase ? activeSchema : nil,
                showsSystem: showSystemContainers,
                searchText: searchText,
                database: database,
                selected: sidebarState?.schemaFilter(for: database) ?? [],
                pinned: schemasWithPendingOperations(database: database),
                contentMatches: { schemaSearchVerdict(database: database, schema: $0).isVisible }
            )
            if visible.isEmpty { return [statusNode(parentId: parentId, status: .empty)] }
            return visible.map {
                node(id: DatabaseTreeNode.schemaId(database: database, schema: $0), kind: .schema(database: database, schema: $0))
            }
        }
    }

    private func objectNodes(database: String, schema: String?) -> [DatabaseTreeNode] {
        let parentId = schema.map { DatabaseTreeNode.schemaId(database: database, schema: $0) }
            ?? DatabaseTreeNode.databaseId(database)
        switch contentSource(database: database, schema: schema) {
        case .pending:
            return [statusNode(parentId: parentId, status: .loading)]
        case .failed(let message):
            return [statusNode(parentId: parentId, status: .error(message))]
        case .loaded:
            return loadedObjectNodes(database: database, schema: schema, parentId: parentId)
        case .listing:
            return groupedObjectNodes(
                buckets: objectBuckets(database: database, schema: schema),
                sidePhases: DatabaseTreeSidePhases(routines: .loaded, triggers: nil, types: nil),
                database: database,
                schema: schema,
                parentId: parentId
            )
        }
    }

    private func contentSource(database: String, schema: String?) -> DatabaseTreeFilter.SchemaContentSource {
        DatabaseTreeFilter.schemaContentSource(
            searching: !searchText.isEmpty,
            tables: service.tablesLoadState(connectionId: connectionId, database: database, schema: schema).erased,
            isTablesCurrent: service.isTablesCurrent(connectionId: connectionId, database: database, schema: schema),
            listingRows: listingRows(database: database, schema: schema)
        )
    }

    /// A schema's rows in the database's all-schema listing, while a search is on and the listing can
    /// answer for it. Nil otherwise, so the schema shows what its own reads hold.
    private func listingRows(database: String, schema: String?) -> [TableInfo]? {
        guard !searchText.isEmpty, let schema, listsTablesPerSchema, rootShape != .hierarchicalSchema,
              !systemSchemas.contains(schema),
              let matches = listingMatches(database: database), matches.answers(for: schema)
        else { return nil }
        return matches.rowsBySchema[CatalogName(schema)] ?? []
    }

    /// The schema-grouped shape reads its objects from the connection's own schema service and the
    /// tree reads them per database, so the one shared bucket cache asks the source that shape owns.
    internal func objectBuckets(database: String, schema: String?) -> DatabaseTreeObjectBuckets {
        let key = DatabaseTreeContainerKey(database: database, schema: schema, searchText: searchText)
        if let cached = objectBucketsCache[key] { return cached }
        let source: DatabaseTreeBucketSource
        if rootShape == .hierarchicalSchema, let schema {
            source = hierarchicalBucketSource(schema: schema)
        } else {
            source = bucketSource(database: database, schema: schema)
        }
        let buckets = bucketMemo.buckets(for: DatabaseTreeContainerSlot(database: database, schema: schema), source: source)
        objectBucketsCache[key] = buckets
        return buckets
    }

    private func bucketSource(database: String, schema: String?) -> DatabaseTreeBucketSource {
        let tables: [TableInfo]
        // A schema drawn from the listing keeps whatever side lists it has read.
        if case .listing(let rows) = contentSource(database: database, schema: schema) {
            tables = rows
        } else {
            tables = service.tables(connectionId: connectionId, database: database, schema: schema)
        }
        // A schema the search opened is never read, so a side list a change overtook would stay
        // on screen with objects that no longer exist; it shows what is current only.
        let showsOvertaken = searchText.isEmpty || schema.map { isOpenedByUser(database: database, schema: $0) } ?? true
        func shown<Item>(_ items: [Item], isCurrent: Bool) -> [Item] {
            showsOvertaken || isCurrent ? items : []
        }
        let serverObjects = Dictionary(uniqueKeysWithValues: serverKinds(database: database, schema: schema).map { kind in
            (kind.id, shown(
                service.serverObjects(connectionId: connectionId, database: database, schema: schema, kindId: kind.id),
                isCurrent: service.isServerObjectsCurrent(
                    connectionId: connectionId, database: database, schema: schema, kindId: kind.id
                )
            ))
        })
        return DatabaseTreeBucketSource(
            tables: tables,
            routines: shown(
                service.routines(connectionId: connectionId, database: database, schema: schema),
                isCurrent: service.isRoutinesCurrent(connectionId: connectionId, database: database, schema: schema)
            ),
            triggers: shown(
                service.triggers(connectionId: connectionId, database: database, schema: schema),
                isCurrent: service.isTriggersCurrent(connectionId: connectionId, database: database, schema: schema)
            ),
            userTypes: shown(
                service.userDefinedTypes(connectionId: connectionId, database: database, schema: schema),
                isCurrent: service.isTypesCurrent(connectionId: connectionId, database: database, schema: schema)
            ),
            serverObjects: serverObjects,
            searchText: searchText,
            database: database
        )
    }

    internal func matchCount(in group: DatabaseTreeObjectGroup) -> Int {
        let buckets = objectBuckets(database: group.database, schema: group.schema)
        guard group.kind.category == .table else { return buckets.itemCounts[group.kind] ?? 0 }
        return containerPlan(database: group.database, schema: group.schema, buckets: buckets).looseCount(of: group.kind)
    }

    /// Nil until the tree has loaded this schema's tables, so a search can tell a schema that holds
    /// no match from one nobody has listed yet.
    private func loadedObjectBuckets(database: String, schema: String?) -> DatabaseTreeObjectBuckets? {
        guard case .loaded = service.tablesLoadState(connectionId: connectionId, database: database, schema: schema) else {
            return nil
        }
        return objectBuckets(database: database, schema: schema)
    }

    // Declared kinds only: an idle fetch the engine never runs would hold every empty container on a spinner.
    private func sideLoadStates(database: String, schema: String?) -> DatabaseTreeSidePhases {
        let declared = declaredObjectKinds
        return DatabaseTreeSidePhases(
            routines: service.routinesLoadState(connectionId: connectionId, database: database, schema: schema).erased,
            triggers: declared.contains(.trigger)
                ? service.triggersLoadState(connectionId: connectionId, database: database, schema: schema).erased
                : nil,
            types: declared.contains(.type)
                ? service.typesLoadState(connectionId: connectionId, database: database, schema: schema).erased
                : nil,
            serverObjects: Dictionary(uniqueKeysWithValues: serverKinds(database: database, schema: schema).map { kind in
                (kind.id, service.serverObjectsLoadState(
                    connectionId: connectionId, database: database, schema: schema, kindId: kind.id
                ).erased)
            })
        )
    }

    private func sidePhases(for group: DatabaseTreeObjectGroup) -> DatabaseTreeSidePhases {
        if rootShape == .hierarchicalSchema, let schema = group.schema {
            return hierarchicalSideLoadStates(schema: schema)
        }
        return sideLoadStates(database: group.database, schema: group.schema)
    }

    private func loadedObjectNodes(database: String, schema: String?, parentId: String) -> [DatabaseTreeNode] {
        groupedObjectNodes(
            buckets: objectBuckets(database: database, schema: schema),
            sidePhases: sideLoadStates(database: database, schema: schema),
            database: database,
            schema: schema,
            parentId: parentId
        )
    }

    private func groupedObjectNodes(
        buckets: DatabaseTreeObjectBuckets,
        sidePhases: DatabaseTreeSidePhases,
        database: String,
        schema: String?,
        parentId: String
    ) -> [DatabaseTreeNode] {
        let plan = containerPlan(database: database, schema: schema, buckets: buckets)
        let folders = containerFolderNodes(plan, database: database, schema: schema)
        let groups = DatabaseTreeObjectGroupResolver.groups(
            database: database,
            schema: schema,
            itemCounts: looseItemCounts(buckets.itemCounts, plan: plan),
            keeping: plan.filedKinds.union(sidePhases.failedKinds(among: declaredObjectKinds)),
            declared: serverKinds(database: database, schema: schema)
        )
        guard !groups.isEmpty || !folders.isEmpty else {
            return [statusNode(parentId: parentId, status: .emptyContainer(sideStates: sidePhases.all))]
        }
        return folders + groups.map { group in
            node(
                id: DatabaseTreeNode.containerObjectKindSectionId(group),
                kind: .containerObjectKindSection(group)
            )
        }
    }

    private func containerObjectNodes(for group: DatabaseTreeObjectGroup) -> [DatabaseTreeNode] {
        let buckets = objectBuckets(database: group.database, schema: group.schema)
        let emptyId = DatabaseTreeNode.containerObjectKindSectionId(group)
        // An empty database name would switch the session to a database called "" the moment the row opened.
        let database: String? = group.database.isEmpty ? nil : group.database
        let placeholder = sidePhases(for: group).placeholder(for: group.kind).map {
            [statusNode(parentId: emptyId, status: $0)]
        } ?? []
        switch group.kind.category {
        case .table:
            let plan = containerPlan(database: group.database, schema: group.schema, buckets: buckets)
            let tables = plan.looseObjects(of: group.kind)
            guard !tables.isEmpty else { return placeholder }
            return tableNodes(parentId: emptyId, tables: tables, database: database, schema: .fixed(group.schema))
        case .routine:
            let routines = buckets.routines[group.kind] ?? []
            guard !routines.isEmpty else { return placeholder }
            return routineNodes(routines, database: database, schema: { _ in group.schema })
        case .trigger:
            guard !buckets.triggers.isEmpty else { return placeholder }
            return buckets.triggers.map { trigger in
                let ref = DatabaseTreeTriggerRef(database: database, schema: group.schema, trigger: trigger)
                return node(id: DatabaseTreeNode.triggerId(ref), kind: .trigger(ref))
            }
        case .type:
            guard !buckets.userTypes.isEmpty else { return placeholder }
            return buckets.userTypes.map { type in
                let ref = DatabaseTreeUserTypeRef(database: database, schema: group.schema, type: type)
                return node(id: DatabaseTreeNode.userTypeId(ref), kind: .userType(ref))
            }
        case .server:
            guard let serverKind = group.kind.serverKind else { return placeholder }
            let objects = buckets.serverObjects[serverKind.id] ?? []
            guard !objects.isEmpty else { return placeholder }
            // A `.database` kind's object keeps its own schema, which is not the group's.
            let fixedSchema = group.schema
            return serverObjectNodes(objects, kind: serverKind, database: database, schema: { fixedSchema ?? $0.schema })
        }
    }

    private func serverObjectNodes(
        _ objects: [ServerObjectInfo],
        kind: SidebarServerObjectKind,
        database: String?,
        schema: (ServerObjectInfo) -> String?
    ) -> [DatabaseTreeNode] {
        objects.map { object in
            let ref = DatabaseTreeServerObjectRef(database: database, schema: schema(object), kind: kind, object: object)
            return node(id: DatabaseTreeNode.serverObjectId(ref), kind: .serverObject(ref))
        }
    }

    // Kinds are written again on a reused row, since another parent may have drawn the same id since.
    private func tableNodes(
        parentId: String,
        tables: [TableInfo],
        database: String?,
        schema: DatabaseTreeTableRows.Schema
    ) -> [DatabaseTreeNode] {
        func ref(_ table: TableInfo) -> DatabaseTreeTableRef {
            switch schema {
            case .own: DatabaseTreeTableRef(database: database, schema: table.schema, table: table)
            case .fixed(let fixed): DatabaseTreeTableRef(database: database, schema: fixed, table: table)
            }
        }
        func reused(_ node: DatabaseTreeNode, for table: TableInfo) -> DatabaseTreeNode {
            node.kind = .table(ref(table))
            node.lastBuiltPass = rebuildPass
            return node
        }
        let rows = SameRows(rows: tables)
        let built = tableRowMemo[CatalogName(parentId)].flatMap {
            CatalogName.same($0.database, database) && $0.schema == schema ? $0 : nil
        }
        if let built, built.tables == rows {
            for (node, table) in zip(built.nodes, tables) {
                _ = reused(node, for: table)
            }
            return built.nodes
        }
        let kept = built?.keptEnds(in: tables) ?? DatabaseTreeTableRows.KeptEnds(head: 0, tail: 0)
        let nodes = tables.indices.map { index -> DatabaseTreeNode in
            if let built, index < kept.head {
                return reused(built.nodes[index], for: tables[index])
            }
            if let built, index >= tables.count - kept.tail {
                return reused(built.nodes[index - tables.count + built.nodes.count], for: tables[index])
            }
            let tableRef = ref(tables[index])
            return node(id: DatabaseTreeNode.tableId(tableRef), kind: .table(tableRef))
        }
        tableRowMemo[CatalogName(parentId)] = DatabaseTreeTableRows(tables: rows, database: database, schema: schema, nodes: nodes)
        return nodes
    }

    /// The labels are decided over the whole section at once, because "is this name ambiguous"
    /// is a question about the section and not about the routine.
    private func routineNodes(
        _ routines: [RoutineInfo],
        database: String?,
        schema: (RoutineInfo) -> String?
    ) -> [DatabaseTreeNode] {
        let labels = RoutineDisplayLabel.labels(for: routines)
        return routines.map { routine in
            let ref = DatabaseTreeRoutineRef(database: database, schema: schema(routine), routine: routine)
            routineDisplayLabels[ref.id] = labels[routine.id] ?? routine.name
            return node(id: DatabaseTreeNode.routineId(ref), kind: .routine(ref))
        }
    }

    private func statusNode(parentId: String, status: DatabaseTreeNode.Status) -> DatabaseTreeNode {
        node(id: DatabaseTreeNode.statusId(parentId: parentId, status: status), kind: .status(status))
    }

    // MARK: - Search

    /// A database is kept when its name answers a plain search, when a schema of it is kept, or when
    /// objects it holds outside any schema match. Only schemas the tree would show are asked, so a
    /// hidden system schema cannot keep a database on screen that shows nothing matching.
    internal func databaseMatchesSearch(_ metadata: DatabaseMetadata) -> Bool {
        let search = SidebarSearch(searchText)
        if search.qualified == nil, DatabaseTreeFilter.matches(searchText, metadata.name) { return true }
        if case .loaded(let schemas) = service.schemaListState(connectionId: connectionId, database: metadata.name) {
            let browsable = DatabaseTreeVisibility.visibleSchemas(
                schemas,
                systemSchemas: systemSchemas,
                activeSchema: metadata.name == browsingDatabase ? activeSchema : nil,
                showsSystem: showSystemContainers,
                selected: sidebarState?.schemaFilter(for: metadata.name) ?? [],
                pinned: schemasWithPendingOperations(database: metadata.name)
            )
            if browsable.contains(where: { schemaSearchVerdict(database: metadata.name, schema: $0).isVisible }) {
                return true
            }
        }
        return databaseContentMatchesSearch(database: metadata.name)
    }

    internal func schemaSearchVerdict(database: String, schema: String) -> DatabaseTreeFilter.SchemaSearchVerdict {
        DatabaseTreeFilter.schemaSearchVerdict(
            schema: schema,
            database: database,
            searchText: searchText,
            loadedContent: loadedObjectBuckets(database: database, schema: schema),
            listingMatches: listingMatches(database: database),
            listingCoversSchema: listsTablesPerSchema && !systemSchemas.contains(schema)
        )
    }

    // Every schema of a database is judged against one scan, shared with the sidebar's body through the view model.
    private func listingMatches(database: String) -> DatabaseTreeFilter.SchemaListingMatches? {
        let key = DatabaseTreeContainerKey(database: database, schema: nil, searchText: searchText)
        if let cached = listingMatchesCache[key] { return cached }
        let matches: DatabaseTreeFilter.SchemaListingMatches
        if let viewModel {
            guard let shared = viewModel.schemaListingMatches(database: database, searchText: searchText) else { return nil }
            matches = shared
        } else {
            guard let listing = service.allSchemaTablesLoadState(connectionId: connectionId, database: database).value else {
                return nil
            }
            matches = DatabaseTreeFilter.SchemaListingMatches(
                listing: listing,
                database: database,
                searchText: searchText,
                covered: DatabaseTreeFilter.coveredSchemas(
                    service.allSchemaTablesSelection(connectionId: connectionId, database: database)
                )
            )
        }
        listingMatchesCache[key] = matches
        return matches
    }

    /// The objects a database holds outside any schema, which is every object on an engine with no
    /// schema level. `shop.` asks for all of them, and a schema engine has none to give.
    private func databaseContentMatchesSearch(database: String) -> Bool {
        let search = SidebarSearch(searchText)
        if search.qualified != nil, search.nameQuery.isEmpty {
            return !supportsSchemaLevel && search.admits(database: database, schema: nil)
        }
        return !objectBuckets(database: database, schema: nil).isEmpty
    }
}
