//
//  TeamLibraryTree.swift
//  TablePro
//

import Foundation
import TableProFFI
import TableProUtilities

internal struct TeamLibraryNode: Equatable, Identifiable {
    internal enum Content: Equatable {
        case query(TeamLibraryQuery)
        case folder(TeamLibraryFolder)
    }

    internal let content: Content
    // False while the team's plan takes no changes, whatever the person's role.
    internal let canEdit: Bool
    internal var mark: QueryMoveMark?
    internal var children: [TeamLibraryNode] = []

    internal var rowID: String {
        switch content {
        case .query(let query): query.rowID
        case .folder(let folder): folder.rowID
        }
    }

    internal var id: String {
        switch content {
        case .query(let query): FavoritesOutlineNode.teamQueryId(query.rowID)
        case .folder(let folder): FavoritesOutlineNode.teamFolderId(folder.rowID)
        }
    }

    internal var name: String {
        switch content {
        case .query(let query): query.name
        case .folder(let folder): folder.name
        }
    }

    internal var teamID: String {
        switch content {
        case .query(let query): query.teamID
        case .folder(let folder): folder.teamID
        }
    }

    internal var folderID: String? {
        switch content {
        case .query(let query): query.folderID
        case .folder(let folder): folder.parentID
        }
    }

    internal var key: QueryItemKey {
        switch content {
        case .query(let query): QueryItemKey(kind: .query, id: query.id)
        case .folder(let folder): QueryItemKey(kind: .folder, id: folder.id)
        }
    }

    internal var query: TeamLibraryQuery? {
        guard case .query(let query) = content else { return nil }
        return query
    }

    internal var isFolder: Bool { query == nil }

    // Beside the name: where a move of it stands, else who last changed it.
    @MainActor internal var detail: String? {
        if let mark { return QueryMoveText.label(for: mark) }
        return query?.lastWriter
    }
}

internal struct TeamLibrarySection: Equatable {
    internal let teamID: String
    internal let title: String
    internal let nodes: [TeamLibraryNode]
}

internal enum TeamLibraryTree {
    internal struct Input {
        var content: TeamLibraryContent
        var moves = QueryMoveList()
        // Shown with no rows too, so a first query has somewhere to be dropped.
        var moveTeams: [TeamLibraryTeam] = []
        var editableTeamIDs: Set<String> = []
        var searchText = ""
        // Each vault then shows under its own name, also when only one has something to show.
        var hasVaults = false
        // The one that holds the window's connection, which comes first.
        var openVaultID: String?
        var teamName: (String) -> String?
    }

    internal static func sections(_ input: Input) -> [TeamLibrarySection] {
        let search = SidebarNameQuery(input.searchText)
        var teamIDs = Set(input.content.queries.map(\.teamID)).union(input.content.folders.map(\.teamID))
        if search.isEmpty {
            teamIDs.formUnion(input.moveTeams.map(\.id))
        }
        var shown: [TeamLibrarySection] = []
        for teamID in teamIDs {
            let all = nodes(of: teamID, input)
            let found = search.isEmpty ? all : filter(all, by: search)
            guard search.isEmpty || !found.isEmpty else { continue }
            let name = input.teamName(teamID) ?? String(localized: "Unnamed team")
            shown.append(TeamLibrarySection(teamID: teamID, title: name, nodes: found))
        }
        if !input.hasVaults, shown.count == 1, let only = shown.first {
            return [TeamLibrarySection(teamID: only.teamID, title: String(localized: "Team Library"), nodes: only.nodes)]
        }
        return shown.sorted { left, right in
            if input.hasVaults, (left.teamID == input.openVaultID) != (right.teamID == input.openVaultID) {
                return left.teamID == input.openVaultID
            }
            let leftName = left.title.localizedLowercase
            let rightName = right.title.localizedLowercase
            return leftName == rightName ? left.teamID < right.teamID : leftName < rightName
        }
    }

    private static func nodes(of teamID: String, _ input: Input) -> [TeamLibraryNode] {
        let place = QueryPlace.team(teamID)
        let canEdit = input.editableTeamIDs.contains(teamID)
        let folders = input.content.folders.filter { $0.teamID == teamID }
        let queries = input.content.queries.filter {
            $0.teamID == teamID && !input.moves.hides(QueryItemKey(kind: .query, id: $0.id), in: place)
        }
        let parents = Dictionary(folders.map { ($0.id, $0.parentID) }, uniquingKeysWith: { first, _ in first })

        func children(of parent: String?) -> [TeamLibraryNode] {
            folders.filter { home(of: $0, parents: parents) == parent }.compactMap { folder in
                let key = QueryItemKey(kind: .folder, id: folder.id)
                let held = children(of: folder.id)
                // It leaves last, so it stays while anything in it does.
                guard !held.isEmpty || !input.moves.hides(key, in: place) else { return nil }
                return TeamLibraryNode(
                    content: .folder(folder),
                    canEdit: canEdit,
                    mark: input.moves.mark(for: key, in: place),
                    children: held
                )
            } + queries.filter { query in query.folderID.flatMap { parents[$0] == nil ? nil : $0 } == parent }.map { query in
                TeamLibraryNode(
                    content: .query(query),
                    canEdit: canEdit,
                    mark: input.moves.mark(for: QueryItemKey(kind: .query, id: query.id), in: place)
                )
            }
        }
        return children(of: nil)
    }

    // The root for a folder whose parent isn't here, or whose parents lead back to it.
    private static func home(of folder: TeamLibraryFolder, parents: [String: String?]) -> String? {
        guard let parent = folder.parentID, parents[parent] != nil else { return nil }
        var seen: Set<String> = [folder.id]
        var cursor: String? = parent
        while let id = cursor {
            guard seen.insert(id).inserted else { return nil }
            cursor = parents[id] ?? nil
        }
        return parent
    }

    private static func filter(_ nodes: [TeamLibraryNode], by search: SidebarNameQuery) -> [TeamLibraryNode] {
        nodes.compactMap { node in
            var kept = node
            kept.children = filter(node.children, by: search)
            let matches = search.tier(of: node.name) != nil || node.query.map { search.tier(of: $0.query) != nil } == true
            return matches || !kept.children.isEmpty ? kept : nil
        }
    }
}

internal extension QueryMoveList {
    // My Queries without the copies a move is taking out of it. A folder leaves last, so it stays while anything in it does.
    func visible(_ nodes: [FavoriteNode]) -> [FavoriteNode] {
        guard !entries.isEmpty else { return nodes }
        return nodes.flatMap { node -> [FavoriteNode] in
            switch node.content {
            case .favorite(let favorite):
                return hides(QueryItemKey(kind: .query, id: favorite.id.uuidString), in: .myQueries) ? [] : [node]
            case .folder(let folder):
                let children = visible(node.children ?? [])
                guard !children.isEmpty || !hides(QueryItemKey(kind: .folder, id: folder.id.uuidString), in: .myQueries) else {
                    return []
                }
                return [.folder(folder, children: children)]
            case .linkedFavorite, .linkedFolder, .linkedSubfolder:
                return [node]
            }
        }
    }
}
