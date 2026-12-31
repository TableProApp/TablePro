//
//  TeamEncryptionText.swift
//  TablePro
//

import Foundation
import TableProFFI

// What an owner can do about a blocker without leaving the sheet.
internal enum TeamEncryptionFix: Equatable, Identifiable {
    case createKeys
    case upload
    case discard
    case resolveConflicts

    var id: Self { self }

    var title: String {
        switch self {
        case .createKeys: String(localized: "Create Team Keys")
        case .upload: String(localized: "Upload Now")
        case .discard: String(localized: "Discard…")
        case .resolveConflicts: String(localized: "Resolve…")
        }
    }

    var identifier: String {
        switch self {
        case .createKeys: "team-encryption-create-keys"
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

    static func name(of status: TeamEncryptionStatus) -> String? {
        status.hasItemsInTheClear ? String(localized: "Not fully encrypted") : status.state.map { name(of: $0) }
    }

    static func line(for status: TeamEncryptionStatus, state: TeamEncryptionState, isOwner: Bool) -> TeamEncryptionStateLine {
        guard status.hasItemsInTheClear else {
            let line = line(for: state, isOwner: isOwner)
            if state == .sealing, !isOwner, status.access != .ready {
                return TeamEncryptionStateLine(
                    symbol: line.symbol,
                    isWarning: line.isWarning,
                    title: line.title,
                    message: String(localized: "The owner is encrypting this library.")
                )
            }
            guard status.waitingItems > 0 else { return line }
            return TeamEncryptionStateLine(
                symbol: line.symbol,
                isWarning: line.isWarning,
                title: line.title,
                message: line.message + " " + waitingItems(status.waitingItems, isOwner: isOwner)
            )
        }
        return TeamEncryptionStateLine(
            symbol: NoticeSeverity.warning.symbolName,
            isWarning: true,
            title: String(localized: "Not fully encrypted"),
            message: itemsInTheClear(status.waitingItems)
        )
    }

    static func line(for state: TeamEncryptionState, isOwner: Bool) -> TeamEncryptionStateLine {
        let title = name(of: state)
        switch state {
        case .unavailable:
            return TeamEncryptionStateLine(
                symbol: "lock.open",
                isWarning: false,
                title: title,
                message: String(localized: "This server doesn't offer encryption for this team.")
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
                    ? String(localized: "Teammates with access can keep working meanwhile.")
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

    nonisolated static func itemsInTheClear(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 item on the server isn't encrypted.")
            : String(format: String(localized: "%lld items on the server aren't encrypted."), Int64(count))
    }

    nonisolated static func waitingItems(_ count: Int, isOwner: Bool) -> String {
        if count == 1 {
            return isOwner
                ? String(localized: "1 item shows once your computer has encrypted it.")
                : String(localized: "1 item shows once the owner's computer has encrypted it.")
        }
        return String(
            format: isOwner
                ? String(localized: "%lld items show once your computer has encrypted them.")
                : String(localized: "%lld items show once the owner's computer has encrypted them."),
            Int64(count)
        )
    }

    // MARK: - The check

    static func itemsToEncrypt(_ count: Int) -> String {
        switch count {
        case 0: String(localized: "The library has nothing to encrypt yet.")
        case 1: String(localized: "1 item to encrypt.")
        default: String(format: String(localized: "%lld items to encrypt."), Int64(count))
        }
    }

    // `keys` is this team's key status, which says why this account doesn't hold the key. An account with no keys of its
    // own can't create the team's either.
    static func line(
        for blocker: TeamEncryptionCheck.Blocker,
        id: Int,
        keys: TeamKeyStatus?,
        hasOwnKeys: Bool = true
    ) -> TeamEncryptionBlockerLine {
        let (text, fixes): (String, [TeamEncryptionFix]) = switch blocker {
        case .notHolder:
            hasOwnKeys
                ? notHolder(keys)
                : (String(localized: "Your account has no recovery key yet. Create it in Settings > Account > End-to-End Encryption first."), [])
        case .rotationDue:
            (
                String(localized: "A team key change is due. A computer that holds the key finishes it the next time it syncs. Check again after that."),
                []
            )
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
        case .unknown:
            (
                String(localized: "The server has a reason this version of TablePro doesn't know. Update TablePro, or ask your server's admin."),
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
            (String(localized: "Your account doesn't hold the team key. An admin needs to confirm you."), [])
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
        case .unknown: String(localized: "Can't open the library, for a reason this version of TablePro doesn't know")
        }
    }

    static func device(_ device: TeamEncryptionCheck.Device) -> String {
        let platform: String? = switch device.platform {
        case "macos": "Mac"
        case "windows": "Windows"
        case "linux": "Linux"
        default: device.platform
        }
        var parts = [device.name ?? String(localized: "Unnamed computer")]
        switch (device.appVersion, platform) {
        case let (version?, platform?):
            parts.append(String(format: String(localized: "TablePro %1$@ on %2$@"), version, platform))
        case (let version?, nil):
            parts.append(String(format: String(localized: "TablePro %@"), version))
        case (nil, let platform?):
            parts.append(platform)
        case (nil, nil):
            break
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
            failed(code, goesOn: !phase.isStalled)
        case .done:
            String(localized: "End-to-end encrypted")
        }
    }

    private static func failed(_ code: String, goesOn: Bool) -> String {
        guard goesOn else { return failure(code: code) }
        return String(format: String(localized: "%@ TablePro tries again shortly."), failure(code: code))
    }

    static func title(of item: TeamItemToDecide) -> String {
        if let name = item.name, !name.isEmpty { return name }
        return String(localized: "Untitled")
    }

    static func kind(of item: TeamItemToDecide) -> String {
        item.kind.map { kindName($0) } ?? String(
            format: String(localized: "This version of TablePro can't show this kind of item (%@)."), item.record.kindName
        )
    }

    static func reason(_ reason: TeamItemToDecide.Reason) -> String {
        switch reason {
        case .changed: String(localized: "Differs from the copy on this Mac.")
        case .notOnThisDevice: String(localized: "It isn't on this Mac.")
        case .noLocalCopy: String(localized: "This Mac knew this item and no longer has a copy.")
        case .unreadable: String(localized: "It looks encrypted and can't be read.")
        case .waitingForApproval:
            String(localized: "It still waits for your approval on this Mac. Keep encrypts it for the team and doesn't approve it here.")
        case .notApplied:
            String(localized: "You chose not to apply it on this Mac. Keep encrypts it for the team and doesn't apply it here.")
        case .newDestination:
            String(localized: "Keep encrypts the new values for the team and doesn't approve them on this Mac.")
        case .sameId:
            String(localized: "Another item has the same ID with different capitalization. It can only be removed.")
        case .refused(code: "too_large"): String(localized: "It's too large once encrypted. Make it smaller, or remove it.")
        case .refused(code: "secret_key"):
            String(localized: "It holds a password or another secret, which the library never stores. It can only be removed.")
        case .refused(code: "quota_exceeded"):
            String(localized: "The server has no room for it. Make room there, then try again.")
        case .refused: String(localized: "The server refused it once encrypted. Try again, or remove it if the team doesn't need it.")
        }
    }

    static var signsInElsewhere: String {
        String(localized: "It now signs in somewhere else than the copy on this Mac. The values shown here are the server's.")
    }

    struct Detail: Equatable, Identifiable {
        let label: String
        let value: String
        var isCode = false

        var id: String { label }
    }

    static func details(of connection: TeamItemToDecide.Connection) -> [Detail] {
        [
            connection.engine.map { Detail(label: String(localized: "Type"), value: $0) },
            connection.host.map { Detail(label: String(localized: "Host"), value: $0) },
            connection.port.map { Detail(label: String(localized: "Port"), value: $0) },
            connection.database.map { Detail(label: String(localized: "Database"), value: $0) },
            connection.username.map { Detail(label: String(localized: "Username"), value: $0) },
            connection.sshHost.map { Detail(label: String(localized: "SSH Host"), value: $0) },
            connection.tunnelCommand.map { Detail(label: String(localized: "Tunnel Command"), value: $0, isCode: true) },
            connection.startupCommands.map { Detail(label: String(localized: "Startup Commands"), value: $0, isCode: true) },
        ].compactMap { $0 }
    }

    static func moreSettings(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 more setting")
            : String(format: String(localized: "%lld more settings"), Int64(count))
    }

    static func value(of member: TeamItemToDecide.Member) -> String {
        member.value ?? String(localized: "A secret, not shown")
    }

    // MARK: - Failures

    // Nil for a cancel, which shows nothing.
    static func failure(_ error: any Error, isOwner: Bool) -> String? {
        if let failure = error as? TeamLibraryFailure {
            return TeamLibraryPublishing.failureText(failure)
        }
        if case .Failed(let info)? = error as? CoreError, let text = text(info.code, isOwner: isOwner) {
            return text
        }
        return TeamKeysFailureText.message(error)
    }

    // Only the owner's Mac encrypts a library, so its codes speak to the owner unless told otherwise.
    static func failure(code: String, isOwner: Bool = true) -> String {
        text(code, isOwner: isOwner) ?? TeamKeysFailureText.message(code: code)
    }

    private static func text(_ code: String, isOwner: Bool) -> String? {
        (isOwner ? ownerText(code) : nil) ?? encryptionText(code) ?? libraryText(code)
    }

    // The library's own words send everyone else to the owner.
    private static func ownerText(_ code: String) -> String? {
        switch code {
        case "sync.team_library.no_team_key":
            String(localized: "This team has no keys yet. Create them on the team's page.")
        case "sync.team_library.not_confirmed":
            String(localized: "Your account doesn't hold the team key. An admin needs to confirm you.")
        default:
            nil
        }
    }

    private static func encryptionText(_ code: String) -> String? {
        switch code {
        case "sync.team_library.encryption_unavailable":
            String(localized: "This server doesn't offer encryption for this team.")
        case "sync.team_library.not_owner":
            String(localized: "Only the team's owner can do this.")
        case "sync.team_library.not_ready":
            String(localized: "Something changed on the team, so this can't start yet. Try again in a moment.")
        case "sync.team_library.conversion_stalled":
            String(localized: "The server keeps asking for items that are already encrypted. Ask your server's admin, then resume.")
        case "sync.team_library.left_in_the_clear":
            String(localized: "The server says this library is encrypted, but still holds items that aren't. Ask your server's admin, then try again.")
        case "sync.seat_required":
            String(localized: "You need a seat on this team to turn on its encryption. Assign yourself one on the web, then try again.")
        case "sync.unimplemented":
            TeamLibraryPublishing.failureText(.unavailable)
        default:
            nil
        }
    }

    private static func libraryText(_ code: String) -> String? {
        let failure = TeamLibraryFailure(code: code)
        switch failure {
        case .encryptionOff, .noTeamKey, .noVaultKey, .notConfirmed, .rotationDue, .keyStopped, .keyEnded, .updateNeeded,
             .sealingUndone, .serverTooOld, .writeForbidden, .licenseExpired, .unreadable:
            return TeamLibraryPublishing.failureText(failure)
        case .signedOut where code.hasPrefix("sync.team_library."):
            return TeamLibraryPublishing.failureText(failure)
        default:
            return nil
        }
    }
}
