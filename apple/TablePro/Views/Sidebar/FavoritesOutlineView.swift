//
//  FavoritesOutlineView.swift
//  TablePro
//

import AppKit
import SwiftUI

/// Everything the outline needs from `FavoritesTabView`, which keeps owning the row content, the
/// menus and the actions. Only the list container moved to AppKit.
internal struct FavoritesOutlineInput {
    internal let connectionId: UUID
    internal let activeDatabase: String?
    internal let databaseGroups: [FavoriteDatabaseGroup]
    internal let databaseEntityName: String
    internal let databaseEntityNamePlural: String
    internal let isNarrowingDatabases: Bool
    internal let tables: [FavoriteTableRow]
    internal let queryNodes: [FavoriteNode]
    internal let teamQueries: [FavoritesOutlineTeamQuery]
    internal let renamingFolderId: UUID?
    internal let allFolders: [SQLFavoriteFolder]
    internal let teamLibraryTeams: [TeamLibraryTeam]
    internal let hasTeamLibraryConflicts: Bool
    internal var linkedFileGitStates: [UUID: LinkedFileGitState] = [:]
    internal var linkedFolderGitStates: [UUID: LinkedFolderGitMenuState] = [:]
}

internal struct FavoritesOutlineTeamQuery {
    internal let id: String
    internal let name: String
    internal let detail: String?

    internal init(_ query: TeamLibraryQuery) {
        id = query.id
        name = query.name
        detail = query.detail
    }
}

/// Both actions carry the row's own kind rather than the persisted `FavoriteSelection`, because a
/// selection cannot name a Team Library row: those queries live outside the favorites tree and have
/// no `FavoriteNode` to look up.
internal struct FavoritesOutlineActions {
    internal let primaryAction: (FavoritesOutlineNode.Kind) -> Void
    internal let deleteSelection: (FavoritesOutlineNode.Kind) -> Void
    internal let commitRename: (SQLFavoriteFolder, String) -> Void
    // The folder whose rename ended, so the end of one never clears a request made for another.
    internal let cancelRename: (UUID) -> Void
    /// Menu commands go back to the view, because several of them end in a confirmation the view
    /// owns. The menu itself stays a pure function of values either way.
    internal let performMenuCommand: (FavoritesMenuCommand) -> Void
}

/// The Favorites list as an `NSOutlineView`, for dragging a favorite out and in-place rename.
/// Rows stay SwiftUI: AppKit publishes `NSTableCellView.backgroundStyle` into the hosted view's
/// environment, so the row content needs no emphasis plumbing of its own.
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
                allowsMultipleSelection: false,
                rowSizePreference: rowSizePreference
            )
        )
        outlineView.setDraggingSourceOperationMask(.copy, forLocal: false)

        outlineView.dataSource = context.coordinator
        outlineView.delegate = context.coordinator
        outlineView.target = context.coordinator
        outlineView.doubleAction = #selector(FavoritesOutlineCoordinator<Row>.handleDoubleClick)
        outlineView.favoritesCoordinator = context.coordinator

        /// The table owns the menu, so AppKit sets `clickedRow`, draws the clicked-row highlight,
        /// and answers a right-click below the last row. The same shape the object list uses.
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

/// Return commits, Delete removes. `NSOutlineView` routes neither on its own.
internal final class FavoritesNSOutlineView: SidebarOutlineView {
    internal weak var favoritesCoordinator: (any FavoritesOutlineKeyHandling)?

    override internal func insertNewline(_ sender: Any?) {
        favoritesCoordinator?.performPrimaryAction()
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

    override internal func validateUserInterfaceItem(_ item: any NSValidatedUserInterfaceItem) -> Bool {
        switch item.action {
        case #selector(copyPath(_:)):
            return favoritesCoordinator?.selectedFilePath != nil
        case #selector(copyRelativePath(_:)):
            return favoritesCoordinator?.selectedFilePath?.relative != nil
        case #selector(shareQuery(_:)):
            return ShareAvailability.isAvailable && favoritesCoordinator?.selectedShareCommand != nil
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
    func performPrimaryAction()
    func performDelete()
    func performMenuCommand(_ command: FavoritesMenuCommand)
}
