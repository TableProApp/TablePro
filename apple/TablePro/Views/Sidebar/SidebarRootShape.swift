//
//  SidebarRootShape.swift
//  TablePro
//

import Foundation
import TableProPluginKit

/// Which shape the sidebar's object outline takes at its root. All three are one `NSOutlineView`;
/// this is the only thing that differs between them.
internal enum SidebarRootShape: Equatable {
    /// Object-kind sections: Tables, Views, Procedures and the rest, plus Recent and Redis keys.
    case flat
    /// Schema sections with lazily loaded tables, for engines that have no database dimension.
    case hierarchicalSchema
    /// Databases, then schemas, then objects.
    case databaseTree
}

internal enum SidebarRootShapeResolver {
    // `showsAllContainers` is Show All Databases, or Show All Schemas on engines grouped by schema.
    internal static func resolve(
        groupingStrategy: GroupingStrategy,
        showsAllContainers: Bool,
        supportsDatabaseTree: Bool
    ) -> SidebarRootShape {
        if groupingStrategy == .hierarchicalSchema {
            return showsAllContainers ? .hierarchicalSchema : .flat
        }
        if supportsDatabaseTree, showsAllContainers { return .databaseTree }
        return .flat
    }
}
