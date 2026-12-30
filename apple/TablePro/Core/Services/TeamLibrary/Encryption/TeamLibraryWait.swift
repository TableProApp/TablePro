//
//  TeamLibraryWait.swift
//  TablePro
//

import Foundation
import TableProFFI

// A team whose items don't show or can be out of date, or whose edits stay on this Mac, until someone acts.
internal struct TeamLibraryWait: Equatable, Identifiable, Sendable {
    enum Reason: Equatable, Sendable {
        case notConfirmed
        case noTeamKey
        case noAccountKeys
        case signInNeeded
        case approvalNeeded
        case rotationDue
        case restartHeld
        case undone
        case serverTooOld
        case encryptionRequired(after: Date)
        case keyStopped(TeamKeyStop)
        case keyEnded
        case updateNeeded
        case rotationBlocked
        case itemsWaiting(Int)
        case itemsInTheClear(Int)

        // The team still syncs, so this hides no other notice and no failed sync.
        var yieldsToOthers: Bool {
            switch self {
            case .itemsWaiting, .itemsInTheClear: true
            case .notConfirmed, .noTeamKey, .noAccountKeys, .signInNeeded, .approvalNeeded, .rotationDue, .restartHeld,
                 .undone, .serverTooOld, .encryptionRequired, .keyStopped, .keyEnded,
                 .updateNeeded, .rotationBlocked: false
            }
        }

        // An unencrypted library takes changes until its server's date.
        var holdsMoves: Bool {
            if case .encryptionRequired = self { return false }
            return !yieldsToOthers
        }
    }

    let teamID: String
    let teamName: String
    let role: TeamRoleTag?
    let reason: Reason

    var id: String { teamID }

    // `problem` is the last pass's code, which says the same until the core has read the team's state this run.
    static func reason(status: TeamEncryptionStatus, role: TeamRoleTag?, problem: String?) -> Reason? {
        if let found = reason(of: status, role: role) { return found }
        if status.state == nil || status.access == nil, let found = problem.flatMap(reason(of:)) { return found }
        guard status.waitingItems > 0 else { return nil }
        return status.hasItemsInTheClear ? .itemsInTheClear(status.waitingItems) : .itemsWaiting(status.waitingItems)
    }

    // What hides the items comes before what only holds edits, but for the owner of an undone team: only they can turn
    // encryption on again, and the check names whatever else is missing.
    private static func reason(of status: TeamEncryptionStatus, role: TeamRoleTag?) -> Reason? {
        switch status.state {
        case nil, .unavailable:
            return nil
        case .off(let requiredAfter):
            guard role == .owner, let requiredAfter else { return nil }
            return .encryptionRequired(after: requiredAfter)
        case .sealing, .sealed, .undone, .serverTooOld:
            break
        }
        if status.state == .undone, role == .owner { return .undone }
        switch status.access {
        case .signInNeeded: return .signInNeeded
        case .noAccountKeys: return .noAccountKeys
        case .approvalNeeded: return .approvalNeeded
        case .waitingForConfirmation: return .notConfirmed
        case .updateNeeded: return .updateNeeded
        case .ready, .noTeamKey, .rotationDue, .rotationBlocked, .restartHeld, .keyStopped, .keyEnded, nil: break
        }
        if status.state == .undone { return .undone }
        if status.state == .serverTooOld { return .serverTooOld }
        switch status.access {
        case .noTeamKey: return .noTeamKey
        case .rotationDue: return .rotationDue
        case .rotationBlocked: return .rotationBlocked
        case .restartHeld: return .restartHeld
        case .keyStopped(let stop): return .keyStopped(stop)
        case .keyEnded: return .keyEnded
        case .ready, .signInNeeded, .noAccountKeys, .approvalNeeded, .waitingForConfirmation, .updateNeeded, nil: return nil
        }
    }

    private static func reason(of problem: String) -> Reason? {
        switch TeamLibraryFailure(code: problem) {
        case .notConfirmed: .notConfirmed
        case .noTeamKey: .noTeamKey
        case .rotationDue: .rotationDue
        case .keyStopped: .keyStopped(.unknown)
        case .keyEnded: .keyEnded
        case .updateNeeded: .updateNeeded
        case .sealingUndone: .undone
        case .serverTooOld: .serverTooOld
        case .approvalNeeded: .approvalNeeded
        default: nil
        }
    }
}
