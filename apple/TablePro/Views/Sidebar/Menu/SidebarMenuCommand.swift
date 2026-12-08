//
//  SidebarMenuCommand.swift
//  TablePro
//

import Foundation
import TableProPluginKit

/// What a sidebar menu item does, with its targets already resolved.
///
/// A command carries values rather than a closure so the spec that produces it stays a pure
/// function of its inputs and can be asserted in a unit test. Resolving the targets here also means
/// the clicked-versus-selection rule runs once, while the menu is being built, rather than again
/// when the item fires against a selection the user may have changed in between.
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
    /// Every command that reaches the database carries the row it was raised from, because the
    /// session may be browsing a different database than the one the user right-clicked in. Acting
    /// without switching there first runs the command against a same-named table somewhere else,
    /// which for Truncate and Drop destroys the wrong data.
    case exportTables(names: Set<String>, ref: DatabaseTreeTableRef)
    case transferTables(names: Set<String>, ref: DatabaseTreeTableRef)
    case importTables(formatId: String, ref: DatabaseTreeTableRef)
    case generateRows(DatabaseTreeTableRef)
    /// Carries the whole descriptor rather than the operation's name, because the sheet it opens needs
    /// the scope and the options to build the statement it shows and the one it runs.
    case maintenance(operation: PluginMaintenanceOperation, tableName: String, ref: DatabaseTreeTableRef)
    /// Queued rather than run, so these carry every target in full: a queue keyed by name is
    /// resolved against whatever the tab in front points at by the time Save runs.
    case truncateTables(targets: [DatabaseTreeTableRef], ref: DatabaseTreeTableRef)
    case dropTables(targets: [DatabaseTreeTableRef], ref: DatabaseTreeTableRef)
    /// Renaming runs at once rather than joining the queue, because the row's label is what the
    /// user edits: a queued rename would leave the tree showing a name the server does not have,
    /// and every later command on that row would name an object that does not exist.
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
    /// Copy carries its objects rather than a scope, because the sheet needs to know what the user
    /// right-clicked: one table preselects that table, a database preselects everything in it.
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
    case debugRoutine(DatabaseTreeRoutineRef)
    case dropUserType(DatabaseTreeUserTypeRef)
    case renameUserType(DatabaseTreeUserTypeRef)
    /// Nil database and schema mean the ones the sidebar is browsing.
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

/// Folders only record which objects belong to them, so none of these reaches the database and
/// none is withheld on a read-only connection.
internal enum TableFolderCommand: Equatable {
    case create(TableFolderContainer)
    case createHolding([DatabaseTreeTableRef])
    case move([DatabaseTreeTableRef], into: TableFolder)
    case remove([DatabaseTreeTableRef])
    case rename(TableFolder)
    case delete(TableFolder)
}
