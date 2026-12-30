//
//  QueryMoveRules.swift
//  TablePro
//

import Foundation
import TableProFFI

// The selected rows as one move: all from one place, without what already goes along inside a selected folder.
internal struct QueryMoveSelection: Equatable {
    internal let place: QueryPlace
    internal let items: [QueryMoveItem]

    internal init?(_ kinds: [FavoritesOutlineNode.Kind]) {
        var place: QueryPlace?
        var items: [QueryMoveItem] = []
        var inside: Set<QueryItemKey> = []
        for kind in kinds {
            let from: QueryPlace
            switch kind {
            case .query(let node):
                guard let item = Self.item(of: node) else { return nil }
                from = .myQueries
                items.append(item)
                inside.formUnion(Self.contents(of: node))
            case .team(let node):
                from = .team(node.teamID)
                items.append(Self.item(of: node))
                inside.formUnion(Self.contents(of: node))
            case .header, .databaseEnvironment, .database, .table:
                return nil
            }
            guard place == nil || place == from else { return nil }
            place = from
        }
        guard let place else { return nil }
        self.place = place
        self.items = items.filter { !inside.contains($0.key) }
    }

    // Linked files and folders are the disk's, so they have no place to move from.
    private static func item(of node: FavoriteNode) -> QueryMoveItem? {
        switch node.content {
        case .favorite(let favorite):
            QueryMoveItem(
                key: QueryItemKey(kind: .query, id: favorite.id.uuidString),
                name: favorite.name,
                folderID: favorite.folderId.map(TeamLibraryID.of),
                queryCount: 0,
                connectionIDs: Set([favorite.connectionId].compactMap { $0 }.map(TeamLibraryID.of))
            )
        case .folder(let folder):
            QueryMoveItem(
                key: QueryItemKey(kind: .folder, id: folder.id.uuidString),
                name: folder.name,
                folderID: folder.parentId.map(TeamLibraryID.of),
                queryCount: 0,
                connectionIDs: []
            )
        case .linkedFavorite, .linkedFolder, .linkedSubfolder:
            nil
        }
    }

    private static func item(of node: TeamLibraryNode) -> QueryMoveItem {
        QueryMoveItem(
            key: node.key,
            name: node.name,
            folderID: node.folderID,
            queryCount: 0,
            connectionIDs: Set([node.query?.connectionID].compactMap { $0?.lowercased() })
        )
    }

    private static func contents(of node: FavoriteNode) -> [QueryItemKey] {
        (node.children ?? []).flatMap { child in [item(of: child)?.key].compactMap { $0 } + contents(of: child) }
    }

    private static func contents(of node: TeamLibraryNode) -> [QueryItemKey] {
        node.children.flatMap { [$0.key] + contents(of: $0) }
    }
}

internal struct QueryMoveRules {
    internal var moves = QueryMoveList()
    // The teams that take a move now.
    internal var teams: [TeamLibraryTeam] = []

    internal func canLeave(_ selection: QueryMoveSelection) -> Bool {
        guard takesMoves(selection.place) else { return false }
        return selection.items.allSatisfy { moves.canMove($0.key, from: selection.place) }
    }

    internal func takesMoves(_ place: QueryPlace) -> Bool {
        guard let teamID = place.teamID else { return true }
        return teams.contains { $0.id == teamID }
    }

    internal func request(
        _ selection: QueryMoveSelection,
        to place: QueryPlace,
        folderID: String? = nil
    ) -> QueryMoveRequest? {
        guard place != selection.place, takesMoves(place), canLeave(selection) else { return nil }
        return QueryMoveRequest(items: selection.items, from: selection.place, to: place, toFolder: folderID)
    }

    internal func requests(for selection: QueryMoveSelection) -> [(name: String, request: QueryMoveRequest)] {
        var places: [(name: String, place: QueryPlace)] = [(String(localized: "My Queries"), .myQueries)]
        places += teams.map { (name: $0.name, place: QueryPlace.team($0.id)) }
        return places.compactMap { target in
            request(selection, to: target.place).map { (name: target.name, request: $0) }
        }
    }

    // The move of the one selected row.
    internal func entry(for selection: QueryMoveSelection) -> QueryMoveEntry? {
        guard selection.items.count == 1, let key = selection.items.first?.key,
              !moves.isRunning(key, in: selection.place) else { return nil }
        return moves.entry(for: key, in: selection.place)
    }
}

internal enum QueryMoveDropResolver {
    internal struct Target: Equatable {
        let place: QueryPlace
        let folderID: String?
        // Its folder in My Queries is one connection's when set; everything goes into any other.
        var folderConnectionID: String?
    }

    internal static func resolve(_ selection: QueryMoveSelection, on target: Target, rules: QueryMoveRules) -> QueryMoveRequest? {
        rules.request(selection, to: target.place, folderID: holdsAll(selection, target) ? target.folderID : nil)
    }

    internal static func holdsAll(_ selection: QueryMoveSelection, _ target: Target) -> Bool {
        guard target.folderID != nil, target.place == .myQueries, let connectionID = target.folderConnectionID else { return true }
        return selection.items.allSatisfy { !$0.isFolder && $0.connectionIDs == [connectionID] }
    }
}

internal extension TeamLibraryContent {
    // The team's items as one request out of it, with what each folder holds.
    func request(for keys: [QueryItemKey], from teamID: String) -> QueryMoveRequest {
        let items = keys.map { key in
            let query = queries.first { $0.teamID == teamID && QueryItemKey(kind: .query, id: $0.id) == key }
            return QueryMoveItem(
                key: key,
                name: query?.name ?? "",
                folderID: nil,
                queryCount: 0,
                connectionIDs: Set([query?.connectionID].compactMap { $0?.lowercased() })
            )
        }
        return counting(QueryMoveRequest(items: items, from: .team(teamID), to: .myQueries), in: teamID)
    }

    func counting(_ request: QueryMoveRequest, in teamID: String) -> QueryMoveRequest {
        request.counting(
            folders: folders.filter { $0.teamID == teamID }.map {
                QueryMoveRequest.Folder(id: $0.id, parentID: $0.parentID, connectionID: nil)
            },
            queries: queries.filter { $0.teamID == teamID }.map {
                QueryMoveRequest.Query(folderID: $0.folderID, connectionID: $0.connectionID)
            },
            shownConnectionID: nil
        )
    }
}

internal extension QueryMoveRequest {
    func concerns(_ move: QueryMoveEntry.ID) -> Bool {
        items.contains { $0.key == move.item } && Set([from, to]) == Set([move.from, move.to])
    }

    struct Folder: Equatable {
        let id: String
        let parentID: String?
        let connectionID: String?
    }

    struct Query: Equatable {
        let folderID: String?
        let connectionID: String?
    }

    // Counts what each folder brings along from everything there is. My Queries leaves out other connections' queries than
    // `shownConnectionID`; a team's section shows them all.
    func counting(folders: [Folder], queries: [Query], shownConnectionID: String?) -> QueryMoveRequest {
        let shown = shownConnectionID?.lowercased()
        return QueryMoveRequest(
            items: items.map { item in
                guard item.isFolder else { return item }
                var inside: Set<String> = [item.key.id]
                var added = true
                while added {
                    let next = folders.filter { folder in
                        !inside.contains(folder.id) && folder.parentID.map(inside.contains) == true
                    }
                    inside.formUnion(next.map(\.id))
                    added = !next.isEmpty
                }
                let held = queries.filter { query in query.folderID.map(inside.contains) == true }
                let connections = held.compactMap(\.connectionID) + folders.filter { inside.contains($0.id) }.compactMap(\.connectionID)
                return QueryMoveItem(
                    key: item.key,
                    name: item.name,
                    folderID: item.folderID,
                    queryCount: held.count,
                    connectionIDs: Set(connections.map { $0.lowercased() }),
                    hiddenCount: from == .myQueries
                        ? held.count { $0.connectionID != nil && $0.connectionID?.lowercased() != shown }
                        : 0
                )
            },
            from: from,
            to: to,
            toFolder: toFolder
        )
    }
}
