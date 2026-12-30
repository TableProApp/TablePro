//
//  TeamLibrary+QueryMoves.swift
//  TablePro
//

import Foundation
import TableProFFI

// Saved queries between My Queries and the teams, and a team's own query edited where it is (core ADR 0157).
extension TeamLibrary {
    func moveSavedQueries(
        _ request: QueryMoveRequest,
        as destination: TeamLibraryDestination
    ) async throws(SavedQueryFailure) -> QueryMoveInfo {
        beginMove(request.places)
        defer { endMove(request.places) }
        do {
            // The core reads and writes its own saved queries, so it takes this Mac's edits first.
            guard await handOverSavedQueries() else { throw SavedQueryFailure.code("sync.adapter.store") }
            let newKeys = request.to.teamID.flatMap { id in writableTeams.first { $0.id == id && $0.createsKeys } }
            let items = request.items.map(\.key.reference)
            let answer = try await onSavedQueries(for: destination, creatingKeysOf: newKeys) { engine, owner in
                try await engine.moveSavedQueries(
                    expectedOwner: owner,
                    from: request.from.tag,
                    to: request.to.tag,
                    toFolder: request.toFolder,
                    items: items
                )
            }
            _ = await handOverSavedQueries()
            return answer
        } catch {
            _ = await handOverSavedQueries()
            throw SavedQueryFailure(error)
        }
    }

    // True when both copies stay.
    func answerMove(
        _ entry: QueryMoveEntry,
        seen: QueryMoveSeenArg?,
        keeping copy: QueryMoveKeepTag,
        as destination: TeamLibraryDestination
    ) async throws(SavedQueryFailure) -> Bool {
        do {
            guard await handOverSavedQueries() else { throw SavedQueryFailure.code("sync.adapter.store") }
            let keepsBoth = try await onSavedQueries(for: destination) { engine, owner in
                try await engine.answerQueryMove(
                    expectedOwner: owner,
                    item: entry.item.reference,
                    from: entry.from.tag,
                    to: entry.to.tag,
                    seen: seen,
                    keepCopy: copy
                )
            }
            _ = await handOverSavedQueries()
            return keepsBoth
        } catch {
            throw SavedQueryFailure(error)
        }
    }

    func dismissMove(_ entry: QueryMoveEntry, as destination: TeamLibraryDestination) async throws(SavedQueryFailure) {
        do {
            try await onSavedQueries(for: destination) { engine, owner in
                try await engine.dismissQueryMove(
                    expectedOwner: owner,
                    item: entry.item.reference,
                    from: entry.from.tag,
                    to: entry.to.tag
                )
            }
        } catch {
            throw SavedQueryFailure(error)
        }
    }

    // `opened` is the query as the person saw it before the change, so a teammate's edit of another field stays.
    func saveTeamQuery(
        _ edited: TeamQueryArg,
        opened: TeamQueryArg,
        in destination: TeamLibraryDestination
    ) async throws(SavedQueryFailure) -> TeamLibraryPublishResult {
        guard writableTeams.contains(where: { $0.id == destination.teamID }) else {
            throw .code("sync.team_library.not_writable")
        }
        guard editableTeamIDs.contains(destination.teamID) else { throw .code("sync.team_library.pull_only") }
        do {
            let publish = try await onSavedQueries(for: destination) { engine, owner in
                try await engine.saveTeamQueries(
                    expectedOwner: owner,
                    teamId: destination.teamID,
                    folders: [],
                    queries: [TeamQueryEditArg(opened: opened, edited: edited)]
                )
            }
            return try Self.result(of: publish)
        } catch {
            throw SavedQueryFailure(error)
        }
    }

    func copyToMyQueries(
        _ items: [QueryItemKey],
        from destination: TeamLibraryDestination
    ) async throws(SavedQueryFailure) -> Int {
        do {
            guard await handOverSavedQueries() else { throw SavedQueryFailure.code("sync.adapter.store") }
            let copies = try await onSavedQueries(for: destination) { engine, owner in
                try await engine.copyTeamItemsToMyQueries(
                    expectedOwner: owner,
                    teamId: destination.teamID,
                    items: items.map(\.reference)
                )
            }
            _ = await handOverSavedQueries()
            return copies.count
        } catch {
            throw SavedQueryFailure(error)
        }
    }
}
