//
//  TeamLibraryFailure.swift
//  TablePro
//

import Foundation
import TableProFFI

internal enum TeamLibraryFailure: Error, Equatable, Sendable {
    case offline
    case rateLimited
    case server
    case signedOut
    // A license key's sign-in, which the server takes no team secret or key from.
    case licenseKeySignIn
    // No seat, the team's plan lacks team_library, or the team is gone: the library is not this account's to read.
    case unreadable
    case writeForbidden
    // Past the license's grace the server takes no edits; pulls go on, and the edits wait on this Mac.
    case licenseExpired
    // The server refused the change as sent; sending it again changes nothing.
    case refused
    // The last account's Team Library data is not deleted yet, so nothing of it is read or sent.
    case deletePending
    // This Mac's sync state for the account can't be opened, so nothing of it can be read or sent.
    case stateUnreadable
    // A team this Mac would be the first to share with, not encrypted yet (core ADR 0152, New teams).
    case encryptionOff
    case noTeamKey
    // In a vault that isn't the team's first, whose own page says who creates, gives out or restores its key.
    case noVaultKey
    case keysNotCreated
    case notConfirmed
    case approvalNeeded
    case rotationDue
    case keyStopped
    // This Mac takes no new key of the team, so its edits never go up.
    case keyEnded
    // The team key is one only a newer TablePro reads; the edits go up after an update.
    case updateNeeded
    // The team's copy of an edited item is under an older key this Mac can't reach, so the edit waits for a new copy.
    case itemUnreadable
    // The server says an encrypted team no longer is, so this Mac sends it nothing.
    case sealingUndone
    case serverTooOld
    case unavailable

    // The engine's code for a pass, a publish or a refused edit (core ADR 0051, Whole-request refusals).
    init(code: String) {
        switch code {
        case "sync.network", "sync.team_library.not_pulled":
            self = .offline
        case "sync.rate_limited":
            self = .rateLimited
        case "sync.server", "sync.restore_check_unavailable", "sync.idempotency_in_progress":
            self = .server
        case "sync.signed_out", "sync.device_removed", "sync.team_library.signed_in_changed",
             "sync.team_library.other_owner":
            self = .signedOut
        case "sync.interactive_sign_in_required":
            self = .licenseKeySignIn
        case "sync.feature_required", "sync.seat_required", "sync.team_library.unknown_team":
            self = .unreadable
        case "sync.team_library.not_writable", "role", "library_write_forbidden":
            self = .writeForbidden
        case "sync.license_expired", "sync.team_library.pull_only", "license_expired":
            self = .licenseExpired
        case "sync.team_library.delete_pending", "sync.team_library.delete_failed":
            self = .deletePending
        case "sync.unimplemented", "sync.not_allowed":
            self = .unavailable
        case "sync.state.wrong_identity", "sync.state.integrity", "sync.state.newer_format":
            self = .stateUnreadable
        case "sync.team_library.encryption_off", "sealed_required":
            self = .encryptionOff
        case "sync.team_library.no_team_key":
            self = .noTeamKey
        case "sync.team_library.not_confirmed":
            self = .notConfirmed
        case "sync.device_not_approved":
            self = .approvalNeeded
        case "sync.team_library.rotation_due":
            self = .rotationDue
        case "sync.team_library.key_stopped":
            self = .keyStopped
        case "sync.team_library.key_ended":
            self = .keyEnded
        case "sync.team_library.update_needed", "keys.suite":
            self = .updateNeeded
        case "sync.team_library.item_unreadable":
            self = .itemUnreadable
        case "sync.team_library.sealing_undone":
            self = .sealingUndone
        case "sync.server_too_old":
            self = .serverTooOld
        default:
            self = .refused
        }
    }

    init(_ error: any Error) {
        if let failure = error as? Self {
            self = failure
        } else if case .Failed(let info) = error as? CoreError {
            self.init(code: info.code)
        } else {
            self = .unavailable
        }
    }

    var logName: String {
        switch self {
        case .offline: "offline"
        case .rateLimited: "rateLimited"
        case .server: "server"
        case .signedOut: "signedOut"
        case .licenseKeySignIn: "licenseKeySignIn"
        case .unreadable: "unreadable"
        case .writeForbidden: "writeForbidden"
        case .licenseExpired: "licenseExpired"
        case .refused: "refused"
        case .deletePending: "deletePending"
        case .stateUnreadable: "stateUnreadable"
        case .encryptionOff: "encryptionOff"
        case .noTeamKey: "noTeamKey"
        case .noVaultKey: "noVaultKey"
        case .keysNotCreated: "keysNotCreated"
        case .notConfirmed: "notConfirmed"
        case .approvalNeeded: "approvalNeeded"
        case .rotationDue: "rotationDue"
        case .keyStopped: "keyStopped"
        case .keyEnded: "keyEnded"
        case .updateNeeded: "updateNeeded"
        case .itemUnreadable: "itemUnreadable"
        case .sealingUndone: "sealingUndone"
        case .serverTooOld: "serverTooOld"
        case .unavailable: "unavailable"
        }
    }

    // The engine tries these again on its own schedule.
    var isRetryable: Bool {
        switch self {
        case .offline, .rateLimited, .server:
            true
        case .signedOut, .licenseKeySignIn, .unreadable, .writeForbidden, .licenseExpired, .refused, .deletePending,
             .stateUnreadable, .encryptionOff, .noTeamKey, .noVaultKey, .keysNotCreated, .notConfirmed, .approvalNeeded, .rotationDue,
             .keyStopped, .keyEnded, .updateNeeded, .itemUnreadable, .sealingUndone, .serverTooOld, .unavailable:
            false
        }
    }

    // The edits stay on this Mac and go up by themselves once someone settles the team's encryption, its keys or its server.
    var waitsOnTeam: Bool {
        switch self {
        case .encryptionOff, .noTeamKey, .noVaultKey, .keysNotCreated, .notConfirmed, .approvalNeeded, .rotationDue, .keyStopped,
             .updateNeeded, .itemUnreadable, .sealingUndone, .serverTooOld:
            true
        case .offline, .rateLimited, .server, .signedOut, .licenseKeySignIn, .unreadable, .writeForbidden, .licenseExpired,
             .refused, .deletePending, .stateUnreadable, .keyEnded, .unavailable:
            false
        }
    }

    // The core answers for a vault as for a team, and the reasons that name the team's owner or its page are wrong there.
    var inVault: TeamLibraryFailure {
        switch self {
        case .noTeamKey, .notConfirmed, .keyStopped, .keyEnded: .noVaultKey
        default: self
        }
    }
}
