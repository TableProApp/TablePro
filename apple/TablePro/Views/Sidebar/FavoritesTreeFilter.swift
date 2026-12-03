//
//  FavoritesTreeFilter.swift
//  TablePro
//

import Foundation
import TableProUtilities

// A folder survives when its own name matches or anything under it does, so a hit never sits under a collapsed,
// empty-looking ancestor. Matching is the sidebar's: trimmed, case and accent insensitive.
internal enum FavoritesTreeFilter {
    internal static func filterTree(_ items: [FavoriteNode], searchText: String) -> [FavoriteNode] {
        let query = SidebarNameQuery(searchText)
        guard !query.isEmpty else { return items }
        return filterTree(items, query: query)
    }

    private static func filterTree(_ items: [FavoriteNode], query: SidebarNameQuery) -> [FavoriteNode] {
        items.compactMap { node in
            switch node.content {
            case .favorite(let fav):
                if query.matches(fav.name) || query.matches(fav.keyword) || query.matches(fav.query) {
                    return node
                }
                return nil
            case .folder(let folder):
                let filteredChildren = filterTree(node.children ?? [], query: query)
                if !filteredChildren.isEmpty || query.matches(folder.name) {
                    return .folder(folder, children: filteredChildren)
                }
                return nil
            case .linkedFavorite(let linked):
                if query.matches(linked.name) || query.matches(linked.keyword) || query.matches(linked.relativePath) {
                    return node
                }
                return nil
            case .linkedFolder(let folder):
                let filteredChildren = filterTree(node.children ?? [], query: query)
                if !filteredChildren.isEmpty || query.matches(folder.name) {
                    return .linkedFolder(folder, children: filteredChildren)
                }
                return nil
            case .linkedSubfolder(let folderId, let displayName, let pathPrefix, let url):
                let filteredChildren = filterTree(node.children ?? [], query: query)
                if !filteredChildren.isEmpty || query.matches(displayName) {
                    return .linkedSubfolder(
                        folderId: folderId,
                        displayName: displayName,
                        pathPrefix: pathPrefix,
                        url: url,
                        children: filteredChildren
                    )
                }
                return nil
            }
        }
    }
}

private extension SidebarNameQuery {
    func matches(_ candidate: String?) -> Bool {
        guard let candidate else { return false }
        return tier(of: candidate) != nil
    }
}
