//
//  TeamEncryptionText.swift
//  TablePro
//

import Foundation
import TableProFFI

// What an owner can do about a blocker without leaving the sheet.
internal enum TeamEncryptionFix: Equatable, Identifiable {
    case createKeys
    case rotateKey
    case upload
    case discard
    case resolveConflicts

    var id: Self { self }

    var title: String {
        switch self {
        case .createKeys: String(localized: "Create Team Keys")
        case .rotateKey: String(localized: "Rotate Team Key")
        case .upload: String(localized: "Upload Now")
        case .discard: String(localized: "Discard…")
        case .resolveConflicts: String(localized: "Resolve…")
        }
    }

    var identifier: String {
        switch self {
        case .createKeys: "team-encryption-create-keys"
        case .rotateKey: "team-encryption-rotate-key"
        case .upload: "team-encryption-upload"
        case .discard: "team-encryption-discard"
        case .resolveConflicts: "team-encryption-resolve-conflicts"
        }
    }
}

internal struct TeamEncryptionBlockerLine: Equatable, Identifiable {
    let id: Int
    let text: String
    let fixes: [TeamEncryptionFix]
}

internal struct TeamEncryptionStateLine: Equatable {
    let symbol: String
    let isWarning: Bool
    let title: String
    let message: String
}

@MainActor
internal enum TeamEncryptionText {
    // For the team's row in the Teams list.
    static func name(of state: TeamEncryptionState) -> String {
        switch state {
        case .unavailable, .off: String(localized: "Not encrypted")
        case .sealing: String(localized: "Encrypting")
        case .sealed: String(localized: "End-to-end encrypted")
        case .undone: String(localized: "No longer encrypted on the server")
        case .serverTooOld: String(localized: "Server too old")
        }
    }

    static func line(for state: TeamEncryptionState, isOwner: Bool) -> TeamEncryptionStateLine {
        let title = name(of: state)
        switch state {
        case .unavailable:
            return TeamEncryptionStateLine(
                symbol: "lock.open",
                isWarning: false,
                title: title,
                message: String(localized: "This server can't encrypt this team's library yet.")
            )
        case .off(let requiredAfter):
            return TeamEncryptionStateLine(
                symbol: "lock.open",
                isWarning: false,
                title: title,
                message: [
                    String(localized: "The server can read this library's connections and queries."),
                    isOwner ? nil : String(localized: "Ask the owner to turn on encryption."),
                    requiredAfter.map {
                        String(
                            format: String(localized: "Your server takes no unencrypted changes after %@."),
                            $0.formatted(date: .long, time: .omitted)
                        )
                    },
                ].compactMap { $0 }.joined(separator: " ")
            )
        case .sealing:
            return TeamEncryptionStateLine(
                symbol: "lock",
                isWarning: false,
                title: title,
                message: isOwner
                    ? String(localized: "Teammates can keep working meanwhile.")
                    : String(localized: "The owner is encrypting this library. You can keep working.")
            )
        case .sealed:
            return TeamEncryptionStateLine(
                symbol: "lock.fill",
                isWarning: false,
                title: title,
                message: String(localized: "Only teammates an owner or admin confirmed can open this library.")
            )
        case .undone:
            return TeamEncryptionStateLine(
                symbol: NoticeSeverity.warning.symbolName,
                isWarning: true,
                title: title,
                message: isOwner
                    ? String(localized: "TablePro sends nothing to this team, and your changes stay on this Mac.")
                    : String(localized: "TablePro sends nothing to this team, and your changes stay on this Mac. Ask the owner to turn on encryption again.")
            )
        case .serverTooOld:
            return TeamEncryptionStateLine(
                symbol: NoticeSeverity.warning.symbolName,
                isWarning: true,
                title: title,
                message: String(localized: "This server is too old for this encrypted team. Your changes stay on this Mac.")
            )
        }
    }

    // MARK: - The check

    static func itemsToEncrypt(_ count: Int) -> String {
        switch count {
        case 0: String(localized: "The library has nothing to encrypt yet.")
        case 1: String(localized: "1 item to encrypt.")
        default: String(format: String(localized: "%lld items to encrypt."), Int64(count))
        }
    }

    // `keys` is this team's key status, which says why this account doesn't hold the key.
    static func line(for blocker: TeamEncryptionCheck.Blocker, id: Int, keys: TeamKeyStatus?) -> TeamEncryptionBlockerLine {
        let (text, fixes): (String, [TeamEncryptionFix]) = switch blocker {
        case .notHolder:
            notHolder(keys)
        case .rotationDue:
            (String(localized: "A team key rotation is due."), [.rotateKey])
        case .stoppedDevice:
            (String(localized: "A computer stopped using the team key. Confirm it again under Stopped Devices on the team's page."), [])
        case .unsentEdits(let count):
            (
                count == 1
                    ? String(localized: "1 change on this Mac isn't uploaded yet.")
                    : String(format: String(localized: "%lld changes on this Mac aren't uploaded yet."), Int64(count)),
                [.upload, .discard]
            )
        case .openConflicts(let count):
            (
                count == 1
                    ? String(localized: "1 conflict is open.")
                    : String(format: String(localized: "%lld conflicts are open."), Int64(count)),
                [.resolveConflicts]
            )
        case .tooLarge(let items):
            (
                String(
                    format: String(localized: "Too large to encrypt: %@. Shorten or remove them."),
                    items.map { name(of: $0) }.formatted(.list(type: .and))
                ),
                []
            )
        }
        return TeamEncryptionBlockerLine(id: id, text: text, fixes: fixes)
    }

    private static func notHolder(_ keys: TeamKeyStatus?) -> (String, [TeamEncryptionFix]) {
        switch keys {
        case .noKeys(canCreate: true):
            (String(localized: "This team has no keys yet."), [.createKeys])
        case .noHolderLeft:
            (String(localized: "No one holds the current team key. Start it over on the team's page."), [])
        default:
            (String(localized: "Your account doesn't hold the team key. Another owner or admin needs to confirm you."), [])
        }
    }

    static func name(of item: TeamEncryptionItem) -> String {
        if let name = item.name, !name.isEmpty {
            return String(format: String(localized: "“%@”"), name)
        }
        return unnamed(item.kind)
    }

    static func kindName(_ kind: TeamLibraryKindTag) -> String {
        switch kind {
        case .connection: String(localized: "Connection")
        case .folder: String(localized: "Folder")
        case .query: String(localized: "Query")
        }
    }

    private static func unnamed(_ kind: TeamLibraryKindTag) -> String {
        switch kind {
        case .connection: String(localized: "a connection")
        case .folder: String(localized: "a folder")
        case .query: String(localized: "a query")
        }
    }

    // MARK: - People

    static func reason(_ reason: TeamEncryptionCheck.Reason) -> String {
        switch reason {
        case .noKeys: String(localized: "Hasn't set up a recovery key")
        case .notConfirmed: String(localized: "Not confirmed by an owner or admin")
        case .licenseKey: String(localized: "Signs in with a license key only")
        case .oldApp: String(localized: "Uses an old version of TablePro")
        }
    }

    static func device(_ device: TeamEncryptionCheck.Device) -> String {
        let platform = switch device.platform {
        case "macos": "Mac"
        case "windows": "Windows"
        default: device.platform
        }
        var parts = [device.name]
        if let version = device.appVersion {
            parts.append(String(format: String(localized: "TablePro %1$@ on %2$@"), version, platform))
        } else {
            parts.append(platform)
        }
        if let lastSeen = device.lastSeen {
            let elapsed = Date.RelativeFormatStyle(presentation: .numeric, unitsStyle: .wide)
            parts.append(String(format: String(localized: "last seen %@"), lastSeen.formatted(elapsed)))
        }
        return parts.joined(separator: ", ")
    }

    // MARK: - Progress

    static func progress(_ progress: TeamEncryptionProgress) -> String {
        String(format: String(localized: "%1$lld of %2$lld items"), Int64(progress.done), Int64(progress.total))
    }

    static func phase(_ phase: TeamEncryptionProgress.Phase) -> String {
        switch phase {
        case .converting:
            String(localized: "Encrypting this library")
        case .paused:
            String(localized: "Paused")
        case .waitingForDecisions:
            String(localized: "Waiting for you to keep or remove some items")
        case .waitingForNetwork:
            String(localized: "Waiting for the server. This goes on by itself.")
        case .failed(let code):
            failure(code: code)
        case .done:
            String(localized: "End-to-end encrypted")
        }
    }

    static func title(of item: TeamItemToDecide) -> String {
        if let name = item.name, !name.isEmpty { return name }
        return item.kind == nil ? item.record.kindName : String(localized: "Untitled")
    }

    static func kind(of item: TeamItemToDecide) -> String {
        item.kind.map { kindName($0) } ?? String(localized: "An item this version of TablePro doesn't know")
    }

    static func reason(_ reason: TeamItemToDecide.Reason) -> String {
        switch reason {
        case .changed: String(localized: "It differs from the copy this Mac last got.")
        case .notOnThisDevice: String(localized: "This Mac hasn't seen it before.")
        case .noLocalCopy: String(localized: "This Mac no longer has its own copy.")
        }
    }

    // MARK: - Failures

    // Nil for a cancel, which shows nothing.
    static func failure(_ error: any Error) -> String? {
        if let failure = error as? TeamLibraryFailure {
            return TeamLibraryPublishing.failureText(failure)
        }
        if case .Failed(let info)? = error as? CoreError, let text = libraryText(info.code) {
            return text
        }
        return TeamKeysFailureText.message(error)
    }

    static func failure(code: String) -> String {
        libraryText(code) ?? TeamKeysFailureText.message(code: code)
    }

    private static func libraryText(_ code: String) -> String? {
        let failure = TeamLibraryFailure(code: code)
        switch failure {
        case .encryptionOff, .noTeamKey, .notConfirmed, .rotationDue, .sealingUndone, .serverTooOld, .writeForbidden,
             .licenseExpired, .unreadable:
            return TeamLibraryPublishing.failureText(failure)
        case .signedOut where code.hasPrefix("sync.team_library."):
            return TeamLibraryPublishing.failureText(failure)
        default:
            return nil
        }
    }
}
