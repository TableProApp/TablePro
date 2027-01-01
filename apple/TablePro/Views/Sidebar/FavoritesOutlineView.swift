//
//  FavoritesOutlineView.swift
//  TablePro
//

import AppKit
import SwiftUI

internal struct FavoritesOutlineInput {
    internal let connectionId: UUID
    internal let activeDatabase: String?
    internal let databaseGroups: [FavoriteDatabaseGroup]
    internal let databaseEntityName: String
    internal let databaseEntityNamePlural: String
    // A filter opens every folder it keeps, and what is opened or closed meanwhile isn't saved.
    internal let isFiltering: Bool
    internal let tables: [FavoriteTableRow]
    internal let queryNodes: [FavoriteNode]
    internal let teamSections: [TeamLibrarySection]
    internal let renamingFolderId: UUID?
    internal let allFolders: [SQLFavoriteFolder]
    internal let teamLibraryTeams: [TeamLibraryTeam]
    internal let hasTeamLibraryConflicts: Bool
    internal var linkedFileGitStates: [UUID: LinkedFileGitState] = [:]
    internal var linkedFolderGitStates: [UUID: LinkedFolderGitMenuState] = [:]
    internal var moveRules = QueryMoveRules()
    internal var historyVaultIDs: Set<String> = []
    // My Queries keeps its header with no rows, so a team's first query has somewhere to be dropped.
    internal var showsEmptyQueries = false
}

internal struct FavoritesOutlineActions {
    internal let primaryAction: (FavoritesOutlineNode.Kind) -> Void
    internal let deleteSelection: (FavoritesOutlineNode.Kind) -> Void
    internal let commitRename: (SQLFavoriteFolder, String) -> Void
    // The folder whose rename ended, so the end of one never clears a request made for another.
    internal let cancelRename: (UUID) -> Void
    internal let performMenuCommand: (FavoritesMenuCommand) -> Void
    internal var moveQueries: (QueryMoveRequest, UndoManager?, NSWindow?) -> Void = { _, _, _ in }
}

internal struct FavoritesOutlineView<Row: View>: NSViewRepresentable {
    internal let input: FavoritesOutlineInput
    @Binding internal var selection: FavoriteSelection?
    internal let rowSizePreference: SidebarRowSizePreference
    internal let actions: FavoritesOutlineActions
    @ViewBuilder internal let row: (FavoritesOutlineNode) -> Row

    internal func makeCoordinator() -> FavoritesOutlineCoordinator<Row> {
        FavoritesOutlineCoordinator(owner: self)
    }

    internal func makeNSView(context: Context) -> NSScrollView {
        let outlineView = FavoritesNSOutlineView()
        let scrollView = SidebarOutlineScaffold.makeScrollView(
            outlineView: outlineView,
            configuration: SidebarOutlineScaffold.Configuration(
                columnIdentifier: "FavoritesColumn",
                allowsMultipleSelection: true,
                rowSizePreference: rowSizePreference
            )
        )
        outlineView.setDraggingSourceOperationMask(.copy, forLocal: false)
        outlineView.registerForDraggedTypes([.tableProSavedQuery])

        outlineView.dataSource = context.coordinator
        outlineView.delegate = context.coordinator
        outlineView.target = context.coordinator
        outlineView.setAccessibilityLabel(String(localized: "Saved Queries"))
        outlineView.doubleAction = #selector(FavoritesOutlineCoordinator<Row>.handleDoubleClick)
        outlineView.favoritesCoordinator = context.coordinator

        let menu = NSMenu()
        menu.delegate = context.coordinator
        outlineView.menu = menu

        context.coordinator.attach(outlineView: outlineView)
        return scrollView
    }

    internal func updateNSView(_ scrollView: NSScrollView, context: Context) {
        SidebarOutlineScaffold.applyRowSize(rowSizePreference, to: scrollView)
        context.coordinator.update(owner: self)
    }
}

internal final class FavoritesNSOutlineView: SidebarOutlineView {
    internal weak var favoritesCoordinator: (any FavoritesOutlineKeyHandling)?

    override internal func insertNewline(_ sender: Any?) {
        favoritesCoordinator?.performPrimaryAction()
    }

    override internal func selectFirstMatch() -> Bool {
        favoritesCoordinator?.selectFirstMatch() ?? false
    }

    override internal func deleteBackward(_ sender: Any?) {
        favoritesCoordinator?.performDelete()
    }

    override internal func deleteForward(_ sender: Any?) {
        favoritesCoordinator?.performDelete()
    }

    @objc internal func copyPath(_ sender: Any?) {
        guard let path = favoritesCoordinator?.selectedFilePath else { return }
        favoritesCoordinator?.performMenuCommand(.copyPath(path.absolute))
    }

    @objc internal func copyRelativePath(_ sender: Any?) {
        guard let relative = favoritesCoordinator?.selectedFilePath?.relative else { return }
        favoritesCoordinator?.performMenuCommand(.copyRelativePath(relative))
    }

    // File > Share Query… on the selected saved query, ahead of the window's editor.
    @objc internal func shareQuery(_ sender: Any?) {
        guard let command = favoritesCoordinator?.selectedShareCommand else { return }
        favoritesCoordinator?.performMenuCommand(command)
    }

    // Query > Saved Query, on the selected rows.
    @objc internal func editSavedQuery(_ sender: Any?) {
        perform(.edit)
    }

    @objc internal func showSavedQueryHistory(_ sender: Any?) {
        perform(.showHistory)
    }

    @objc internal func copyToMyQueries(_ sender: Any?) {
        perform(.copyToMyQueries)
    }

    @objc internal func moveSavedQueries(_ sender: Any?) {
        guard let place = Self.destination(of: sender) else { return }
        perform(.move(place))
    }

    @objc internal func showMoveStatus(_ sender: Any?) {
        perform(.showMoveStatus)
    }

    @objc internal func cancelMove(_ sender: Any?) {
        perform(.cancelMove)
    }

    private func perform(_ action: SavedQueryAction) {
        guard let command = favoritesCoordinator?.command(for: action) else { return }
        favoritesCoordinator?.performMenuCommand(command)
    }

    private func canPerform(_ action: SavedQueryAction?) -> Bool {
        action.flatMap { favoritesCoordinator?.command(for: $0) } != nil
    }

    private static func destination(of sender: Any?) -> QueryPlace? {
        ((sender as? NSMenuItem)?.representedObject as? SavedQueryDestination)?.place
    }

    override internal func validateUserInterfaceItem(_ item: any NSValidatedUserInterfaceItem) -> Bool {
        switch item.action {
        case #selector(copyPath(_:)):
            return favoritesCoordinator?.selectedFilePath != nil
        case #selector(copyRelativePath(_:)):
            return favoritesCoordinator?.selectedFilePath?.relative != nil
        case #selector(shareQuery(_:)):
            return ShareAvailability.isAvailable && favoritesCoordinator?.selectedShareCommand != nil
        case #selector(editSavedQuery(_:)):
            return canPerform(.edit)
        case #selector(showSavedQueryHistory(_:)):
            return canPerform(.showHistory)
        case #selector(copyToMyQueries(_:)):
            return canPerform(.copyToMyQueries)
        case #selector(moveSavedQueries(_:)):
            return canPerform(Self.destination(of: item).map(SavedQueryAction.move))
        case #selector(showMoveStatus(_:)):
            return canPerform(.showMoveStatus)
        case #selector(cancelMove(_:)):
            return canPerform(.cancelMove)
        default:
            return super.validateUserInterfaceItem(item)
        }
    }
}

@MainActor
internal protocol FavoritesOutlineKeyHandling: AnyObject {
    var selectedFilePath: FavoriteFilePath? { get }
    // Share… for the selected saved query or linked file, nil for anything else.
    var selectedShareCommand: FavoritesMenuCommand? { get }
    // What a Query > Saved Query command does to the selected rows; nil dims it.
    func command(for action: SavedQueryAction) -> FavoritesMenuCommand?
    func performPrimaryAction()
    func performDelete()
    func performMenuCommand(_ command: FavoritesMenuCommand)
    func selectFirstMatch() -> Bool
    // The selected row's commands, for the sidebar's Actions button.
    func fillActionsMenu(_ menu: NSMenu)
}
