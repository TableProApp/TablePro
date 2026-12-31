//
//  ResetKeysModel.swift
//  TablePro
//

import Combine
import Foundation
import os
import TableProFFI

internal struct ResetProposalRequest: Identifiable, Equatable {
    let kind: ResetKindTag

    var id: String {
        switch kind {
        case .keepScopeKeys: "keep-scope-keys"
        case .startEmpty: "start-empty"
        }
    }
}

internal struct ResetCancelRequest: Identifiable, Equatable {
    let reset: PendingResetInfo

    var id: String { reset.reset }
}

internal struct ResetNotice: Identifiable, Equatable {
    enum Kind: Equatable {
        case ended(ResetStateTag)
        // The server may have gone back to a backup before the reset, so a teammate may refuse the new keys (core ADR 0051).
        case endedAfterRestore
        // A kind 3 reset a server restore lost, which goes up again only after a fresh step-up (core ADR 0065).
        case waitsForStepUp(reset: String)
    }

    let id: String
    let kind: Kind

    var text: String {
        switch kind {
        case .ended(.cancelled): String(localized: "The key reset was stopped.")
        case .ended(.superseded): String(localized: "The key reset ended without changing your keys.")
        case .ended(.active): String(localized: "Your keys were reset.")
        case .ended(.pending): String(localized: "A key reset is waiting.")
        case .endedAfterRestore:
            [
                String(localized: "Your keys were reset."),
                String(
                    localized: "The server may have gone back to a backup before this reset. If a teammate can't confirm you, replace your recovery key."
                ),
            ].joined(separator: "\n\n")
        case .waitsForStepUp: String(localized: "A server restore lost your key reset. Confirm it's you to ask for it again.")
        }
    }

    var severity: NoticeSeverity {
        switch kind {
        case .ended(.active): .success
        case .ended: .info
        case .endedAfterRestore, .waitsForStepUp: .warning
        }
    }
}

// A reset when the recovery key is lost (core ADR 0056, Account flows, Reset): a proposal held 7 days that any device
// certified at the current `av`, or the recovery key, can cancel, then the proposing device's activation.
@MainActor
internal final class ResetKeysModel: ObservableObject {
    enum Work: Equatable {
        case cancelling
        case activating
        case proposingAgain
        case dismissing(String)
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "ResetKeys")

    @Published private(set) var keyState: KeyStateInfo?
    @Published private(set) var pending: PendingResetInfo?
    @Published private(set) var notices: [ResetNotice] = []
    @Published private(set) var isLoading = false
    @Published private(set) var loadFailure: String?
    @Published private(set) var work: Work?
    @Published var proposal: ResetProposalRequest?
    @Published var cancelsWithRecoveryKey: ResetCancelRequest? {
        didSet { recoveryKeyFailure = nil }
    }
    // Shown in the sheet that asks for the recovery key: an alert behind an open sheet waits until it closes.
    @Published private(set) var recoveryKeyFailure: String?
    @Published var pendingActivation: PendingResetInfo?
    @Published var pendingCancel: PendingResetInfo?
    @Published var failure: AccountActionFailure?
    // A finished reset whose new certificate some teams have not taken yet.
    @Published var teamsWaiting: AccountActionFailure?

    let service: any ResetKeysService
    let stepUp: StepUpRetry
    private let now: @MainActor () -> Date
    private var observers: Set<AnyCancellable> = []
    private var generation = 0
    // Bumped when the account signs in or out, so what an operation for the old one answers lands nowhere.
    private var account = 0

    init(
        service: any ResetKeysService,
        stepUp: StepUpRetry,
        changes: AnyPublisher<Void, Never>,
        accountChanges: AnyPublisher<Void, Never> = Empty().eraseToAnyPublisher(),
        now: @escaping @MainActor () -> Date = { Date() }
    ) {
        self.service = service
        self.stepUp = stepUp
        self.now = now
        changes
            .sink { [weak self] _ in
                guard let self else { return }
                Task { await self.load() }
            }
            .store(in: &observers)
        accountChanges
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.forgetAccount()
                    await self?.load()
                }
            }
            .store(in: &observers)
    }

    // Over the keys page's service and step-up.
    convenience init(environment: AccountKeysEnvironment) {
        self.init(
            service: environment.resets,
            stepUp: environment.stepUp,
            changes: environment.keyChanges.receive(on: DispatchQueue.main).eraseToAnyPublisher(),
            accountChanges: environment.accountChanges,
            now: environment.now
        )
    }

    // Another account's reset, notices and open questions never show under the next one, even when its first read fails.
    private func forgetAccount() {
        account += 1
        generation += 1
        keyState = nil
        pending = nil
        notices = []
        isLoading = false
        loadFailure = nil
        proposal = nil
        cancelsWithRecoveryKey = nil
        pendingActivation = nil
        pendingCancel = nil
        failure = nil
        teamsWaiting = nil
    }

    // Kind 2 keeps the scope keys and starts from an approved device; kind 3 starts empty from one waiting for
    // approval or one a key change left out. Any other lock refuses both (core ADR 0106).
    var offeredKind: ResetKindTag? {
        switch keyState {
        case .approved: .keepScopeKeys
        case .needsApproval, .locked(cause: .leftOutOfRotation): .startEmpty
        case .locked, .noDeviceStore, .unknown, .notIncluded, .interactiveSignInRequired, .noKeys, nil: nil
        }
    }

    // A lock this sign-in can't reset from, which a new sign-in clears. A reset made on another device is approved
    // from that device instead.
    var resetsAfterSigningOut: Bool {
        guard case .locked(let cause) = keyState else { return false }
        switch cause {
        case .deviceRemoved, .accountEnded, .unanchored, .personalStopped: return true
        case .leftOutOfRotation, .ownAccountReset, .updateNeeded: return false
        }
    }

    // Keys this version can't read are not lost, so a reset waits for the update.
    var resetsAfterUpdating: Bool {
        keyState == .locked(cause: .updateNeeded)
    }

    // Only a device certified at the current `av` cancels without the recovery key. A Mac that waits for an update may
    // be one, so it offers both ways.
    var cancelsWithoutRecoveryKey: Bool {
        if case .approved = keyState { return true }
        return resetsAfterUpdating
    }

    var offersRecoveryKeyToCancel: Bool {
        resetsAfterUpdating || !cancelsWithoutRecoveryKey
    }

    func canActivate(_ reset: PendingResetInfo) -> Bool {
        reset.mine && reset.state == .pending && now() >= Self.date(reset.heldUntilUs) && !resetsAfterUpdating
    }

    static func date(_ microseconds: Int64) -> Date {
        Date(timeIntervalSince1970: TimeInterval(microseconds) / 1_000_000)
    }

    func load() async {
        generation += 1
        let current = generation
        isLoading = true
        defer {
            if current == generation { isLoading = false }
        }
        do {
            let state = try await service.keyState()
            let reset = try await service.pendingReset()
            guard current == generation else { return }
            keyState = state
            pending = reset?.state == .pending ? reset : nil
            loadFailure = nil
        } catch {
            guard current == generation else { return }
            loadFailure = TeamKeysFailureText.message(error)
        }
        do {
            let notices = try await service.keyNotices()
            guard current == generation else { return }
            self.notices = notices.compactMap { notice -> ResetNotice? in
                switch notice.kind {
                case .resetEnded(_, .active, true): ResetNotice(id: notice.id, kind: .endedAfterRestore)
                case .resetEnded(_, let state, _): ResetNotice(id: notice.id, kind: .ended(state))
                case .resetWaitsForStepUp(let reset): ResetNotice(id: notice.id, kind: .waitsForStepUp(reset: reset))
                default: nil
                }
            }
        } catch {
            Self.logger.error("Could not read the key notices: \(error.publicLogShape, privacy: .public)")
        }
    }

    func cancel(_ reset: PendingResetInfo) async {
        await perform(.cancelling, failureTitle: String(localized: "Couldn't Stop the Reset")) { [service] in
            try await service.cancelReset(reset: reset.reset, recoveryKey: nil)
        }
    }

    @discardableResult
    func cancel(_ reset: PendingResetInfo, recoveryKey: String) async -> Bool {
        recoveryKeyFailure = nil
        return await perform(.cancelling, report: { self.recoveryKeyFailure = $0 }) { [service] in
            try await service.cancelReset(reset: reset.reset, recoveryKey: recoveryKey)
        }
    }

    func activate(_ reset: PendingResetInfo) async {
        let started = account
        var waiting: [TeamWaitingInfo] = []
        let finished = await perform(.activating, failureTitle: String(localized: "Couldn't Finish the Reset")) { [service] in
            waiting = try await service.activateReset(reset: reset.reset).teamsWaiting
        }
        // The account may have changed while the page read again after the call.
        if finished, started == account, !waiting.isEmpty {
            teamsWaiting = AccountActionFailure(
                title: String(localized: "Your Keys Were Reset"),
                message: Self.waitingText(waiting)
            )
        }
    }

    static func waitingText(_ waiting: [TeamWaitingInfo]) -> String {
        let name = { (team: TeamWaitingInfo) in team.teamName ?? String(localized: "A team") }
        let seatless = waiting.filter { $0.code == "sync.seat_required" }.map(name)
        let later = waiting.filter { $0.code != "sync.seat_required" }.map(name)
        var lines: [String] = []
        if !seatless.isEmpty {
            lines.append(String(
                format: String(
                    localized: "%@ didn't get your new keys because you don't have a seat there. Ask an owner for one, and TablePro sends them once you do."
                ),
                seatless.formatted(.list(type: .and))
            ))
        }
        if !later.isEmpty {
            lines.append(String(
                format: String(localized: "%@ didn't get your new keys yet. TablePro sends them the next time it syncs."),
                later.formatted(.list(type: .and))
            ))
        }
        return lines.joined(separator: "\n\n")
    }

    // A refusal of a reset because of this Mac's lock says what to do: sign out, then sign in again.
    static func proposalFailureText(_ error: any Error) -> String? {
        if case .Failed(let info)? = error as? CoreError, case .locked? = info.sync {
            return String(localized: "This Mac can't reset your keys while it's locked. Sign out, then sign in again to reset them.")
        }
        return TeamKeysFailureText.message(error)
    }

    func proposeAgain(_ reset: String) async {
        await perform(.proposingAgain, failureTitle: String(localized: "Couldn't Ask for the Reset Again")) { [service, stepUp] in
            try await stepUp.run { try await service.proposeResetAgain(reset: reset) }
        }
    }

    func dismiss(_ notice: ResetNotice) async {
        await perform(.dismissing(notice.id), failureTitle: String(localized: "Couldn't Dismiss the Notice")) { [service] in
            try await service.dismissKeyNotice(notice: notice.id)
        }
    }

    @discardableResult
    private func perform(_ work: Work, failureTitle: String, _ call: @escaping () async throws -> Void) async -> Bool {
        await perform(work, report: { self.failure = AccountActionFailure(title: failureTitle, message: $0) }, call)
    }

    private func perform(_ work: Work, report: (String) -> Void, _ call: @escaping () async throws -> Void) async -> Bool {
        guard self.work == nil else { return false }
        self.work = work
        defer { self.work = nil }
        let started = account
        var succeeded = false
        do {
            try await call()
            succeeded = true
        } catch {
            if started == account, let message = TeamKeysFailureText.message(error) {
                report(message)
            }
        }
        guard started == account else { return false }
        await load()
        return succeeded
    }
}

// One proposal: R' shown once, two of its groups typed back, then the `key.reset` (core ADR 0056, The recovery key).
// A kind 3 proposal needs a fresh step-up, which the account runs once when the server asks for it.
@MainActor
internal final class ResetProposalModel: ObservableObject {
    private static let logger = Logger(subsystem: "com.TablePro", category: "ResetKeys")

    enum Phase: Equatable {
        case explain
        case preparing
        case showKey
        case typeBack
        case submitting
        case done
    }

    let kind: ResetKindTag
    @Published private(set) var phase: Phase = .explain
    @Published var typed = ["", ""]
    @Published private(set) var failure: String?
    @Published private(set) var proposed: PendingResetInfo?
    // The teams that would have no one to confirm this account after the reset (core ADR 0106).
    @Published private(set) var teamsOnlyYouConfirm: [String] = []
    private(set) var draft: RecoveryKeyDraftInfo?
    // Set when the sheet closes, so a draft that arrives after that is discarded as it lands.
    private var isClosed = false
    private let service: any ResetKeysService
    private let stepUp: StepUpRetry

    init(kind: ResetKindTag, service: any ResetKeysService, stepUp: StepUpRetry) {
        self.kind = kind
        self.service = service
        self.stepUp = stepUp
    }

    // R is 14 groups of 4 joined by `-` (core ADR 0056, The recovery key).
    var groups: [String] {
        draft?.text.split(separator: "-").map(String.init) ?? []
    }

    // The two groups to type back, counted from 1 as the person reads them.
    var checkedGroups: [Int] {
        draft.map { $0.check.map { Int($0) + 1 } } ?? []
    }

    var canSubmit: Bool {
        phase == .typeBack && typed.allSatisfy { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
    }

    // A warning only: the reset goes ahead whatever this reads, so a failed read shows nothing.
    func readTeams() async {
        do {
            teamsOnlyYouConfirm = try await service.teamsOnlyYouConfirm().map { $0.teamName ?? String(localized: "A team") }
        } catch {
            Self.logger.error("Could not read the teams only this account confirms: \(error.publicLogShape, privacy: .public)")
        }
    }

    var teamsWarning: String? {
        guard !teamsOnlyYouConfirm.isEmpty else { return nil }
        return String(
            format: String(localized: """
                You're the only owner or admin of %@, and others there hold the team key. Make another holder an admin \
                first, so they can confirm you after the reset.
                """),
            teamsOnlyYouConfirm.formatted(.list(type: .and))
        )
    }

    func begin() async {
        guard phase == .explain else { return }
        phase = .preparing
        failure = nil
        do {
            let kind = kind
            let service = service
            let made = try await stepUp.run { try await service.beginReset(kind: kind) }
            guard !isClosed else {
                await discard(made)
                return
            }
            draft = made
            phase = .showKey
        } catch {
            failure = ResetKeysModel.proposalFailureText(error)
            phase = .explain
        }
    }

    func continueToTypeBack() {
        guard phase == .showKey else { return }
        typed = ["", ""]
        failure = nil
        phase = .typeBack
    }

    func showKeyAgain() {
        guard phase == .typeBack else { return }
        phase = .showKey
    }

    // The sheet closed before the proposal went up, so the core drops the draft and the recovery key it holds.
    func close() async {
        isClosed = true
        guard let draft, phase != .submitting else { return }
        self.draft = nil
        typed = ["", ""]
        await discard(draft)
    }

    private func discard(_ draft: RecoveryKeyDraftInfo) async {
        do {
            try await service.discardKeyDraft(draft: draft.draft)
        } catch {
            Self.logger.error("Could not discard the reset draft: \(error.publicLogShape, privacy: .public)")
        }
    }

    func submit() async {
        guard canSubmit, let draft else { return }
        phase = .submitting
        failure = nil
        do {
            let service = service
            let typed = typed
            proposed = try await stepUp.run {
                try await service.finishResetProposal(draft: draft.draft, typed: typed)
            }
            self.draft = nil
            phase = .done
        } catch {
            // The sheet closed while the proposal went up, so nothing sends this draft again.
            if isClosed {
                self.draft = nil
                self.typed = ["", ""]
                await discard(draft)
                return
            }
            failure = ResetKeysModel.proposalFailureText(error)
            phase = .typeBack
        }
    }
}
