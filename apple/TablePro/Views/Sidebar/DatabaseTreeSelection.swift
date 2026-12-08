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

    internal static func navigationTarget(
        selectedNodes: [DatabaseTreeNode],
        previousRefs: Set<DatabaseTreeTableRef>,
        newRefs: Set<DatabaseTreeTableRef>
    ) -> DatabaseTreeTableRef? {
        guard selectedNodes.count == 1 else { return nil }
        return SelectionDelta.singleAddition(old: previousRefs, new: newRefs)
    }
}
