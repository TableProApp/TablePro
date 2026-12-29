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
        case saved(isSent: Bool)
        case conflicts
        case canceled
        case failed(String)
    }

    static func save(
        _ edited: TeamQueryArg,
        origin: TeamQueryOrigin,
        through library: TeamLibrary,
        note: @MainActor (TeamLibraryPublishing.Message) -> Void = { TeamLibraryPublishNotice.shared.message = $0 }
    ) async -> Outcome {
        guard library.writableTeams.contains(where: { $0.id == origin.teamID }) else {
            return .failed(String(localized: "You can view this query, not change it."))
        }
        do throws(SavedQueryFailure) {
            // The core puts back an item that left the team, which would bring a moved query's second copy.
            guard library.content.query(rowID: origin.rowID) != nil else { throw .code("sync.team_library.item_gone") }
            let result = try await library.saveTeamQuery(
                edited,
                opened: origin.argument,
                in: library.destination(origin.teamID)
            )
            switch result {
            case .unchanged, .published, .publishedWithoutPasswords:
                return .saved(isSent: true)
            case .queued(let failure):
                note(TeamLibraryPublishing.Message(
                    title: String(localized: "Not Sent Yet"),
                    text: String(
                        format: String(localized: "%@ Your changes stay on this Mac until then."),
                        TeamLibraryPublishing.failureText(failure)
                    ),
                    isError: false
                ))
                return .saved(isSent: false)
            case .conflicts:
                return .conflicts
            }
        } catch {
            let isOwner = library.ownedTeamIDs.contains(origin.teamID)
            return QueryMoveText.reason(error, isOwner: isOwner).map(Outcome.failed) ?? .canceled
        }
    }
}
