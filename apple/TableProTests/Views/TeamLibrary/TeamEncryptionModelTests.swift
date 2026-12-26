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

    // MARK: - The check

    @Test("The sheet checks the team, then lists its blockers and the people who lose it")
    func checkListsWhatStandsInTheWay() async throws {
        let ana = F.person(TeamKeysFixtures.ana, reasons: [.noKeys, .oldApp])
        let rig = try await rig { $0.check = F.check(blockers: [.rotationDue, .openConflicts(2)], people: [ana], soleHolder: true) }
        rig.model.openSheet()
        #expect(rig.model.screen == .checking)

        await rig.model.prepareSheet()

        #expect(rig.model.screen == .review(rig.encryption.read { $0.check }))
        #expect(rig.model.blockers.map { $0.fixes } == [[.rotateKey], [.resolveConflicts]])
        #expect(rig.model.name(of: ana) == "Ana")
    }

    @Test("Someone the core and the roster can't name still shows")
    func unnamedPersonShows() async throws {
        let rig = try await rig()
        await rig.model.runCheck()

        #expect(rig.model.name(of: F.person("acct_gone")) == String(localized: "Unknown person"))
        #expect(rig.model.name(of: F.person("acct_gone", name: "Cy")) == "Cy")
    }

    @Test("A check that fails says why and offers nothing to turn on")
    func failedCheck() async throws {
        let rig = try await rig { $0.failures["check"] = TeamConflictFixture.failure("sync.network") }

        await rig.model.prepareSheet()
        #expect(rig.model.screen == .checkFailed(TeamKeysFailureText.message(code: "sync.network")))

        rig.encryption.update { $0.failures = [:] }
        await rig.model.runCheck()
        #expect(rig.model.screen == .review(F.check()))
    }

    @Test("A missing team key offers the fix this account has")
    func notHolderFixes() {
        func line(_ keys: TeamKeyStatus?) -> TeamEncryptionBlockerLine {
            TeamEncryptionText.line(for: .notHolder, id: 0, keys: keys)
        }

        #expect(line(.noKeys(canCreate: true)).fixes == [.createKeys])
        #expect(line(.noHolderLeft(canRestart: true)).fixes.isEmpty)
        #expect(line(.awaitingConfirmation).fixes.isEmpty)
        #expect(Set([line(.noKeys(canCreate: true)).text, line(.noHolderLeft(canRestart: true)).text, line(nil).text]).count == 3)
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
        let reasons: [TeamEncryptionCheck.Reason] = [.noKeys, .notConfirmed, .licenseKey, .oldApp]
        #expect(Set(reasons.map { TeamEncryptionText.reason($0) }).count == reasons.count)

        let device = TeamEncryptionCheck.Device(name: "Ana's MacBook", platform: "macos", appVersion: "0.88.0", lastSeen: nil)
        let text = TeamEncryptionText.device(device)
        #expect(text.contains("Ana's MacBook"))
        #expect(text.contains("0.88.0"))
        #expect(text.contains("Mac"))
    }

    @Test("A fix runs its call, then the team is checked again", arguments: [TeamEncryptionFix.createKeys, .rotateKey])
    func keyFixes(fix: TeamEncryptionFix) async throws {
        let rig = try await rig()

        await rig.model.apply(fix)

        let team = TeamLibraryFixture.team
        #expect(rig.keys.calls == [fix == .createKeys ? .create(team: team) : .rotate(team: team, remove: [])])
        #expect(rig.encryption.calls == [.check])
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

    @Test("Another of the owner's Macs has no conversion of its own and offers Resume")
    func secondMacResumes() async throws {
        let rig = try await rig(F.status(.sealing))
        await rig.model.refresh()

        #expect(rig.model.screen == .progress(nil))
        #expect(rig.model.canResume)
    }

    @Test("A conversion that stopped says why")
    func failedPhaseText() {
        #expect(TeamEncryptionText.phase(.failed(code: "sync.server")) == TeamKeysFailureText.message(code: "sync.server"))
        #expect(
            TeamEncryptionText.phase(.failed(code: "sync.team_library.rotation_due"))
                == TeamLibraryPublishing.failureText(.rotationDue)
        )
    }

    // MARK: - Keep or Remove

    @Test("An answer names the item and the exact copy on screen", arguments: [true, false])
    func answersNameTheCopy(keeps: Bool) async throws {
        let item = F.item("q1", digest: 7)
        let waiting = F.progress(.waitingForDecisions, undecided: [item, F.item("q2")])
        let rig = try await rig(F.status(.sealing)) { state in
            state.progress = waiting
            state.afterAnswer = F.progress(.waitingForDecisions, undecided: [F.item("q2")])
        }
        await rig.model.refresh()

        await rig.model.decide(item, keeps: keeps)

        #expect(rig.encryption.calls == [.answer([TeamItemAnswer(record: item.record, digest: Data([7]), keeps: keeps)])])
        #expect(rig.model.progress?.undecided.map { $0.record.id } == ["q2"])
        #expect(rig.model.changedItems.isEmpty)
    }

    @Test("An item that changed under the person comes back marked, and an answer for the new copy clears it")
    func staleAnswerComesBack() async throws {
        let shown = F.item("q1", digest: 1)
        let changed = F.item("q1", digest: 2, detail: "drop table orders")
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

    @Test("Each reason, a missing name and a kind this version doesn't know read plainly")
    func undecidedText() {
        let reasons: [TeamItemToDecide.Reason] = [.changed, .notOnThisDevice, .noLocalCopy]
        #expect(Set(reasons.map { TeamEncryptionText.reason($0) }).count == reasons.count)
        #expect(TeamEncryptionText.title(of: F.item("q1", name: nil)) == String(localized: "Untitled"))
        #expect(TeamEncryptionText.title(of: F.item("x", kind: nil, name: nil)) == "library_query")
        #expect(TeamEncryptionText.kind(of: F.item("x", kind: nil)) != TeamEncryptionText.kind(of: F.item("x")))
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
        ] as [(TeamEncryptionStatus, TeamRoleTag, Bool)] {
            let rig = try await rig(status, role: role) { $0.itemsToSendAgain = [item] }
            await rig.model.refresh()
            #expect(rig.model.itemsToSendAgain.isEmpty == !listed)
        }
    }

    @Test("Send Again sends the item and the list shrinks; one that stays says why")
    func sendsAgain() async throws {
        let items = ["q1", "q2"].map { TeamEncryptionItem(kind: .query, id: $0, name: $0) }
        let rig = try await rig(F.status(.sealed)) { $0.itemsToSendAgain = items }
        await rig.model.refresh()

        await rig.model.sendAgain([items[0]])
        #expect(rig.encryption.calls == [.sendAgain(["q1"])])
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

        #expect(rig.encryption.calls == [.removeUnreadable])
        try await waitUntil { rig.model.status.unreadableItems == 0 }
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
