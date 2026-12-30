//
//  FavoritesOutlineSelection.swift
//  TablePro
//

import Foundation

internal enum FavoritesOutlineSelection {
    internal static func isSelectable(_ kind: FavoritesOutlineNode.Kind) -> Bool {
        guard case .header = kind else { return true }
        return false
    }

    internal static func selection(for kind: FavoritesOutlineNode.Kind) -> FavoriteSelection? {
        switch kind {
        case .header:
            return nil
        case .databaseEnvironment(let group):
            return .node(id: FavoritesOutlineNode.databaseEnvironmentId(group.environment))
        case .database(let entry):
            return .node(id: FavoritesOutlineNode.databaseId(entry))
        case .table(let row):
            return .table(database: row.entry.database, schema: row.entry.schema, name: row.entry.name)
        case .query(let node):
            return .node(id: node.id)
        case .team(let node):
            return .node(id: node.id)
        }
    }

    internal static func nodeId(for selection: FavoriteSelection) -> String {
        switch selection {
        case .table(let database, let schema, let name):
            return FavoritesOutlineNode.tableId(database: database, schema: schema, name: name)
        case .node(let id):
            return id
        }
    }

    internal static func matchString(for kind: FavoritesOutlineNode.Kind) -> String? {
        switch kind {
        case .header:
            return nil
        case .databaseEnvironment(let group):
            return group.environment.title
        case .database(let entry):
            return entry.database
        case .table(let row):
            return row.entry.name
        case .team(let node):
            return node.name
        case .query(let node):
            switch node.content {
            case .favorite(let favorite): return favorite.name
            case .folder(let folder): return folder.name
            case .linkedFolder(let folder): return folder.name
            case .linkedSubfolder(_, let displayName, _, _): return displayName
            case .linkedFavorite(let linked): return linked.name
            }
        }
    }
}
