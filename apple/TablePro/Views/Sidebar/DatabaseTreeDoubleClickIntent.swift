//
//  DatabaseTreeDoubleClickIntent.swift
//  TablePro
//

import Foundation

/// What a double-click, or a Return press, on a tree row means: the row's primary action.
internal enum DatabaseTreeDoubleClickIntent: Equatable {
    /// Open the table in a tab the next sidebar click will not replace.
    case openPermanently(DatabaseTreeTableRef)
    case openRedis(RedisKeyNode)
    /// Open a routine's, trigger's or type's source. Selection alone does not open one, because
    /// fetching a definition is a round trip, and arrowing through a section would fire one per row.
    case openObjectSource(DatabaseObjectRef)
    /// Expand or collapse a container row.
    case toggleDisclosure
    case ignore
}

internal enum DatabaseTreeDoubleClickResolver {
    // Being a table wins over being expandable: the HIG puts disclosure on the triangle and the arrow keys.
    internal static func resolve(
        node: DatabaseTreeNode,
        clickAction: TableClickAction
    ) -> DatabaseTreeDoubleClickIntent {
        if let ref = DatabaseTreeSelection.tableRef(of: node) {
            return .openPermanently(ref)
        }
        switch node.kind {
        case .routine(let ref):
            return .openObjectSource(ref.objectRef)
        case .trigger(let ref):
            return .openObjectSource(ref.objectRef)
        case .userType(let ref):
            return .openObjectSource(ref.objectRef)
        case .serverObject(let ref):
            return .openObjectSource(ref.objectRef)
        case .redisNode(let redisNode):
            // Where a click already filters by the namespace, the double-click is left for its disclosure.
            if case .namespace = redisNode, clickAction.opensTable { return .toggleDisclosure }
            return .openRedis(redisNode)
        default:
            return node.isExpandable ? .toggleDisclosure : .ignore
        }
    }
}
