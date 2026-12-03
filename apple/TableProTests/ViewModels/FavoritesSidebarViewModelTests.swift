import Combine
import Foundation
import TableProPluginKit
import TableProTestSupport
import Testing

@testable import TablePro

struct FavoriteNodeTests {
    // MARK: - Helpers

    private func makeFavorite(
        id: UUID = UUID(),
        name: String = "Test",
        query: String = "SELECT 1",
        keyword: String? = nil,
        folderId: UUID? = nil
    ) -> SQLFavorite {
        SQLFavorite(id: id, name: name, query: query, keyword: keyword, folderId: folderId)
    }

    private func makeFolder(
        id: UUID = UUID(),
        name: String = "Folder",
        parentId: UUID? = nil
    ) -> SQLFavoriteFolder {
        SQLFavoriteFolder(id: id, name: name, parentId: parentId)
    }

    // MARK: - Tree Node IDs

    @Test("Favorite node ID has 'fav-' prefix")
    func favoriteNodeId() {
        let fav = makeFavorite()
        let node = FavoriteNode.favorite(fav)
        #expect(node.id == "fav-\(fav.id)")
    }

    @Test("Folder node ID has 'folder-' prefix")
    func folderNodeId() {
        let folder = makeFolder()
        let node = FavoriteNode.folder(folder, children: [])
        #expect(node.id == "folder-\(folder.id)")
    }

    // MARK: - Disabled linked folders

    @Test("A disabled linked folder keeps a row so its Enable command stays reachable")
    func disabledLinkedFolderIsALeafRow() {
        let folder = LinkedSQLFolder(path: "~/queries")
        let node = FavoriteNode.disabledLinkedFolder(folder)

        #expect(node.asLinkedFolder?.id == folder.id)
        #expect(node.isFolder == false)
    }

    @Test("Enabling a linked folder does not change its node ID")
    func disabledLinkedFolderKeepsItsIdentity() {
        var folder = LinkedSQLFolder(path: "~/queries")
        folder.isEnabled = false
        let disabled = FavoriteNode.disabledLinkedFolder(folder)

        folder.isEnabled = true
        let enabled = FavoriteNode.linkedFolder(folder, children: [])

        #expect(disabled.id == enabled.id)
    }

    // MARK: - File paths

    private func linkedFile(_ relativePath: String, in folder: LinkedSQLFolder) -> LinkedSQLFavorite {
        LinkedSQLFavorite(
            folderId: folder.id,
            fileURL: folder.expandedURL.appendingPathComponent(relativePath),
            relativePath: relativePath,
            name: (relativePath as NSString).lastPathComponent,
            mtime: Date(),
            fileSize: 1
        )
    }

    @MainActor
    @Test("Each linked subfolder knows its own path under the linked folder")
    func linkedSubfoldersCarryTheirPaths() throws {
        let folder = LinkedSQLFolder(path: "/tmp/queries")
        let tree = FavoritesSidebarViewModel.linkedTree(
            files: [linkedFile("reports/2026/daily.sql", in: folder)],
            in: folder
        )

        let reports = try #require(tree.first)
        let year = try #require(reports.children?.first)
        let daily = try #require(year.children?.first)

        #expect(reports.content.filePath == FavoriteFilePath(absolute: "/tmp/queries/reports", relative: "reports"))
        #expect(year.content.filePath == FavoriteFilePath(absolute: "/tmp/queries/reports/2026", relative: "reports/2026"))
        #expect(daily.content.filePath == FavoriteFilePath(
            absolute: "/tmp/queries/reports/2026/daily.sql",
            relative: "reports/2026/daily.sql"
        ))
    }

    @Test("A linked folder's root has an absolute path and no relative one")
    func linkedFolderRootPath() {
        let folder = LinkedSQLFolder(path: "~/queries")
        let node = FavoriteNode.linkedFolder(folder, children: [])

        #expect(node.content.filePath == FavoriteFilePath(absolute: NSHomeDirectory() + "/queries", relative: nil))
    }

    @Test("Saved queries and their folders have no file path")
    func storedNodesHaveNoPath() {
        #expect(FavoriteNode.favorite(makeFavorite()).content.filePath == nil)
        #expect(FavoriteNode.folder(makeFolder(), children: []).content.filePath == nil)
    }

    // MARK: - collectFavorites

    @Test("collectFavorites from flat list")
    func collectFromFlat() {
        let fav1 = makeFavorite(name: "A")
        let fav2 = makeFavorite(name: "B")
        let nodes: [FavoriteNode] = [.favorite(fav1), .favorite(fav2)]

        let collected = nodes.collectFavorites()
        #expect(collected.count == 2)
        #expect(collected.contains { $0.id == fav1.id })
        #expect(collected.contains { $0.id == fav2.id })
    }

    @Test("collectFavorites from nested folders")
    func collectFromNested() {
        let fav1 = makeFavorite(name: "Root Fav")
        let fav2 = makeFavorite(name: "In Folder")
        let fav3 = makeFavorite(name: "In Subfolder")

        let subfolder = FavoriteNode.folder(
            makeFolder(name: "Sub"),
            children: [.favorite(fav3)]
        )
        let folder = FavoriteNode.folder(
            makeFolder(name: "Parent"),
            children: [.favorite(fav2), subfolder]
        )
        let nodes: [FavoriteNode] = [.favorite(fav1), folder]

        let collected = nodes.collectFavorites()
        #expect(collected.count == 3)
        #expect(collected.contains { $0.id == fav1.id })
        #expect(collected.contains { $0.id == fav2.id })
        #expect(collected.contains { $0.id == fav3.id })
    }

    @Test("collectFavorites from empty tree")
    func collectFromEmpty() {
        let collected = [FavoriteNode]().collectFavorites()
        #expect(collected.isEmpty)
    }

    @Test("collectFavorites from folders only (no favorites)")
    func collectFromFoldersOnly() {
        let folder = FavoriteNode.folder(makeFolder(), children: [])
        let collected = [folder].collectFavorites()
        #expect(collected.isEmpty)
    }

    // MARK: - Delete Selection Matching

    @Test("Selected favorite IDs match collectFavorites output")
    func selectionMatching() {
        let fav1 = makeFavorite(name: "A")
        let fav2 = makeFavorite(name: "B")
        let fav3 = makeFavorite(name: "C")

        let folder = FavoriteNode.folder(
            makeFolder(),
            children: [.favorite(fav2)]
        )
        let nodes: [FavoriteNode] = [.favorite(fav1), folder, .favorite(fav3)]

        let selectedIds: Set<String> = ["fav-\(fav1.id)", "fav-\(fav2.id)"]

        let allFavorites = nodes.collectFavorites()
        let toDelete = allFavorites.filter { selectedIds.contains("fav-\($0.id)") }

        #expect(toDelete.count == 2)
        #expect(toDelete.contains { $0.id == fav1.id })
        #expect(toDelete.contains { $0.id == fav2.id })
        #expect(!toDelete.contains { $0.id == fav3.id })
    }

    @Test("Folder selection IDs are excluded from favorite deletion")
    func folderSelectionExcluded() {
        let fav = makeFavorite()
        let folder = makeFolder()
        let nodes: [FavoriteNode] = [
            .favorite(fav),
            .folder(folder, children: [])
        ]

        let selectedIds: Set<String> = ["folder-\(folder.id)"]

        let allFavorites = nodes.collectFavorites()
        let toDelete = allFavorites.filter { selectedIds.contains("fav-\($0.id)") }

        #expect(toDelete.isEmpty)
    }

    @Test("Mixed selection of favorites and folders only deletes favorites")
    func mixedSelection() {
        let fav1 = makeFavorite(name: "A")
        let fav2 = makeFavorite(name: "B")
        let folder = makeFolder()

        let nodes: [FavoriteNode] = [
            .favorite(fav1),
            .folder(folder, children: [.favorite(fav2)])
        ]

        let selectedIds: Set<String> = [
            "fav-\(fav1.id)",
            "folder-\(folder.id)",
            "fav-\(fav2.id)"
        ]

        let allFavorites = nodes.collectFavorites()
        let toDelete = allFavorites.filter { selectedIds.contains("fav-\($0.id)") }

        #expect(toDelete.count == 2)
        #expect(toDelete.contains { $0.id == fav1.id })
        #expect(toDelete.contains { $0.id == fav2.id })
    }

    // MARK: - Filtering

    @Test("Filter tree by name")
    func filterByName() {
        let fav1 = makeFavorite(name: "User Report")
        let fav2 = makeFavorite(name: "Sales Data")
        let nodes: [FavoriteNode] = [.favorite(fav1), .favorite(fav2)]

        let filtered = FavoritesTreeFilter.filterTree(nodes, searchText: "user")
        #expect(filtered.count == 1)
        if let first = filtered.first?.asFavorite {
            #expect(first.id == fav1.id)
        }
    }

    @Test("Filter tree ignores accents and surrounding spaces, like the table rows beside it")
    func filterFoldsAccentsAndTrims() {
        let fav1 = makeFavorite(name: "Café report")
        let fav2 = makeFavorite(name: "Sales Data")
        let nodes: [FavoriteNode] = [.favorite(fav1), .favorite(fav2)]

        #expect(FavoritesTreeFilter.filterTree(nodes, searchText: "cafe").compactMap(\.asFavorite?.id) == [fav1.id])
        #expect(FavoritesTreeFilter.filterTree(nodes, searchText: "report ").compactMap(\.asFavorite?.id) == [fav1.id])
        #expect(FavoritesTreeFilter.filterTree(nodes, searchText: " ").count == 2)
    }

    @Test("Filter tree by keyword")
    func filterByKeyword() {
        let fav1 = makeFavorite(name: "A", keyword: "usr")
        let fav2 = makeFavorite(name: "B", keyword: "sls")
        let nodes: [FavoriteNode] = [.favorite(fav1), .favorite(fav2)]

        let filtered = FavoritesTreeFilter.filterTree(nodes, searchText: "usr")
        #expect(filtered.count == 1)
    }

    @Test("Filter tree by query text")
    func filterByQuery() {
        let fav1 = makeFavorite(name: "A", query: "SELECT * FROM large_table")
        let fav2 = makeFavorite(name: "B", query: "INSERT INTO logs")
        let nodes: [FavoriteNode] = [.favorite(fav1), .favorite(fav2)]

        let filtered = FavoritesTreeFilter.filterTree(nodes, searchText: "large_table")
        #expect(filtered.count == 1)
    }

    @Test("Filter tree preserves folder with matching children")
    func filterPreservesFolder() {
        let fav = makeFavorite(name: "Matching Item")
        let folder = makeFolder(name: "Unrelated Folder")
        let nodes: [FavoriteNode] = [
            .folder(folder, children: [.favorite(fav)])
        ]

        let filtered = FavoritesTreeFilter.filterTree(nodes, searchText: "matching")
        #expect(filtered.count == 1)
        if let first = filtered.first, let children = first.children {
            #expect(children.count == 1)
        }
    }

    // MARK: - autoName

    @Test("autoName extracts comment text")
    func autoNameFromComment() {
        let name = SQLFavorite.autoName(from: "-- Get active users\nSELECT * FROM users WHERE active = 1")
        #expect(name == "Get active users")
    }

    @Test("autoName uses first non-empty line when no comment")
    func autoNameFromFirstLine() {
        let name = SQLFavorite.autoName(from: "SELECT * FROM orders")
        #expect(name == "SELECT * FROM orders")
    }

    @Test("autoName truncates to 50 characters")
    func autoNameTruncation() {
        let longQuery = String(repeating: "A", count: 100)
        let name = SQLFavorite.autoName(from: longQuery)
        #expect((name as NSString).length == 50)
    }

    @Test("autoName returns Untitled for empty input")
    func autoNameEmpty() {
        let name = SQLFavorite.autoName(from: "")
        #expect(name == String(localized: "Untitled"))
    }

    @Test("autoName skips empty comment lines")
    func autoNameSkipsEmptyComment() {
        let name = SQLFavorite.autoName(from: "--\nSELECT 1")
        #expect(name == "SELECT 1")
    }

    // MARK: - collectFolders

    @Test("collectFolders gathers all folders from tree")
    func collectFoldersFromTree() {
        let folder1 = makeFolder(name: "A")
        let folder2 = makeFolder(name: "B")
        let fav = makeFavorite()

        let nodes: [FavoriteNode] = [
            .folder(folder1, children: [
                .folder(folder2, children: []),
                .favorite(fav)
            ])
        ]

        let folders = nodes.collectFolders()
        #expect(folders.count == 2)
        #expect(folders.contains { $0.id == folder1.id })
        #expect(folders.contains { $0.id == folder2.id })
    }
}

/// The view model publishes the Favorites tab's whole Queries tree, but that tree
/// lives in a cache of its own, and SwiftUI hears only the object a property wrapper names.
@MainActor
struct FavoritesSidebarCacheObservationTests {
    /// Returns on a timeout too, so the case's own expectation reports the missing signal.
    private func waitForEmission(from counter: EmissionCounter) async {
        _ = try? await waitUntil(timeout: .seconds(5)) { !counter.emissions.isEmpty }
    }

    @MainActor
    private final class EmissionCounter {
        private(set) var emissions: [Void] = []
        private var cancellable: AnyCancellable?

        init(watching viewModel: FavoritesSidebarViewModel) {
            cancellable = viewModel.objectWillChange.sink { [weak self] _ in
                self?.emissions.append(())
            }
        }
    }

    @Test("The view model republishes when its cache finishes loading")
    func republishesWhenTheInitialLoadLands() async {
        let connectionId = UUID()
        defer { ConnectionDataCache.removeConnection(connectionId) }
        let viewModel = FavoritesSidebarViewModel(connectionId: connectionId)
        let counter = EmissionCounter(watching: viewModel)

        await waitForEmission(from: counter)

        #expect(viewModel.isInitialLoadComplete)
        #expect(counter.emissions.isEmpty == false, "The tab renders from this signal, so a finished load has to send one")
    }

    @Test("The view model republishes when favorites change elsewhere in the app")
    func republishesWhenFavoritesChange() async {
        let connectionId = UUID()
        defer { ConnectionDataCache.removeConnection(connectionId) }
        let viewModel = FavoritesSidebarViewModel(connectionId: connectionId)
        let cache = ConnectionDataCache.shared(for: connectionId)
        let counter = EmissionCounter(watching: viewModel)
        cache.commit(ConnectionFavoritesSnapshot(), generation: cache.nextRefreshGeneration())

        #expect(counter.emissions.isEmpty == false, "Saving a favorite from the editor has to reach an open sidebar")
    }

    @Test("A cache change invalidates the tree the next read rebuilds")
    func aCacheChangeInvalidatesTheTree() {
        let connectionId = UUID()
        defer { ConnectionDataCache.removeConnection(connectionId) }
        let viewModel = FavoritesSidebarViewModel(connectionId: connectionId)
        let cache = ConnectionDataCache.shared(for: connectionId)
        cache.commit(
            ConnectionFavoritesSnapshot(folders: [SQLFavoriteFolder(name: "Reports")]),
            generation: cache.nextRefreshGeneration()
        )
        #expect(viewModel.nodes.count == 1)

        cache.commit(ConnectionFavoritesSnapshot(), generation: cache.nextRefreshGeneration())

        #expect(viewModel.nodes.isEmpty)
    }

    /// A connection fetches its own folders plus every global one, so a folder
    /// belonging to another connection never arrives. The global query inside it does, and used to
    /// be drawn at no level at all: present in storage, in the Quick Switcher and in AI chat, and
    /// missing from the sidebar.
    @Test("A global query whose folder belongs to another connection is listed at the root")
    func aGlobalQueryOutlivesAFolderThisConnectionCannotSee() {
        let connectionId = UUID()
        defer { ConnectionDataCache.removeConnection(connectionId) }
        let viewModel = FavoritesSidebarViewModel(connectionId: connectionId)
        let cache = ConnectionDataCache.shared(for: connectionId)
        let stranded = SQLFavorite(
            name: "Daily counts",
            query: "SELECT count(*) FROM orders",
            folderId: UUID(),
            connectionId: nil
        )

        cache.commit(
            ConnectionFavoritesSnapshot(folders: [], favorites: [stranded]),
            generation: cache.nextRefreshGeneration()
        )
        let rootFavoriteIds = viewModel.nodes.compactMap { $0.asFavorite?.id }

        #expect(rootFavoriteIds == [stranded.id])
    }

    @Test("A global query is still listed inside a global folder the connection can see")
    func aGlobalQueryStaysInAGlobalFolder() {
        let connectionId = UUID()
        defer { ConnectionDataCache.removeConnection(connectionId) }
        let viewModel = FavoritesSidebarViewModel(connectionId: connectionId)
        let cache = ConnectionDataCache.shared(for: connectionId)
        let folder = SQLFavoriteFolder(name: "Reports", connectionId: nil)
        let nested = SQLFavorite(
            name: "Daily counts",
            query: "SELECT count(*) FROM orders",
            folderId: folder.id,
            connectionId: nil
        )

        cache.commit(
            ConnectionFavoritesSnapshot(folders: [folder], favorites: [nested]),
            generation: cache.nextRefreshGeneration()
        )

        let folderChildren = viewModel.nodes.first.flatMap { $0.children } ?? []
        let rootFolderIds = viewModel.nodes.compactMap { $0.asFolder?.id }
        let rootFavoriteIds = viewModel.nodes.compactMap { $0.asFavorite?.id }
        let nestedFavoriteIds = folderChildren.compactMap { $0.asFavorite?.id }

        #expect(rootFolderIds == [folder.id])
        #expect(rootFavoriteIds.isEmpty)
        #expect(nestedFavoriteIds == [nested.id])
    }
}
