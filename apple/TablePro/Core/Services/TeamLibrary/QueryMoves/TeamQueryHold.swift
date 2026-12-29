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
}

// Why this account can't save to a team.
internal enum TeamSaveBlock: Equatable {
    case signedOut
    case noSeat
    case viewer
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
        return nil
    }

    // Its items don't show, so one missing from the list can still be there.
    func isWaiting(_ teamID: String) -> Bool {
        waits.contains { $0.teamID == teamID && $0.reason.holdsMoves }
    }
}
