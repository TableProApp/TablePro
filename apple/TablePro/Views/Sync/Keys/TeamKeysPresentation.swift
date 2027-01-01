//
//  TeamKeysPresentation.swift
//  TablePro
//

import Foundation
import TableProFFI
import TableProPluginKit

// What the team key status row says and offers. The order is the order of precedence: an ended or stopped team key
// says so before anything else about it.
internal enum TeamKeyStatus: Equatable {
    case ended
    case updateNeeded
    case stoppedCatchUp(version: UInt32?)
    case restoreWait
    case restartHeld
    case newestKeyWaits(TeamNewestKeyWait)
    case noKeys(canCreate: Bool)
    // This Mac has not read the team's roster yet, or has the version but not yet who holds it, so no key action is
    // offered (core ADR 0118, 0120).
    case readingKeys
    case noHolderLeft(canRestart: Bool)
    case awaitingConfirmation
    // This account waits while it is the team's only owner or admin, so a holder must be made an admin first.
    case awaitingAnotherAdmin
    case rotationDue
    // The rotation waits for these members, who hold the key: this version can't read their newest keys, or this Mac
    // can't prove they still should get the next one, as after a recovery (core ADR 0108).
    case rotationWaits(for: [TeamMemberKeys])
    case holder(version: UInt32)
}

internal enum TeamMemberAction: Equatable {
    case confirm
    case compareAgain
    case compareKeyChange
}

internal enum TeamKeyNoticeAction: Equatable {
    case compareKeyChange(account: String)
    case compareRestart
}

internal struct TeamKeyNotice: Equatable, Identifiable {
    let id: String
    let text: String
    let severity: NoticeSeverity
    let action: TeamKeyNoticeAction?
}

internal enum TeamKeysPresentation {
    static func status(_ snapshot: TeamKeysSnapshot, team: TeamKeysTeam) -> TeamKeyStatus {
        switch snapshot.state {
        case .ended:
            return .ended
        case .stopped:
            switch snapshot.stoppedCause {
            case .restartHeld: return .restartHeld
            case .restoreWait: return .restoreWait
            case .catchUp, nil: return .stoppedCatchUp(version: snapshot.version)
            }
        case .ok:
            break
        }
        if snapshot.needsUpdate {
            return .updateNeeded
        }
        if let wait = snapshot.newestKeyWait {
            return .newestKeyWaits(wait)
        }
        // Before the roster is read, no version can mean a team with no keys or one this Mac has not pulled yet.
        guard snapshot.rosterKnown else {
            return .readingKeys
        }
        guard let version = snapshot.version else {
            return .noKeys(canCreate: team.role == .owner)
        }
        // A restart before this Mac read who holds the version would replace a key the account may hold.
        if !snapshot.holdersKnown {
            return .readingKeys
        }
        // 0056, Teams, No holder left: only an owner restarts, and only while no one on the roster holds the key.
        if !snapshot.holder, !snapshot.members.contains(where: \.isHolder) {
            return .noHolderLeft(canRestart: team.role == .owner)
        }
        if !snapshot.holder {
            return snapshot.soleConfirmer ? .awaitingAnotherAdmin : .awaitingConfirmation
        }
        guard snapshot.rotationDue else { return .holder(version: version) }
        let waits = snapshot.members.filter {
            !$0.isYou && $0.isHolder && ($0.status == .updateNeeded || $0.status == .awaitingConfirmation)
        }
        return waits.isEmpty ? .rotationDue : .rotationWaits(for: waits)
    }

    // Wrapping the current version is a write under the team key, so a stopped Mac and a non-holder confirm no one, and
    // neither does one whose version isn't the newest.
    static func canWrapCurrentVersion(_ snapshot: TeamKeysSnapshot, team: TeamKeysTeam) -> Bool {
        team.managesKeys && snapshot.state == .ok && snapshot.holder && snapshot.version != nil && !snapshot.needsUpdate
            && snapshot.newestKeyWait == nil
    }

    // Confirming a stopped device again rotates the key.
    static func canReconfirm(_ device: TeamStoppedDevice, in snapshot: TeamKeysSnapshot) -> Bool {
        device.canReconfirm && !snapshot.needsUpdate && snapshot.newestKeyWait == nil
    }

    static func newestKeyWaitsText(_ wait: TeamNewestKeyWait) -> String {
        let text = wait.wordsDiffer
            ? String(localized: """
                The words or keys of %@ didn't match on one of your devices. Compare them again before this Mac uses the team's newest key.
                """)
            : String(localized: "The keys of %@ changed. Compare their words before this Mac uses the team's newest key.")
        return String(format: text, VaultText.name(wait.person))
    }

    static func action(for member: TeamMemberKeys, in snapshot: TeamKeysSnapshot, team: TeamKeysTeam) -> TeamMemberAction? {
        guard !member.isYou else { return nil }
        switch member.status {
        case .alert:
            return .compareKeyChange
        case .wordsDiffer:
            return .compareAgain
        case .awaitingConfirmation:
            return canWrapCurrentVersion(snapshot, team: team) ? .confirm : nil
        case .holder, .noKeys, .updateNeeded:
            return nil
        }
    }

    // Owners can restart with no member at all, so the restart lists only those who could take a wrap. A member under
    // a key-change alert takes none until this Mac accepts the new key (0056, Pins), so it is left out until then.
    static func restartCandidates(_ snapshot: TeamKeysSnapshot) -> [TeamMemberKeys] {
        snapshot.members.filter { !$0.isYou && ($0.status == .awaitingConfirmation || $0.status == .holder) }
    }

    static func restartWaitsForKeyChange(_ snapshot: TeamKeysSnapshot) -> [TeamMemberKeys] {
        snapshot.members.filter { !$0.isYou && $0.status == .alert }
    }

    static func restartWaitsForWords(_ snapshot: TeamKeysSnapshot) -> [TeamMemberKeys] {
        snapshot.members.filter { !$0.isYou && $0.status == .wordsDiffer }
    }

    static func statusText(of member: TeamMemberKeys) -> String {
        switch member.status {
        case .holder: String(localized: "Confirmed")
        case .awaitingConfirmation: String(localized: "Waiting for confirmation")
        case .noKeys: String(localized: "Waiting for this person to set up their keys")
        case .alert: String(localized: "Keys changed")
        case .wordsDiffer: String(localized: "Their words or keys didn't match on one of your devices")
        case .updateNeeded: String(localized: "May use a newer TablePro. Update this Mac to share keys with this person.")
        }
    }

    static func roleName(_ role: TeamRoleTag) -> String {
        switch role {
        case .owner: String(localized: "Owner")
        case .admin: String(localized: "Admin")
        case .editor: String(localized: "Editor")
        case .member: String(localized: "Member")
        }
    }

    static func memberTitle(_ member: TeamMemberKeys) -> String {
        member.isYou ? String(format: String(localized: "%@ (You)"), member.displayName) : member.displayName
    }

    // A driver's own secret is `plugin.<field id>`, named by the label that driver gives the field.
    static func secretName(_ fieldKey: String, driverLabel: (String) -> String?) -> String {
        switch fieldKey {
        case "password": return String(localized: "Password")
        case "ssh_password": return String(localized: "SSH password")
        case "ssh_totp_secret": return String(localized: "SSH one-time code secret")
        default:
            guard fieldKey.hasPrefix("plugin.") else { return String(localized: "Secret") }
            return driverLabel(String(fieldKey.dropFirst("plugin.".count))) ?? String(localized: "Secret")
        }
    }

    // The label the connection's driver gives that secure field, while the driver is known on this Mac.
    static func driverFieldLabel(_ fieldID: String, driver: String?, registry: PluginMetadataRegistry = .shared) -> String? {
        guard let driver else { return nil }
        return registry.snapshot(for: DatabaseType(rawValue: driver))?.connection.additionalConnectionFields
            .first { $0.id == fieldID && $0.isSecure }?.label
    }

    // The notices about this team and its members. A stopped or ended team key shows in the status row instead.
    static func notices(_ notices: [KeyNoticeInfo], team: TeamKeysTeam, snapshot: TeamKeysSnapshot?) -> [TeamKeyNotice] {
        notices.compactMap { notice -> TeamKeyNotice? in
            switch notice.kind {
            case .keysChanged(let account):
                guard let member = snapshot?.member(account) else { return nil }
                return TeamKeyNotice(
                    id: notice.id,
                    text: String(
                        format: member.status == .wordsDiffer
                            ? String(localized: "%@'s words or keys didn't match on one of your devices. Compare their words.")
                            : String(localized: "%@'s keys changed. Compare their words before sharing team keys with them."),
                        member.displayName
                    ),
                    severity: .warning,
                    action: .compareKeyChange(account: account)
                )
            case .recoveryKeyReplaced(let account):
                guard let member = snapshot?.member(account) else { return nil }
                return TeamKeyNotice(
                    id: notice.id,
                    text: String(format: String(localized: "%@ replaced their recovery key."), member.displayName),
                    severity: .info,
                    action: nil
                )
            case .teamKeyRestarted(let scope) where scope == team.id:
                return TeamKeyNotice(
                    id: notice.id,
                    text: team.vaultOf == nil
                        ? String(localized: "The team key was started over.")
                        : String(localized: "The vault's key was started over."),
                    severity: .info,
                    action: nil
                )
            // A vault's page says these two in its key's own note.
            case .restartHeld(let scope, let signer) where scope == team.id && team.vaultOf == nil:
                return TeamKeyNotice(
                    id: notice.id,
                    text: restartHeldText(signer: snapshot?.member(signer)),
                    severity: .warning,
                    action: .compareRestart
                )
            case .supersededWrap(let scope) where scope == team.id:
                return TeamKeyNotice(
                    id: notice.id,
                    text: team.vaultOf == nil
                        ? String(
                            localized: """
                                A teammate's Mac sent the team key to your old keys, so TablePro shared your current keys with the team again. \
                                The server may have kept your key change from that teammate.
                                """
                        )
                        : String(
                            localized: """
                                Someone's Mac sent the vault's key to your old keys, so TablePro shared your current keys with the vault again. \
                                The server may have kept your key change from that person.
                                """
                        ),
                    severity: .warning,
                    action: nil
                )
            case .conflict(let scope) where scope == team.id && team.vaultOf == nil:
                return TeamKeyNotice(
                    id: notice.id,
                    text: String(
                        localized: "The server offered a team key that differs from one this Mac already checked. This Mac stopped using this team's keys."
                    ),
                    severity: .error,
                    action: nil
                )
            default:
                return nil
            }
        }
    }

    static func rotationMessage(encrypted: Bool) -> String {
        let change = encrypted
            ? String(localized: "Every confirmed member gets the new key. Changes to this team's library go up again once it is done.")
            : String(localized: "Every confirmed member gets the new key. New passwords for this team can be saved again once it is done.")
        let check = String(localized: "A lost computer may have confirmed someone, so check who is marked Confirmed first.")
        return change + "\n\n" + check
    }

    static func rotationWaitsText(for members: [TeamMemberKeys], managesKeys: Bool) -> String {
        let unconfirmed = members.filter { $0.status == .awaitingConfirmation }
        if !unconfirmed.isEmpty {
            guard managesKeys else {
                return String(localized: "A team key change is due. The TablePro of an owner or admin finishes it the next time it syncs.")
            }
            return String(
                format: String(
                    localized: """
                        Confirm %@ again, so the team key can change. That's needed after you or another owner or admin used a \
                        recovery key. Confirm everyone on the same computer, compare the words with each person first, and remove \
                        anyone you don't know from the team. Until then your changes to this team wait here, and a lost computer can \
                        still open what the team shares.
                        """
                ),
                names(unconfirmed)
            )
        }
        return String(
            format: String(
                localized: """
                    A team key change is due, but this version of TablePro can't read the newest keys of %@. Update TablePro on \
                    this Mac. If it's already up to date, an owner or admin can rotate the key without them.
                    """
            ),
            names(members)
        )
    }

    static func names(_ members: [TeamMemberKeys]) -> String {
        members.map(\.displayName).formatted(.list(type: .and))
    }

    // What someone standing in for the member would get. `sharesKey` is false on a Mac that only pins the keys.
    static func uncomparedWarning(_ member: TeamMemberKeys, team: String, sharesKey: Bool, opensLibrary: Bool) -> String {
        guard sharesKey else {
            return String(
                format: String(localized: """
                    If someone is standing in for %@, this Mac trusts that person's keys from now on. If their words didn't match \
                    before, don't accept without comparing.
                    """),
                member.displayName
            )
        }
        return String(
            format: opensLibrary
                ? String(localized: """
                    If someone is standing in for %1$@, that person can open the whole library of “%2$@”: every connection, query and \
                    saved password. Only comparing the six words shows it. If their words didn't match before, don't accept without \
                    comparing.
                    """)
                : String(localized: """
                    If someone is standing in for %1$@, that person can open every password saved for “%2$@”. Only comparing the six \
                    words shows it. If their words didn't match before, don't accept without comparing.
                    """),
            member.displayName,
            team
        )
    }

    static func absenceText(_ name: String, from absence: TeamAbsence) -> String {
        let text = switch absence {
        case .vault: String(localized: "%@ is no longer in this vault. Comparing their words doesn't give them its key.")
        case .team: String(localized: "%@ is no longer in the team. Comparing their words doesn't give them any key.")
        }
        return String(format: text, name)
    }

    static func differedText(_ member: TeamMemberKeys) -> String {
        member.absence == nil
            ? String(localized: "Their words or keys didn't match on one of your devices. This Mac won't give them a team key until they do.")
            : String(localized: "Their words or keys didn't match on one of your devices.")
    }

    // Someone out of the team has no page of it, so no place is named for their words.
    static func compareInstructions(_ member: TeamMemberKeys, page: String) -> String {
        if member.absence == .team {
            return String(format: String(localized: "Ask %@ to check their own six words, then compare them with these."), member.displayName)
        }
        let text = member.status == .wordsDiffer
            ? String(localized: "Ask %@ to check their own words under Settings > Account > Teams > %@ > Show My Words, then compare them with these.")
            : String(localized: "Ask %@ to read the six words under Settings > Account > Teams > %@ > Show My Words. Confirm only if they match these.")
        return String(format: text, member.displayName, page)
    }

    static func mismatchTitle(_ member: TeamMemberKeys) -> String {
        member.absence == nil
            ? String(format: String(localized: "Don't Confirm “%@”"), member.displayName)
            : String(format: String(localized: "%@'s Words Don't Match"), member.displayName)
    }

    // Another owner or admin, and this account's other devices, know nothing of it.
    static func mismatchText(_ member: TeamMemberKeys? = nil) -> String {
        guard member?.absence == nil else {
            return String(localized: """
                Ask them to check their own words, then compare again. If they still don't match, someone may be standing in for them: \
                tell the person who runs your TablePro server.
                """)
        }
        return String(localized: """
            This Mac won't give them the key of any team you share until their words match. Another owner or admin still can. Ask them \
            to check their own words, then compare again. If they still don't match, someone may be standing in for them: tell the \
            person who runs your TablePro server.
            """)
    }

    // Names both, since the sheet's title shows no email.
    static func renamedText(from before: ShownAsInfo, to now: ShownAsInfo) -> String {
        String(
            format: String(localized: "You compared words with them as %1$@. The server now shows them as %2$@. Compare the words again."),
            fullName(before),
            fullName(now)
        )
    }

    private static func fullName(_ shown: ShownAsInfo) -> String {
        guard let name = shown.name else { return shown.email ?? String(localized: "Unknown person") }
        return shown.email.map { "\(name) (\($0))" } ?? name
    }

    static func codeText(_ comparison: TeamCodeComparison, of member: TeamMemberKeys, in snapshot: TeamKeysSnapshot?) -> String {
        switch comparison {
        case .matches:
            return String(localized: "Their code matches. You can confirm them.")
        case .differs:
            return String(localized: "Their code doesn't match the keys this Mac has for them. Don't confirm them.")
        case .own:
            return String(format: String(localized: "That's your own code. Ask %@ to show theirs."), member.displayName)
        case .someoneElse(let account):
            guard let owner = snapshot?.member(account) else {
                return String(
                    format: String(localized: """
                        That code is someone else's. Ask %1$@ to show theirs. If this is on %1$@'s own screen, click Words Don't Match.
                        """),
                    member.displayName
                )
            }
            return String(
                format: String(localized: """
                    That code is %1$@'s. Ask %2$@ to show theirs. If this is on %2$@'s own screen, click Words Don't Match.
                    """),
                owner.displayName,
                member.displayName
            )
        case .unreadable:
            return String(localized: "No TablePro code was found in the photo. Try again closer to the screen.")
        }
    }

    static func restartHeldText(signer: TeamMemberKeys?) -> String {
        guard let signer else {
            return String(
                localized: "Someone who is not on this team started the team key over. Don't accept it unless an owner tells you why."
            )
        }
        return String(
            format: String(localized: "%@ started the team key over. Compare their words before this Mac uses it."),
            signer.displayName
        )
    }
}

// The words a key flow's failure shows. Nil for a cancel, which shows nothing.
@MainActor
internal enum TeamKeysFailureText {
    static func message(_ error: any Error) -> String? {
        if let stepUp = StepUpRetry.failure(error) {
            switch stepUp {
            case .canceled: return nil
            case .timedOut: return StepUpRetry.timedOutMessage
            case .failed(let message): return message
            }
        }
        if error is KeyServiceUnavailable {
            return String(localized: "Sign in to your TablePro account to use end-to-end keys.")
        }
        guard let error = error as? CoreError else { return generic }
        guard case .Failed(let info) = error else { return nil }
        if case .rejected(let code)? = info.sync {
            return rejected(code)
        }
        return message(code: info.code)
    }

    static var updateNeeded: String {
        String(
            localized: """
                Keys this team uses may have been changed by a newer version of TablePro. Update TablePro on this Mac. If it's \
                already up to date, use Check Again in Settings > Account > Teams.
                """
        )
    }

    nonisolated static var rotationBlocked: String {
        String(
            localized: """
                The team key has to change first, and that waits for someone who holds it, so your edits wait here. Update \
                TablePro. If it's already up to date, Team Settings says who it waits for, and what to do.
                """
        )
    }

    nonisolated static var accountChoice: String {
        String(
            localized: """
                Another account's data on this Mac waits for your choice, so your own data stays on this Mac. Choose Move My Data or \
                Start Empty in Settings > Sync.
                """
        )
    }

    private static var generic: String {
        String(localized: "Something went wrong. Try again.")
    }

    static func message(code: String) -> String {
        switch code {
        case "sync.cancelled":
            return generic
        case "sync.unimplemented":
            return String(localized: "End-to-end keys are not available in this build yet.")
        case "sync.network":
            return String(localized: "TablePro couldn't reach the server. Check your connection and try again.")
        case "sync.server", "sync.rate_limited", "sync.restore_check_unavailable", "sync.idempotency_in_progress":
            return String(localized: "The server couldn't take this right now. Try again in a moment.")
        case "sync.signed_out":
            return String(localized: "Sign in to your TablePro account again, then try again.")
        case "sync.interactive_sign_in_required":
            return String(localized: "This Mac signed in with a license key. Sign in to your TablePro account in Settings > Account, then try again.")
        case "sync.device_removed":
            return String(localized: "This Mac was removed from your account. Sign in again to use your keys.")
        case "sync.device_not_approved":
            return String(localized: "Approve this Mac from another of your devices first.")
        case "sync.locked":
            return String(localized: "This Mac is locked. Approve it again from another of your devices.")
        case "sync.update_needed":
            return AccountKeysText.lockMessage(.updateNeeded)
        case "sync.account_choice":
            return accountChoice
        case "sync.not_allowed":
            return String(localized: "This Mac can't do that right now.")
        case "sync.team_not_read":
            return String(localized: "This Mac is still reading the team from the server. Try again in a moment.")
        case "sync.team_key_change_first":
            return String(
                localized: """
                    Nothing changed, because the team key has to change first. If you used your recovery key on another \
                    computer, confirm everyone there. Otherwise confirm whoever is still waiting here, or try again once the \
                    key has changed.
                    """
            )
        case "sync.team_library.key_stopped":
            return String(
                localized: """
                    Nothing changed, because this Mac doesn't use the newest team key yet. The team's page says what it needs.
                    """
            )
        case "sync.name_changed":
            return String(localized: "Their name or email isn't the one you compared words under. Compare the words again.")
        case "sync.typed_back_wrong":
            return String(localized: "The groups you typed don't match the recovery key. Check them and try again.")
        case "sync.unknown":
            return String(localized: "That step is no longer open. Start again.")
        case "keys.not_holder":
            return String(localized: "The account that made this team key didn't hold the key before it, so this Mac won't use it.")
        case "keys.stale":
            return String(localized: "This Mac's keys are behind. Wait for it to sync, then try again.")
        case "keys.conflict":
            return String(localized: "The server offered a key that differs from one this Mac already checked, so nothing changed.")
        case "keys.recovery_key":
            return String(localized: "That isn't a valid recovery key. Check it and try again.")
        case "sync.wrong_recovery_key":
            return String(localized: """
                That isn't the recovery key the server has for your account. If you replaced it, enter the new one. \
                After a server restore, it may be the one you had when the backup was made.
                """)
        case "keys.suite", "sync.team_library.update_needed":
            return updateNeeded
        default:
            if let reason = queryMove(code) {
                return reason
            }
            if code.hasPrefix("keys.") {
                return String(localized: "The keys the server sent didn't check out, so nothing changed.")
            }
            return generic
        }
    }

    // Why a query stays where it is, or came back (core ADR 0157), and why a version is not restored (0161).
    private static func queryMove(_ code: String) -> String? {
        switch code {
        case "sync.team_library.rotation_blocked":
            rotationBlocked
        case "sync.team_library.malformed":
            String(localized: "Team Library holds an item this version can't read.")
        case "sync.team_library.only_on_this_computer":
            String(
                localized: """
                    This query wouldn't sync outside the team, because its connection isn't in your list or stays on this Mac. The \
                    team keeps its copy.
                    """
            )
        case "sync.team_library.not_in_icloud":
            String(localized: "The team keeps its copy until iCloud has this query too.")
        case "sync.team_library.my_queries_not_synced":
            String(localized: "The team keeps its copy until your own queries sync again.")
        case "sync.team_library.came_back":
            String(localized: "This query was deleted in the other place, so TablePro put it back.")
        case "sync.team_library.item_gone":
            String(localized: "This item isn't there anymore. Someone may have moved or deleted it.")
        case "sync.team_library.item_differs":
            String(localized: "A different version of this item is already there, so nothing changed.")
        case "sync.team_library.still_moving":
            String(localized: "This item is still being moved. Try again once it has arrived.")
        case "sync.team_library.in_conflict":
            String(localized: "This item was changed in two places. Choose which version to keep, then try again.")
        case "sync.team_library.needs_approval":
            String(
                localized: """
                    This connection isn't on this Mac yet, because it needs your approval. Review it first, then restore the \
                    version.
                    """
            )
        case "sync.team_library.id_case_collision", "id_case_collision":
            String(localized: "The team has two items under this id, so TablePro can't move it.")
        case "too_large":
            String(localized: "This item is too large for the team library.")
        case "quota_exceeded":
            String(localized: "The team library is full.")
        default:
            nil
        }
    }

    static func rejected(_ code: String) -> String {
        switch code {
        case "create_only":
            return String(localized: "Someone else made this change at the same time. The latest state is shown.")
        case "role":
            return String(localized: "Your role on this team doesn't allow this.")
        case "team_full":
            return String(localized: "5,000 members of this team already hold its key. An admin needs to split the team.")
        case "key_dependency":
            return String(localized: "This person hasn't shared their keys with the team yet. Try again later.")
        case "rotation_due":
            return String(localized: "The team key needs to be rotated first.")
        case "reset_held":
            return String(localized: "The reset can't finish before its waiting period ends.")
        case "request_closed":
            return String(localized: "That step is no longer open. Start again.")
        default:
            return String(localized: "The server refused the change. Try again.")
        }
    }
}
