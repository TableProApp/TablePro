//
//  QueryMoveText.swift
//  TablePro
//

import Foundation
import TableProFFI

// What the app asks before a saved query changes places, and says while it is on its way (core ADR 0157).
@MainActor
internal enum QueryMoveText {
    struct Names {
        let team: @MainActor (String) -> String

        static let live = Names { TeamLibrary.shared.teamName(of: $0) ?? String(localized: "Team Library") }

        @MainActor
        func name(of place: QueryPlace) -> String {
            switch place {
            case .myQueries: String(localized: "My Queries")
            case .team(let id): team(id)
            }
        }
    }

    static func actionName(to place: QueryPlace, names: Names) -> String {
        String(format: String(localized: "Move to %@"), names.name(of: place))
    }

    static func question(_ request: QueryMoveRequest, names: Names) -> String {
        let target = names.name(of: request.to)
        guard request.items.count == 1, let item = request.items.first else {
            return String(format: String(localized: "Move %1$lld Items to %2$@?"), request.items.count, target)
        }
        return String(format: String(localized: "Move “%1$@” to %2$@?"), item.name, target)
    }

    static func consequence(_ request: QueryMoveRequest, createsKeys: Bool, leavesVersions: Bool = false, names: Names) -> String {
        let versions = leavesVersions ? versionsStay(request, names: names) : nil
        let text = [who(request, names: names), contents(request), hidden(request), versions].compactMap { $0 }.joined(separator: " ")
        return TeamLibraryPublishing.confirmation(text, createsKeys: createsKeys)
    }

    // Versions are the vault's, so a moved item starts with none (core ADR 0161).
    private static func versionsStay(_ request: QueryMoveRequest, names: Names) -> String {
        let format = request.items.count == 1 && request.items.first?.isFolder == false
            ? String(localized: "Its earlier versions stay in %@.")
            : String(localized: "Their earlier versions stay in %@.")
        return String(format: format, names.name(of: request.from))
    }

    private static func who(_ request: QueryMoveRequest, names: Names) -> String {
        let isOne = request.items.count == 1
        let source = names.name(of: request.from)
        let target = names.name(of: request.to)
        switch (request.from, request.to) {
        case (.myQueries, _):
            let format = isOne
                ? String(localized: "Everyone in %@ can see it, and editors can change it. It leaves My Queries.")
                : String(localized: "Everyone in %@ can see them, and editors can change them. They leave My Queries.")
            return String(format: format, target)
        case (.team, .myQueries):
            let format = isOne
                ? String(localized: "Everyone else in %@ loses it.")
                : String(localized: "Everyone else in %@ loses them.")
            return String(format: format, source)
        case (.team, .team):
            let format = isOne
                ? String(localized: "Everyone in %1$@ can see it. Everyone in %2$@ who isn't in %1$@ loses it.")
                : String(localized: "Everyone in %1$@ can see them. Everyone in %2$@ who isn't in %1$@ loses them.")
            return String(format: format, target, source)
        }
    }

    private static func contents(_ request: QueryMoveRequest) -> String? {
        let folders = request.items.filter(\.isFolder)
        let count = folders.reduce(0) { $0 + $1.queryCount }
        guard count > 0 else { return nil }
        switch (folders.count, count) {
        case (1, 1): return String(localized: "1 query goes with the folder.")
        case (1, _): return String(format: String(localized: "%lld queries go with the folder."), count)
        case (_, 1): return String(localized: "1 query in the folders goes with them.")
        default: return String(format: String(localized: "%lld queries in the folders go with them."), count)
        }
    }

    // What a move takes that the sidebar doesn't show.
    static func hidden(_ request: QueryMoveRequest) -> String? {
        let count = request.items.reduce(0) { $0 + $1.hiddenCount }
        guard count > 0 else { return nil }
        if request.items.reduce(0, { $0 + $1.queryCount }) == 1 {
            return String(localized: "It's from another connection and isn't shown here.")
        }
        return count == 1
            ? String(localized: "1 of them is from another connection and isn't shown here.")
            : String(format: String(localized: "%lld of them are from other connections and aren't shown here."), count)
    }

    // MARK: - Failures

    // Nil for a cancel, which shows nothing.
    static func reason(_ failure: SavedQueryFailure, isOwner: Bool) -> String? {
        switch failure {
        case .canceled: nil
        case .library(let failure): TeamLibraryPublishing.failureText(failure)
        case .code(let code): reason(code: code, isOwner: isOwner)
        }
    }

    // The words for encryption and publishing name what the person didn't ask for here.
    static func reason(code: String, isOwner: Bool) -> String {
        switch code {
        case "sync.seat_required":
            String(localized: "You need a seat on this team to change its library.")
        case "sync.team_library.not_writable", "role", "library_write_forbidden":
            String(localized: "Only the team's owner, admins and editors can change its library.")
        default:
            TeamEncryptionText.failure(code: code, isOwner: isOwner)
        }
    }

    static func refusedTitle(names refused: [String?], of total: Int) -> String {
        guard refused.count == 1, let name = refused.first ?? nil else {
            return total == 1
                ? String(localized: "Couldn't Move the Item")
                : String(format: String(localized: "Couldn't Move %lld Items"), refused.count)
        }
        return String(format: String(localized: "Couldn't Move “%@”"), name)
    }

    // MARK: - On its way

    static func label(for mark: QueryMoveMark) -> String {
        switch mark {
        case .moving: String(localized: "Moving")
        case .paused: String(localized: "Move paused")
        case .twoVersions: String(localized: "Two versions")
        case .notMoved: String(localized: "Not moved")
        case .putBack: String(localized: "Put back")
        }
    }

    static func name(of entry: QueryMoveEntry) -> String {
        if let name = entry.name, !name.isEmpty { return name }
        return entry.item.kind == .folder ? String(localized: "Untitled Folder") : String(localized: "Untitled Query")
    }

    static func notice(for entry: QueryMoveEntry) -> String {
        let format = switch entry.state {
        case .waiting, .blocked: String(localized: "“%@” hasn't finished moving")
        case .differs: String(localized: "“%@” has two versions")
        case .refused: String(localized: "“%@” wasn't moved")
        case .cameBack: String(localized: "“%@” was put back")
        }
        return String(format: format, name(of: entry))
    }

    static func statusTitle(for entry: QueryMoveEntry) -> String {
        let format = switch entry.state {
        case .waiting, .blocked, .differs: String(localized: "“%@” Hasn't Finished Moving")
        case .refused: String(localized: "“%@” Wasn't Moved")
        case .cameBack: String(localized: "“%@” Was Put Back")
        }
        return String(format: format, name(of: entry))
    }

    static func statusReason(for entry: QueryMoveEntry, isOwner: Bool) -> String {
        switch entry.state {
        case .waiting, .differs:
            return entry.hasSource
                ? String(localized: "TablePro finishes the move by itself.")
                : reason(code: "sync.team_library.item_gone", isOwner: isOwner)
        case .blocked(let code):
            return reason(code: code, isOwner: isOwner)
        case .refused(let code, let keptBoth):
            let text = reason(code: code, isOwner: isOwner)
            return keptBoth ? text + " " + String(localized: "Both copies stay.") : text
        case .cameBack:
            return reason(code: "sync.team_library.came_back", isOwner: isOwner)
        }
    }

    // MARK: - After a move

    static func waitingNotice(for items: [QueryItemKey], problem: String?, isOwner: Bool) -> TeamLibraryPublishing.Message? {
        guard let problem else { return nil }
        let failure = TeamLibraryFailure(code: problem)
        let why = switch failure {
        // The code's own words say to try again.
        case .rateLimited, .server: TeamLibraryPublishing.failureText(failure)
        default: reason(code: problem, isOwner: isOwner)
        }
        return TeamLibraryPublishing.Message(
            title: String(localized: "Not Moved Yet"),
            text: failure == .offline
                ? String(localized: "TablePro couldn't reach the server. It finishes the move by itself once it can.")
                : String(format: String(localized: "%@ TablePro finishes the move by itself after that."), why),
            isError: false,
            wait: .move(Set(items))
        )
    }

    static var keptBothNotice: TeamLibraryPublishing.Message {
        TeamLibraryPublishing.Message(
            title: String(localized: "Kept in Both Places"),
            text: String(localized: "The other copy was changed meanwhile, so nothing was deleted."),
            isError: false
        )
    }

    static var copiedToOtherConnectionNotice: TeamLibraryPublishing.Message {
        TeamLibraryPublishing.Message(
            title: String(localized: "Copied to My Queries"),
            text: String(localized: "It shows with the connection it belongs to."),
            isError: false
        )
    }

    static var movedToOtherConnectionNotice: TeamLibraryPublishing.Message {
        TeamLibraryPublishing.Message(
            title: String(localized: "Moved to My Queries"),
            text: String(localized: "It shows with the connection it belongs to."),
            isError: false
        )
    }
}
