//
//  TeamQuerySaving.swift
//  TablePro
//

import Foundation
import TableProFFI

// One save of a team's query where it is, for its tab and for Edit….
@MainActor
internal enum TeamQuerySaving {
    enum Outcome: Equatable {
        case saved
        case conflicts
        case canceled
        // The team doesn't have the query anymore, so the text needs a new one.
        case gone(String)
        // The core keeps the text as this Mac's copy, and the team doesn't have it.
        case refused(String)
        case failed(String)
    }

    private static let itemGone = "sync.team_library.item_gone"
    private static let inConflict = "sync.team_library.in_conflict"

    // `refused` is what this editor sent last, when the team turned it down.
    static func save(
        _ edited: TeamQueryArg,
        origin: TeamQueryOrigin,
        refused: TeamQueryArg? = nil,
        through library: TeamLibrary,
        note: @MainActor (TeamLibraryPublishing.Message) -> Void = { TeamLibraryPublishNotice.shared.message = $0 }
    ) async -> Outcome {
        if let block = await library.saveBlock(of: origin.teamID) { return .failed(reason(block)) }
        var opened = origin.argument
        // Against the text from before a refused save, the next one would contest this person's own.
        if let refused {
            if let failure = await library.unreadFailure() { return .failed(TeamLibraryPublishing.failureText(failure)) }
            if let current = library.content.query(rowID: origin.rowID) {
                opened = opened.taking(refused, whereHeldIn: TeamQueryOrigin(current).argument)
            }
        }
        let isOwner = library.ownedTeamIDs.contains(origin.teamID)
        do throws(SavedQueryFailure) {
            let result = try await library.saveTeamQuery(
                edited,
                opened: opened,
                in: library.destination(origin.teamID)
            )
            switch result {
            case .unchanged:
                // The core plans nothing for a text it already holds, whether or not the team took it.
                switch library.hold(teamID: origin.teamID, queryID: origin.id) {
                case .conflict: return .conflicts
                case .refused(let code): return .refused(QueryMoveText.reason(code: code, isOwner: isOwner))
                case .unknown(let failure): return .refused(TeamLibraryPublishing.failureText(failure))
                case nil: return .saved
                }
            case .published, .publishedWithoutPasswords:
                return .saved
            case .queued(let failure):
                note(TeamLibraryPublishing.Message(
                    title: String(localized: "Not Sent Yet"),
                    text: String(
                        format: String(localized: "%@ Your changes stay on this Mac until they're sent."),
                        TeamLibraryPublishing.failureText(failure)
                    ),
                    isError: false,
                    wait: .save(teamID: origin.teamID, QueryItemKey(kind: .query, id: origin.id))
                ))
                return .saved
            case .conflicts:
                return .conflicts
            }
        } catch {
            if error == .code(inConflict) { return .conflicts }
            guard let reason = QueryMoveText.reason(error, isOwner: isOwner) else { return .canceled }
            switch error {
            case .code(itemGone): return .gone(reason)
            // A code is the core saying no before it wrote anything.
            case .code, .canceled: return .failed(reason)
            case .library: return .refused(reason)
            }
        }
    }

    static func reason(_ block: TeamSaveBlock) -> String {
        switch block {
        case .signedOut: String(localized: "Sign in to your TablePro account to save this query.")
        case .noSeat: String(localized: "You need a seat on this team to save this query.")
        case .viewer: String(localized: "You can view this query, not change it.")
        case .paused: String(localized: "The team's plan or the server's license no longer covers changes, so nobody can change this query until it's renewed.")
        case .unread(let failure): TeamLibraryPublishing.failureText(failure)
        }
    }
}

private extension TeamQueryArg {
    // The fields of `refused` that `held` still has are this person's own. Any other in `held` is a teammate's, or came
    // back when the edit was discarded, and nobody here has seen it.
    func taking(_ refused: TeamQueryArg, whereHeldIn held: TeamQueryArg) -> TeamQueryArg {
        var next = self
        func take<Value: Equatable>(_ field: WritableKeyPath<TeamQueryArg, Value>) {
            if refused[keyPath: field] == held[keyPath: field] {
                next[keyPath: field] = held[keyPath: field]
            }
        }
        take(\.name)
        take(\.query)
        take(\.keyword)
        take(\.folderId)
        take(\.connectionId)
        take(\.sortOrder)
        return next
    }
}
