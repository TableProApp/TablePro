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
        var teamName: (String) -> String?
    }

    internal static func sections(_ input: Input) -> [TeamLibrarySection] {
        let search = SidebarNameQuery(input.searchText)
        var teamIDs = Set(input.content.queries.map(\.teamID)).union(input.content.folders.map(\.teamID))
        if search.isEmpty {
            teamIDs.formUnion(input.moveTeams.map(\.id))
        }
        let shown = teamIDs
            .map { teamID in (id: teamID, name: input.teamName(teamID) ?? String(localized: "Unnamed team"), nodes: nodes(of: teamID, input)) }
            .map { ($0.id, $0.name, search.isEmpty ? $0.nodes : filter($0.nodes, by: search)) }
            .filter { search.isEmpty || !$0.2.isEmpty }
            .sorted { ($0.1.localizedLowercase, $0.0) < ($1.1.localizedLowercase, $1.0) }
        return shown.map { id, name, nodes in
            TeamLibrarySection(teamID: id, title: shown.count == 1 ? String(localized: "Team Library") : name, nodes: nodes)
        }
    }

    private static func nodes(of teamID: String, _ input: Input) -> [TeamLibraryNode] {
        let place = QueryPlace.team(teamID)
        let canEdit = input.editableTeamIDs.contains(teamID)
        let folders = input.content.folders.filter {
            $0.teamID == teamID && !input.moves.hides(QueryItemKey(kind: .folder, id: $0.id), in: place)
        }
        let queries = input.content.queries.filter {
            $0.teamID == teamID && !input.moves.hides(QueryItemKey(kind: .query, id: $0.id), in: place)
        }
        let parents = Dictionary(folders.map { ($0.id, $0.parentID) }, uniquingKeysWith: { first, _ in first })

        func children(of parent: String?) -> [TeamLibraryNode] {
            folders.filter { home(of: $0, parents: parents) == parent }.map { folder in
                TeamLibraryNode(
                    content: .folder(folder),
                    canEdit: canEdit,
                    mark: input.moves.mark(for: QueryItemKey(kind: .folder, id: folder.id), in: place),
                    children: children(of: folder.id)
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
    // My Queries without the copies a move is taking out of it. What sits in a folder on its way shows at its level.
    func visible(_ nodes: [FavoriteNode]) -> [FavoriteNode] {
        guard !entries.isEmpty else { return nodes }
        return nodes.flatMap { node -> [FavoriteNode] in
            switch node.content {
            case .favorite(let favorite):
                return hides(QueryItemKey(kind: .query, id: favorite.id.uuidString), in: .myQueries) ? [] : [node]
            case .folder(let folder):
                let children = visible(node.children ?? [])
                guard !hides(QueryItemKey(kind: .folder, id: folder.id.uuidString), in: .myQueries) else { return children }
                return [.folder(folder, children: children)]
            case .linkedFavorite, .linkedFolder, .linkedSubfolder:
                return [node]
            }
        }
    }
}
