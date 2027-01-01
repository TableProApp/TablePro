//
//  TeamKeysModelTests.swift
//  TableProTests
//

import Combine
import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct TeamKeysModelTests {
    private typealias F = TeamKeysFixtures

    private let service = FakeTeamKeysService()
    private let changes = PassthroughSubject<Void, Never>()

    private func model(role: TeamRoleTag? = .admin) -> TeamKeysModel {
        TeamKeysModel(team: F.keysTeam(role: role), service: service, changes: changes.eraseToAnyPublisher())
    }

    @Test("A load shows the team key, this team's notices and the credentials to rotate")
    func loadsEverything() async {
        let credential = TeamCredentialToRotate(envelope: "library_connection/c1/password", connectionName: "Prod", driver: "PostgreSQL", fieldKey: "password")
        service.update { state in
            state.notices = [F.notice("n1", .keysChanged(account: F.bo)), F.notice("n2", .teamKeyRestarted(team: "team_other"))]
            state.credentials = [credential]
        }
        let model = model()

        await model.load()

        #expect(model.snapshot == F.snapshot())
        #expect(model.status == .holder(version: 3))
        #expect(model.notices.map { $0.id } == ["n1"])
        #expect(model.credentials == [credential])
        #expect(model.loadFailure == nil)
    }

    @Test("A failed refresh keeps what was loaded and says why")
    func failedRefreshKeepsTheSnapshot() async {
        let model = model()
        await model.load()
        service.update { $0.failures["teamKeys"] = F.failure("sync.network") }

        await model.load()

        #expect(model.snapshot == F.snapshot())
        #expect(model.loadFailure == TeamKeysFailureText.message(code: "sync.network"))
    }

    // E2E O5: the web portal made the team after this Mac's last pass.
    @Test("Opening a team this Mac has not read runs one pass, then offers Create")
    func openingAnUnreadTeamRunsAPass() async {
        let read = F.snapshot(version: nil, holder: false, members: [F.member(F.you, isYou: true, role: .owner, status: .noKeys)])
        service.update { state in
            state.snapshot = F.snapshot(version: nil, holder: false, members: [], rosterKnown: false)
            state.afterPass = read
        }
        let model = model(role: .owner)

        await model.refresh()

        #expect(service.calls == [.syncKeys])
        #expect(model.snapshot == read)
        #expect(model.status == .noKeys(canCreate: true))
    }

    @Test("Opening a team this Mac has read runs no pass")
    func openingAReadTeamRunsNoPass() async {
        let model = model()

        await model.refresh()

        #expect(service.calls.isEmpty)
        #expect(model.status == .holder(version: 3))
    }

    @Test("A pass that fails while the team is unread says why and offers no key action")
    func failedPassForAnUnreadTeamSaysWhy() async {
        service.update { state in
            state.snapshot = F.snapshot(version: nil, holder: false, members: [], rosterKnown: false)
            state.failures["syncKeysNow"] = F.failure("sync.network")
        }
        let model = model(role: .owner)

        await model.refresh()

        #expect(model.status == .readingKeys)
        #expect(model.loadFailure == TeamKeysFailureText.message(code: "sync.network"))
    }

    @Test("Check Again runs a pass for a team this Mac has read, and shows what it brought")
    func checkAgainRunsAPass() async {
        let read = F.snapshot()
        service.update { state in
            state.snapshot = F.snapshot(needsUpdate: true)
            state.afterPass = read
        }
        let model = model()
        await model.refresh()
        #expect(model.status == .updateNeeded)
        #expect(service.calls.isEmpty)

        await model.checkAgain()

        #expect(service.calls == [.syncKeys])
        #expect(model.status == .holder(version: 3))
        #expect(!model.isChecking)
    }

    @Test("Check Again that changes nothing says it checked, and one that fails does not")
    func checkAgainSaysItChecked() async {
        service.update { $0.snapshot = F.snapshot(needsUpdate: true) }
        let model = model()
        await model.refresh()
        #expect(!model.checkedJustNow)

        await model.checkAgain()
        #expect(model.checkedJustNow)

        service.update { $0.failures["syncKeysNow"] = F.failure("sync.network") }
        await model.checkAgain()
        #expect(!model.checkedJustNow)
    }

    private var shown: FingerprintInfo {
        FingerprintInfo(ik: "their-ik", words: F.otherWords, qr: F.qr)
    }

    @Test("Confirming settles the words shown, wraps to that member and reloads")
    func confirmsAndReloads() async {
        let model = model()
        await model.load()
        let ana = F.member(F.ana, name: "Ana", role: .editor, status: .awaitingConfirmation)
        let loads = service.read { $0.loads }

        let confirmed = await model.confirm(ana, shown: shown)

        #expect(confirmed)
        #expect(service.calls == [
            .wordsMatch(account: F.ana, ik: "their-ik", shownAs: ana.shownAs),
            .confirm(team: F.teamID, account: F.ana, shownAs: ana.shownAs),
        ])
        #expect(service.read { $0.loads } == loads + 1)
        #expect(model.work == nil)
    }

    @Test("Words this Mac no longer has for the member confirm no one")
    func staleWordsConfirmNoOne() async {
        service.update { $0.failures["wordsCompared"] = F.failure("sync.unknown") }
        let model = model()
        await model.load()

        let confirmed = await model.confirm(F.member(F.ana, status: .awaitingConfirmation), shown: shown)

        #expect(!confirmed)
        #expect(service.calls == [.wordsMatch(account: F.ana, ik: "their-ik", shownAs: ShownAsInfo(name: nil, email: nil))])
    }

    @Test("Words that don't match are saved for the keys shown, and the member is read again")
    func savesAMismatch() async {
        let model = model()
        await model.load()
        let loads = service.read { $0.loads }

        let saved = await model.wordsDiffer(F.ana, shown: shown)

        #expect(saved)
        #expect(service.calls == [.wordsDiffer(account: F.ana, ik: "their-ik")])
        #expect(service.read { $0.loads } == loads + 1)
    }

    @Test("Someone compared under another name is shown as both")
    func namesWhomTheWordsWereComparedWith() {
        let text = TeamKeysPresentation.renamedText(
            from: ShownAsInfo(name: "Ana", email: "ana@example.com"),
            to: ShownAsInfo(name: "Ana", email: "bo@example.com")
        )

        #expect(text.contains("Ana (ana@example.com)"))
        #expect(text.contains("Ana (bo@example.com)"))
    }

    @Test("A member who can't share the team key only settles their own comparison")
    func memberOnlySettlesTheWords() async {
        let model = model(role: .member)
        await model.load()

        await model.confirm(F.member(F.ana, status: .wordsDiffer), shown: shown)

        #expect(service.calls == [.wordsMatch(account: F.ana, ik: "their-ik", shownAs: ShownAsInfo(name: nil, email: nil))])
    }

    @Test("A confirmation another admin made first says so and still reloads")
    func confirmationRaceReloads() async {
        service.update { $0.failures["confirmMember"] = F.rejected("create_only") }
        let model = model()
        await model.load()
        let loads = service.read { $0.loads }

        let confirmed = await model.confirm(F.member(F.ana, name: "Ana", status: .awaitingConfirmation), shown: shown)

        #expect(!confirmed)
        #expect(model.failure?.message == TeamKeysFailureText.rejected("create_only"))
        #expect(service.read { $0.loads } == loads + 1)
    }

    @Test("An admin holding the key accepts a key change, then wraps the current version to the new key")
    func adminReconfirmsAfterAccepting() async {
        let model = model(role: .admin)
        await model.load()
        let bo = F.member(F.bo, name: "Bo", status: .alert)

        await model.acceptKeyChange(bo, offeredIk: "new-ik", compared: true)

        #expect(service.calls == [
            .accept(account: F.bo, offeredIk: "new-ik", compared: true),
            .confirm(team: F.teamID, account: F.bo, shownAs: bo.shownAs),
        ])
    }

    @Test("A member accepts a key change for this Mac's pin only, recorded as compared or not")
    func memberOnlyAccepts() async {
        let model = model(role: .member)
        await model.load()
        let bo = F.member(F.bo, name: "Bo", status: .alert)

        await model.acceptKeyChange(bo, offeredIk: "new-ik", compared: false)

        #expect(service.calls == [.accept(account: F.bo, offeredIk: "new-ik", compared: false)])
    }

    @Test("A scanned code matches, differs, or does not parse")
    func comparesCodes() async {
        service.update { $0.matchingCodes[F.ana] = F.qr }
        let model = model()
        let ana = F.member(F.ana, status: .awaitingConfirmation)

        #expect(await model.compareCode(F.qr, with: ana) == .matches)
        #expect(await model.compareCode("TPF1:OTHER", with: ana) == .differs)
        service.update { $0.failures["compareFingerprintQr"] = F.failure("keys.encoding") }
        #expect(await model.compareCode("not a code", with: ana) == .unreadable)
        #expect(model.failure == nil)
    }

    @Test("A code of this account or of someone else says whose it is, and is no mismatch")
    func namesSomeoneElsesCode() async {
        service.update { $0.scannedCodes = ["TPF1:MINE": .own, "TPF1:BO": .someone(account: F.bo)] }
        let model = model()
        await model.load()
        let ana = F.member(F.ana, name: "Ana", status: .awaitingConfirmation)

        let own = await model.compareCode("TPF1:MINE", with: ana)
        let bos = await model.compareCode("TPF1:BO", with: ana)

        #expect(own == .own)
        #expect(bos == .someoneElse(account: F.bo))
        #expect(TeamKeysPresentation.codeText(bos, of: ana, in: model.snapshot).contains("Bo"))
        #expect(TeamKeysPresentation.codeText(bos, of: ana, in: model.snapshot).contains("Ana's own screen"))
        #expect(TeamKeysPresentation.codeText(bos, of: ana, in: nil) != TeamKeysPresentation.codeText(own, of: ana, in: nil))
    }

    @Test("A notice about words that didn't match opens the comparison, not a key change there isn't")
    func noticeOpensTheComparison() async {
        let bo = F.member(F.bo, name: "Bo", status: .wordsDiffer)
        service.update { $0.snapshot = F.snapshot(members: [bo]) }
        let model = model()
        await model.load()

        model.noticeAction(.compareKeyChange(account: F.bo))

        #expect(model.sheet == .confirm(bo))
    }

    @Test("A held restart is accepted for the signer's key the person compared")
    func acceptsTheComparedRestart() async {
        let model = model()

        let accepted = await model.acceptRestart(signerIk: "signer-ik")

        #expect(accepted)
        #expect(service.calls == [.acceptRestart(team: F.teamID, signerIk: "signer-ik")])
    }

    @Test("A restart wraps to the members the owner included, and a rotation removes no one")
    func restartAndRotate() async {
        let model = model(role: .owner)

        await model.restart(confirming: [F.ana])
        await model.rotate()

        #expect(service.calls == [
            .restart(team: F.teamID, confirm: [F.ana]),
            .rotate(team: F.teamID, remove: []),
        ])
    }

    @Test("A due rotation goes on without the holders it waits for")
    func rotateWithoutTheOnesItWaitsFor() async {
        let newer = F.member(F.bo, name: "Bo", status: .updateNeeded, isHolder: true)
        service.update { $0.snapshot = F.snapshot(rotationDue: true, members: [newer]) }
        let model = model(role: .owner)
        await model.load()

        #expect(model.rotationWaitsFor == [newer])
        await model.rotate(without: model.rotationWaitsFor.map(\.account))

        #expect(service.calls == [.rotate(team: F.teamID, remove: [F.bo])])
    }

    @Test("Comparing for the newest key settles the words and confirms nobody, for a listed person and one who left", arguments: [
        (true, false), (true, true), (false, false), (false, true),
    ])
    func comparesForTheNewestKey(isListed: Bool, wordsDiffer: Bool) async {
        let bo = F.member(F.bo, name: "Bo", role: .editor, status: wordsDiffer ? .wordsDiffer : .alert)
        let wait = F.wait(for: F.bo, name: "Bo", wordsDiffer: wordsDiffer)
        service.update { $0.snapshot = F.snapshot(members: isListed ? [bo] : [], newestKeyWait: wait) }
        let model = model(role: .owner)
        await model.load()

        model.compareForNewestKey()

        var member = isListed ? bo : F.member(F.bo, name: "Bo", status: bo.status)
        member.absence = isListed ? nil : .team
        #expect(model.sheet == (wordsDiffer ? .confirm(member) : .keyChange(member)))
        #expect(model.mustCompare(F.bo))
        #expect(!model.mustCompare(F.ana))
        #expect(!model.sharesKey(with: member))

        if wordsDiffer {
            await model.confirm(member, shown: shown)
            #expect(service.calls == [.wordsMatch(account: F.bo, ik: "their-ik", shownAs: member.shownAs)])
        } else {
            await model.acceptKeyChange(member, offeredIk: "new-ik", compared: true)
            #expect(service.calls == [.accept(account: F.bo, offeredIk: "new-ik", compared: true)])
        }
    }

    @Test("Nobody is said to have left before this Mac read who is in the team")
    func unreadTeamSaysNobodyLeft() async {
        service.update { $0.snapshot = F.snapshot(members: [], rosterKnown: false, newestKeyWait: F.wait(for: F.bo, name: "Bo")) }
        let model = model()
        await model.load()

        model.compareForNewestKey()

        #expect(model.sheet == .keyChange(F.member(F.bo, name: "Bo", status: .alert)))
    }

    @Test("A notice's action opens the sheet it asks for")
    func noticeActionsOpenSheets() async {
        let model = model()
        await model.load()

        model.noticeAction(.compareKeyChange(account: F.bo))
        #expect(model.sheet == .keyChange(F.member(F.bo, name: "Bo", status: .alert)))

        model.noticeAction(.compareRestart)
        #expect(model.sheet == .heldRestart)
    }

    @Test("Dismissing a notice removes it")
    func dismissesNotices() async throws {
        service.update { $0.notices = [F.notice("n1", .keysChanged(account: F.bo))] }
        let model = model()
        await model.load()
        let notice = try #require(model.notices.first)

        await model.dismiss(notice)

        #expect(service.calls == [.dismiss(notice: "n1")])
        #expect(model.notices.isEmpty)
    }

    @Test("A key change signal from the engine reloads the page")
    func keyChangesReload() async throws {
        let model = model()
        await model.load()
        service.update { $0.snapshot = F.snapshot(version: 4) }

        changes.send()

        try await waitUntil { model.snapshot?.version == 4 }
    }
}
