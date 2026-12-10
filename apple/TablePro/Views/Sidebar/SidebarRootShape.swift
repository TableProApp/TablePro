//
//  SidebarRootShape.swift
//  TablePro
//

import Foundation
import TableProPluginKit

internal enum SidebarRootShape: Equatable {
    case flat
    case hierarchicalSchema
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
