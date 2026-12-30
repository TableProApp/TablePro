//
//  QueryMoveRequest.swift
//  TablePro
//

import Foundation
import TableProFFI

internal struct QueryMoveItem: Equatable, Sendable {
    let key: QueryItemKey
    let name: String
    // Where undo puts it back.
    let folderID: String?
    // A folder's queries at any depth; none for a query.
    let queryCount: Int
    let connectionIDs: Set<String>
    // Those of `queryCount` the sidebar leaves out, since they belong to another connection.
    var hiddenCount = 0

    var isFolder: Bool { key.kind == .folder }
}

internal struct QueryMoveRequest: Equatable, Sendable {
    let items: [QueryMoveItem]
    let from: QueryPlace
    let to: QueryPlace
    var toFolder: String?

    var teamIDs: [String] {
        [from, to].compactMap(\.teamID)
    }

    var places: Set<QueryItemPlace> {
        Set(items.flatMap { item in [from, to].map { QueryItemPlace(key: item.key, place: $0) } })
    }

    // One call per folder the items came from, since a move lands everything in one.
    var undoing: [QueryMoveRequest] {
        Dictionary(grouping: items, by: \.folderID)
            .sorted { ($0.key ?? "") < ($1.key ?? "") }
            .map { folderID, items in
                QueryMoveRequest(items: items.map { $0.placed(in: toFolder) }, from: to, to: from, toFolder: folderID)
            }
    }

    // What `refused` leaves, or nil when nothing moved, which leaves nothing to undo.
    func without(_ refused: Set<QueryItemKey>) -> QueryMoveRequest? {
        keeping(Set(items.map(\.key)).subtracting(refused))
    }

    func keeping(_ keys: Set<QueryItemKey>) -> QueryMoveRequest? {
        let kept = items.filter { keys.contains($0.key) }
        guard !kept.isEmpty else { return nil }
        return QueryMoveRequest(items: kept, from: from, to: to, toFolder: toFolder)
    }
}

private extension QueryMoveItem {
    func placed(in folderID: String?) -> QueryMoveItem {
        QueryMoveItem(
            key: key,
            name: name,
            folderID: folderID,
            queryCount: queryCount,
            connectionIDs: connectionIDs,
            hiddenCount: hiddenCount
        )
    }
}

internal enum SavedQueryFailure: Error, Equatable {
    case canceled
    case library(TeamLibraryFailure)
    // As the core names it.
    case code(String)

    init(_ error: any Error) {
        switch error {
        case let failure as SavedQueryFailure:
            self = failure
        case let failure as TeamLibraryFailure:
            self = .library(failure)
        case TeamLibraryPublishError.canceled:
            self = .canceled
        case TeamLibraryPublishError.notWritable:
            self = .code("sync.team_library.not_writable")
        case TeamLibraryPublishError.failed(let failure):
            self = .library(failure)
        case let error as CoreError:
            guard case .Failed(let info) = error else {
                self = .canceled
                return
            }
            self = .code(info.code)
        default:
            self = .library(.unavailable)
        }
    }
}
