//
//  FavoritesMenuCommand.swift
//  TablePro
//

import Foundation
import TableProPluginKit

/// What a Favorites menu item does.
///
/// Several of these end in a confirmation the view owns, so the command names the intent and the
/// view decides how to ask. Keeping that split is what lets the whole menu be a pure function.
internal enum FavoritesMenuCommand: Equatable {
    case useDatabase(FavoriteDatabaseEntry)
    case setDatabaseEnvironment(FavoriteDatabaseEntry, FavoriteDatabaseEnvironment)
    case removeDatabaseFavorite(FavoriteDatabaseEntry)

    case openTable(FavoriteTableRow)
    case showERDiagram(schema: String?)
    case removeTableFavorite(FavoriteTablesStorage.FavoriteEntry)

    case insertFavorite(SQLFavorite)
    case runFavoriteInNewTab(SQLFavorite)
    case copyText(String)
    case editFavorite(SQLFavorite)
    case moveFavorite(id: UUID, toFolder: UUID?)
    case deleteFavorite(SQLFavorite)
    case showFavoriteHistory(SQLFavorite)
    case shareFavorite(SQLFavorite)
    case shareLinkedFavorite(LinkedSQLFavorite)

    case openLinkedFavorite(LinkedSQLFavorite)
    case editLinkedMetadata(LinkedSQLFavorite)
    case copyLinkedFavoriteQuery(LinkedSQLFavorite)
    case revealLinkedFavorite(LinkedSQLFavorite)
    case trashLinkedFavorite(LinkedSQLFavorite)
    case showLinkedFileHistory(LinkedSQLFavorite)
    case discardLinkedFileChanges(LinkedSQLFavorite)
    case commitLinkedFile(LinkedSQLFavorite)

    case copyPath(String)
    case copyRelativePath(String)
    case revealLinkedSubfolder(URL)

    case revealLinkedFolder(LinkedSQLFolder)
    case setLinkedFolderEnabled(LinkedSQLFolder, Bool)
    case reloadLinkedFolders
    case addLinkedFolder
    case removeLinkedFolder(LinkedSQLFolder)
    case commitLinkedFolder(LinkedSQLFolder)
    case pullLinkedFolder(LinkedSQLFolder)
    case pushLinkedFolder(LinkedSQLFolder)

    case renameFolder(SQLFavoriteFolder)
    case setFolderGlobal(SQLFavoriteFolder, Bool)
    case newFavorite(folderId: UUID?)
    case newFolder(parentId: UUID?)
    case deleteFolder(SQLFavoriteFolder)

    case deleteTeamQuery(id: String)

    case newQuery
    case publishSavedQueriesToTeam(teamID: String)
    case resolveTeamLibraryConflicts
}
