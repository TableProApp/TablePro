//
//  TeamKeysModel.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProFFI

internal enum TeamCodeComparison: Equatable {
    case matches
    case differs
    case own
    case someoneElse(account: String)
    case unreadable

    // The person looked at one screen and this Mac at another account's code. The server names the accounts, so it could be
    // the right person under a wrong name: only a code that matches settles it.
    var allowsConfirming: Bool {
        switch self {
        case .matches, .unreadable: true
        case .differs, .own, .someoneElse: false
        }
    }

    // A mismatch stands until a code that matches, and someone else's code until one that can be judged: a photo with no
    // code in it, or a check that failed, proves nothing.
    static func settled(after previous: TeamCodeComparison?, reading next: TeamCodeComparison) -> TeamCodeComparison {
        guard let previous, !previous.allowsConfirming, next != .matches else { return next }
        return previous == .differs || next == .unreadable ? previous : next
    }
}

// One team's keys page: the team key's state, its members' keys, the devices stopped on it and what a removed party
// could read (core ADR 0056, Pins and Teams).
@MainActor
internal final class TeamKeysModel: ObservableObject {
    enum Sheet: Identifiable, Equatable {
        case confirm(TeamMemberKeys)
        case keyChange(TeamMemberKeys)
        case heldRestart
        case restart
        case ownWords

        var id: String {
            switch self {
            case .confirm(let member): "confirm-\(member.account)"
            case .keyChange(let member): "key-change-\(member.account)"
            case .heldRestart: "held-restart"
            case .restart: "restart"
            case .ownWords: "own-words"
            }
        }
    }

    enum Work: Equatable {
        case creating
        case rotating
        case restarting
        case acceptingRestart
        case confirming(String)
        case comparing(String)
        case accepting(String)
        case dismissing(String)
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "TeamKeys")

    @Published private(set) var snapshot: TeamKeysSnapshot?
    @Published private(set) var notices: [TeamKeyNotice] = []
    @Published private(set) var credentials: [TeamCredentialToRotate] = []
    @Published private(set) var isLoading = false
    @Published private(set) var isChecking = false
    @Published private(set) var checkedJustNow = false
    @Published private(set) var loadFailure: String?
    @Published private(set) var work: Work?
    @Published var sheet: Sheet?
    @Published var failure: AccountActionFailure?
    @Published var pendingReconfirm: TeamStoppedDevice?
    @Published var asksRotation = false
    @Published var asksRotationWithoutThem = false

    let team: TeamKeysTeam
    let service: any TeamKeysService
    // Runs after an action here in place of `load`, for a page that shows more than this and loads this too. The core
    // doesn't signal a comparison, so nothing else tells that page.
    var reload: (() async -> Void)?
    private let stepUp: StepUpRetry
    private var allNotices: [KeyNoticeInfo] = []
    private var changeObserver: AnyCancellable?
    // A load still out when a newer one starts lands nowhere, so a slow answer never overwrites a newer one.
    private var generation = 0

    init(
        team: TeamKeysTeam,
        service: any TeamKeysService,
        changes: AnyPublisher<Void, Never>,
        stepUp: StepUpRetry = .live
    ) {
        self.team = team
        self.service = service
        self.stepUp = stepUp
        changeObserver = changes.sink { [weak self] _ in
            guard let self else { return }
            Task { await self.load() }
        }
    }

    convenience init(team: TeamKeysTeam) {
        self.init(
            team: team,
            service: TeamKeysLiveService.shared,
            changes: SyncEngineHost.shared.keyChanges.eraseToAnyPublisher()
        )
    }

    var status: TeamKeyStatus? {
        snapshot.map { TeamKeysPresentation.status($0, team: team) }
    }

    var rotationWaitsFor: [TeamMemberKeys] {
        guard case .rotationWaits(let members) = status else { return [] }
        return members
    }

    var canWrapCurrentVersion: Bool {
        snapshot.map { TeamKeysPresentation.canWrapCurrentVersion($0, team: team) } ?? false
    }

    func sharesKey(with member: TeamMemberKeys) -> Bool {
        member.absence == nil && canWrapCurrentVersion
    }

    func canReconfirm(_ device: TeamStoppedDevice) -> Bool {
        snapshot.map { TeamKeysPresentation.canReconfirm(device, in: $0) } ?? false
    }

    // The newest key hangs on this person's new keys, so they are compared, never only accepted.
    func mustCompare(_ account: String) -> Bool {
        snapshot?.newestKeyWait?.person.account == account
    }

    func action(for member: TeamMemberKeys) -> TeamMemberAction? {
        snapshot.flatMap { TeamKeysPresentation.action(for: member, in: $0, team: team) }
    }

    func load() async {
        generation += 1
        let current = generation
        isLoading = true
        defer {
            if current == generation { isLoading = false }
        }
        do {
            let loaded = try await service.teamKeys(team: team.id)
            guard current == generation else { return }
            snapshot = loaded
            loadFailure = nil
        } catch {
            guard current == generation else { return }
            loadFailure = TeamKeysFailureText.message(error)
        }
        do {
            let loaded = try await service.keyNotices()
            guard current == generation else { return }
            allNotices = loaded
        } catch {
            Self.logger.error("Could not read the key notices: \(error.publicLogShape, privacy: .public)")
        }
        guard current == generation else { return }
        notices = TeamKeysPresentation.notices(allNotices, team: team, snapshot: snapshot)
        do {
            let loaded = try await service.credentialsToRotate(team: team.id)
            guard current == generation else { return }
            credentials = loaded
        } catch {
            Self.logger.error("Could not read the credentials to rotate: \(error.publicLogShape, privacy: .public)")
        }
    }

    // As the page opens, and its Try Again: what this Mac holds, then one pass while it has not read the team, as right
    // after the web portal made it, so the page offers no key action it would refuse (E2E O5). One pass at a time.
    func refresh() async {
        await load()
        guard snapshot?.rosterKnown == false else { return }
        await checkAgain()
    }

    func checkAgain() async {
        guard !isChecking else { return }
        isChecking = true
        checkedJustNow = false
        defer { isChecking = false }
        do {
            try await service.syncKeysNow()
        } catch {
            Self.logger.notice("The pass for the team keys page did not run: \(error.publicLogShape, privacy: .public)")
            loadFailure = TeamKeysFailureText.message(error)
            return
        }
        await load()
        checkedJustNow = loadFailure == nil && status == .updateNeeded
    }

    func forgetCheck() {
        checkedJustNow = false
    }

    func createKeys() async {
        await perform(.creating, failureTitle: String(localized: "Couldn't Create Team Keys")) { [service, team, stepUp] in
            try await stepUp.run { try await service.createTeamKeys(team: team.id) }
        }
    }

    // The keys the words on screen stand for are the only ones confirmed: the core refuses if this Mac has others by now.
    // Whoever can't share the team key only settles their own comparison.
    @discardableResult
    func confirm(_ member: TeamMemberKeys, shown: FingerprintInfo) async -> Bool {
        let shares = sharesKey(with: member)
        return await perform(
            .confirming(member.account),
            failureTitle: String(format: String(localized: "Couldn't Confirm %@"), member.displayName)
        ) { [service, team] in
            try await service.wordsCompared(account: member.account, ik: shown.ik, shownAs: member.shownAs)
            if shares {
                try await service.confirmMember(team: team.id, account: member.account, shownAs: member.shownAs)
            }
        }
    }

    @discardableResult
    func wordsDiffer(_ account: String, shown: FingerprintInfo) async -> Bool {
        await perform(
            .comparing(account),
            failureTitle: String(localized: "Couldn't Save That the Words Don't Match")
        ) { [service] in
            try await service.accountWordsDiffer(account: account, ik: shown.ik)
        }
    }

    // Accepting is this Mac's pin; an owner or admin then wraps the current version to the new key (0056, Teams,
    // Re-confirming).
    @discardableResult
    func acceptKeyChange(_ member: TeamMemberKeys, offeredIk: String, compared: Bool) async -> Bool {
        let reconfirms = sharesKey(with: member)
        return await perform(
            .accepting(member.account),
            failureTitle: String(format: String(localized: "Couldn't Accept %@'s New Keys"), member.displayName)
        ) { [service, team] in
            try await service.acceptKeyChange(
                account: member.account,
                offeredIk: offeredIk,
                compared: compared,
                shownAs: member.shownAs
            )
            if reconfirms {
                try await service.confirmMember(team: team.id, account: member.account, shownAs: member.shownAs)
            }
        }
    }

    func rotate(without accounts: [String] = []) async {
        await perform(.rotating, failureTitle: String(localized: "Couldn't Rotate the Team Key")) { [service, team] in
            try await service.rotateTeamKey(team: team.id, remove: accounts)
        }
    }

    @discardableResult
    func acceptRestart(signerIk: String) async -> Bool {
        await perform(.acceptingRestart, failureTitle: String(localized: "Couldn't Use the New Team Key")) { [service, team] in
            try await service.acceptTeamRestart(team: team.id, signerIk: signerIk)
        }
    }

    @discardableResult
    func restart(confirming accounts: [String]) async -> Bool {
        await perform(.restarting, failureTitle: String(localized: "Couldn't Start the Team Key Over")) { [service, team] in
            try await service.restartTeamKey(team: team.id, confirm: accounts)
        }
    }

    func dismiss(_ notice: TeamKeyNotice) async {
        await perform(.dismissing(notice.id), failureTitle: String(localized: "Couldn't Dismiss the Notice")) { [service] in
            try await service.dismissKeyNotice(notice: notice.id)
        }
    }

    func compareCode(_ text: String, with member: TeamMemberKeys) async -> TeamCodeComparison {
        do {
            let code = try await service.compareFingerprintQr(account: member.account, text: text, shownAs: member.shownAs)
            await loadAfterAction()
            switch code {
            case .matches: return .matches
            case .differs: return .differs
            case .own: return .own
            case .someone(let account): return .someoneElse(account: account)
            }
        } catch {
            if case .Failed(let info)? = error as? CoreError, info.code == "keys.encoding" {
                return .unreadable
            }
            failure = AccountActionFailure(
                title: String(localized: "Couldn't Check the Code"),
                message: TeamKeysFailureText.message(error) ?? ""
            )
            return .unreadable
        }
    }

    func compareForNewestKey() {
        guard let snapshot, let wait = snapshot.newestKeyWait else { return }
        let person = wait.person
        let listed = snapshot.member(person.account)
        let member = TeamMemberKeys(
            account: person.account,
            name: person.name,
            email: person.email,
            isYou: person.isSelf,
            role: listed?.role ?? .member,
            status: wait.wordsDiffer ? .wordsDiffer : .alert,
            isHolder: listed?.isHolder ?? false,
            absence: listed == nil && snapshot.rosterKnown ? .team : nil
        )
        sheet = wait.wordsDiffer ? .confirm(member) : .keyChange(member)
    }

    func noticeAction(_ action: TeamKeyNoticeAction) {
        switch action {
        case .compareKeyChange(let account):
            if let member = snapshot?.member(account) {
                sheet = member.status == .wordsDiffer ? .confirm(member) : .keyChange(member)
            }
        case .compareRestart:
            sheet = .heldRestart
        }
    }

    // Every action reloads after it ends: a refusal such as `create_only` means the state moved on.
    @discardableResult
    private func perform(_ work: Work, failureTitle: String, _ call: @escaping () async throws -> Void) async -> Bool {
        guard self.work == nil else { return false }
        self.work = work
        defer { self.work = nil }
        var succeeded = false
        do {
            try await call()
            succeeded = true
        } catch {
            if let message = TeamKeysFailureText.message(error) {
                failure = AccountActionFailure(title: failureTitle, message: message)
            }
        }
        await loadAfterAction()
        return succeeded
    }

    private func loadAfterAction() async {
        if let reload {
            await reload()
        } else {
            await load()
        }
    }
}
