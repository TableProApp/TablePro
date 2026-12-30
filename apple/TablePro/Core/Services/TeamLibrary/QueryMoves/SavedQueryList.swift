//
//  SavedQueryList.swift
//  TablePro
//

import Foundation
import TableProFFI

// This Mac's saved queries and folders, for a publish of everything.
internal struct SavedQueryList {
    var favorites: [SQLFavorite] = []
    var folders: [SQLFavoriteFolder] = []

    var folderArguments: [TeamFolderArg] {
        folders.map {
            TeamFolderArg(
                id: TeamLibraryID.of($0.id),
                name: $0.name,
                parentId: $0.parentId.map(TeamLibraryID.of),
                sortOrder: Int64($0.sortOrder)
            )
        }
    }

    var queryArguments: [TeamQueryArg] {
        favorites.map {
            TeamQueryArg(
                id: TeamLibraryID.of($0.id),
                name: $0.name,
                query: $0.query,
                keyword: $0.keyword.flatMap { $0.isEmpty ? nil : $0 },
                folderId: $0.folderId.map(TeamLibraryID.of),
                connectionId: $0.connectionId.map(TeamLibraryID.of),
                sortOrder: Int64($0.sortOrder)
            )
        }
    }
}
