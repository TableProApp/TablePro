//
//  FavoritesSidebarViewModel+LinkedFolders.swift
//  TablePro
//

import AppKit
import Foundation
import TableProImport
import TableProPluginKit

/// Linked SQL folders are files on disk, so managing them is storage work rather than view work.
/// It lived in `FavoritesTabView` alongside the rows it drew, which meant the view owned an
/// `NSOpenPanel`, two storage classes and the folder watcher.
extension FavoritesSidebarViewModel {
    internal enum AddFolderOutcome: Equatable {
        case added
        case reEnabled
        case alreadyLinked(folderId: UUID)
    }

    internal func startWatchingLinkedFolders() {
        SQLFolderWatcher.shared.start()
        LinkedFolderGitStatusStore.shared.start()
    }

    internal func reloadLinkedFolders() {
        SQLFolderWatcher.shared.reload()
    }

    internal func setLinkedFolder(_ folder: LinkedSQLFolder, enabled: Bool) {
        var updated = folder
        updated.isEnabled = enabled
        LinkedSQLFolderStorage.shared.updateFolder(updated)
        SQLFolderWatcher.shared.reload()
    }

    internal func removeLinkedFolder(_ folder: LinkedSQLFolder) {
        LinkedSQLFolderStorage.shared.removeFolder(folder)
        SQLFolderWatcher.shared.reload()
    }

    @discardableResult
    internal func addLinkedFolder(at url: URL) -> AddFolderOutcome {
        let path = PathPortability.contractHome(url.path)
        guard let existing = LinkedSQLFolderStorage.shared.loadFolders().first(where: { $0.path == path }) else {
            LinkedSQLFolderStorage.shared.addFolder(LinkedSQLFolder(path: path))
            SQLFolderWatcher.shared.reload()
            return .added
        }
        guard existing.isEnabled else {
            setLinkedFolder(existing, enabled: true)
            return .reEnabled
        }
        return .alreadyLinked(folderId: existing.id)
    }

    // A folder already linked is selected instead of added twice.
    internal func chooseLinkedFolder() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = false
        panel.message = String(localized: "Choose a folder containing .sql files")

        guard let window = AlertHelper.resolveWindow(nil) else { return }
        panel.beginSheetModal(for: window) { [weak self] response in
            guard response == .OK, let url = panel.url else { return }
            MainActor.assumeIsolated {
                guard let self, case .alreadyLinked(let folderId) = self.addLinkedFolder(at: url),
                      let row = self.nodes.first(where: { $0.asLinkedFolder?.id == folderId })
                else { return }
                SharedSidebarState.forConnection(self.connectionId).selectedFavorite = .node(id: row.id)
            }
        }
    }

    // The navigator's Add menu and the list's own menus create through here.
    @discardableResult
    internal func performCreation(_ command: FavoritesMenuCommand, coordinator: MainContentCoordinator?) -> Bool {
        switch command {
        case .newQuery:
            coordinator?.commandActions?.newTab()
        case .newFavorite(let folderId):
            createFavorite(folderId: folderId)
        case .newFolder(let parentId):
            createFolder(parentId: parentId)
        case .addLinkedFolder:
            chooseLinkedFolder()
        default:
            return false
        }
        return true
    }

    internal func revealLinkedFolder(_ folder: LinkedSQLFolder) {
        NSWorkspace.shared.activateFileViewerSelecting([folder.expandedURL])
    }

    internal func favoriteTables(for connectionId: UUID) -> [FavoriteTablesStorage.FavoriteEntry] {
        FavoriteTablesStorage.shared.favorites(for: connectionId).sorted { $0.name < $1.name }
    }

    internal func removeTableFavorite(_ entry: FavoriteTablesStorage.FavoriteEntry) {
        FavoriteTablesStorage.shared.removeFavorite(
            name: entry.name, schema: entry.schema, database: entry.database, connectionId: entry.connectionId
        )
    }
}
