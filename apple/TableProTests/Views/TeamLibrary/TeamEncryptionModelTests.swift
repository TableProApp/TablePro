//
//  TeamEncryptionModelTests.swift
//  TableProTests
//

import Combine
import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct TeamEncryptionModelTests {
    private typealias F = TeamEncryptionFixtures

    @MainActor
    private final class StepUps {
        var asked: [StepUpChallenge] = []
        var failure: AccountError?
    }

    private struct Rig {
        let fixture: TeamLibraryFixture
        let keys: FakeTeamKeysService
        let stepUps: StepUps
        let model: TeamEncryptionModel

        var encryption: FakeTeamEncryption { fixture.engine.encryption }
    }

    private static let challenge = TeamKeysFixtures.failure(
        "sync.step_up_required", sync: .stepUp(acrValues: ["urn:tablepro:acr:passkey"], maxAgeSecs: 300)
    )

    private func rig(
        _ status: TeamEncryptionStatus = F.status(.off(requiredAfter: nil)),
        role: TeamRoleTag = .owner,
        _ change: (inout FakeTeamEncryption.State) -> Void = { _ in }
    ) async throws -> Rig {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(role: role)])
        engine.encryption.update { state in
            state.statuses[TeamLibraryFixture.team] = status
            change(&state)
        }
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        let keys = FakeTeamKeysService()
        let stepUps = StepUps()
        let model = TeamEncryptionModel(
            team: TeamKeysTeam(id: TeamLibraryFixture.team, name: "Acme", role: role),
            library: fixture.library,
            keys: keys,
            stepUp: StepUpRetry { challenge in
                stepUps.asked.append(challenge)
                if let failure = stepUps.failure { throw failure }
            }
        )
        return Rig(fixture: fixture, keys: keys, stepUps: stepUps, model: model)
    }

    // MARK: - Who can do what

    @Test("Only the owner turns encryption on, and only where the server can", arguments: [
        (TeamEncryptionState.off(requiredAfter: nil), true),
        (.undone, true),
        (.unavailable, false),
        (.sealing, false),
        (.sealed, false),
        (.serverTooOld, false),
    ] as [(TeamEncryptionState, Bool)])
    func whoTurnsItOn(state: TeamEncryptionState, offered: Bool) async throws {
        #expect(try await rig(F.status(state)).model.canTurnOn == offered)
        #expect(try await !rig(F.status(state), role: .admin).model.canTurnOn)
    }

    @Test("Once the plan ended nobody turns encryption on")
    func endedPlanTurnsNothingOn() async throws {
        let rig = try await rig(F.status(.off(requiredAfter: nil)))
        #expect(rig.model.canTurnOn)
        rig.fixture.engine.hold(statuses: [TeamScopeStatusInfo(
            teamId: TeamLibraryFixture.team, lastSyncedMs: nil, pullOnly: true, writeForbidden: false, problem: nil
        )])
        await rig.fixture.library.refresh()
        #expect(!rig.model.canTurnOn)
    }

    @Test("Nothing offers turning on before the team's state is read")
    func unreadStateOffersNothing() async throws {
        let model = try await rig(.unknown).model
        #expect(!model.canTurnOn)
        #expect(!model.canResume)
        #expect(model.itemsToSendAgain.isEmpty)
    }

    @Test("The owner of an undone team can always turn it on again", arguments: [
        TeamLibraryAccess.waitingForConfirmation, .noTeamKey, .noAccountKeys, .approvalNeeded, .rotationDue, .restartHeld, nil,
    ] as [TeamLibraryAccess?])
    func undoneIsAlwaysOffered(access: TeamLibraryAccess?) async throws {
        #expect(try await rig(F.status(.undone, access: access)).model.canTurnOn)
    }

    @Test("Every state has its own words, and only an owner is told to act")
    func stateLines() {
        let states: [TeamEncryptionState] = [.unavailable, .off(requiredAfter: nil), .sealing, .sealed, .undone, .serverTooOld]
        let messages = states.map { TeamEncryptionText.line(for: $0, isOwner: false).message }
        #expect(Set(messages).count == states.count)
        #expect(states.filter { TeamEncryptionText.line(for: $0, isOwner: false).isWarning } == [.undone, .serverTooOld])
        #expect(TeamEncryptionText.name(of: .unavailable) == TeamEncryptionText.name(of: .off(requiredAfter: nil)))
        for state in [TeamEncryptionState.off(requiredAfter: nil), .sealing, .undone] {
            #expect(TeamEncryptionText.line(for: state, isOwner: true) != TeamEncryptionText.line(for: state, isOwner: false))
        }
    }

    @Test("A sealed team is called end-to-end encrypted only once nothing on the server is in the clear")
    func sealedWithItemsInTheClear() {
        #expect(TeamEncryptionText.name(of: F.status(.sealed)) == String(localized: "End-to-end encrypted"))
        #expect(TeamEncryptionText.name(of: F.status(.sealed, waiting: 1)) == String(localized: "Not fully encrypted"))
        #expect(TeamEncryptionText.name(of: F.status(.sealing, waiting: 1)) == String(localized: "Encrypting"))
        #expect(TeamEncryptionText.name(of: F.status(nil)) == nil)
        for isOwner in [true, false] {
            let line = TeamEncryptionText.line(for: F.status(.sealed, waiting: 2), state: .sealed, isOwner: isOwner)
            #expect(line.isWarning)
            #expect(line.title == String(localized: "Not fully encrypted"))
            #expect(line.message.contains("2"))
        }
    }

    @Test("Only a member whose Mac opens the library is told to keep working")
    func keepsWorkingOnlyWithAccess() {
        func message(_ access: TeamLibraryAccess?, isOwner: Bool = false) -> String {
            TeamEncryptionText.line(for: F.status(.sealing, access: access), state: .sealing, isOwner: isOwner).message
        }
        #expect(message(.ready) == String(localized: "The owner is encrypting this library. You can keep working."))
        for access in [
            TeamLibraryAccess.waitingForConfirmation, .noTeamKey, .noAccountKeys, .signInNeeded, .approvalNeeded, .rotationDue,
            .restartHeld, .keyStopped(.unknown), .compareWords, .keyEnded, .updateNeeded, .rotationBlocked, nil,
        ] as [TeamLibraryAccess?] {
            #expect(message(access) == String(localized: "The owner is encrypting this library."))
        }
    }

    @Test("Only the owner can try again for items left in the clear, and it names no one")
    func finishesEncryption() async throws {
        let member = try await rig(F.status(.sealed, waiting: 2), role: .admin)
        #expect(!member.model.canFinish)

        let left = F.progress(.failed(code: "sync.team_library.left_in_the_clear"))
        let rig = try await rig(F.status(.sealed, waiting: 2)) { $0.progress = left }
        #expect(rig.model.canFinish)
        #expect(!rig.model.canResume)

        await rig.model.finish()
        #expect(rig.encryption.calls.contains(.turnOn(acknowledged: [])))
        #expect(rig.model.failure?.message == TeamEncryptionText.failure(code: "sync.team_library.left_in_the_clear"))
        #expect(rig.model.canFinish)

        rig.model.failure = nil
        rig.encryption.update { $0.progress = F.progress(.done) }
        await rig.model.finish()
        #expect(rig.model.failure == nil)
        #expect(!rig.model.canFinish)
    }

    // MARK: - The check

    @Test("The sheet checks the team, then lists its blockers and the people who lose it")
    func checkListsWhatStandsInTheWay() async throws {
        let ana = F.person(TeamKeysFixtures.ana, reasons: [.noKeys, .oldApp])
        let rig = try await rig { $0.check = F.check(blockers: [.rotationDue, .openConflicts(2)], people: [ana], soleHolder: true) }
        rig.model.openSheet()
        #expect(rig.model.screen == .checking)

        await rig.model.prepareSheet()

        #expect(rig.model.screen == .review(rig.encryption.read { $0.check }))
        #expect(rig.model.blockers.map { $0.fixes } == [[], [.resolveConflicts]])
        #expect(rig.model.name(of: ana) == "Ana")
    }

    @Test("Someone the core and the roster can't name still shows")
    func unnamedPersonShows() async throws {
        let rig = try await rig()
        await rig.model.runCheck()

        #expect(rig.model.name(of: F.person("acct_gone")) == String(localized: "Unknown person"))
        #expect(rig.model.name(of: F.person("acct_gone", name: "Cy", email: "cy@example.com")) == "Cy")
        #expect(rig.model.name(of: F.person("acct_gone", email: "cy@example.com")) == "cy@example.com")
        #expect(rig.model.name(of: F.person("acct_gone", name: "Cy", isYou: true)) != "Cy")
    }

    @Test("A check that fails says why and offers nothing to turn on")
    func failedCheck() async throws {
        let rig = try await rig { $0.failures["check"] = TeamConflictFixture.failure("sync.network") }

        await rig.model.prepareSheet()
        #expect(rig.model.screen == .checkFailed(
            TeamEncryptionModel.CheckFailure(message: TeamKeysFailureText.message(code: "sync.network"))
        ))

        rig.encryption.update { $0.failures = [:] }
        await rig.model.runCheck()
        #expect(rig.model.screen == .review(F.check()))
    }

    @Test("An owner without a seat is sent to the web for one, whichever call says so")
    func seatlessOwner() async throws {
        let seatless = TeamConflictFixture.failure("sync.seat_required")
        let checked = try await rig { $0.failures["check"] = seatless }
        await checked.model.prepareSheet()
        #expect(checked.model.checkFailure?.needsSeat == true)

        let refused = try await rig { $0.turnOnRefusals = [seatless] }
        await refused.model.prepareSheet()
        await refused.model.turnOn()
        #expect(refused.model.checkFailure?.needsSeat == true)
        #expect(refused.model.failure == nil)
    }

    @Test("Each code of its own reads as its own reason", arguments: [
        "sync.team_library.encryption_unavailable", "sync.team_library.not_owner", "sync.team_library.not_ready",
        "sync.team_library.conversion_stalled", "sync.seat_required", "sync.unimplemented", "sync.team_library.rotation_due",
        "sync.team_library.no_team_key", "sync.team_library.not_confirmed", "sync.locked", "sync.team_not_read",
        "sync.device_not_approved", "keys.stale", "keys.open",
    ])
    func ownCodes(code: String) {
        let text = TeamEncryptionText.failure(code: code)
        #expect(text != TeamKeysFailureText.message(code: "sync.cancelled"))
        #expect(text != TeamLibraryPublishing.failureText(.refused))
    }

    @Test("A key this account can't write under says so over the same check, and never sends the owner to the owner", arguments: [
        "sync.team_library.rotation_due", "sync.team_library.no_team_key", "sync.team_library.not_confirmed",
        "sync.locked", "sync.team_not_read", "keys.stale",
    ])
    func keyRefusesTurnOn(code: String) async throws {
        let rig = try await rig { $0.turnOnRefusals = [TeamConflictFixture.failure(code)] }
        await rig.model.prepareSheet()

        await rig.model.turnOn()

        #expect(rig.model.failure?.message == TeamEncryptionText.failure(code: code))
        #expect(!rig.model.checkWasOutdated)
        #expect(rig.model.screen == .review(F.check()))
        #expect(rig.encryption.calls == [.check, .turnOn(acknowledged: [])])
        #expect(rig.model.failure?.message != TeamLibraryPublishing.failureText(.noTeamKey))
        #expect(rig.model.failure?.message != TeamLibraryPublishing.failureText(.notConfirmed))
    }

    @Test("A missing team key offers the fix this account has")
    func notHolderFixes() {
        func line(_ keys: TeamKeyStatus?) -> TeamEncryptionBlockerLine {
            TeamEncryptionText.line(for: .notHolder, id: 0, keys: keys)
        }

        #expect(line(.noKeys(canCreate: true)).fixes == [.createKeys])
        #expect(line(.noHolderLeft(canRestart: true)).fixes.isEmpty)
        #expect(line(.awaitingConfirmation).fixes.isEmpty)
        let noOwnKeys = TeamEncryptionText.line(for: .notHolder, id: 0, keys: .noKeys(canCreate: true), hasOwnKeys: false)
        #expect(noOwnKeys.fixes.isEmpty)
        let texts = [line(.noKeys(canCreate: true)).text, line(.noHolderLeft(canRestart: true)).text, line(nil).text, noOwnKeys.text]
        #expect(Set(texts).count == 4)
    }

    @Test("The app's own blockers count, name and offer their fixes")
    func appBlockers() {
        func line(_ blocker: TeamEncryptionCheck.Blocker) -> TeamEncryptionBlockerLine {
            TeamEncryptionText.line(for: blocker, id: 0, keys: nil)
        }

        #expect(line(.unsentEdits(4)).text.contains("4"))
        #expect(line(.unsentEdits(4)).fixes == [.upload, .discard])
        #expect(line(.openConflicts(1)).text != line(.openConflicts(2)).text)
        #expect(line(.stoppedDevice).fixes.isEmpty)
        #expect(line(.rotationDue).fixes.isEmpty)
        #expect(line(.unknown(code: "new_reason")).fixes.isEmpty)
        #expect(!line(.unknown(code: "new_reason")).text.isEmpty)
        let large = line(.tooLarge([
            TeamEncryptionItem(kind: .query, id: "q1", name: "Big Report"),
            TeamEncryptionItem(kind: .folder, id: "f1", name: nil),
        ]))
        #expect(large.text.contains("Big Report"))
        #expect(large.text.contains(String(localized: "a folder")))
        #expect(large.fixes.isEmpty)
    }

    @Test("Each reason and an old computer read plainly")
    func peopleText() {
        let reasons: [TeamEncryptionCheck.Reason] = [.noKeys, .notConfirmed, .licenseKey, .oldApp, .unknown(code: "x")]
        #expect(Set(reasons.map { TeamEncryptionText.reason($0) }).count == reasons.count)

        #expect(TeamEncryptionText.device(F.device(nil, platform: nil, appVersion: nil)) == String(localized: "Unnamed computer"))
        #expect(TeamEncryptionText.device(F.device("Ana's MacBook", platform: nil)).contains("0.88.0"))
        let text = TeamEncryptionText.device(F.device("Ana's MacBook"))
        #expect(text.contains("Ana's MacBook"))
        #expect(text.contains("0.88.0"))
        #expect(text.contains("Mac"))
    }

    @Test("Creating the team's keys runs its call, then the team is checked again")
    func keyFix() async throws {
        let rig = try await rig()

        await rig.model.apply(.createKeys)

        #expect(rig.keys.calls == [.create(team: TeamLibraryFixture.team)])
        #expect(rig.encryption.calls == [.check])
    }

    @Test("A step-up the keys ask for runs once, and a second challenge says so")
    func keyFixStepsUp() async throws {
        let rig = try await rig()
        rig.keys.update { $0.failures["createTeamKeys"] = Self.challenge }

        await rig.model.apply(.createKeys)

        #expect(rig.stepUps.asked.count == 1)
        #expect(rig.keys.calls.count == 2)
        #expect(rig.model.failure != nil)
    }

    @Test("Unsent changes upload in one pass, or go once the owner discards them")
    func unsentFixes() async throws {
        let rig = try await rig()
        rig.fixture.engine.hold(unsent: [TeamLibraryFixture.unsent("Orders")])
        await rig.fixture.library.refresh()
        #expect(rig.model.unsentNames == ["Orders"])

        await rig.model.apply(.discard)
        #expect(rig.fixture.engine.discards == [TeamLibraryFixture.team])
        #expect(rig.model.unsentNames.isEmpty)

        await rig.model.apply(.upload)
        #expect(rig.fixture.engine.passes == 1)
        #expect(rig.model.failure == nil)
    }

    // MARK: - Turning it on

    @Test("Turning on names exactly the people on screen, after one step-up")
    func turnOnStepsUpAndNamesPeople() async throws {
        let people = [F.person("acct_ana"), F.person("acct_bo", reasons: [.licenseKey])]
        let rig = try await rig { state in
            state.check = F.check(people: people)
            state.turnOnRefusals = [Self.challenge]
        }
        rig.model.openSheet()
        await rig.model.prepareSheet()

        await rig.model.turnOn()

        let asked = FakeTeamEncryption.Call.turnOn(acknowledged: ["acct_ana", "acct_bo"])
        #expect(rig.encryption.calls == [.check, asked, asked])
        #expect(rig.stepUps.asked == [StepUpChallenge(acrValues: ["urn:tablepro:acr:passkey"], maxAgeSecs: 300)])
        #expect(rig.model.screen == .progress(F.progress(.converting, done: 0)))
        #expect(rig.model.status.state == .sealing)
    }

    @Test("Closing the browser's confirmation turns nothing on and shows no error")
    func cancelledStepUp() async throws {
        let rig = try await rig { $0.turnOnRefusals = [Self.challenge] }
        rig.stepUps.failure = .canceled
        await rig.model.prepareSheet()

        await rig.model.turnOn()

        #expect(rig.model.failure == nil)
        #expect(rig.model.work == nil)
        #expect(rig.model.screen == .review(F.check()))
    }

    @Test("A blocker holds the call back")
    func blockerHoldsTurnOn() async throws {
        let rig = try await rig { $0.check = F.check(blockers: [.stoppedDevice]) }
        await rig.model.prepareSheet()

        await rig.model.turnOn()

        #expect(rig.encryption.calls == [.check])
    }

    @Test("A person found since the check is shown before anyone turns on without them")
    func outdatedCheckIsReadAgain() async throws {
        let next = F.check(people: [F.person("acct_new")])
        let rig = try await rig { state in
            state.turnOnRefusals = [TeamConflictFixture.failure("sync.team_library.not_ready")]
            state.nextCheck = next
        }
        await rig.model.prepareSheet()

        await rig.model.turnOn()

        #expect(rig.model.checkWasOutdated)
        #expect(rig.model.screen == .review(next))
        #expect(rig.model.failure == nil)
        #expect(rig.encryption.calls == [.check, .turnOn(acknowledged: []), .check])
    }

    @Test("Any other refusal is an error over the same check")
    func refusedTurnOn() async throws {
        let rig = try await rig { $0.turnOnRefusals = [TeamConflictFixture.failure("sync.server")] }
        await rig.model.prepareSheet()

        await rig.model.turnOn()

        #expect(rig.model.failure?.message == TeamKeysFailureText.message(code: "sync.server"))
        #expect(rig.model.screen == .review(F.check()))
    }

    @Test("A team with nothing to convert is done at once and says so")
    func emptyTeamIsDone() async throws {
        let rig = try await rig { $0.progress = F.progress(.done, done: 0, total: 0) }
        rig.encryption.update { $0.check = F.check(items: 0) }
        await rig.model.prepareSheet()

        await rig.model.turnOn()

        #expect(rig.model.screen == .progress(F.progress(.done, done: 0, total: 0)))
        #expect(rig.model.status.state == .sealed)
    }

    @Test("After a restore the same sheet turns it on again from a new check")
    func turnsOnAgain() async throws {
        let rig = try await rig(F.status(.undone)) { $0.check = F.check(state: .undone) }
        #expect(rig.model.turnsOnAgain)
        rig.model.openSheet()

        await rig.model.prepareSheet()

        #expect(rig.model.screen == .review(F.check(state: .undone)))
    }

    @Test("The button warns when someone loses the library, and Return then does nothing")
    func turnOnButton() {
        let clear = F.check()
        let atRisk = F.check(people: [F.person("acct_ana")])

        #expect(TeamEncryptionSheet.turnOnTitle(for: clear, again: false) == String(localized: "Turn On"))
        #expect(TeamEncryptionSheet.turnOnTitle(for: clear, again: true) == String(localized: "Turn On Again"))
        #expect(TeamEncryptionSheet.turnOnTitle(for: atRisk, again: true) == String(localized: "Turn On Anyway"))
        #expect(TeamEncryptionSheet.turnOnKeys(for: clear).primary == .defaultAction)
        #expect(TeamEncryptionSheet.turnOnKeys(for: atRisk).primary == .none)
    }

    // MARK: - The conversion

    @Test("The engine's signal moves the progress, without a poll")
    func signalMovesTheProgress() async throws {
        let rig = try await rig(F.status(.sealing)) { $0.progress = F.progress(.converting) }
        await rig.model.refresh()
        #expect(rig.model.progress == F.progress(.converting))

        rig.encryption.update { $0.progress = F.progress(.waitingForNetwork, done: 2) }
        rig.fixture.source.signals.send()

        try await waitUntil { rig.model.progress == F.progress(.waitingForNetwork, done: 2) }
    }

    @Test("Pause and Resume each show in the phase that takes them", arguments: [
        (TeamEncryptionProgress.Phase.converting, true, false),
        (.waitingForNetwork, true, false),
        (.waitingForDecisions, true, false),
        (.paused, false, true),
        (.failed(code: "sync.server"), false, true),
        (.done, false, false),
    ] as [(TeamEncryptionProgress.Phase, Bool, Bool)])
    func pauseAndResumeOffers(phase: TeamEncryptionProgress.Phase, pauses: Bool, resumes: Bool) async throws {
        let rig = try await rig(F.status(.sealing)) { $0.progress = F.progress(phase) }
        await rig.model.refresh()

        #expect(rig.model.canPause == pauses)
        #expect(rig.model.canResume == resumes)
    }

    @Test("Pause stops the conversion and Resume goes on")
    func pauseThenResume() async throws {
        let rig = try await rig(F.status(.sealing)) { $0.progress = F.progress(.converting) }
        await rig.model.refresh()

        await rig.model.pause()
        #expect(rig.model.progress?.phase == .paused)

        await rig.model.resume()
        #expect(rig.model.progress?.phase == .converting)
        #expect(rig.encryption.calls == [.pause, .resume])
    }

    @Test("Before the first sync of a run nothing is offered; after it another Mac or a relaunch offers Resume")
    func secondMacResumes() async throws {
        let rig = try await rig(F.status(.sealing))
        await rig.model.refresh()
        #expect(rig.model.screen == .progress(nil))
        #expect(!rig.model.canResume)
        #expect(!rig.model.canPause)

        rig.encryption.update { $0.progress = F.progress(.paused, done: 0, total: 0) }
        rig.fixture.source.signals.send()
        try await waitUntil { rig.model.canResume }
    }

    @Test("A conversion that failed says why, and that it goes on by itself unless it stalled")
    func failedPhaseText() {
        let failed = TeamEncryptionText.phase(.failed(code: "sync.server"))
        #expect(failed.hasPrefix(TeamKeysFailureText.message(code: "sync.server")))
        #expect(failed != TeamKeysFailureText.message(code: "sync.server"))
        #expect(TeamEncryptionText.phase(.failed(code: "sync.team_library.rotation_due")).hasPrefix(TeamLibraryPublishing.failureText(.rotationDue)))

        let stalled = "sync.team_library.conversion_stalled"
        #expect(TeamEncryptionProgress.Phase.failed(code: stalled).isStalled)
        #expect(TeamEncryptionText.phase(.failed(code: stalled)) == TeamEncryptionText.failure(code: stalled))
    }

    // MARK: - Keep or Remove

    @Test("An answer names the item and the exact copy on screen", arguments: [true, false])
    func answersNameTheCopy(keeps: Bool) async throws {
        let item = F.item("q1", digest: "d7")
        let waiting = F.progress(.waitingForDecisions, undecided: [item, F.item("q2")])
        let rig = try await rig(F.status(.sealing)) { state in
            state.progress = waiting
            state.afterAnswer = F.progress(.waitingForDecisions, undecided: [F.item("q2")])
        }
        await rig.model.refresh()

        await rig.model.decide(item, keeps: keeps)

        #expect(rig.encryption.calls == [.answer([TeamItemAnswer(record: item.record, digest: "d7", keeps: keeps)])])
        #expect(rig.model.progress?.undecided.map { $0.record.id } == ["q2"])
        #expect(rig.model.changedItems.isEmpty)
    }

    @Test("An item that changed under the person comes back marked, and an answer for the new copy clears it")
    func staleAnswerComesBack() async throws {
        let shown = F.item("q1", digest: "d1")
        let changed = F.item("q1", digest: "d2", query: "drop table orders")
        let rig = try await rig(F.status(.sealing)) { state in
            state.progress = F.progress(.waitingForDecisions, undecided: [shown])
            state.afterAnswer = F.progress(.waitingForDecisions, undecided: [changed])
        }
        await rig.model.refresh()

        await rig.model.decide(shown, keeps: true)
        #expect(rig.model.changedItems == [shown.record])
        #expect(rig.model.progress?.undecided == [changed])

        rig.encryption.update { $0.afterAnswer = F.progress(.converting) }
        await rig.model.decide(changed, keeps: true)
        #expect(rig.model.changedItems.isEmpty)
    }

    @Test("A Keep given before the new destination showed is dropped, and a Remove or a later Keep goes out", arguments: [
        (false, true, false), (false, false, true), (true, true, true),
    ])
    func keepBeforeTheWarning(sawWarning: Bool, keeps: Bool, isSent: Bool) async throws {
        let shown = F.item("c1", kind: .connection, reason: .changed, destinationChanged: sawWarning)
        let moved = F.item("c1", kind: .connection, reason: .changed, destinationChanged: true)
        let rig = try await rig(F.status(.sealing)) { state in
            state.progress = F.progress(.waitingForDecisions, undecided: [moved])
            state.afterAnswer = F.progress(.converting)
        }
        await rig.model.refresh()

        await rig.model.decide(shown, keeps: keeps)

        let answer = TeamItemAnswer(record: shown.record, digest: shown.digest, keeps: keeps)
        #expect(rig.encryption.calls == (isSent ? [.answer([answer])] : []))
        #expect(rig.model.progress?.undecided == (isSent ? [] : [moved]))
        #expect(rig.model.work == nil)
        #expect(rig.model.failure == nil)
    }

    @Test("An item that changes after its answer was taken comes back marked by the engine's signal")
    func laterChangeComesBack() async throws {
        let shown = F.item("q1", digest: "d1")
        let rig = try await rig(F.status(.sealing)) { state in
            state.progress = F.progress(.waitingForDecisions, undecided: [shown])
            state.afterAnswer = F.progress(.converting)
        }
        await rig.model.refresh()
        await rig.model.decide(shown, keeps: true)

        rig.encryption.update {
            $0.progress = F.progress(.waitingForDecisions, undecided: [F.item("q1", digest: "d2"), F.item("q2")])
        }
        rig.fixture.source.signals.send()

        try await waitUntil { rig.model.changedItems == [shown.record] }
    }

    @Test("Only an item the server refused or one with another's id can't be kept")
    func refusedItemIsOnlyRemoved() {
        #expect(!F.item("q1", reason: .refused(code: "too_large")).canKeep)
        #expect(!F.item("q1", reason: .sameId).canKeep)
        for reason in [
            TeamItemToDecide.Reason.changed, .notOnThisDevice, .noLocalCopy, .unreadable, .waitingForApproval, .notApplied,
            .newDestination,
        ] {
            #expect(F.item("q1", reason: reason).canKeep)
        }
    }

    @Test("A connection shows everything its copy sets, and a secret only by its name")
    func connectionDetails() {
        let connection = TeamItemToDecide.Connection(
            engine: "postgresql", host: "db", port: "5432", database: "shop", username: "app", sshHost: "jump",
            tunnelCommand: "ssh -L", startupCommands: "set role x"
        )
        #expect(TeamEncryptionText.details(of: connection).map { $0.value }
            == ["postgresql", "db", "5432", "shop", "app", "jump", "ssh -L", "set role x"])
        #expect(TeamEncryptionText.details(of: TeamItemToDecide.Connection(host: "db")).count == 1)
        #expect(TeamEncryptionText.value(of: TeamItemToDecide.Member(path: "sshConfig.port", value: "22")) == "22")
        #expect(TeamEncryptionText.value(of: TeamItemToDecide.Member(path: "additionalFields.pgPassword", value: nil))
            == String(localized: "A secret, not shown"))
        #expect(TeamEncryptionText.moreSettings(1) != TeamEncryptionText.moreSettings(2))
    }

    @Test("Each reason, a missing name and a kind this version doesn't know read plainly")
    func undecidedText() {
        let reasons: [TeamItemToDecide.Reason] = [
            .changed, .notOnThisDevice, .noLocalCopy, .unreadable, .refused(code: "x"), .refused(code: "too_large"), .refused(code: "secret_key"),
            .refused(code: "quota_exceeded"),
            .waitingForApproval, .notApplied, .newDestination, .sameId,
        ]
        #expect(Set(reasons.map { TeamEncryptionText.reason($0) }).count == reasons.count)
        #expect(TeamEncryptionText.title(of: F.item("q1", name: nil)) == String(localized: "Untitled"))
        #expect(TeamEncryptionText.title(of: F.item("x", kind: nil, name: nil)) == String(localized: "Untitled"))
        #expect(TeamEncryptionText.kind(of: F.item("x", kind: nil))
            == String(format: String(localized: "This version of TablePro can't show this kind of item (%@)."), "library_query"))
    }

    @Test("A refused item is offered another try, but for one with a secret")
    func refusedItemTriesAgain() async throws {
        #expect(F.item("q1", reason: .refused(code: "too_large")).canTryAgain)
        #expect(!F.item("q1", reason: .refused(code: "secret_key")).canTryAgain)
        #expect(!F.item("q1", reason: .changed).canTryAgain)
        #expect(!F.item("q1", reason: .sameId).canTryAgain)
        let full = F.item("q1", reason: .refused(code: "quota_exceeded"))
        #expect(full.canTryAgain)
        #expect(!full.canKeep)

        let rig = try await rig(F.status(.sealing)) { $0.progress = F.progress(.waitingForDecisions, undecided: [full]) }
        await rig.model.refresh()
        await rig.model.resume()
        #expect(rig.encryption.calls == [.resume])
    }

    @Test("A changed item and one of an unknown kind open with every setting in sight")
    func opensOthers() {
        for reason in [TeamItemToDecide.Reason.changed, .waitingForApproval, .notApplied, .newDestination] {
            #expect(F.item("c1", kind: .connection, reason: reason).opensOthers)
        }
        #expect(F.item("x", kind: nil, reason: .notOnThisDevice).opensOthers)
        #expect(!F.item("c1", kind: .connection, reason: .notOnThisDevice).opensOthers)
        #expect(F.item("c1", kind: .connection, reason: .noLocalCopy, destinationChanged: true).opensOthers)
    }

    @Test("A new destination is said under any reason")
    func destinationUnderAnyReason() {
        #expect(F.item("c1", reason: .newDestination).signsInElsewhere)
        for reason in [TeamItemToDecide.Reason.sameId, .notApplied, .waitingForApproval, .changed, .refused(code: "too_large")] {
            #expect(F.item("c1", reason: reason, destinationChanged: true).signsInElsewhere)
            #expect(!F.item("c1", reason: reason).signsInElsewhere)
        }
    }

    @Test("Two items whose ids differ only in case are two rows, and the answer names the one shown")
    func idsDifferingInCase() async throws {
        let kept = F.item("q1")
        let duplicate = F.item("Q1", digest: "d2", reason: .sameId)
        #expect(kept.id != duplicate.id)
        #expect(!duplicate.canKeep)

        let rig = try await rig(F.status(.sealing)) {
            $0.progress = F.progress(.waitingForDecisions, undecided: [duplicate])
            $0.afterAnswer = F.progress(.converting)
        }
        await rig.model.refresh()
        await rig.model.decide(duplicate, keeps: false)
        #expect(rig.encryption.calls.contains(.answer([
            TeamItemAnswer(record: duplicate.record, digest: "d2", keeps: false),
        ])))
    }

    // MARK: - After a restore or a restart

    @Test("Items the server lost are listed to an owner or admin of an encrypted team only")
    func whoSendsAgain() async throws {
        let item = TeamEncryptionItem(kind: .query, id: "q1", name: "Orders")
        for (status, role, listed) in [
            (F.status(.sealed), TeamRoleTag.admin, true),
            (F.status(.sealed), .editor, false),
            (F.status(.sealing), .owner, false),
            (F.status(.sealed, access: .rotationDue), .owner, false),
            (F.status(.sealed, access: nil), .owner, false),
        ] as [(TeamEncryptionStatus, TeamRoleTag, Bool)] {
            let rig = try await rig(status, role: role) { $0.itemsToSendAgain = [item] }
            await rig.model.refresh()
            #expect(rig.model.itemsToSendAgain.isEmpty == !listed)
        }
    }

    @Test("The list is read as the page opens, or once the state is known, and not on each signal")
    func listsOnce() async throws {
        let rig = try await rig(F.status(.sealed, access: nil))
        await rig.model.refresh()
        #expect(rig.encryption.calls.isEmpty)

        rig.encryption.update { $0.statuses[TeamLibraryFixture.team] = F.status(.sealed) }
        rig.fixture.source.signals.send()
        try await waitUntil { rig.encryption.calls == [.listSendAgain] }

        rig.encryption.update { $0.statuses[TeamLibraryFixture.team] = F.status(.sealed, unreadable: 1) }
        rig.fixture.source.signals.send()
        try await waitUntil { rig.model.status.unreadableItems == 1 }
        await rig.model.apply(.resolveConflicts)
        #expect(rig.encryption.calls == [.listSendAgain, .check])
    }

    @Test("Send Again sends the item and the list shrinks; one that stays says why")
    func sendsAgain() async throws {
        let items = ["q1", "q2"].map { TeamEncryptionItem(kind: .query, id: $0, name: $0) }
        let rig = try await rig(F.status(.sealed)) { $0.itemsToSendAgain = items }
        await rig.model.refresh()

        await rig.model.sendAgain([items[0]])
        #expect(rig.encryption.calls == [.listSendAgain, .sendAgain(["q1"]), .listSendAgain])
        #expect(rig.model.itemsToSendAgain == [items[1]])

        rig.encryption.update {
            $0.sendAgainAnswer = TeamPublishInfo(edits: 1, conflicts: 0, unsent: 1, problem: "sync.team_library.rotation_due")
        }
        await rig.model.sendAgain([items[1]])
        #expect(rig.model.failure?.message == TeamLibraryPublishing.failureText(.rotationDue))
    }

    @Test("Starting the key over waits until what is lost shows, and only for an encrypted team")
    func restartPreview() async throws {
        let plain = try await rig()
        await plain.model.loadRestartPreview()
        #expect(plain.model.restartPreview == .notNeeded)
        #expect(plain.model.restartPreview.allowsRestart)

        let loss = TeamRestartLoss(localItems: 4, newerOnServer: 1, onlyOnServer: 2)
        let sealed = try await rig(F.status(.sealed)) { state in
            state.restartLoss = loss
            state.failures["restartLoss"] = TeamConflictFixture.failure("sync.network")
        }
        #expect(!sealed.model.restartPreview.allowsRestart)
        await sealed.model.loadRestartPreview()
        #expect(!sealed.model.restartPreview.allowsRestart)

        sealed.encryption.update { $0.failures = [:] }
        await sealed.model.loadRestartPreview()
        #expect(sealed.model.restartPreview == .loaded(loss))
        #expect(sealed.model.restartPreview.allowsRestart)
    }

    @Test("What a restart loses is said in full")
    func restartLossLines() {
        func lines(_ local: Int, _ newer: Int, _ only: Int) -> [NoticeSeverity] {
            TeamRestartLossText.lines(for: TeamRestartLoss(localItems: local, newerOnServer: newer, onlyOnServer: only))
                .map { $0.severity }
        }

        #expect(lines(4, 0, 0) == [.info])
        #expect(lines(4, 1, 2) == [.info, .warning, .warning])
        #expect(lines(0, 0, 5) == [.error])
        #expect(lines(0, 0, 0) == [.info])
    }

    @Test("Removing what no one can open clears it from the team")
    func removesUnreadable() async throws {
        let rig = try await rig(F.status(.sealed, unreadable: 2))
        #expect(rig.model.status.unreadableItems == 2)

        await rig.model.removeUnreadable()

        #expect(rig.encryption.calls.first == .removeUnreadable)
        try await waitUntil { rig.model.status.unreadableItems == 0 }
        #expect(rig.model.failure == nil)
    }

    @Test("Items that stay after Remove are an error")
    func unreadableThatStay() async throws {
        let rig = try await rig(F.status(.sealed, unreadable: 2)) { $0.removesUnreadable = false }

        await rig.model.removeUnreadable()

        #expect(rig.model.failure?.message == TeamLibraryPublishing.failureText(.server))
    }

    // MARK: - Accepting keys without comparing

    @Test("Accepting without comparing says how much the key opens")
    func uncomparedWarnings() {
        let bo = TeamKeysFixtures.member(TeamKeysFixtures.bo, name: "Bo", status: .alert)
        func warning(sharesKey: Bool, opensLibrary: Bool) -> String {
            TeamKeysPresentation.uncomparedWarning(bo, team: "Acme", sharesKey: sharesKey, opensLibrary: opensLibrary)
        }

        let library = warning(sharesKey: true, opensLibrary: true)
        #expect(library.contains("Bo"))
        #expect(library.contains("Acme"))
        #expect(library != warning(sharesKey: true, opensLibrary: false))
        #expect(warning(sharesKey: false, opensLibrary: true) == warning(sharesKey: false, opensLibrary: false))
    }
}
