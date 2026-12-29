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
        var edited = edited
        var opened = origin.argument
        // The core keeps a refused save as this Mac's copy, so against the text from before it the next one would contest
        // this person's own.
        if case .refused = library.hold(teamID: origin.teamID, queryID: origin.id),
           let current = library.content.query(rowID: origin.rowID) {
            let base = TeamQueryOrigin(current).argument
            edited = edited.rebased(onto: base, leavingWhatEquals: [opened, refused].compactMap { $0 })
            opened = base
        }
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
                case .refused(let code): throw .code(code)
                case .unknown(let failure): throw .library(failure)
                case nil: return .saved
                }
            case .published, .publishedWithoutPasswords:
                return .saved
            case .queued(let failure):
                note(TeamLibraryPublishing.Message(
                    title: String(localized: "Not Sent Yet"),
                    text: String(
                        format: String(localized: "%@ Your changes stay on this Mac until then."),
                        TeamLibraryPublishing.failureText(failure)
                    ),
                    isError: false
                ))
                return .saved
            case .conflicts:
                return .conflicts
            }
        } catch {
            if error == .code(inConflict) { return .conflicts }
            let isOwner = library.ownedTeamIDs.contains(origin.teamID)
            guard let reason = QueryMoveText.reason(error, isOwner: isOwner) else { return .canceled }
            return error == .code(itemGone) ? .gone(reason) : .failed(reason)
        }
    }

    static func reason(_ block: TeamSaveBlock) -> String {
        switch block {
        case .signedOut: String(localized: "Sign in to your TablePro account to save this query.")
        case .noSeat: String(localized: "You need a seat on this team to save this query.")
        case .viewer: String(localized: "You can view this query, not change it.")
        case .unread(let failure): TeamLibraryPublishing.failureText(failure)
        }
    }
}

private extension TeamQueryArg {
    // A field equal in every one of `copies` is one the person left alone, and takes what `base` has.
    func rebased(onto base: TeamQueryArg, leavingWhatEquals copies: [TeamQueryArg]) -> TeamQueryArg {
        var next = self
        func leave<Value: Equatable>(_ field: WritableKeyPath<TeamQueryArg, Value>) {
            if copies.allSatisfy({ $0[keyPath: field] == self[keyPath: field] }) {
                next[keyPath: field] = base[keyPath: field]
            }
        }
        leave(\.name)
        leave(\.query)
        leave(\.keyword)
        leave(\.folderId)
        leave(\.connectionId)
        leave(\.sortOrder)
        return next
    }
}
