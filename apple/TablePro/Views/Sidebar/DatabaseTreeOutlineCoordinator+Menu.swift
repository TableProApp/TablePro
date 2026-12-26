//
//  DatabaseTreeOutlineCoordinator+Menu.swift
//  TablePro
//

import AppKit
import TableProPluginKit

extension DatabaseTreeOutlineCoordinator: NSMenuDelegate {
    internal func menuNeedsUpdate(_ menu: NSMenu) {
        SidebarMenuBuilder.fill(
            menu,
            with: DatabaseTreeMenuSpec.sections(for: menuContext(for: clickedNode())),
            target: self,
            action: #selector(performMenuCommand(_:))
        )
    }

    internal func fillActionsMenu(_ menu: NSMenu) {
        SidebarMenuBuilder.fill(
            menu,
            with: DatabaseTreeMenuSpec.actionSections(for: menuContext(for: selectedNodes().first), headers: shownObjectKinds),
            target: self,
            action: #selector(performMenuCommand(_:)),
            showsShortcuts: false
        )
    }

    private var shownObjectKinds: [SidebarObjectKind] {
        guard let outlineView else { return [] }
        return (0..<outlineView.numberOfChildren(ofItem: nil)).compactMap { index in
            guard let node = outlineView.child(index, ofItem: nil) as? DatabaseTreeNode,
                  case .objectKindSection(let kind) = node.kind else { return nil }
            return kind
        }
    }

    private func clickedNode() -> DatabaseTreeNode? {
        guard let outlineView, outlineView.clickedRow >= 0 else { return nil }
        return outlineView.item(atRow: outlineView.clickedRow) as? DatabaseTreeNode
    }

    // The keyboard asks with the row it acts on, the menu with the row it was opened on.
    internal func menuContext(for clicked: DatabaseTreeNode?) -> DatabaseTreeMenuContext {
        let clickedRef = clicked.flatMap(DatabaseTreeSelection.tableRef)
        let settings = AppSettingsManager.shared.general
        let selected = Set(selectedRefs())
        let creation = SidebarCreationFacts.resolve(
            connectionId: connectionId,
            databaseType: databaseType,
            offersBrowsedFolders: offersBrowsedFolders,
            activeDatabase: activeDatabase
        )
        return DatabaseTreeMenuContext(
            clicked: clicked?.kind,
            selectedTables: selected,
            selectedContainers: selectedContainerRefs(),
            activeDatabase: activeDatabase,
            activeSchema: activeSchema,
            canReachOtherDatabases: databaseType.supportsConnectionPooling,
            systemSchemas: systemSchemas,
            isReadOnly: mainCoordinator?.safeModeLevel.blocksAllWrites ?? false,
            supportsImport: PluginManager.shared.supportsImport(for: databaseType),
            importFormats: PluginManager.shared.importFormatOptions(for: databaseType),
            maintenanceOperations: mainCoordinator?.maintenanceOperations() ?? [],
            dropEligibility: ContainerDropEligibility.Context(
                activeDatabase: activeDatabase,
                activeSchema: activeSchema,
                supportsDropDatabase: PluginManager.shared.supportsDropDatabase(for: databaseType),
                supportsDropSchema: PluginManager.shared.supportsDropSchema(for: databaseType),
                isReadOnly: mainCoordinator?.safeModeLevel.blocksAllWrites ?? false
            ),
            renameEligibility: ObjectRenameEligibility.Context(
                activeDatabase: activeDatabase,
                activeSchema: activeSchema,
                supportsRenameTable: PluginManager.shared.supportsRenameTable(for: databaseType),
                supportsRenameView: PluginManager.shared.supportsRenameView(for: databaseType),
                supportsRenameDatabase: PluginManager.shared.supportsRenameDatabase(for: databaseType),
                supportsRenameSchema: PluginManager.shared.supportsRenameSchema(for: databaseType),
                isReadOnly: mainCoordinator?.safeModeLevel.blocksAllWrites ?? false
            ),
            schemaEditEligibility: SchemaEditEligibility.Context(
                supportsCreateSchema: PluginManager.shared.supportsCreateSchema(for: databaseType),
                supportsSchemaOwner: PluginManager.shared.supportsSchemaOwner(for: databaseType),
                supportsSchemaPrivileges: PluginManager.shared.supportsSchemaPrivileges(for: databaseType),
                supportsRenameSchema: PluginManager.shared.supportsRenameSchema(for: databaseType),
                isReadOnly: mainCoordinator?.safeModeLevel.blocksAllWrites ?? false
            ),
            tableOperationEligibility: tableOperationEligibility(
                candidates: selected.union(clickedRef.map { [$0] } ?? [])
            ),
            containerEntityName: PluginManager.shared.containerEntityName(for: databaseType),
            containerEntityNamePlural: PluginManager.shared.containerEntityNamePlural(for: databaseType),
            schemaEntityName: PluginManager.shared.schemaEntityName(for: databaseType),
            schemaEntityNamePlural: PluginManager.shared.schemaEntityNamePlural(for: databaseType),
            supportsCascadeDrop: PluginManager.shared.supportsCascadeDrop(for: databaseType),
            objectKindTitles: objectKindTitles(),
            isFavorite: clickedRef.map { isFavorite($0) } ?? false,
            favoriteDatabaseEnvironments: favoriteDatabaseEnvironments(),
            showObjectComments: settings.showObjectComments,
            showSystemContainers: settings.showSystemContainers,
            showPartitions: settings.showPartitions,
            showRowCounts: settings.showRowCounts,
            containerOption: sidebarState.flatMap {
                SidebarViewOptionsMenu.ContainerOption.resolve(databaseType: databaseType, sidebarState: $0)
            },
            canFilterDatabases: PluginManager.shared.supportsDatabaseTree(for: databaseType)
                && sidebarState?.sidebarLayout == .tree,
            hasDatabaseFilter: DatabaseTreeVisibility.isFiltering(
                selected: sidebarState?.databaseFilterSelected ?? [],
                databases: service.databases(for: connectionId),
                showsSystem: showSystemContainers
            ),
            canFilterSchemas: listsTablesPerSchema,
            hasSchemaFilter: SidebarSchemaFilter().keptSchemas(connectionId: connectionId, database: browsingDatabase ?? "") != nil,
            canCopyObjects: ObjectCopyEligibility.supportsCopying(
                editorLanguage: PluginManager.shared.editorLanguage(for: databaseType)
            ),
            canDuplicateDatabase: ObjectCopyEligibility.mayOfferDuplicateDatabase(
                editorLanguage: PluginManager.shared.editorLanguage(for: databaseType),
                supportsDatabaseSwitching: PluginManager.shared.supportsDatabaseSwitching(for: databaseType),
                isReadOnly: mainCoordinator?.safeModeLevel.blocksAllWrites ?? false
            ),
            canSearchData: DatabaseSearchEligibility.supportsSearch(databaseType),
            canGenerateRows: RowGenerationEligibility.supportsGeneration(databaseType),
            canBackUp: backupIsAvailable(),
            canCreateTable: creation.canCreateTable,
            canCreateView: creation.canCreateView,
            canCreateSequence: creation.canCreateSequence,
            canCreateDatabase: creation.supportsCreateDatabase,
            objectToolSupport: .of(DatabaseManager.shared.driver(for: connectionId)),
            tableFolderOptions: tableFolderMenuOptions(clicked: clicked, selected: selectedRefs()),
            offersBrowsedFolders: creation.offersBrowsedFolders,
            canShowAllTables: mainCoordinator?.allTablesListing() != nil,
            listsAttachedSchemas: listsAttachedSchemas,
            canRunRoutine: canRun(clicked?.kind),
            canDebugRoutine: DatabaseTreeMenuContext.canDebugRoutine(clicked?.kind, modules: .shared) {
                mainCoordinator?.routineDebugTarget(for: $0)
            }
        )
    }

    private func canRun(_ clicked: DatabaseTreeNode.Kind?) -> Bool {
        guard case .routine(let ref) = clicked else { return false }
        return mainCoordinator?.canRunRoutine(ref.routine) ?? false
    }

    private func tableFolderMenuOptions(
        clicked: DatabaseTreeNode?,
        selected: [DatabaseTreeTableRef]
    ) -> TableFolderMenuOptions? {
        guard case .table(let ref) = clicked?.kind, let scope = folderScope(of: ref) else { return nil }
        let targets = SidebarMenuTarget.resolve(clicked: ref, selection: selected)
            .filter { folderScope(of: $0) == scope }
        let layout = tableFolderStorage.layout(in: scope)
        let placements = Set(targets.map { layout.placements[$0.table.name] })
        return TableFolderMenuOptions(
            targets: targets,
            folders: layout.folders,
            folderHoldingEveryTarget: placements.count == 1 ? placements.first ?? nil : nil,
            hasFiledTargets: placements.contains { $0 != nil }
        )
    }

    private func backupIsAvailable() -> Bool {
        guard let connection = DatabaseManager.shared.session(for: connectionId)?.connection else {
            return false
        }
        return NativeDumpRegistry.supports(
            connection,
            localFilePath: NativeDumpService.localFilePath(for: connection)
        )
    }

    private func tableOperationEligibility(candidates: Set<DatabaseTreeTableRef>)
        -> TableOperationEligibility.Context {
        guard let driver = DatabaseManager.shared.driver(for: connectionId) else { return .unavailable }
        return driver.tableOperationEligibility(
            for: candidates,
            isReadOnly: mainCoordinator?.safeModeLevel.blocksAllWrites ?? false
        )
    }

    private func objectKindTitles() -> [SidebarObjectKind: String] {
        let tableEntityName = PluginManager.shared.tableEntityName(for: databaseType)
        var titles: [SidebarObjectKind: String] = [:]
        for kind in SidebarObjectKind.ordered(declared: declaredServerKinds) {
            titles[kind] = kind.title(tableEntityName: tableEntityName)
        }
        return titles
    }

    @objc
    internal func performMenuCommand(_ sender: NSMenuItem) {
        guard let box = sender.representedObject as? SidebarMenuCommandBox<SidebarMenuCommand> else { return }
        perform(box.command)
    }
}
