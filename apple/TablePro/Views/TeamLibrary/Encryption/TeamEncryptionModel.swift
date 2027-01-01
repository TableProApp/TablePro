//
//  TeamEncryptionModel.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProFFI

// One team's encryption: its state, the owner's check before turning it on, the conversion and what a restore or a
// restarted key leaves behind (core ADR 0152).
@MainActor
internal final class TeamEncryptionModel: ObservableObject {
    enum Screen: Equatable {
        case checking
        case checkFailed(CheckFailure)
        case review(TeamEncryptionCheck)
        // Nil until the first sync of a run has read how far it is.
        case progress(TeamEncryptionProgress?)
    }

    struct CheckFailure: Equatable {
        let message: String
        // The owner has no seat, which only the web portal gives.
        var needsSeat = false
    }

    enum Work: Equatable {
        case turningOn
        case fixing(TeamEncryptionFix)
        case pausing
        case resuming
        case finishing
        case deciding(TeamItemToDecide.Record)
        case sendingAgain
        case removingUnreadable
    }

    enum RestartPreview: Equatable {
        case notNeeded
        case loading
        case loaded(TeamRestartLoss)
        case failed(String)

        // What is lost shows before anyone can start over.
        var allowsRestart: Bool {
            switch self {
            case .notNeeded, .loaded: true
            case .loading, .failed: false
            }
        }
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "TeamEncryption")

    let team: TeamKeysTeam
    let conflicts: TeamLibraryConflictsModel

    @Published private(set) var status: TeamEncryptionStatus
    @Published private(set) var isPaused = false
    @Published private(set) var check: TeamEncryptionCheck?
    @Published private(set) var checkFailure: CheckFailure?
    @Published private(set) var isChecking = false
    // The server found something new after the check on screen, so the button did nothing.
    @Published private(set) var checkWasOutdated = false
    @Published private(set) var progress: TeamEncryptionProgress?
    @Published private(set) var itemsToSendAgain: [TeamEncryptionItem] = []
    @Published private var loadedRestartPreview: RestartPreview = .loading
    @Published private(set) var work: Work?
    @Published var presentsSheet = false
    @Published var failure: AccountActionFailure?
    @Published var asksToRemoveUnreadable = false

    private let library: TeamLibrary
    private let keys: any TeamKeysService
    private let stepUp: StepUpRetry
    private var roster: TeamKeysSnapshot?
    // Set once this sheet turned encryption on, so it stays on the progress when the team ends up encrypted.
    private var followsConversion = false
    private var listedSendAgain = false
    // The digest each answer named, to tell an item that came back changed.
    private var answered: [TeamItemToDecide.Record: String] = [:]
    private var checkGeneration = 0
    private var progressGeneration = 0
    private var observers: Set<AnyCancellable> = []

    init(
        team: TeamKeysTeam,
        library: TeamLibrary = .shared,
        keys: any TeamKeysService = TeamKeysLiveService.shared,
        stepUp: StepUpRetry = .live
    ) {
        self.team = team
        self.library = library
        self.keys = keys
        self.stepUp = stepUp
        conflicts = library.conflicts
        status = library.encryption[team.id] ?? .unknown
        library.$encryption
            .map { $0[team.id] ?? .unknown }
            .removeDuplicates()
            .dropFirst()
            .sink { [weak self] status in
                self?.status = status
                Task { @MainActor [weak self] in await self?.followStatus() }
            }
            .store(in: &observers)
        library.$vaultScopes
            .map { scopes in scopes.contains { $0.id == team.id && $0.isPaused } }
            .removeDuplicates()
            .sink { [weak self] in self?.isPaused = $0 }
            .store(in: &observers)
        library.engineChanges
            .sink { [weak self] in
                Task { @MainActor [weak self] in await self?.loadProgress() }
            }
            .store(in: &observers)
    }

    var isOwner: Bool {
        team.role == .owner
    }

    // Turning on again after a restore is the same call and the same sheet.
    var turnsOnAgain: Bool {
        status.state == .undone
    }

    var canTurnOn: Bool {
        guard isOwner, !isPaused else { return false }
        switch status.state {
        case .off, .undone: return true
        case .unavailable, .sealing, .sealed, .serverTooOld, nil: return false
        }
    }

    var canResume: Bool {
        guard isOwner, status.state == .sealing || followsConversion, !canFinish else { return false }
        switch progress?.phase {
        case .paused, .failed: return true
        case .converting, .waitingForDecisions, .waitingForNetwork, .done, nil: return false
        }
    }

    // The server calls the team encrypted and still holds items that aren't, which Resume doesn't take.
    var canFinish: Bool {
        isOwner && (status.hasItemsInTheClear || followsConversion && progress?.phase.leftItemsInTheClear == true)
    }

    var canPause: Bool {
        switch progress?.phase {
        case .converting, .waitingForNetwork, .waitingForDecisions: true
        case nil, .paused, .failed, .done: false
        }
    }

    var screen: Screen {
        if followsConversion || status.state == .sealing {
            return .progress(progress)
        }
        if let check {
            return .review(check)
        }
        return checkFailure.map(Screen.checkFailed) ?? .checking
    }

    var blockers: [TeamEncryptionBlockerLine] {
        let keyStatus = roster.map { TeamKeysPresentation.status($0, team: team) }
        let ownKeys = roster?.members.first { $0.isYou }?.status
        return (check?.blockers ?? []).enumerated().map { index, blocker in
            TeamEncryptionText.line(for: blocker, id: index, keys: keyStatus, hasOwnKeys: ownKeys != .noKeys)
        }
    }

    // Items that came back after an answer, since the server's copy changed while it was read.
    var changedItems: Set<TeamItemToDecide.Record> {
        Set((progress?.undecided ?? []).filter { item in
            answered[item.record].map { $0 != item.digest } ?? false
        }.map(\.record))
    }

    // Someone the core can't name still shows: the owner's click names everyone listed.
    func name(of person: TeamEncryptionCheck.Person) -> String {
        let name = person.name ?? roster?.member(person.account)?.displayName ?? person.email ?? String(localized: "Unknown person")
        return person.isYou ? String(format: String(localized: "%@ (You)"), name) : name
    }

    var unsentNames: [String] {
        library.unsent.filter { $0.teamId == team.id }.map(TeamLibrary.name(of:))
    }

    // MARK: - Reading

    // As the page opens.
    func refresh() async {
        await loadProgress()
        await listItemsToSendAgain()
    }

    // The list reads the server, so a page open before the team's state is known reads it once that is, not each time.
    private func followStatus() async {
        await loadProgress()
        guard !(canSendAgain && listedSendAgain) else { return }
        await listItemsToSendAgain()
    }

    private var canSendAgain: Bool {
        status.state == .sealed && team.managesKeys && status.access == .ready
    }

    private func listItemsToSendAgain() async {
        listedSendAgain = canSendAgain
        guard canSendAgain else {
            itemsToSendAgain = []
            return
        }
        do {
            itemsToSendAgain = try await library.withEncryption { [team] in try await $0.itemsToSendAgain(owner: $1, team: team.id) }
        } catch {
            Self.logger.error("Listing the items to send again failed: \(error.publicLogShape, privacy: .public)")
        }
    }

    func openSheet() {
        followsConversion = false
        check = nil
        checkFailure = nil
        checkWasOutdated = false
        answered = [:]
        presentsSheet = true
    }

    func prepareSheet() async {
        guard status.state != .sealing, !followsConversion else {
            await loadProgress()
            return
        }
        await runCheck()
    }

    // The last check stays on screen until the next one answers.
    func runCheck() async {
        checkGeneration += 1
        let current = checkGeneration
        isChecking = true
        defer {
            if current == checkGeneration { isChecking = false }
        }
        let snapshot = try? await keys.teamKeys(team: team.id)
        do {
            let loaded = try await library.withEncryption { [team] in try await $0.checkEncryption(owner: $1, team: team.id) }
            guard current == checkGeneration else { return }
            roster = snapshot ?? roster
            check = loaded
            checkFailure = nil
        } catch {
            guard current == checkGeneration else { return }
            showCheckFailure(error)
        }
    }

    // An old check would offer a button the server no longer agrees with.
    private func showCheckFailure(_ error: any Error) {
        check = nil
        checkFailure = CheckFailure(
            message: TeamEncryptionText.failure(error, isOwner: isOwner) ?? String(localized: "Something went wrong. Try again."),
            needsSeat: Self.code(of: error) == "sync.seat_required"
        )
    }

    private static func code(of error: any Error) -> String? {
        guard case .Failed(let info)? = error as? CoreError else { return nil }
        return info.code
    }

    private func loadProgress() async {
        guard isOwner, status.state == .sealing || followsConversion else { return }
        progressGeneration += 1
        let current = progressGeneration
        do {
            let loaded = try await library.withEncryption { [team] in try await $0.encryptionProgress(owner: $1, team: team.id) }
            guard current == progressGeneration, let loaded else { return }
            progress = loaded
        } catch {
            Self.logger.error("Reading a team's conversion failed: \(error.publicLogShape, privacy: .public)")
        }
    }

    private func take(_ next: TeamEncryptionProgress) {
        progressGeneration += 1
        progress = next
    }

    // MARK: - Turning it on

    func turnOn() async {
        guard work == nil, let check, check.blockers.isEmpty else { return }
        // Exactly the people on screen: anyone the server adds since comes back as `not_ready`.
        let accounts = check.people.map(\.account)
        work = .turningOn
        defer { work = nil }
        do {
            let started = try await stepUp.run { [library, team] in
                try await library.withEncryption {
                    try await $0.turnOnEncryption(owner: $1, team: team.id, acknowledging: accounts)
                }
            }
            followsConversion = true
            checkWasOutdated = false
            take(started)
            await library.refresh()
            await loadProgress()
        } catch {
            switch Self.code(of: error) {
            case "sync.team_library.not_ready":
                checkWasOutdated = true
                await runCheck()
            case "sync.seat_required":
                showCheckFailure(error)
            default:
                fail(String(localized: "Couldn't Turn On Encryption"), error)
            }
        }
    }

    func apply(_ fix: TeamEncryptionFix) async {
        guard work == nil else { return }
        work = .fixing(fix)
        defer { work = nil }
        do {
            switch fix {
            case .createKeys:
                try await stepUp.run { [keys, team] in try await keys.createTeamKeys(team: team.id) }
            case .upload:
                if let failure = await library.upload().failure { throw failure }
            case .discard:
                try await library.discardUnsent(team: team.id)
            case .resolveConflicts:
                break
            }
        } catch {
            fail(Self.failureTitle(of: fix), error)
        }
        await runCheck()
    }

    private static func failureTitle(of fix: TeamEncryptionFix) -> String {
        switch fix {
        case .createKeys: String(localized: "Couldn't Create Team Keys")
        case .upload: String(localized: "Couldn't Upload Your Changes")
        case .discard: String(localized: "Couldn't Discard Your Changes")
        case .resolveConflicts: String(localized: "Couldn't Resolve the Conflicts")
        }
    }

    // MARK: - The conversion

    func pause() async {
        await perform(.pausing, failureTitle: String(localized: "Couldn't Pause Encryption")) { [library, team] in
            try await library.withEncryption { try await $0.pauseEncrypting(owner: $1, team: team.id) }
        }
        await loadProgress()
    }

    func resume() async {
        await perform(.resuming, failureTitle: String(localized: "Couldn't Resume Encryption")) { [self] in
            take(try await library.withEncryption { [team] in try await $0.resumeEncrypting(owner: $1, team: team.id) })
        }
    }

    func finish() async {
        let title = String(localized: "Couldn't Finish Encryption")
        await perform(.finishing, failureTitle: title) { [self] in
            let next = try await stepUp.run { [library, team] in
                try await library.withEncryption { try await $0.turnOnEncryption(owner: $1, team: team.id, acknowledging: []) }
            }
            take(next)
            await library.refresh()
            if next.phase.leftItemsInTheClear, case .failed(let code) = next.phase {
                failure = AccountActionFailure(title: title, message: TeamEncryptionText.failure(code: code))
            }
        }
    }

    func decide(_ item: TeamItemToDecide, keeps: Bool) async {
        let answer = TeamItemAnswer(record: item.record, digest: item.digest, keeps: keeps)
        await perform(.deciding(item.record), failureTitle: String(localized: "Couldn't Save Your Choice")) { [self] in
            let next: TeamEncryptionProgress? = try await library.withEncryption { [self] in
                if keeps, movedSince(item) { return nil }
                return try await $0.answer(owner: $1, team: team.id, [answer])
            }
            guard let next else { return }
            answered[item.record] = item.digest
            take(next)
        }
    }

    // This Mac's own copy can change under the same digest, so the core would take a Keep given before the warning.
    private func movedSince(_ shown: TeamItemToDecide) -> Bool {
        guard !shown.signsInElsewhere else { return false }
        return progress?.undecided.contains { $0.record == shown.record && $0.signsInElsewhere } ?? false
    }

    // MARK: - After a restore or a restart

    func sendAgain(_ items: [TeamEncryptionItem]) async {
        await perform(.sendingAgain, failureTitle: String(localized: "Couldn't Send the Items Again")) { [library, team] in
            let publish = try await library.withEncryption {
                try await $0.sendAgain(owner: $1, team: team.id, items: items)
            }
            if publish.unsent > 0 {
                throw publish.problem.map(TeamLibraryFailure.init(code:)) ?? TeamLibraryFailure.offline
            }
        }
        await library.refresh()
        await listItemsToSendAgain()
    }

    var restartPreview: RestartPreview {
        status.isOn ? loadedRestartPreview : .notNeeded
    }

    func loadRestartPreview() async {
        guard status.isOn else { return }
        loadedRestartPreview = .loading
        do {
            loadedRestartPreview = .loaded(try await library.withEncryption { [team] in
                try await $0.restartLoss(owner: $1, team: team.id)
            })
        } catch {
            loadedRestartPreview = .failed(TeamEncryptionText.failure(error, isOwner: isOwner) ?? String(localized: "Something went wrong. Try again."))
        }
    }

    func removeUnreadable() async {
        await perform(.removingUnreadable, failureTitle: String(localized: "Couldn't Remove the Items")) { [library, team] in
            let removed = try await library.withEncryption { try await $0.removeUnreadableItems(owner: $1, team: team.id) }
            await library.refresh()
            if removed == 0, library.encryption[team.id]?.unreadableItems ?? 0 > 0 { throw TeamLibraryFailure.server }
        }
    }

    private func perform(_ work: Work, failureTitle: String, _ call: () async throws -> Void) async {
        guard self.work == nil else { return }
        self.work = work
        defer { self.work = nil }
        do {
            try await call()
        } catch {
            fail(failureTitle, error)
        }
    }

    private func fail(_ title: String, _ error: any Error) {
        guard let message = TeamEncryptionText.failure(error, isOwner: isOwner) else { return }
        failure = AccountActionFailure(title: title, message: message)
    }
}
