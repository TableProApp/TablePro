//
//  TeamQueryHold.swift
//  TablePro
//

import Foundation
import TableProFFI

// Why the team doesn't have this Mac's last save of a query, when it isn't just on its way.
internal enum TeamQueryHold: Equatable {
    case conflict
    case refused(code: String)
    // The list of unsent edits couldn't be read, so either of the two can be true.
    case unknown(TeamLibraryFailure)
}

// Why this account can't save to a team.
internal enum TeamSaveBlock: Equatable {
    case signedOut
    case noSeat
    case viewer
    // The plan or the server's license ended.
    case paused
    case unread(TeamLibraryFailure)
}

extension TeamLibrary {
    func hold(teamID: String, queryID: String) -> TeamQueryHold? {
        let key = QueryItemKey(kind: .query, id: queryID)
        for edit in unsent where edit.teamId == teamID && QueryItemKey(edit.item) == key {
            switch edit.state {
            case .conflict: return .conflict
            case .refused(let code): return .refused(code: code)
            case .pending, .waiting: continue
            }
        }
        return unsentFailure.map { .unknown($0) }
    }
}
