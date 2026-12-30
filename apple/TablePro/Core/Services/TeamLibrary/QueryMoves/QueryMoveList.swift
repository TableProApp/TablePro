//
//  QueryMoveList.swift
//  TablePro
//

import Foundation
import TableProFFI

internal enum QueryPlace: Hashable, Sendable {
    case myQueries
    case team(String)

    init(_ tag: QueryPlaceTag) {
        switch tag {
        case .myQueries: self = .myQueries
        case .team(let teamId): self = .team(teamId)
        }
    }

    var tag: QueryPlaceTag {
        switch self {
        case .myQueries: .myQueries
        case .team(let id): .team(teamId: id)
        }
    }

    var teamID: String? {
        guard case .team(let id) = self else { return nil }
        return id
    }
}

// The core matches ids without case, so a key holds them in lower case.
internal struct QueryItemKey: Hashable, Sendable {
    let kind: TeamLibraryKindTag
    let id: String

    init(kind: TeamLibraryKindTag, id: String) {
        self.kind = kind
        self.id = id.lowercased()
    }

    init(_ reference: TeamLibraryItemRef) {
        self.init(kind: reference.kind, id: reference.id)
    }

    var reference: TeamLibraryItemRef {
        TeamLibraryItemRef(kind: kind, id: id)
    }
}

// One id can be in several places at once (core ADR 0157), so a row is named by its place too.
internal struct QueryItemPlace: Hashable, Sendable {
    let key: QueryItemKey
    let place: QueryPlace
}

internal struct QueryMoveEntry: Equatable, Identifiable, Sendable {
    let item: QueryItemKey
    let name: String?
    let from: QueryPlace
    let to: QueryPlace
    let hasSource: Bool
    let state: QueryMoveStateTag

    init(item: QueryItemKey, name: String?, from: QueryPlace, to: QueryPlace, hasSource: Bool, state: QueryMoveStateTag) {
        self.item = item
        self.name = name
        self.from = from
        self.to = to
        self.hasSource = hasSource
        self.state = state
    }

    init(_ status: QueryMoveStatusInfo) {
        self.init(
            item: QueryItemKey(status.item),
            name: status.name,
            from: QueryPlace(status.from),
            to: QueryPlace(status.to),
            hasSource: status.hasSource,
            state: status.state
        )
    }

    struct ID: Hashable, Sendable {
        let item: QueryItemKey
        let from: QueryPlace
        let to: QueryPlace
    }

    var id: ID { ID(item: item, from: from, to: to) }

    var isOver: Bool {
        switch state {
        case .refused, .cameBack: true
        case .waiting, .blocked, .differs: !hasSource
        }
    }

    var needsPerson: Bool {
        state != .waiting || !hasSource
    }

    // Taking a move back needs the copy it started from.
    var canCancel: Bool {
        guard hasSource else { return false }
        switch state {
        case .waiting, .blocked: return true
        case .differs, .refused, .cameBack: return false
        }
    }
}

internal enum QueryMoveMark: Equatable, Sendable {
    case moving
    case paused
    case twoVersions
    case notMoved
    case putBack
}

internal struct QueryMoveList: Equatable, Sendable {
    var entries: [QueryMoveEntry] = []
    // Moves the app asked for and the core has not answered yet, counted: an undo can overlap the redo after it.
    private(set) var running: [QueryItemPlace: Int] = [:]

    init(entries: [QueryMoveEntry] = []) {
        self.entries = entries
    }

    mutating func begin(_ places: Set<QueryItemPlace>) {
        for place in places {
            running[place, default: 0] += 1
        }
    }

    mutating func end(_ places: Set<QueryItemPlace>) {
        for place in places {
            guard let count = running[place] else { continue }
            running[place] = count > 1 ? count - 1 : nil
        }
    }

    func entry(for key: QueryItemKey, in place: QueryPlace) -> QueryMoveEntry? {
        entries.first { $0.item == key && ($0.from == place || $0.to == place) }
    }

    func hides(_ key: QueryItemKey, in place: QueryPlace) -> Bool {
        entries.contains { $0.item == key && $0.from == place && $0.state == .waiting && $0.hasSource }
    }

    func isRunning(_ key: QueryItemKey, in place: QueryPlace) -> Bool {
        running[QueryItemPlace(key: key, place: place)] != nil
    }

    func mark(for key: QueryItemKey, in place: QueryPlace) -> QueryMoveMark? {
        if isRunning(key, in: place) { return .moving }
        guard let entry = entry(for: key, in: place) else { return nil }
        switch entry.state {
        case .waiting: return .moving
        case .blocked: return .paused
        case .differs: return .twoVersions
        case .refused: return .notMoved
        case .cameBack: return .putBack
        }
    }

    // An item that is still on its way starts no other move.
    func canMove(_ key: QueryItemKey, from place: QueryPlace) -> Bool {
        guard !isRunning(key, in: place) else { return false }
        return entry(for: key, in: place)?.isOver ?? true
    }

    var needingPerson: [QueryMoveEntry] {
        entries.filter(\.needsPerson)
    }

    // This Mac's list still has the source copy of these, and sending that would write over the team's.
    var leftOutOfPublish: Set<QueryItemKey> {
        Set(entries.filter { entry in
            switch entry.state {
            case .waiting, .blocked, .differs: true
            case .refused, .cameBack: false
            }
        }.map(\.item))
    }
}
