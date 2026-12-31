//
//  DatabaseTreeSelection.swift
//  TablePro
//

import Foundation

internal enum DatabaseTreeSelection {
    internal static func isSelectable(_ kind: DatabaseTreeNode.Kind) -> Bool {
        switch kind {
        case .status, .favoritesSection, .recentSection, .temporarySection, .foldersSection, .objectKindSection,
             .redisKeysSection:
            return false
        case .database, .schema, .hierarchicalSchemaSection, .table, .partition, .routine, .trigger, .userType,
             .serverObject, .favoriteTable, .recentTable, .temporaryTable, .containerObjectKindSection, .tableFolder,
             .redisNode:
            return true
        }
    }

    internal static func isObject(_ kind: DatabaseTreeNode.Kind) -> Bool {
        switch kind {
        case .table, .partition, .favoriteTable, .recentTable, .temporaryTable, .routine, .trigger, .userType,
             .serverObject:
            return true
        case .redisNode(let node):
            if case .key = node { return true }
            return false
        case .status, .favoritesSection, .recentSection, .temporarySection, .foldersSection, .objectKindSection,
             .redisKeysSection, .database, .schema, .hierarchicalSchemaSection, .containerObjectKindSection,
             .tableFolder:
            return false
        }
    }

    internal static func tableRef(of node: DatabaseTreeNode) -> DatabaseTreeTableRef? {
        commandableRef(of: node) ?? node.temporaryTableRef
    }

    // A temporary table opens but takes no Table menu command: those run on a pooled connection, where its name
    // reaches the database's own table of that name, if any.
    private static func commandableRef(of node: DatabaseTreeNode) -> DatabaseTreeTableRef? {
        node.tableRef ?? node.shortcutTableRef
    }

    internal static func tableRefs(of nodes: [DatabaseTreeNode]) -> [DatabaseTreeTableRef] {
        nodes.compactMap(commandableRef)
    }

    internal static func openableRefs(of nodes: [DatabaseTreeNode]) -> [DatabaseTreeTableRef] {
        nodes.compactMap(tableRef)
    }

    // What a click on one row opens. A second row extends the selection into a batch for Export, Truncate or Delete,
    // and narrowing back to a table that was already selected is no new pick, so neither opens anything.
    internal static func clickTarget(
        selectedNodes: [DatabaseTreeNode],
        previousRefs: Set<DatabaseTreeTableRef>
    ) -> DatabaseTreeClickTarget? {
        guard selectedNodes.count == 1, let node = selectedNodes.first else { return nil }
        if case .redisNode(let redisNode) = node.kind { return .redis(redisNode) }
        guard let ref = tableRef(of: node), !previousRefs.contains(ref) else { return nil }
        return .table(ref)
    }
}

internal enum DatabaseTreeClickTarget: Equatable {
    case table(DatabaseTreeTableRef)
    case redis(RedisKeyNode)
}
