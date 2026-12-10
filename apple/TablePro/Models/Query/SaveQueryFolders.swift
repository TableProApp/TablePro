//
//  SaveQueryFolders.swift
//  TablePro
//

import Foundation

// The folders a saved query may go in: none narrower than its scope, or a global query lands in one connection's
// folder that no other connection draws.
enum SaveQueryFolders {
    // The folder the query arrived in stays while it is still selected, so Save never moves a query saved before the
    // rule; once the scope changes and the selection clears it goes.
    static func selectable(
        from folders: [SQLFavoriteFolder],
        scope connectionId: UUID?,
        original: SQLFavoriteFolder?,
        selected: UUID?
    ) -> [SQLFavoriteFolder] {
        var result = folders.filter { SQLFavoriteScopeRule.folder($0.connectionId, canHold: connectionId) }
        if let original, original.id == selected, !result.contains(where: { $0.id == original.id }) {
            result.append(original)
        }
        return result
    }

    static func hidesFolders(_ folders: [SQLFavoriteFolder], scope connectionId: UUID?) -> Bool {
        folders.contains { !SQLFavoriteScopeRule.folder($0.connectionId, canHold: connectionId) }
    }
}
