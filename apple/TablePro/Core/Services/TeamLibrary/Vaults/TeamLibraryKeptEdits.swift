//
//  TeamLibraryKeptEdits.swift
//  TablePro
//

import Foundation
import TableProFFI

// Unsent edits to a vault or a team this account no longer reaches.
internal struct TeamLibraryKeptEdits: Equatable, Identifiable, Sendable {
    struct Change: Equatable, Sendable {
        let item: TeamLibraryItemRef
        let name: String
        let isDeletion: Bool
    }

    let id: String
    // Nil after a restart: the core keeps no name of what this account lost.
    let name: String?
    let changes: [Change]

    // My Queries has no place for a connection.
    var copyable: [QueryItemKey] {
        changes.filter { !$0.isDeletion && $0.item.kind != .connection }.map { QueryItemKey($0.item) }
    }

    static func list(of unsent: [UnsentTeamEditInfo], names: [String: String]) -> [TeamLibraryKeptEdits] {
        let lost = Set(unsent.filter { $0.state == .refused(code: "sync.team_library.unknown_team") }.map(\.teamId))
        return lost.sorted().map { id in
            TeamLibraryKeptEdits(id: id, name: names[id], changes: unsent.filter { $0.teamId == id }.map { edit in
                Change(
                    item: edit.item,
                    name: edit.name.flatMap { $0.isEmpty ? nil : $0 } ?? String(localized: "Unnamed item"),
                    isDeletion: edit.deletion
                )
            })
        }
    }
}
