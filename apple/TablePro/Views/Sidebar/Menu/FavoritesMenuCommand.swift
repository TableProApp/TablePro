//
//  FavoritesMenuCommand.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// Several of these end in a confirmation, so a command names the intent and the view decides how to ask.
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

    // Team queries are named by their row id: one id can be in two teams while it moves.
    case openTeamQuery(id: String)
    case editTeamQuery(id: String)
    case deleteTeamQuery(id: String)
    case showTeamQueryHistory(id: String)
    case copyTeamItems(teamID: String, items: [QueryItemKey])

    case deleteFavorites([SQLFavorite])
    case moveQueries(QueryMoveRequest)
    case showMoveStatus(QueryMoveEntry)
    case cancelMove(QueryMoveEntry)

    case newQuery
    case publishSavedQueriesToTeam(teamID: String)
    case resolveTeamLibraryConflicts
}

// Query > Saved Query in the menu bar, on the rows selected in the sidebar.
internal enum SavedQueryAction: Equatable {
    case edit
    case showHistory
    case copyToMyQueries
    case move(QueryPlace)
    case showMoveStatus
    case cancelMove
}
