//
//  FavoritesOutlineNode.swift
//  TablePro
//

import AppKit

// A class: NSOutlineView tracks rows by identity, which keeps expansion and selection across a reload.
internal final class FavoritesOutlineNode: NSObject, SidebarOutlineNode {
    internal enum Kind {
        case header(String)
        case databaseEnvironment(FavoriteDatabaseGroup)
        case database(FavoriteDatabaseEntry)
        case table(FavoriteTableRow)
        case query(FavoriteNode)
        case team(TeamLibraryNode)
    }

    internal let id: String
    internal var kind: Kind

    internal init(id: String, kind: Kind) {
        self.id = id
        self.kind = kind
        super.init()
    }

    internal var isExpandable: Bool {
        switch kind {
        case .databaseEnvironment:
            return true
        case .query(let node):
            return node.isFolder
        case .team(let node):
            return node.isFolder
        case .header, .database, .table:
            return false
        }
    }

    // Buckets, not objects, so AppKit draws them as source list group rows.
    internal var isGroupRow: Bool {
        guard case .header = kind else { return false }
        return true
    }

    internal static let tablesHeaderId = "favorites\u{1}header\u{1}tables"
    internal static let databasesHeaderId = "favorites\u{1}header\u{1}databases"
    internal static let queriesHeaderId = "favorites\u{1}header\u{1}queries"

    internal static func teamHeaderId(_ teamID: String) -> String { "favorites\u{1}header\u{1}team\u{1}\(teamID)" }

    // From the persisted selection's strings, so a selection restores without a live row.
    internal static func tableId(database: String?, schema: String?, name: String) -> String {
        ["favtable", database ?? "", schema ?? "", name].joined(separator: "\u{1}")
    }

    internal static func databaseEnvironmentId(_ environment: FavoriteDatabaseEnvironment) -> String {
        "favdatabaseenv\u{1}\(environment.rawValue)"
    }

    internal static func databaseId(_ entry: FavoriteDatabaseEntry) -> String {
        "favdatabase\u{1}\(entry.id)"
    }

    internal static func teamQueryId(_ rowID: String) -> String { "favteam\u{1}\(rowID)" }

    internal static func teamFolderId(_ rowID: String) -> String { "favteamfolder\u{1}\(rowID)" }
}

// Starred tables moved to the Objects navigator; the outline keeps the kind until its table rows go.
internal struct FavoriteTableRow: Equatable, Identifiable {
    internal let entry: FavoriteTablesStorage.FavoriteEntry
    internal let listedTable: TableInfo?
    internal let isVerified: Bool
    internal let otherSchema: String?

    internal var id: String {
        FavoritesOutlineNode.tableId(database: entry.database, schema: entry.schema, name: entry.name)
    }

    internal var table: TableInfo {
        listedTable ?? TableInfo(name: entry.name, type: .table, rowCount: nil, schema: entry.schema)
    }
}

extension NSPasteboard.PasteboardType {
    static let tableProSavedQuery = NSPasteboard.PasteboardType("com.tablepro.saved-query")
}
