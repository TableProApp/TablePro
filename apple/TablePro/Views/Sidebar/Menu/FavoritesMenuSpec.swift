//
//  FavoritesMenuSpec.swift
//  TablePro
//

import Foundation
import TableProPluginKit

internal struct LinkedFolderGitMenuState: Equatable {
    internal let hasChanges: Bool
    internal let isBusy: Bool
}

internal struct FavoritesMenuContext {
    internal let clicked: FavoritesOutlineNode.Kind?
    // Every selected row, when the command is for more than one.
    internal let selected: [FavoritesOutlineNode.Kind]
    internal let allFolders: [SQLFavoriteFolder]
    internal let teamLibraryTeams: [TeamLibraryTeam]
    internal let hasTeamLibraryConflicts: Bool
    internal let databaseEntityName: String
    internal let activeDatabase: String?
    internal let linkedFileGitStates: [UUID: LinkedFileGitState]
    internal let linkedFolderGitStates: [UUID: LinkedFolderGitMenuState]
    internal let sharesLinks: Bool
    internal let moveRules: QueryMoveRules
    // The vaults whose server keeps earlier versions.
    internal let historyVaultIDs: Set<String>

    internal init(
        clicked: FavoritesOutlineNode.Kind?,
        selected: [FavoritesOutlineNode.Kind] = [],
        allFolders: [SQLFavoriteFolder] = [],
        teamLibraryTeams: [TeamLibraryTeam] = [],
        hasTeamLibraryConflicts: Bool = false,
        databaseEntityName: String = "Database",
        activeDatabase: String? = nil,
        linkedFileGitStates: [UUID: LinkedFileGitState] = [:],
        linkedFolderGitStates: [UUID: LinkedFolderGitMenuState] = [:],
        sharesLinks: Bool = true,
        moveRules: QueryMoveRules = QueryMoveRules(),
        historyVaultIDs: Set<String> = []
    ) {
        self.clicked = clicked
        self.selected = selected
        self.allFolders = allFolders
        self.teamLibraryTeams = teamLibraryTeams
        self.hasTeamLibraryConflicts = hasTeamLibraryConflicts
        self.databaseEntityName = databaseEntityName
        self.activeDatabase = activeDatabase
        self.linkedFileGitStates = linkedFileGitStates
        self.linkedFolderGitStates = linkedFolderGitStates
        self.sharesLinks = sharesLinks
        self.moveRules = moveRules
        self.historyVaultIDs = historyVaultIDs
    }

    internal var rows: [FavoritesOutlineNode.Kind] {
        selected.count > 1 ? selected : [clicked].compactMap { $0 }
    }

    internal var selection: QueryMoveSelection? { QueryMoveSelection(rows) }
}

internal enum FavoritesMenuSpec {
    internal static func sections(for context: FavoritesMenuContext) -> [FavoritesMenuSection] {
        if context.selected.count > 1 { return multipleSections(context) }
        guard let clicked = context.clicked else { return backgroundSections(context) }
        switch clicked {
        case .databaseEnvironment:
            return backgroundSections(context)
        case .database(let entry):
            return databaseSections(entry, context: context)
        case .table(let row):
            return tableSections(row)
        case .query(let node):
            return querySections(node, context: context)
        case .team(let node):
            return teamSections(node, context: context)
        case .header:
            return backgroundSections(context)
        }
    }

    // The sidebar's Actions menu: the selected row's own commands, then the library's, which no row carries.
    internal static func actionSections(for context: FavoritesMenuContext) -> [FavoritesMenuSection] {
        if context.selected.count > 1 { return multipleSections(context) + [teamSection(context)] }
        guard let clicked = context.clicked else { return backgroundSections(context) }
        switch clicked {
        case .database, .table, .query, .team:
            return sections(for: context) + [teamSection(context)]
        case .databaseEnvironment, .header:
            return sections(for: context)
        }
    }

    private static func teamSections(_ node: TeamLibraryNode, context: FavoritesMenuContext) -> [FavoritesMenuSection] {
        let moves = [moveSubmenu(context)].compactMap { $0 } + copyItems(context) + statusItems(context)
        guard let query = node.query else { return [FavoritesMenuSection(moves)] }
        var edits: [FavoritesMenuItem] = [.command(String(localized: "Copy Query"), .copyText(query.query))]
        if node.canEdit {
            edits.append(.command(String(localized: "Edit…"), .editTeamQuery(id: query.rowID)))
        }
        if context.historyVaultIDs.contains(query.teamID) {
            edits.append(.command(String(localized: "Show History"), .showTeamQueryHistory(id: query.rowID)))
        }
        return [
            FavoritesMenuSection([.command(String(localized: "Open in New Tab"), .openTeamQuery(id: query.rowID))]),
            FavoritesMenuSection(edits + moves),
            FavoritesMenuSection(
                node.canEdit ? [.command(String(localized: "Delete"), .deleteTeamQuery(id: query.rowID))] : []
            )
        ]
    }

    private static func multipleSections(_ context: FavoritesMenuContext) -> [FavoritesMenuSection] {
        let favorites = Self.favorites(in: context.rows)
        let moves = [moveSubmenu(context)].compactMap { $0 } + copyItems(context)
        // Rows of two places have no command in common, and an empty menu opens as a blank frame.
        guard !moves.isEmpty || !favorites.isEmpty else { return creationSections() }
        return [
            FavoritesMenuSection(moves),
            FavoritesMenuSection(
                favorites.isEmpty ? [] : [.command(String(localized: "Delete"), .deleteFavorites(favorites))]
            )
        ]
    }

    // Empty unless every row is a saved query of this person's.
    internal static func favorites(in rows: [FavoritesOutlineNode.Kind]) -> [SQLFavorite] {
        let favorites = rows.compactMap { row -> SQLFavorite? in
            guard case .query(let node) = row else { return nil }
            return node.asFavorite
        }
        return favorites.count == rows.count ? favorites : []
    }

    // MARK: - Moves

    private static func destinationItems(_ context: FavoritesMenuContext) -> [FavoritesMenuItem] {
        guard let selection = context.selection else { return [] }
        return context.moveRules.requests(for: selection).map { .command($0.name, .moveQueries($0.request)) }
    }

    private static func moveSubmenu(
        _ context: FavoritesMenuContext,
        folders: [FavoritesMenuSection] = []
    ) -> FavoritesMenuItem? {
        let sections = folders + [FavoritesMenuSection(destinationItems(context))]
        guard sections.contains(where: { !$0.items.isEmpty }) else { return nil }
        return .submenu(title: String(localized: "Move to"), sections: sections)
    }

    private static func copyItems(_ context: FavoritesMenuContext) -> [FavoritesMenuItem] {
        guard let selection = context.selection, let teamID = selection.place.teamID else { return [] }
        return [.command(
            String(localized: "Copy to My Queries"),
            .copyTeamItems(teamID: teamID, items: selection.items.map(\.key))
        )]
    }

    private static func statusItems(_ context: FavoritesMenuContext) -> [FavoritesMenuItem] {
        guard let selection = context.selection, let entry = context.moveRules.entry(for: selection) else { return [] }
        var items: [FavoritesMenuItem] = [.command(String(localized: "Show Move Status…"), .showMoveStatus(entry))]
        if entry.canCancel {
            items.append(.command(String(localized: "Cancel Move"), .cancelMove(entry)))
        }
        return items
    }

    // What a menu bar command does to the selected rows, or nil when it can't, which dims it.
    internal static func command(for action: SavedQueryAction, in context: FavoritesMenuContext) -> FavoritesMenuCommand? {
        switch action {
        case .edit:
            guard context.rows.count == 1, let row = context.rows.first else { return nil }
            if case .query(let node) = row { return node.asFavorite.map(FavoritesMenuCommand.editFavorite) }
            guard case .team(let node) = row, node.canEdit, let query = node.query else { return nil }
            return .editTeamQuery(id: query.rowID)
        case .showHistory:
            guard context.rows.count == 1, let row = context.rows.first else { return nil }
            if case .query(let node) = row { return node.asFavorite.map(FavoritesMenuCommand.showFavoriteHistory) }
            guard case .team(let node) = row, let query = node.query, context.historyVaultIDs.contains(query.teamID) else {
                return nil
            }
            return .showTeamQueryHistory(id: query.rowID)
        case .copyToMyQueries:
            guard let selection = context.selection, let teamID = selection.place.teamID else { return nil }
            return .copyTeamItems(teamID: teamID, items: selection.items.map(\.key))
        case .move(let place):
            return context.selection
                .flatMap { context.moveRules.request($0, to: place) }
                .map(FavoritesMenuCommand.moveQueries)
        case .showMoveStatus:
            return context.selection
                .flatMap { context.moveRules.entry(for: $0) }
                .map(FavoritesMenuCommand.showMoveStatus)
        case .cancelMove:
            guard let entry = context.selection.flatMap({ context.moveRules.entry(for: $0) }), entry.canCancel else { return nil }
            return .cancelMove(entry)
        }
    }

    private static func databaseSections(
        _ entry: FavoriteDatabaseEntry,
        context: FavoritesMenuContext
    ) -> [FavoritesMenuSection] {
        var items: [FavoritesMenuItem] = []
        if entry.database != context.activeDatabase {
            items.append(.command(
                String(
                    format: String(localized: "Use as Active %@"),
                    context.databaseEntityName
                ),
                .useDatabase(entry)
            ))
        }
        let state = FavoriteDatabaseSelectionState(environments: [entry.environment])
        items.append(.submenu(
            title: FavoriteDatabaseMenu.submenuTitle(for: state),
            items: FavoriteDatabaseMenu.environmentItems(for: state).map { item in
                .command(SidebarMenuEntry(
                    title: item.title,
                    command: .setDatabaseEnvironment(entry, item.environment),
                    isOn: item.isOn
                ))
            }
        ))
        return [
            FavoritesMenuSection(items),
            FavoritesMenuSection([
                .command(FavoriteDatabaseMenu.removeTitle, .removeDatabaseFavorite(entry))
            ])
        ]
    }

    // "View ER Diagram" as the Database menu and the object tree spell it, so it reads as one command.
    private static func tableSections(_ row: FavoriteTableRow) -> [FavoritesMenuSection] {
        [
            FavoritesMenuSection([
                .command(String(localized: "Open Table"), .openTable(row)),
                .command(String(localized: "View ER Diagram"), .showERDiagram(schema: row.otherSchema))
            ]),
            FavoritesMenuSection([
                .command(String(localized: "Remove from Favorites"), .removeTableFavorite(row.entry))
            ])
        ]
    }

    private static func querySections(
        _ node: FavoriteNode,
        context: FavoritesMenuContext
    ) -> [FavoritesMenuSection] {
        switch node.content {
        case .favorite(let favorite):
            return favoriteSections(favorite, context: context)
        case .linkedFavorite(let linked):
            return linkedFavoriteSections(
                linked,
                pathCommands: pathItems(node.content.filePath),
                gitState: context.linkedFileGitStates[linked.id],
                folderGitState: context.linkedFolderGitStates[linked.folderId],
                sharesLinks: context.sharesLinks
            )
        case .folder(let folder):
            return folderSections(folder, context: context)
        case .linkedFolder(let folder):
            return linkedFolderSections(
                folder,
                pathCommands: pathItems(node.content.filePath),
                gitState: context.linkedFolderGitStates[folder.id]
            )
        case .linkedSubfolder(_, _, _, let url):
            return [
                FavoritesMenuSection(
                    [.command(String(localized: "Show in Finder"), .revealLinkedSubfolder(url))]
                        + pathItems(node.content.filePath)
                )
            ]
        }
    }

    private static func favoriteSections(
        _ favorite: SQLFavorite,
        context: FavoritesMenuContext
    ) -> [FavoritesMenuSection] {
        var edits: [FavoritesMenuItem] = [.command(String(localized: "Copy Query"), .copyText(favorite.query))]
        if context.sharesLinks {
            edits.append(.command(String(localized: "Share…"), .shareFavorite(favorite)))
        }
        edits += [
            .command(String(localized: "Edit…"), .editFavorite(favorite)),
            .command(String(localized: "Show History"), .showFavoriteHistory(favorite))
        ]
        if let moveTo = moveSubmenu(context, folders: folderTargets(of: favorite, folders: context.allFolders)) {
            edits.append(moveTo)
        }
        edits += statusItems(context)
        return [
            FavoritesMenuSection([
                .command(String(localized: "Insert in Editor"), .insertFavorite(favorite)),
                .command(String(localized: "Run in New Tab"), .runFavoriteInNewTab(favorite))
            ]),
            FavoritesMenuSection(edits),
            FavoritesMenuSection([.command(String(localized: "Delete"), .deleteFavorite(favorite))])
        ]
    }

    private static func folderTargets(
        of favorite: SQLFavorite,
        folders: [SQLFavoriteFolder]
    ) -> [FavoritesMenuSection] {
        var root: [FavoritesMenuItem] = []
        if favorite.folderId != nil {
            root.append(.command(
                String(localized: "Root Level"),
                .moveFavorite(id: favorite.id, toFolder: nil)
            ))
        }
        let targets: [FavoritesMenuItem] = folders
            .filter { $0.id != favorite.folderId }
            .filter { SQLFavoriteScopeRule.folder($0.connectionId, canHold: favorite.connectionId) }
            .map { .command($0.name, .moveFavorite(id: favorite.id, toFolder: $0.id)) }
        return [FavoritesMenuSection(root), FavoritesMenuSection(targets)]
    }

    private static func linkedFavoriteSections(
        _ favorite: LinkedSQLFavorite,
        pathCommands: [FavoritesMenuItem],
        gitState: LinkedFileGitState?,
        folderGitState: LinkedFolderGitMenuState?,
        sharesLinks: Bool
    ) -> [FavoritesMenuSection] {
        [
            FavoritesMenuSection([
                .command(String(localized: "Open in New Tab"), .openLinkedFavorite(favorite)),
                .command(String(localized: "Edit Metadata…"), .editLinkedMetadata(favorite))
            ]),
            FavoritesMenuSection(gitItems(favorite, gitState: gitState, folderGitState: folderGitState)),
            FavoritesMenuSection(
                [.command(String(localized: "Copy Query"), .copyLinkedFavoriteQuery(favorite))]
                    + (sharesLinks ? [.command(String(localized: "Share…"), .shareLinkedFavorite(favorite))] : [])
                    + pathCommands
                    + [.command(String(localized: "Show in Finder"), .revealLinkedFavorite(favorite))]
            ),
            FavoritesMenuSection([
                .command(String(localized: "Move File to Trash"), .trashLinkedFavorite(favorite))
            ])
        ]
    }

    private static func gitItems(
        _ favorite: LinkedSQLFavorite,
        gitState: LinkedFileGitState?,
        folderGitState: LinkedFolderGitMenuState?
    ) -> [FavoritesMenuItem] {
        guard let gitState else { return [] }
        var items: [FavoritesMenuItem] = []
        if let status = gitState.status, !status.isConflicted, folderGitState?.isBusy == false {
            items.append(.command(String(localized: "Commit…"), .commitLinkedFile(favorite)))
        }
        if gitState.hasCommittedHistory {
            items.append(.command(String(localized: "Show History"), .showLinkedFileHistory(favorite)))
        }
        if gitState.canDiscardChanges {
            items.append(.command(String(localized: "Discard Changes…"), .discardLinkedFileChanges(favorite)))
        }
        return items
    }

    private static func linkedFolderSections(
        _ folder: LinkedSQLFolder,
        pathCommands: [FavoritesMenuItem],
        gitState: LinkedFolderGitMenuState?
    ) -> [FavoritesMenuSection] {
        [
            FavoritesMenuSection(
                [.command(String(localized: "Show in Finder"), .revealLinkedFolder(folder))]
                    + pathCommands
            ),
            FavoritesMenuSection(folderGitItems(folder, gitState: gitState)),
            FavoritesMenuSection([
                .command(
                    folder.isEnabled ? String(localized: "Disable") : String(localized: "Enable"),
                    .setLinkedFolderEnabled(folder, !folder.isEnabled)
                ),
                .command(String(localized: "Reload"), .reloadLinkedFolders),
                .command(String(localized: "Add Another SQL Folder…"), .addLinkedFolder)
            ]),
            FavoritesMenuSection([
                .command(String(localized: "Remove from Sidebar"), .removeLinkedFolder(folder))
            ])
        ]
    }

    // Hidden while any Git command runs in the repository: two at once fight over its index lock.
    private static func folderGitItems(_ folder: LinkedSQLFolder, gitState: LinkedFolderGitMenuState?) -> [FavoritesMenuItem] {
        guard let gitState, !gitState.isBusy else { return [] }
        var items: [FavoritesMenuItem] = []
        if gitState.hasChanges {
            items.append(.command(String(localized: "Commit…"), .commitLinkedFolder(folder)))
        }
        items.append(.command(String(localized: "Pull"), .pullLinkedFolder(folder)))
        items.append(.command(String(localized: "Push"), .pushLinkedFolder(folder)))
        return items
    }

    // Both shown rather than one behind Option: the HIG keeps dynamic items out of contextual menus.
    private static func pathItems(_ path: FavoriteFilePath?) -> [FavoritesMenuItem] {
        guard let path else { return [] }
        var items: [FavoritesMenuItem] = [.command(String(localized: "Copy Path"), .copyPath(path.absolute))]
        if let relative = path.relative {
            items.append(.command(String(localized: "Copy Relative Path"), .copyRelativePath(relative)))
        }
        return items
    }

    private static func folderSections(
        _ folder: SQLFavoriteFolder,
        context: FavoritesMenuContext
    ) -> [FavoritesMenuSection] {
        let isGlobal = folder.connectionId == nil
        return [
            FavoritesMenuSection([
                .command(String(localized: "New Saved Query…"), .newFavorite(folderId: folder.id)),
                .command(String(localized: "New Subfolder"), .newFolder(parentId: folder.id))
            ]),
            FavoritesMenuSection([
                .command(String(localized: "Rename"), .renameFolder(folder)),
                .command(SidebarMenuEntry(
                    title: String(localized: "Global"),
                    command: .setFolderGlobal(folder, !isGlobal),
                    isOn: isGlobal
                ))
            ] + [moveSubmenu(context)].compactMap { $0 } + statusItems(context)),
            FavoritesMenuSection([.command(String(localized: "Delete Folder"), .deleteFolder(folder))])
        ]
    }

    internal static func creationSections() -> [FavoritesMenuSection] {
        [
            FavoritesMenuSection([.command(String(localized: "New Query"), .newQuery)]),
            FavoritesMenuSection([
                .command(String(localized: "New Saved Query…"), .newFavorite(folderId: nil)),
                .command(String(localized: "New Folder"), .newFolder(parentId: nil)),
                .command(String(localized: "Link a Folder…"), .addLinkedFolder)
            ])
        ]
    }

    internal static func backgroundSections(_ context: FavoritesMenuContext) -> [FavoritesMenuSection] {
        creationSections() + [teamSection(context)]
    }

    private static func teamSection(_ context: FavoritesMenuContext) -> FavoritesMenuSection {
        var team: [FavoritesMenuItem] = []
        if context.teamLibraryTeams.count == 1, let only = context.teamLibraryTeams.first {
            team.append(.command(
                String(localized: "Publish Saved Queries to Team…"),
                .publishSavedQueriesToTeam(teamID: only.id)
            ))
        } else if context.teamLibraryTeams.count > 1 {
            team.append(.submenu(
                title: String(localized: "Publish Saved Queries to Team"),
                items: context.teamLibraryTeams.map { each in
                    .command(String(format: String(localized: "%@…"), each.name), .publishSavedQueriesToTeam(teamID: each.id))
                }
            ))
        }
        if context.hasTeamLibraryConflicts {
            team.append(.command(
                String(localized: "Resolve Team Library Conflicts…"),
                .resolveTeamLibraryConflicts
            ))
        }
        return FavoritesMenuSection(team)
    }
}
