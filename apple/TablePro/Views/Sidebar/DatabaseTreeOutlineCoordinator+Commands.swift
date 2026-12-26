//
//  DatabaseTreeOutlineCoordinator+Commands.swift
//  TablePro
//

import AppKit
import TableProPluginKit

extension DatabaseTreeOutlineCoordinator {
    internal func perform(_ command: SidebarMenuCommand) {
        switch command {
        case .createTable:
            mainCoordinator?.createNewTable()
        case .createView:
            mainCoordinator?.createView()
        case .createSequence:
            mainCoordinator?.createSequence()
        case .createDatabase:
            mainCoordinator?.createDatabase()
        case .createSchema(let database):
            mainCoordinator?.createSchema(database: database)
        case .editSchema(let container):
            mainCoordinator?.editSchema(container)
        case .filterDatabases:
            mainCoordinator?.splitViewController?.presentDatabaseFilter()
        case .showAllDatabases:
            mainCoordinator?.splitViewController?.clearDatabaseFilter()
        case .filterSchemas:
            mainCoordinator?.splitViewController?.presentSchemaFilter()
        case .showAllSchemas:
            mainCoordinator?.splitViewController?.clearSchemaFilter()
        case .openInNewTab(let ref):
            activateThen(ref) { [weak self] in
                self?.mainCoordinator?.openTableTab(ref.table, schema: ref.schema, forceNewTab: true)
            }
        case .editViewDefinition(let ref):
            activateThen(ref) { [weak self] in
                self?.mainCoordinator?.editViewDefinition(ref)
            }
        case .copyDDL, .refreshMaterializedView, .editComment, .setSequenceNextValue, .editSequence:
            performObjectTool(command)
        case .showStructure(let ref):
            mainCoordinator?.showStructure(of: ref)
        case .showERDiagram:
            mainCoordinator?.showERDiagram()
        case .copyTableNames(let names):
            ClipboardService.shared.writeText(names.joined(separator: ","))
        case .exportTables(let targets, let ref):
            // Read before activating, which can move the browsed schema a row without one belongs to.
            let isBrowsed = CatalogName.same(ref.database ?? "", mainCoordinator?.browseDatabaseName)
            let preselection = isBrowsed ? mainCoordinator?.exportPreselection(of: targets) : nil
            activateThen(ref) { [weak self] in
                guard let coordinator = self?.mainCoordinator else { return }
                coordinator.openExportDialog(preselection: preselection ?? coordinator.exportPreselection(of: targets))
            }
        case .transferTables(let names, let ref):
            activateThen(ref) { [weak self] in
                self?.mainCoordinator?.openCopyObjects(
                    mode: .copyTo,
                    database: ref.database,
                    schema: ref.qualifyingSchema,
                    preselection: .objects(names.sorted().map {
                        ObjectCopySelection(kind: .table, name: $0.text, schema: ref.qualifyingSchema)
                    })
                )
            }
        case .importTables(let formatId, let ref):
            activateThen(ref) { [weak self] in
                self?.mainCoordinator?.openImportDialog(formatId: formatId)
            }
        case .generateRows(let ref):
            mainCoordinator?.openGenerateRows(ref)
        case .maintenance(let operation, let tableName, let ref):
            activateThen(ref) { [weak self] in
                self?.mainCoordinator?.showMaintenanceSheet(
                    operation: operation,
                    tableName: tableName,
                    database: ref.database,
                    schema: ref.qualifyingSchema,
                    isTemporary: ref.table.isTemporary
                )
            }
        case .truncateTables(let targets, let ref):
            activateThen(ref) { [weak self] in
                guard let self, let windowState = self.windowState else { return }
                self.viewModel?.batchToggleTruncate(refs: targets, from: windowState)
            }
        case .dropTables(let targets, let ref):
            activateThen(ref) { [weak self] in
                guard let self, let windowState = self.windowState else { return }
                self.viewModel?.batchToggleDelete(refs: targets, from: windowState)
            }
        case .beginRenameTable(let ref, let row):
            activateThen(ref) { [weak self] in
                self?.beginRename(.table(ref), row: row)
            }
        case .renameContainer(let ref):
            beginRename(.container(ref))
        case .toggleFavorite(let ref):
            toggleFavorite(ref)
        case .tableFolder(let folderCommand):
            perform(folderCommand)
        case .removeRecent(let ref):
            sidebarState?.removeRecentTable(database: ref.database, schema: ref.schema, name: ref.table.name)
        case .clearRecents:
            sidebarState?.clearRecentTables(inDatabase: mainCoordinator?.browseDatabaseName)
        case .useAsActive(let container):
            useAsActive(container)
        case .setFavoriteDatabases(let databases, let environment):
            setFavoriteDatabases(databases, environment: environment)
        case .removeFavoriteDatabases(let databases):
            removeFavoriteDatabases(databases)
        case .refreshContainers(let targets):
            refreshContainers(targets)
        case .copyContainerNames(let targets):
            ClipboardService.shared.writeText(targets.map(\.name).joined(separator: ","))
        case .exportContainers(let targets):
            mainCoordinator?.openExportDialog(containers: targets)
        case .backUpContainers(let databases):
            mainCoordinator?.activeSheet = .backupDatabase(databases: Set(databases))
        case .dropContainers(let targets):
            mainCoordinator?.requestContainerDrop(targets)
        case .copyObjectsTo, .copyContainerTo, .duplicateDatabase, .searchContainer:
            performSheetCommand(command)
        case .showAllTablesMetadata:
            mainCoordinator?.showAllTablesMetadata()
        case .refreshObjectKind(let kind):
            refreshObjectKind(kind)
        case .refreshContainerObjectKind(let group):
            refreshContainerObjectKind(group)
        case .refreshHierarchicalSchema(let schema):
            reloadHierarchicalSchemaObjects(schema)
        case .copyText(let text):
            ClipboardService.shared.writeText(text)
        case .showObjectSource(let ref):
            mainCoordinator?.showObjectSource(ref)
        case .runRoutine(let ref):
            mainCoordinator?.showRunRoutineSheet(ref.routine, database: ref.database, schema: ref.schema)
        case .debugRoutine(let ref):
            debugRoutine(ref)
        case .dropUserType, .renameUserType, .newUserType:
            performUserTypeCommand(command)
        case .refreshRedisKeys:
            sidebarState?.redisKeyTreeViewModel?.reload()
        case .copyRedisNamespacePrefix(let prefix):
            ClipboardService.shared.writeText(prefix)
        case .copyRedisKey(let key):
            ClipboardService.shared.writeText(key)
        case .openRedisKey(let key, let keyType):
            mainCoordinator?.openRedisKey(key, keyType: keyType)
        case .toggleObjectIcons, .toggleObjectComments, .toggleSystemContainers, .togglePartitions,
             .toggleRowCounts, .toggleShowAllContainers, .setRowSize:
            _ = SidebarViewOptionsMenu.apply(command, sidebarState: sidebarState, databaseType: databaseType)
        }
    }

    private func performObjectTool(_ command: SidebarMenuCommand) {
        switch command {
        case .copyDDL(let ref):
            mainCoordinator?.copyDDL(of: ref)
        case .refreshMaterializedView(let ref):
            mainCoordinator?.refreshMaterializedView(ref)
        case .editComment(let ref):
            mainCoordinator?.editComment(of: ref)
        case .setSequenceNextValue(let ref):
            mainCoordinator?.setSequenceNextValue(of: ref)
        case .editSequence(let ref):
            mainCoordinator?.editSequence(ref)
        default:
            break
        }
    }

    private func performSheetCommand(_ command: SidebarMenuCommand) {
        switch command {
        case .copyObjectsTo(let objects, let ref):
            mainCoordinator?.openCopyObjects(
                mode: .copyTo,
                database: ref?.database,
                schema: ref?.qualifyingSchema,
                preselection: .objects(objects)
            )
        case .copyContainerTo(let container):
            mainCoordinator?.openCopyObjects(
                mode: .copyTo,
                database: container.database,
                schema: container.kind == .schema ? container.schema : nil,
                preselection: .wholeScope
            )
        case .duplicateDatabase(let container):
            mainCoordinator?.openCopyObjects(
                mode: .duplicateDatabase,
                database: container.database,
                schema: nil,
                preselection: .wholeScope
            )
        case .searchContainer(let container):
            mainCoordinator?.openDatabaseSearch(
                database: container.database,
                schema: container.kind == .schema ? container.schema : nil
            )
        default:
            break
        }
    }

    private func setFavoriteDatabases(_ databases: [String], environment: FavoriteDatabaseEnvironment) {
        for database in databases {
            favoriteDatabasesStorage.setFavorite(database: database, environment: environment, connectionId: connectionId)
        }
    }

    private func removeFavoriteDatabases(_ databases: [String]) {
        for database in databases {
            favoriteDatabasesStorage.removeFavorite(database: database, connectionId: connectionId)
        }
    }

    internal func activateThen(_ ref: DatabaseTreeTableRef, _ body: @escaping @MainActor () -> Void) {
        Task { @MainActor in
            guard await activate(ref) else { return }
            body()
        }
    }

    // The run dials its own connections on the row's database, so the browse cursor never has to move, and a switch that
    // fails or is cancelled cannot leave the run on another database.
    private func debugRoutine(_ ref: DatabaseTreeRoutineRef) {
        mainCoordinator?.debugRoutine(ref.routine, database: ref.database, schema: ref.schema)
    }

    private func performUserTypeCommand(_ command: SidebarMenuCommand) {
        switch command {
        case .dropUserType(let ref):
            mainCoordinator?.dropUserType(ref)
        case .renameUserType(let ref):
            beginRename(.userType(ref))
        case .newUserType(let database, let schema):
            mainCoordinator?.newUserType(database: database, schema: schema)
        default:
            break
        }
    }

    private func useAsActive(_ container: DatabaseContainerRef) {
        switch container.kind {
        case .database:
            guard let database = container.database else { return }
            setActiveDatabase(database)
        case .schema:
            guard let schema = container.schema else { return }
            setActiveSchema(database: container.database, schema: schema)
        }
    }
}
