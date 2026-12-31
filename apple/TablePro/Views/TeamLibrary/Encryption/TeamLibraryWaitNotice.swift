//
//  TeamLibraryWaitNotice.swift
//  TablePro
//

import SwiftUI
import TableProFFI

internal enum TeamLibraryWaitAction: Equatable {
    case signIn
    case openEncryption
    case openTeam(id: String, name: String)
    case openVault(id: String, name: String, teamID: String)

    var title: String {
        switch self {
        case .signIn: LicenseNoticeAction.renewSignIn.title
        case .openEncryption: String(localized: "Open Encryption Settings")
        case .openTeam: String(localized: "Open Team Settings")
        case .openVault: String(localized: "Open Vault Settings")
        }
    }

    @MainActor
    func perform() {
        switch self {
        case .signIn:
            Task { await AccountSignInRenewal.run() }
        case .openEncryption:
            WindowOpener.shared.openSettings(SettingsLocation(page: .accountEncryption))
        case .openTeam(let id, let name):
            WindowOpener.shared.openSettings(SettingsLocation(
                pane: .account,
                routes: [.page(.accountTeams), .team(id: id, name: name)]
            ))
        case .openVault(let id, let name, let teamID):
            VaultSettings.open(vault: id, name: name, teamID: teamID)
        }
    }
}

// What a team waits for, over the lists its items would be in.
internal struct TeamLibraryWaitPresentation: Equatable {
    let severity: NoticeSeverity
    let title: String
    let detail: String
    let action: TeamLibraryWaitAction

    init(_ wait: TeamLibraryWait) {
        let team = wait.vaultOf.map { TeamLibraryWaitAction.openVault(id: wait.teamID, name: wait.teamName, teamID: $0) }
            ?? .openTeam(id: wait.teamID, name: wait.teamName)
        switch wait.reason {
        case .vaultKey(let key):
            let note = VaultText.note(key, for: VaultKeyReader(vaultName: wait.teamName, role: wait.role))
            severity = note?.severity ?? .info
            title = note?.text ?? Self.format(String(localized: "You can't open “%@” yet."), wait)
            detail = note?.detail ?? String(localized: "The vault's settings say what it needs.")
            action = team
        case .notConfirmed:
            severity = .info
            title = String(localized: "Waiting for an owner or admin to confirm you")
            detail = Self.format(String(localized: "“%@” shows its connections and queries here after that."), wait)
            action = team
        case .noTeamKey:
            severity = .info
            title = Self.format(String(localized: "“%@” has no team keys yet"), wait)
            detail = wait.role == .owner
                ? String(localized: "Create them so your teammates can open its connections and queries.")
                : String(localized: "Ask the owner of this team to create its keys.")
            action = team
        case .noAccountKeys:
            severity = .warning
            title = Self.format(String(localized: "Set up encryption to open “%@”"), wait)
            detail = String(localized: "Create your recovery key first. Then an owner or admin confirms you.")
            action = .openEncryption
        case .signInNeeded:
            severity = .warning
            title = Self.format(String(localized: "Sign in to open “%@”"), wait)
            detail = String(localized: "This Mac signed in with a license key, which can't open an encrypted team.")
            action = .signIn
        case .approvalNeeded:
            severity = .warning
            title = Self.format(String(localized: "Approve this Mac to open “%@”"), wait)
            detail = String(localized: "Approve it from another of your devices, or with your recovery key.")
            action = .openEncryption
        case .rotationDue:
            severity = .info
            title = Self.format(String(localized: "Changes to “%@” are waiting"), wait)
            detail = String(localized: "Changes go up once the key change is finished. If they keep waiting, Settings > Account > Teams says who it waits for.")
            action = team
        case .restartHeld:
            severity = .warning
            title = Self.format(String(localized: "The team key of “%@” was started over"), wait)
            detail = String(localized: "Compare the owner's words before this Mac syncs the team again.")
            action = team
        case .undone:
            severity = .warning
            title = Self.format(String(localized: "“%@” is no longer encrypted"), wait)
            detail = wait.role == .owner
                ? String(localized: "TablePro sends nothing to it. Turn on encryption again to go on.")
                : String(localized: "TablePro sends nothing to it. Ask the owner to turn on encryption again.")
            action = team
        case .serverTooOld:
            severity = .warning
            title = Self.format(String(localized: "Changes to “%@” are waiting"), wait)
            detail = String(localized: "This server is too old for this encrypted team.")
            action = team
        case .encryptionRequired(let date):
            severity = .warning
            title = Self.format(String(localized: "“%@” needs encryption"), wait)
            detail = String(
                format: String(localized: "Your server takes no unencrypted changes after %@."),
                date.formatted(date: .long, time: .omitted)
            )
            action = team
        case .keyStopped(let stop):
            severity = .warning
            title = Self.format(String(localized: "Changes to “%@” are waiting"), wait)
            detail = Self.detail(of: stop)
            action = team
        // A team's first vault: the core names nobody for it, and the team's page has Compare beside the person.
        case .compareWords:
            severity = .warning
            title = Self.format(String(localized: "Changes to “%@” are waiting"), wait)
            detail = String(
                localized: """
                    There is a newer key, and this Mac uses it once you compare someone's words. Until then you don't see what others \
                    change. Nothing is lost.
                    """
            )
            action = team
        case .keyEnded:
            severity = .warning
            title = Self.format(String(localized: "This Mac can't change “%@” anymore"), wait)
            detail = wait.role == .owner
                ? String(localized: "The team key ended on this Mac. Create a new team and share the items there.")
                : String(localized: "The team key ended on this Mac. Ask the owner to create a new team and share the items there.")
            action = team
        case .updateNeeded:
            severity = .warning
            title = Self.format(String(localized: "Update TablePro to change “%@”"), wait)
            detail = String(
                localized: """
                    Keys this team uses may have been changed by a newer version of TablePro, so changes stay on this Mac for now. Update \
                    TablePro. If it's already up to date, use Check Again in Team Settings.
                    """
            )
            action = team
        case .rotationBlocked:
            severity = .warning
            title = Self.format(String(localized: "Changes to “%@” are waiting"), wait)
            detail = TeamKeysFailureText.rotationBlocked
            action = team
        case .itemsInTheClear(let count):
            severity = .info
            title = Self.format(String(localized: "“%@” isn't fully encrypted"), wait)
            detail = TeamEncryptionText.itemsInTheClear(count)
            action = team
        case .itemsWaiting(let count):
            severity = .info
            title = Self.format(String(localized: "“%@” isn't complete on this Mac"), wait)
            detail = TeamEncryptionText.waitingItems(count, isOwner: wait.role == .owner)
            action = team
        }
    }

    private static func detail(of stop: TeamKeyStop) -> String {
        switch stop {
        case .restored:
            String(localized: "The server was restored from a backup. Your changes go up once the computer that made the team's key opens TablePro online.")
        case .needsConfirmation:
            String(localized: "This Mac couldn't check a newer team key. An owner or admin who held the key this Mac stopped at confirms it again.")
        case .unknown:
            String(localized: "This Mac can't use the team key right now.")
        }
    }

    private static func format(_ text: String, _ wait: TeamLibraryWait) -> String {
        String(format: text, wait.teamName)
    }
}

// The first team that waits, over the saved queries.
internal struct TeamLibraryWaitNoticeBar: View {
    @ObservedObject private var library = TeamLibrary.shared

    var body: some View {
        if let wait = library.waits.first {
            TeamLibraryWaitNoticeRow(notice: TeamLibraryWaitPresentation(wait))
        }
    }
}

internal struct TeamLibraryWaitNoticeRow: View {
    let notice: TeamLibraryWaitPresentation

    var body: some View {
        NoticeBar(
            severity: notice.severity,
            message: notice.title,
            detail: notice.detail,
            actions: [PaneAction(notice.action.title, identifier: "team-library-wait-action") { notice.action.perform() }],
            messageLineLimit: 3,
            detailLineLimit: 6,
            stacksActions: true
        )
        .accessibilityIdentifier("team-library-wait")
    }
}
