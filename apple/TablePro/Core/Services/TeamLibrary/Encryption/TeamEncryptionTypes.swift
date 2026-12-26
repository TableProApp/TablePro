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
    case signInNeeded
    case approvalNeeded
    case rotationDue
    case restartHeld
}

internal struct TeamEncryptionStatus: Equatable, Sendable {
    static let unknown = TeamEncryptionStatus()

    // Nil until the core has read what the server says, so nothing claims either way.
    var state: TeamEncryptionState?
    var access: TeamLibraryAccess = .ready
    // Items under a key no one holds, left after a restart until the owner removes them.
    var unreadableItems = 0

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
    }

    enum Reason: Equatable, Sendable {
        case noKeys
        case notConfirmed
        case licenseKey
        case oldApp
    }

    struct Device: Equatable, Sendable {
        let name: String
        let platform: String
        let appVersion: String?
        let lastSeen: Date?
    }

    // Someone who loses the library until each reason is gone.
    struct Person: Equatable, Identifiable, Sendable {
        let account: String
        let name: String?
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
    }

    struct Record: Hashable, Sendable {
        let kindName: String
        let id: String
    }

    let record: Record
    // Nil for a kind this version doesn't know.
    let kind: TeamLibraryKindTag?
    // The exact copy on screen, which an answer names.
    let digest: Data
    let name: String?
    // A connection's host or a query's SQL.
    let detail: String?
    let reason: Reason

    var id: Record { record }
}

internal struct TeamItemAnswer: Equatable, Sendable {
    let record: TeamItemToDecide.Record
    let digest: Data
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
    }

    let phase: Phase
    let done: Int
    // Can grow while it runs.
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
