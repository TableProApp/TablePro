//
//  ResetKeysModelTests.swift
//  TableProTests
//

import AppKit
import Combine
import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct ResetKeysModelTests {
    private typealias R = ResetKeysFixtures
    private typealias F = TeamKeysFixtures

    private final class StepUps {
        var challenges: [StepUpChallenge] = []
        var answer: (any Error)?
        var gate: AsyncGate?
    }

    private let service = FakeResetKeysService()
    private let stepUps = StepUps()
    private let changes = PassthroughSubject<Void, Never>()

    private var stepUp: StepUpRetry {
        StepUpRetry { [stepUps] challenge in
            stepUps.challenges.append(challenge)
            await stepUps.gate?.wait()
            if let answer = stepUps.answer { throw answer }
        }
    }

    private func model(now: Date = R.held.addingTimeInterval(-3600)) -> ResetKeysModel {
        ResetKeysModel(service: service, stepUp: stepUp, changes: changes.eraseToAnyPublisher(), now: { now })
    }

    private func proposal(_ kind: ResetKindTag = .startEmpty) -> ResetProposalModel {
        ResetProposalModel(kind: kind, service: service, stepUp: stepUp)
    }

    private static let stepUpRequired = F.failure(
        "sync.step_up_required",
        sync: .stepUp(acrValues: ["urn:tablepro:acr:passkey"], maxAgeSecs: 300)
    )

    @Test("An approved Mac offers the reset that keeps the keys, one waiting for approval or left out a reset that starts empty")
    func offeredKindFollowsTheKeyState() async {
        let model = model()

        await model.load()
        #expect(model.offeredKind == .keepScopeKeys)
        #expect(model.cancelsWithoutRecoveryKey)

        service.update { $0.keyState = .needsApproval(request: nil) }
        await model.load()
        #expect(model.offeredKind == .startEmpty)
        #expect(!model.cancelsWithoutRecoveryKey)

        service.update { $0.keyState = .locked(cause: .leftOutOfRotation) }
        await model.load()
        #expect(model.offeredKind == .startEmpty)
        #expect(!model.resetsAfterSigningOut)

        service.update { $0.keyState = .noKeys }
        await model.load()
        #expect(model.offeredKind == nil)
        #expect(!model.resetsAfterSigningOut)
    }

    @Test("A lock a new sign-in clears offers no reset and says to sign out first")
    func lockThatNeedsANewSignIn() async {
        let model = model()

        for cause: LockCauseTag in [.deviceRemoved, .accountEnded, .unanchored, .personalStopped] {
            service.update { $0.keyState = .locked(cause: cause) }
            await model.load()

            #expect(model.offeredKind == nil, "\(cause)")
            #expect(model.resetsAfterSigningOut, "\(cause)")
        }
    }

    @Test("A reset made on another device offers no reset here: that device approves this Mac")
    func ownAccountResetOffersNothing() async {
        service.update { $0.keyState = .locked(cause: .ownAccountReset) }
        let model = model()

        await model.load()

        #expect(model.offeredKind == nil)
        #expect(!model.resetsAfterSigningOut)
    }

    @Test("A pending reset can be stopped while an update is needed, and is not finished before it")
    func pendingResetWhileAnUpdateIsNeeded() async throws {
        service.update {
            $0.keyState = .locked(cause: .updateNeeded)
            $0.pending = R.pending()
        }
        let model = model(now: R.held.addingTimeInterval(60))

        await model.load()

        let pending = try #require(model.pending)
        #expect(model.cancelsWithoutRecoveryKey)
        #expect(model.offersRecoveryKeyToCancel)
        #expect(model.resetsAfterUpdating)
        #expect(!model.canActivate(pending))
    }

    @Test("Keys only a newer TablePro reads offer no reset, and a new sign-in would not help")
    func keysPastThisVersionOfferNothing() async {
        service.update { $0.keyState = .locked(cause: .updateNeeded) }
        let model = model()

        await model.load()

        #expect(model.offeredKind == nil)
        #expect(!model.resetsAfterSigningOut)
    }

    @Test("A reset this Mac's lock refuses says to sign out, never that the server refused it")
    func lockedRefusalSaysSignOut() async {
        service.update { $0.failures["beginReset"] = [F.failure("sync.locked", sync: .locked(cause: .personalStopped))] }
        let proposal = proposal(.startEmpty)

        await proposal.begin()

        #expect(proposal.phase == .explain)
        #expect(proposal.failure == String(
            localized: "This Mac can't reset your keys while it's locked. Sign out, then sign in again to reset them."
        ))
    }

    @Test("A finished reset names the teams that don't have the new keys yet, and reads as finished")
    func finishedResetNamesWaitingTeams() async {
        service.update {
            $0.teamsWaiting = [
                TeamWaitingInfo(team: "team-1", teamName: "Acme", code: "sync.seat_required"),
                TeamWaitingInfo(team: "team-2", teamName: "Ops", code: "sync.network"),
            ]
        }
        let model = model(now: R.held)

        await model.activate(R.pending())

        #expect(model.failure == nil)
        #expect(model.teamsWaiting?.title == String(localized: "Your Keys Were Reset"))
        #expect(model.teamsWaiting?.message.contains("Acme") == true)
        #expect(model.teamsWaiting?.message.contains("Ops") == true)
    }

    @Test("A finished reset that follows a restore asks for a new recovery key in its notice")
    func finishedResetAfterRestore() async throws {
        service.update {
            $0.notices = [
                F.notice("n1", .resetEnded(reset: "reset-0", state: .active, replaceRecoveryKey: true)),
                F.notice("n2", .resetEnded(reset: "reset-1", state: .active, replaceRecoveryKey: false)),
            ]
        }
        let model = model()

        await model.load()

        #expect(model.notices == [
            ResetNotice(id: "n1", kind: .endedAfterRestore),
            ResetNotice(id: "n2", kind: .ended(.active)),
        ])
        let notice = try #require(model.notices.first)
        #expect(notice.text.contains(String(localized: "Your keys were reset.")))
        #expect(notice.text.contains("replace your recovery key"))
        #expect(notice.severity == .warning)
    }

    @Test("A finished reset that reached every team says nothing more")
    func finishedResetEverywhere() async {
        let model = model(now: R.held)

        await model.activate(R.pending())

        #expect(model.failure == nil)
        #expect(model.teamsWaiting == nil)
        #expect(service.calls == [.activate(reset: "reset-1")])
    }

    @Test("Only a pending reset shows as pending, and the reset notices come from the key notices")
    func loadsPendingAndNotices() async {
        service.update { state in
            state.pending = R.pending(state: .cancelled)
            state.notices = [
                F.notice("n1", .resetEnded(reset: "reset-0", state: .superseded, replaceRecoveryKey: false)),
                F.notice("n2", .keysChanged(account: F.ana)),
                F.notice("n3", .resetWaitsForStepUp(reset: "reset-1")),
            ]
        }
        let model = model()

        await model.load()

        #expect(model.pending == nil)
        #expect(model.notices == [
            ResetNotice(id: "n1", kind: .ended(.superseded)),
            ResetNotice(id: "n3", kind: .waitsForStepUp(reset: "reset-1")),
        ])
    }

    @Test("A sign-in or sign-out forgets the reset, its notices and the open question, even when the next read fails")
    func accountChangeForgetsTheReset() async throws {
        let accountChanges = PassthroughSubject<Void, Never>()
        service.update { state in
            state.pending = R.pending(mine: false)
            state.notices = [F.notice("n1", .resetEnded(reset: "reset-0", state: .cancelled, replaceRecoveryKey: false))]
        }
        let model = ResetKeysModel(
            service: service,
            stepUp: stepUp,
            changes: changes.eraseToAnyPublisher(),
            accountChanges: accountChanges.eraseToAnyPublisher()
        )
        await model.load()
        model.pendingCancel = model.pending
        service.update { state in
            state.failures["keyState"] = [F.failure("sync.network")]
            state.failures["keyNotices"] = [F.failure("sync.network")]
        }

        accountChanges.send()

        try await waitUntil { model.loadFailure != nil }
        #expect(model.pending == nil)
        #expect(model.keyState == nil)
        #expect(model.notices.isEmpty)
        #expect(model.pendingCancel == nil)
    }

    @Test("Only the proposing Mac finishes, and only once the wait has passed")
    func activationWaitsForTheHold() {
        let before = model(now: R.held.addingTimeInterval(-1))
        let after = model(now: R.held)

        #expect(!before.canActivate(R.pending()))
        #expect(after.canActivate(R.pending()))
        #expect(!after.canActivate(R.pending(mine: false)))
        #expect(!after.canActivate(R.pending(state: .cancelled)))
    }

    @Test("A certified Mac cancels without the recovery key, another Mac with it")
    func cancelsBothWays() async {
        let model = model()

        await model.cancel(R.pending(mine: false))
        let cancelled = await model.cancel(R.pending(mine: false), recoveryKey: R.recoveryKey)

        #expect(cancelled)
        #expect(service.calls == [
            .cancel(reset: "reset-1", recoveryKey: nil),
            .cancel(reset: "reset-1", recoveryKey: R.recoveryKey),
        ])
    }

    @Test("A recovery key that didn't stop the reset says why in its own sheet, not in an alert behind it")
    func recoveryKeyFailureShowsInTheSheet() async {
        service.update { $0.failures["cancelReset"] = [F.failure("sync.network")] }
        let model = model()
        let reset = R.pending(mine: false)
        model.cancelsWithRecoveryKey = ResetCancelRequest(reset: reset)

        let stopped = await model.cancel(reset, recoveryKey: R.recoveryKey)

        #expect(!stopped)
        #expect(model.failure == nil)
        #expect(model.recoveryKeyFailure == TeamKeysFailureText.message(code: "sync.network"))

        model.cancelsWithRecoveryKey = nil
        #expect(model.recoveryKeyFailure == nil)
    }

    @Test("A lost kind 3 proposal goes up again behind the step-up the server asks for")
    func proposesAgainAfterAStepUp() async {
        service.update { $0.failures["proposeResetAgain"] = [Self.stepUpRequired] }
        let model = model()

        await model.proposeAgain("reset-1")

        #expect(stepUps.challenges.count == 1)
        #expect(service.calls == [.proposeAgain(reset: "reset-1"), .proposeAgain(reset: "reset-1")])
        #expect(model.failure == nil)
    }

    @Test("A wait not over yet is refused with its own words")
    func activationTooEarly() async {
        service.update { $0.failures["activateReset"] = [F.rejected("reset_held")] }
        let model = model()

        await model.activate(R.pending())

        #expect(model.failure?.message == TeamKeysFailureText.rejected("reset_held"))
    }

    @Test("The reset sheet names the teams only you confirm, and says nothing when there are none or the read fails")
    func namesTheTeamsOnlyYouConfirm() async {
        service.update {
            $0.teamsOnlyYouConfirm = [
                TeamNameInfo(team: "team-1", teamName: "Acme"),
                TeamNameInfo(team: "team-2", teamName: "Ops"),
            ]
        }
        let named = proposal(.keepScopeKeys)
        await named.readTeams()

        service.update {
            $0.teamsOnlyYouConfirm = []
            $0.failures["teamsOnlyYouConfirm"] = [F.failure("sync.network")]
        }
        let failed = proposal(.keepScopeKeys)
        await failed.readTeams()
        let none = proposal(.keepScopeKeys)
        await none.readTeams()

        #expect(named.teamsOnlyYouConfirm == ["Acme", "Ops"])
        #expect(named.teamsWarning?.contains("Acme") == true)
        #expect(named.teamsWarning?.contains("Ops") == true)
        #expect(failed.teamsWarning == nil)
        #expect(none.teamsWarning == nil)
        #expect(named.phase == .explain)
    }

    @Test("The new recovery key shows in its 14 groups, and the groups to type back count from 1")
    func showsTheKeyThenAsksForTwoGroups() async {
        let proposal = proposal(.keepScopeKeys)

        await proposal.begin()

        #expect(proposal.phase == .showKey)
        #expect(proposal.groups.count == 14)
        #expect(proposal.groups.first == "0123")
        #expect(proposal.checkedGroups == [3, 12])
        #expect(service.calls == [.begin(.keepScopeKeys)])

        proposal.continueToTypeBack()
        #expect(proposal.phase == .typeBack)
        #expect(!proposal.canSubmit)
    }

    @Test("The reset's new key shows in the recovery key grid with Copy and Print, as Set Up does")
    func resetKeyOffersCopyAndPrint() async throws {
        let proposal = proposal(.keepScopeKeys)
        await proposal.begin()
        #expect(proposal.phase == .showKey)

        let window = try await HostedAccessibility.host(
            ResetProposalSheet(proposal: proposal, onFinish: {}),
            showing: "account-recovery-key-grid",
            size: NSSize(width: 520, height: 560)
        )
        defer { window.orderOut(nil) }

        #expect(HostedAccessibility.element("account-recovery-key-copy", in: window) != nil)
        #expect(HostedAccessibility.element("account-recovery-key-print", in: window) != nil)
    }

    @Test("Typing back sends the groups with the draft, and the proposal ends pending")
    func submitsTheTypedGroups() async {
        let proposal = proposal(.keepScopeKeys)
        await proposal.begin()
        proposal.continueToTypeBack()
        proposal.typed = ["89AB", "MNPQ"]

        await proposal.submit()

        #expect(proposal.phase == .done)
        #expect(proposal.proposed == R.pending())
        #expect(proposal.draft == nil)
        #expect(service.calls.last == .finish(draft: "draft-1", typed: ["89AB", "MNPQ"]))
        #expect(stepUps.challenges.isEmpty)
    }

    @Test("Groups typed back wrong keep the person on that step with the reason")
    func wrongGroupsStay() async {
        service.update { $0.failures["finishResetProposal"] = [F.failure("sync.typed_back_wrong")] }
        let proposal = proposal()
        await proposal.begin()
        proposal.continueToTypeBack()
        proposal.typed = ["AAAA", "BBBB"]

        await proposal.submit()

        #expect(proposal.phase == .typeBack)
        #expect(proposal.failure == TeamKeysFailureText.message(code: "sync.typed_back_wrong"))
    }

    @Test("A kind 3 proposal the server challenges steps up once and is sent again")
    func startEmptyStepsUp() async {
        service.update { $0.failures["finishResetProposal"] = [Self.stepUpRequired] }
        let proposal = proposal(.startEmpty)
        await proposal.begin()
        proposal.continueToTypeBack()
        proposal.typed = ["89AB", "MNPQ"]

        await proposal.submit()

        #expect(stepUps.challenges == [StepUpChallenge(acrValues: ["urn:tablepro:acr:passkey"], maxAgeSecs: 300)])
        #expect(proposal.phase == .done)
        #expect(service.calls.filter { if case .finish = $0 { true } else { false } }.count == 2)
    }

    @Test("A sheet closed before the proposal went up discards its draft once, and one that finished discards nothing")
    func closingDiscardsTheDraft() async {
        let closed = proposal(.keepScopeKeys)
        await closed.begin()
        await closed.close()
        await closed.close()

        let finished = proposal(.keepScopeKeys)
        await finished.begin()
        finished.continueToTypeBack()
        finished.typed = ["89AB", "MNPQ"]
        await finished.submit()
        await finished.close()

        let discards = service.calls.filter { if case .discard = $0 { true } else { false } }
        #expect(discards == [.discard(draft: "draft-1")])
        #expect(closed.draft == nil)
        #expect(closed.groups.isEmpty)
    }

    @Test("A draft that arrives after the sheet closed is discarded as it lands")
    func lateDraftIsDiscarded() async {
        let stepUpOpen = AsyncGate()
        stepUps.gate = stepUpOpen
        service.update { $0.failures["beginReset"] = [Self.stepUpRequired] }
        let proposal = proposal(.startEmpty)

        let preparing = Task { await proposal.begin() }
        try? await waitUntil { stepUps.challenges.count == 1 }
        await proposal.close()
        await stepUpOpen.open()
        await preparing.value

        #expect(proposal.draft == nil)
        #expect(proposal.phase == .preparing)
        #expect(service.calls.last == .discard(draft: "draft-1"))
    }

    @Test("A proposal that fails after its sheet closed discards the draft and the recovery key it holds")
    func failedProposalAfterCloseDiscards() async {
        let stepUpOpen = AsyncGate()
        stepUps.gate = stepUpOpen
        service.update {
            $0.failures["finishResetProposal"] = [Self.stepUpRequired, F.failure("sync.reset_held")]
        }
        let proposal = proposal(.startEmpty)
        await proposal.begin()
        proposal.continueToTypeBack()
        proposal.typed = ["89AB", "MNPQ"]

        let submitting = Task { await proposal.submit() }
        try? await waitUntil { stepUps.challenges.count == 1 }
        await proposal.close()
        let discardsWhileUp = service.calls.filter { if case .discard = $0 { true } else { false } }
        await stepUpOpen.open()
        await submitting.value

        #expect(discardsWhileUp.isEmpty)
        #expect(service.calls.last == .discard(draft: "draft-1"))
        #expect(proposal.draft == nil)
        #expect(proposal.typed == ["", ""])
    }

    @Test("Closing the passkey page leaves the proposal on its step with no error")
    func closedStepUpShowsNothing() async {
        service.update { $0.failures["finishResetProposal"] = [Self.stepUpRequired] }
        stepUps.answer = AccountError.canceled
        let proposal = proposal(.startEmpty)
        await proposal.begin()
        proposal.continueToTypeBack()
        proposal.typed = ["89AB", "MNPQ"]

        await proposal.submit()

        #expect(proposal.phase == .typeBack)
        #expect(proposal.failure == nil)
    }
}
