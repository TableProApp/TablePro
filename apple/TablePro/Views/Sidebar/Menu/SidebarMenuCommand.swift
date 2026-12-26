//
//  SidebarMenuCommand.swift
//  TablePro
//

import Foundation
import TableProPluginKit

internal enum SidebarMenuCommand: Equatable {
    case createTable
    case createView
    case createSequence
    case createDatabase
    case filterDatabases
    case showAllDatabases
    case filterSchemas
    case showAllSchemas
    case openInNewTab(DatabaseTreeTableRef)
    case editViewDefinition(DatabaseTreeTableRef)
    case copyDDL(DatabaseTreeTableRef)
    case refreshMaterializedView(DatabaseTreeTableRef)
    case editComment(DatabaseTreeTableRef)
    case setSequenceNextValue(DatabaseTreeTableRef)
    case editSequence(DatabaseTreeTableRef)
    case showStructure(DatabaseTreeTableRef)
    case showERDiagram
    case copyTableNames([String])
    case exportTables(targets: Set<DatabaseTreeTableRef>, ref: DatabaseTreeTableRef)
    case transferTables(names: Set<CatalogName>, ref: DatabaseTreeTableRef)
    case importTables(formatId: String, ref: DatabaseTreeTableRef)
    case generateRows(DatabaseTreeTableRef)
    case maintenance(operation: PluginMaintenanceOperation, tableName: String, ref: DatabaseTreeTableRef)
    case truncateTables(targets: [DatabaseTreeTableRef], ref: DatabaseTreeTableRef)
    case dropTables(targets: [DatabaseTreeTableRef], ref: DatabaseTreeTableRef)
    case beginRenameTable(ref: DatabaseTreeTableRef, row: DatabaseTreeTableRowSource)
    case renameContainer(DatabaseContainerRef)
    case createSchema(database: String?)
    case editSchema(DatabaseContainerRef)
    case toggleFavorite(DatabaseTreeTableRef)
    case tableFolder(TableFolderCommand)
    case removeRecent(DatabaseTreeTableRef)
    case clearRecents
    case useAsActive(DatabaseContainerRef)
    case setFavoriteDatabases(databases: [String], environment: FavoriteDatabaseEnvironment)
    case removeFavoriteDatabases([String])
    case refreshContainers([DatabaseContainerRef])
    case copyContainerNames([DatabaseContainerRef])
    case exportContainers([DatabaseContainerRef])
    case backUpContainers([String])
    case dropContainers([DatabaseContainerRef])
    case copyObjectsTo(objects: [ObjectCopySelection], ref: DatabaseTreeTableRef?)
    case copyContainerTo(DatabaseContainerRef)
    case duplicateDatabase(DatabaseContainerRef)
    case searchContainer(DatabaseContainerRef)
    case showAllTablesMetadata
    case refreshObjectKind(SidebarObjectKind)
    case refreshContainerObjectKind(DatabaseTreeObjectGroup)
    case refreshHierarchicalSchema(String)
    case copyText(String)
    case showObjectSource(DatabaseObjectRef)
    case runRoutine(DatabaseTreeRoutineRef)
    case debugRoutine(DatabaseTreeRoutineRef)
    case dropUserType(DatabaseTreeUserTypeRef)
    case renameUserType(DatabaseTreeUserTypeRef)
    case newUserType(database: String?, schema: String?)
    case refreshRedisKeys
    case copyRedisNamespacePrefix(String)
    case copyRedisKey(String)
    case openRedisKey(key: String, keyType: String?)
    case toggleObjectIcons
    case toggleObjectComments
    case toggleSystemContainers
    case togglePartitions
    case toggleRowCounts
    case toggleShowAllContainers
    case setRowSize(SidebarRowSizePreference)
}

// A table can be drawn twice, in its own section and in Favorites or Recent; the field goes on the row clicked.
internal enum DatabaseTreeTableRowSource: Equatable {
    case list
    case favorites
    case recent
}

internal enum TableFolderCommand: Equatable {
    case create(TableFolderContainer)
    case createHolding([DatabaseTreeTableRef])
    case move([DatabaseTreeTableRef], into: TableFolder)
    case remove([DatabaseTreeTableRef])
    case rename(TableFolder)
    case delete(TableFolder)
}
