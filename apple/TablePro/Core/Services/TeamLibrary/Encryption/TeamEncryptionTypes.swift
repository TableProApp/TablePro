//
//  TeamEncryptionTypes.swift
//  TablePro
//

import Foundation
import TableProFFI

// What the server and this Mac's marker say about a team's library (core ADR 0152, States and The marker).
internal enum TeamEncryptionState: Equatable, Sendable {
    // The server can't encrypt this team, or doesn't open it yet.
    case unavailable
    case off(requiredAfter: Date?)
    case sealing
    case sealed
    // This Mac holds the marker, and the server says the team is not encrypted.
    case undone
    case serverTooOld

    // Its items go up sealed or not at all.
    var isOn: Bool {
        switch self {
        case .unavailable, .off: false
        case .sealing, .sealed, .undone, .serverTooOld: true
        }
    }
}

// Why a team's items don't show, or why an edit of them waits.
internal enum TeamLibraryAccess: Equatable, Sendable {
    case ready
    case waitingForConfirmation
    case noTeamKey
    // This account never set up its own keys.
    case noAccountKeys
    case signInNeeded
    case approvalNeeded
    case rotationDue
    case restartHeld
}

internal struct TeamEncryptionStatus: Equatable, Sendable {
    static let unknown = TeamEncryptionStatus()

    // Nil until the core has read what the server says, so nothing claims either way.
    var state: TeamEncryptionState?
    // Nil until then too, but for a team this Mac knows it can't open. Nil never reads as ready: the last items stay on
    // screen with no reason beside them.
    var access: TeamLibraryAccess?
    // Items under a key no one holds, left after a restart until the owner removes them.
    var unreadableItems = 0
    // Items this Mac holds back, or shows an older copy of, until the owner's computer has encrypted them.
    var waitingItems = 0

    var isOn: Bool {
        state?.isOn ?? false
    }
}

internal struct TeamEncryptionItem: Equatable, Hashable, Identifiable, Sendable {
    let kind: TeamLibraryKindTag
    let id: String
    let name: String?
}

// What stands between the owner and Turn On, worked out by the server and the core together.
internal struct TeamEncryptionCheck: Equatable, Sendable {
    // Any one of these holds the button back.
    enum Blocker: Equatable, Sendable {
        case notHolder
        case rotationDue
        case stoppedDevice
        case unsentEdits(Int)
        case openConflicts(Int)
        case tooLarge([TeamEncryptionItem])
        // A newer server's reason, by its code.
        case unknown(code: String)
    }

    enum Reason: Equatable, Sendable {
        case noKeys
        case notConfirmed
        case licenseKey
        case oldApp
        case unknown(code: String)
    }

    struct Device: Equatable, Sendable {
        let id: String
        let name: String?
        let platform: String?
        let appVersion: String?
        let lastSeen: Date?
    }

    // Someone who loses the library until each reason is gone.
    struct Person: Equatable, Identifiable, Sendable {
        let account: String
        let name: String?
        let email: String?
        let isYou: Bool
        let reasons: [Reason]
        let devices: [Device]

        var id: String { account }
    }

    let state: TeamEncryptionState
    let itemCount: Int
    let blockers: [Blocker]
    let people: [Person]
    let isSoleHolder: Bool
}

// A row on the server that this Mac can't vouch for, so the owner decides (core ADR 0152, Conversion).
internal struct TeamItemToDecide: Equatable, Identifiable, Sendable {
    enum Reason: Equatable, Sendable {
        case changed
        case notOnThisDevice
        case noLocalCopy
        // It looks encrypted and does not open.
        case unreadable
        case waitingForApproval
        // The owner refused it on this Mac.
        case notApplied
        case newDestination
        // Its id differs from another item's only in case, so only Remove settles it.
        case sameId
        // Refused once encrypted. Remove settles it, and so can another try for what isn't in the item itself.
        case refused(code: String)
    }

    // Where a connection goes and what it runs, as the server's copy spells it.
    struct Connection: Equatable, Sendable {
        var engine: String?
        var host: String?
        var port: String?
        var database: String?
        var username: String?
        var sshHost: String?
        var tunnelCommand: String?
        var startupCommands: String?
    }

    // Any other member the copy sets, by its path. No value: its name reads as a secret's.
    struct Member: Equatable, Sendable {
        let path: String
        let value: String?
    }

    struct Record: Hashable, Sendable {
        let kindName: String
        let id: String
    }

    let record: Record
    // Nil for a kind this version doesn't know.
    let kind: TeamLibraryKindTag?
    // The exact copy on screen, which an answer names.
    let digest: String
    let name: String?
    let connection: Connection?
    let query: String?
    let others: [Member]
    let reason: Reason
    // One reason arrives per item, so a new destination can come under any of them.
    let destinationChanged: Bool

    var id: Record { record }

    var signsInElsewhere: Bool { destinationChanged || reason == .newDestination }

    var canKeep: Bool {
        switch reason {
        case .refused, .sameId: false
        case .changed, .notOnThisDevice, .noLocalCopy, .unreadable, .waitingForApproval, .notApplied, .newDestination: true
        }
    }

    // The same item is refused again for its size or its secret.
    var canTryAgain: Bool {
        guard case .refused(let code) = reason else { return false }
        return !["too_large", "secret_key"].contains(code)
    }

    // What the owner has to look at may be in a member no named line shows, and an unknown kind has no other lines.
    var opensOthers: Bool {
        switch reason {
        case .changed, .waitingForApproval, .notApplied, .newDestination: true
        case .notOnThisDevice, .noLocalCopy, .unreadable, .sameId, .refused: kind == nil || signsInElsewhere
        }
    }
}

internal struct TeamItemAnswer: Equatable, Sendable {
    let record: TeamItemToDecide.Record
    let digest: String
    let keeps: Bool
}

internal struct TeamEncryptionProgress: Equatable, Sendable {
    enum Phase: Equatable, Sendable {
        case converting
        case paused
        case waitingForDecisions
        case waitingForNetwork
        case failed(code: String)
        case done

        // The core tries any other failure again by itself.
        var isStalled: Bool {
            self == .failed(code: "sync.team_library.conversion_stalled")
        }
    }

    let phase: Phase
    // Since this Mac started or resumed.
    let done: Int
    // Can grow while it runs; 0 until the server first said.
    let total: Int
    let undecided: [TeamItemToDecide]
}

// What starting the team key over costs when no one holds the old one (core ADR 0152, Keys over time).
internal struct TeamRestartLoss: Equatable, Sendable {
    let localItems: Int
    let newerOnServer: Int
    let onlyOnServer: Int

    var losesItems: Bool {
        newerOnServer > 0 || onlyOnServer > 0
    }
}
