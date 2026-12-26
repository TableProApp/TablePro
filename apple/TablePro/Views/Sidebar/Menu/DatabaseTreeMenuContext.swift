//
//  DatabaseTreeMenuContext.swift
//  TablePro
//

import Foundation
import TableProPluginKit

internal struct DatabaseTreeMenuContext {
    internal let clicked: DatabaseTreeNode.Kind?
    internal let selectedTables: Set<DatabaseTreeTableRef>
    internal let selectedContainers: [DatabaseContainerRef]
    internal let activeDatabase: String?
    internal let activeSchema: String?
    internal let canReachOtherDatabases: Bool
    internal let systemSchemas: Set<String>
    internal let isReadOnly: Bool
    internal let supportsImport: Bool
    internal let importFormats: [ImportFormatOption]
    internal let maintenanceOperations: [PluginMaintenanceOperation]
    internal let dropEligibility: ContainerDropEligibility.Context
    internal let renameEligibility: ObjectRenameEligibility.Context
    internal let schemaEditEligibility: SchemaEditEligibility.Context
    internal let tableOperationEligibility: TableOperationEligibility.Context
    internal let containerEntityName: String
    internal let containerEntityNamePlural: String
    internal let schemaEntityName: String
    internal let schemaEntityNamePlural: String
    internal let supportsCascadeDrop: Bool
    internal let objectKindTitles: [SidebarObjectKind: String]
    internal let isFavorite: Bool
    internal var favoriteDatabaseEnvironments: [String: FavoriteDatabaseEnvironment] = [:]
    internal let showObjectComments: Bool
    internal let showSystemContainers: Bool
    internal let showPartitions: Bool
    internal let showRowCounts: Bool
    internal var containerOption: SidebarViewOptionsMenu.ContainerOption?
    internal var canFilterDatabases: Bool = false
    internal var hasDatabaseFilter: Bool = false
    internal var canFilterSchemas: Bool = false
    internal var hasSchemaFilter: Bool = false
    internal var canCopyObjects: Bool = false
    internal var canDuplicateDatabase: Bool = false
    internal var canSearchData: Bool = false
    internal var canGenerateRows: Bool = false

    internal var canBackUp: Bool = false
    internal var canCreateTable: Bool = false
    internal var canCreateView: Bool = false
    internal var canCreateSequence: Bool = false
    internal var canCreateDatabase: Bool = false
    internal var objectToolSupport: DatabaseObjectToolEligibility.Support = .none
    internal var tableFolderOptions: TableFolderMenuOptions?
    internal var offersBrowsedFolders: Bool = false
    internal var canShowAllTables: Bool = false
    internal var listsAttachedSchemas: Bool = false
    internal var canRunRoutine: Bool = false
    internal var canDebugRoutine: Bool = false
}

internal extension DatabaseTreeMenuContext {
    // The module is asked first, so with it off the debugger's code is never reached from a menu.
    @MainActor
    static func canDebugRoutine(
        _ clicked: DatabaseTreeNode.Kind?,
        modules: AppModuleSettings,
        debugTarget: (RoutineInfo) -> PluginDebugTarget?
    ) -> Bool {
        guard modules.isEnabled(.routineDebugger), case .routine(let ref) = clicked else { return false }
        return debugTarget(ref.routine) != nil
    }
}

internal extension DatabaseTreeMenuContext {
    // The raw capability, not `SchemaEditEligibility.canCreate`, which folds read-only in.
    var creationFacts: SidebarCreationFacts {
        SidebarCreationFacts(
            canCreateTable: canCreateTable,
            canCreateView: canCreateView,
            canCreateSequence: canCreateSequence,
            supportsCreateSchema: schemaEditEligibility.supportsCreateSchema,
            supportsCreateDatabase: canCreateDatabase,
            offersBrowsedFolders: offersBrowsedFolders,
            schemaEntityName: schemaEntityName,
            activeDatabase: activeDatabase
        )
    }
}

internal struct TableFolderMenuOptions: Equatable {
    internal let targets: [DatabaseTreeTableRef]
    internal let folders: [TableFolder]
    internal let folderHoldingEveryTarget: UUID?
    internal let hasFiledTargets: Bool
}
