//
//  TeamLibraryPublishing.swift
//  TablePro
//

import AppKit
import Combine
import TableProFFI
import TableProUIModels

internal enum TeamLibraryPublishOutcome: Equatable {
    case declined
    case finished(TeamLibraryPublishResult)
    case failed(TeamLibraryPublishError)

    // Closing the browser's confirmation is a no, not a failure.
    static func ended(by error: TeamLibraryPublishError) -> Self {
        error == .canceled ? .declined : .failed(error)
    }
}

// What the welcome window and the Favorites sidebar say once a publish to the team library ends.
internal enum TeamLibraryPublishing {
    struct Message: Equatable {
        let title: String
        let text: String
        let isError: Bool
        var wait: Wait?
    }

    // What a notice says is still to come. The notice goes once it came, or once a person has to settle it, which other
    // notices ask for.
    enum Wait: Equatable {
        case move(Set<QueryItemKey>)
        case save(teamID: String, QueryItemKey)
        // Of any team: a publish or a deletion of several items.
        case edits

        func isOver(moves: QueryMoveList, unsent: [UnsentTeamEditInfo]) -> Bool {
            switch self {
            case .move(let keys):
                return !moves.entries.contains { keys.contains($0.item) && !$0.needsPerson }
            case .save(let teamID, let key):
                return !unsent.contains { $0.teamId == teamID && QueryItemKey($0.item) == key && $0.isOnItsWay }
            case .edits:
                return !unsent.contains(where: \.isOnItsWay)
            }
        }
    }

    // The first publish to an encrypted team also makes the key its members open the library with.
    static func confirmation(_ message: String, createsKeys: Bool) -> String {
        guard createsKeys else { return message }
        return message + "\n\n" + String(
            localized: "This also creates the team's keys. Teammates see the library once you or an admin confirms them."
        )
    }

    // A publish that went through says nothing: the section shows the items once the pull after the push lands.
    static func message(for result: TeamLibraryPublishResult) -> Message? {
        switch result {
        case .published, .unchanged, .conflicts:
            return nil
        case .publishedWithoutPasswords(_, let leftOut):
            return Message(
                title: String(localized: "Published Without Passwords"),
                text: passwordsText(leftOut),
                isError: false
            )
        case .queued(let failure) where failure.waitsOnTeam:
            return Message(
                title: String(localized: "Not Published Yet"),
                text: String(format: String(localized: "%@ Your changes stay on this Mac until they're sent."), failureText(failure)),
                isError: false,
                wait: .edits
            )
        case .queued(let failure):
            return Message(
                title: String(localized: "Not Published Yet"),
                text: String(format: String(localized: "%@ TablePro publishes your changes once the team library answers again."), failureText(failure)),
                isError: false,
                wait: .edits
            )
        }
    }

    static func message(for error: TeamLibraryPublishError) -> Message {
        switch error {
        case .notWritable:
            return Message(
                title: String(localized: "Couldn't Publish to the Team Library"),
                text: String(localized: "Only the team's owner, admins and editors publish to its library."),
                isError: true
            )
        case .canceled:
            return Message(
                title: String(localized: "Not Published Yet"),
                text: String(localized: "TablePro creates this team's keys first, and you didn't confirm it's you."),
                isError: false
            )
        case .failed(let failure):
            return Message(
                title: String(localized: "Couldn't Publish to the Team Library"),
                text: failureText(failure),
                isError: true
            )
        }
    }

    static func passwordsText(_ leftOut: TeamPasswordsLeftOut) -> String {
        switch leftOut {
        case .off:
            return String(localized: "Your team doesn't sync passwords, so teammates enter their own.")
        case .notConfirmed:
            return String(localized: "Passwords go to the team once an owner or admin confirms your keys. Publish again after that.")
        case .rotationDue:
            return String(localized: "The team's key is being replaced, so passwords wait. Publish again in a moment.")
        case .role:
            return String(localized: "Your role in this team doesn't share passwords.")
        case .licenseKeySignIn:
            return String(localized: "This Mac signed in with a license key, so passwords stay here. Sign in to your TablePro account in Settings > Account, then publish again.")
        }
    }

    static func failureText(_ failure: TeamLibraryFailure) -> String {
        switch failure {
        case .offline:
            return String(localized: "TablePro couldn't reach the team library.")
        case .rateLimited:
            return String(localized: "The team library is busy right now.")
        case .server:
            return String(localized: "The team library had a problem on its side.")
        case .signedOut:
            return String(localized: "Sign in again to sync the team library.")
        case .licenseKeySignIn:
            return String(localized: "This Mac signed in with a license key. Sign in to your TablePro account in Settings > Account, then try again.")
        case .unreadable:
            return String(localized: "Your account no longer has a seat in this team's library.")
        case .writeForbidden:
            return String(localized: "Only the team's owner, admins and editors publish to its library.")
        case .licenseExpired:
            // Only a server someone runs themselves has a license; elsewhere it is the plan that ended.
            return FeatureAccess.shared.state.serverLicense == nil
                ? String(localized: "Your plan no longer includes TablePro Sync. This Mac still downloads changes and keeps its own until you renew.")
                : String(localized: "The server's TablePro license has expired, so it takes no changes. They stay on this Mac until your administrator renews the license.")
        case .refused:
            return String(localized: "The team library refused the change. It may be too large or hold a field the library never stores.")
        case .deletePending:
            return String(localized: "TablePro is still deleting the Team Library data of the last account on this Mac. Team Library stays off until it is gone.")
        case .stateUnreadable:
            return String(localized: "TablePro couldn't read this Mac's sync data for the account.")
        case .encryptionOff:
            return String(localized: "Turn on encryption for this team before sharing. Its owner does that in Settings > Account > Teams.")
        case .noTeamKey:
            return String(localized: "Ask the owner of this team to create its keys.")
        case .keysNotCreated:
            return String(localized: "TablePro couldn't create this team's keys. Create them in Settings > Account > Teams, then publish again.")
        case .notConfirmed:
            return String(localized: "Waiting for an owner or admin to confirm you.")
        case .approvalNeeded:
            return String(localized: "Approve this Mac from another of your devices first.")
        case .rotationDue:
            return String(localized: "Changes go up once the key change is finished. If they keep waiting, Settings > Account > Teams says who it waits for.")
        case .keyStopped:
            return String(localized: "Changes go up once this Mac can use the team key again. Settings > Account > Teams says what it needs.")
        case .keyEnded:
            return String(localized: "The team key ended on this Mac, so your changes stay on this Mac. The owner needs to create a new team and share the items there.")
        case .updateNeeded:
            return String(
                localized: """
                    Keys this team uses may have been changed by a newer version of TablePro, so changes stay on this Mac for now. Update \
                    TablePro. If it's already up to date, use Check Again in Settings > Account > Teams.
                    """
            )
        case .itemUnreadable:
            return String(localized: "This Mac can't open the team's copy of an item you changed. Ask a teammate to change that item and save it.")
        case .sealingUndone:
            return String(localized: "The server says this team is no longer encrypted. TablePro sends nothing.")
        case .serverTooOld:
            return String(localized: "This server is too old for this encrypted team.")
        case .unavailable:
            return String(localized: "Team Library isn't available on this Mac right now.")
        }
    }

    // Returns once the message is read, so a quit that waits on a publish never goes before it.
    @MainActor
    static func present(_ message: Message, in window: NSWindow? = nil) async {
        let alert = message.isError
            ? ErrorAlert(ErrorPresentation(title: message.title, message: message.text)).alert
            : AlertHelper.infoAlert(title: message.title, message: message.text)
        _ = await AlertHelper.response(to: alert, in: window)
    }

    // A publish that went through with a reservation is news, not a decision, so it is a notice (HIG Alerts: no alert
    // merely to inform); a failure is still an alert.
    @MainActor
    static func present(_ outcome: TeamLibraryPublishOutcome, showConflicts: () -> Void) async {
        switch outcome {
        case .declined:
            return
        case .finished(.conflicts):
            showConflicts()
        case .finished(let result):
            TeamLibraryPublishNotice.shared.message = message(for: result)
        case .failed(.failed(.encryptionOff)):
            let message = Self.message(for: TeamLibraryPublishError.failed(.encryptionOff))
            if await AlertHelper.confirm(
                title: message.title,
                message: message.text,
                confirmButton: String(localized: "Open Team Settings")
            ) {
                WindowOpener.shared.openSettings(SettingsLocation(page: .accountTeams))
            }
        case .failed(let error):
            await present(message(for: error))
        }
    }
}

// The last publish's reservation, shown in the welcome window's notice and over the saved queries in the sidebar until
// it is dismissed, the next publish replaces it, or what it waits for is over.
@MainActor
internal final class TeamLibraryPublishNotice: ObservableObject {
    static let shared = TeamLibraryPublishNotice(library: .shared)

    @Published var message: TeamLibraryPublishing.Message?
    private var observer: AnyCancellable?

    init(library: TeamLibrary) {
        // Every read of the library sets its status, also one that found the wait over before the notice was up.
        observer = library.$moves.combineLatest(library.$unsent, library.$status)
            .sink { [weak self] moves, unsent, _ in
                guard let self, let wait = self.message?.wait, wait.isOver(moves: moves, unsent: unsent) else { return }
                self.message = nil
            }
    }
}

private extension UnsentTeamEditInfo {
    var isOnItsWay: Bool {
        switch state {
        case .pending, .waiting: true
        case .conflict, .refused: false
        }
    }
}
