//
//  VaultPageModelTests.swift
//  TableProTests
//

import Combine
import Foundation
@testable import TablePro
import os
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct VaultPageModelTests {
    @MainActor
    private final class Fixture {
        let service: FakeTeamVaultsService
        let keys = FakeTeamKeysService()
        let changes = PassthroughSubject<Void, Never>()
        let vaults: TeamVaults
        var unsent: Int? = 0
        private(set) var stepUps = 0
        private(set) var model: VaultPageModel!

        init(_ vaults: [VaultInfo] = [TeamVaultFixtures.first(), TeamVaultFixtures.production()], vault: String = TeamVaultFixtures.vault) {
            service = FakeTeamVaultsService(vaults)
            self.vaults = TeamVaults(service: service)
            model = VaultPageModel(
                vaultID: vault,
                team: TeamVaultFixtures.team,
                vaults: self.vaults,
                changes: changes.eraseToAnyPublisher(),
                stepUp: StepUpRetry { [weak self] _ in self?.stepUps += 1 },
                countUnsent: { [weak self] _ in self?.unsent },
                makeKeys: { [keys] team in
                    TeamKeysModel(team: team, service: keys, changes: Empty().eraseToAnyPublisher())
                }
            )
        }

        func member(_ account: String) throws -> VaultMemberInfo {
            try #require(model.vault?.people.first { $0.person.account == account })
        }
    }

    @Test("An admin of the vault changes and removes others, never the Owner or themselves")
    func whoCanBeChanged() async throws {
        let fixture = Fixture()
        await fixture.model.load()

        #expect(fixture.model.canChangeRole(of: try fixture.member(TeamKeysFixtures.ana)))
        #expect(fixture.model.canRemove(try fixture.member(TeamKeysFixtures.ana)))
        #expect(!fixture.model.canChangeRole(of: try fixture.member("mina")))
        #expect(!fixture.model.canRemove(try fixture.member("mina")))
        #expect(!fixture.model.canRemove(try fixture.member(TeamKeysFixtures.you)))
        #expect(fixture.model.canLeave)
        #expect(fixture.model.candidates.map(\.person.account) == [TeamKeysFixtures.bo])
    }

    @Test("In the team's first vault roles are the team's, and someone can still be removed")
    func firstVault() async throws {
        let fixture = Fixture(vault: TeamVaultFixtures.team.id)
        await fixture.model.load()

        #expect(!fixture.model.canChangeRole(of: try fixture.member(TeamKeysFixtures.ana)))
        #expect(fixture.model.canRemove(try fixture.member(TeamKeysFixtures.ana)))
    }

    @Test("A team admin who isn't in the vault gets its people to read, no keys and no change")
    func outsider() async throws {
        let fixture = Fixture([TeamVaultFixtures.first(), TeamVaultFixtures.production(role: nil)])
        fixture.service.update { $0.key = .reading }
        await fixture.model.load()

        #expect(fixture.model.vault?.people.count == 2)
        #expect(fixture.model.keys == nil)
        #expect(fixture.model.keyState == nil)
        #expect(fixture.model.note == nil)
        #expect(!fixture.model.manages)
        #expect(!fixture.model.canLeave)
        #expect(!fixture.model.canRemove(try fixture.member(TeamKeysFixtures.ana)))
    }

    @Test("Once the plan ended nothing is offered that the server refuses, and people can still go")
    func endedPlan() async throws {
        let fixture = Fixture([TeamVaultFixtures.first(), TeamVaultFixtures.production(role: .admin, canDelete: true)])
        fixture.vaults.follow([TeamVaultFixtures.scope(isPaused: true)])
        await fixture.model.load()
        fixture.model.name = "Staging"

        #expect(fixture.model.isPaused)
        #expect(!fixture.model.takesChanges)
        #expect(!fixture.model.canChangeRole(of: try fixture.member(TeamKeysFixtures.ana)))
        #expect(!fixture.model.canRename)
        #expect(fixture.model.canRemove(try fixture.member(TeamKeysFixtures.ana)))
        #expect(fixture.model.canLeave)

        fixture.vaults.follow([TeamVaultFixtures.scope(isPaused: false)])
        try await waitUntil { fixture.model.takesChanges }
    }

    @Test("Once the plan ended the page still says a key is missing, and offers to create none")
    func endedPlanMakesNoKey() async throws {
        let fixture = Fixture([TeamVaultFixtures.first(), TeamVaultFixtures.production(role: .admin)])
        fixture.service.update { $0.key = .noKey(by: TeamVaultFixtures.you) }
        await fixture.model.load()
        #expect(fixture.model.note?.action == .start)

        fixture.vaults.follow([TeamVaultFixtures.scope(isPaused: true)])
        try await waitUntil { fixture.model.isPaused }
        #expect(fixture.model.note != nil)
        #expect(fixture.model.note?.action == nil)
    }

    private static let cy = TeamVaultFixtures.person("cy", "Cy")

    private func firstVaultFixture(cy role: TeamRoleTag?) -> Fixture {
        let fixture = Fixture(vault: TeamVaultFixtures.team.id)
        fixture.service.update { state in
            state.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list(
                [TeamVaultFixtures.first(), TeamVaultFixtures.production()],
                team: role.map { [TeamVaultFixtures.teamPerson(TeamVaultFixtures.mina, .owner), TeamVaultFixtures.teamPerson(Self.cy, $0)] }
            )
        }
        return fixture
    }

    @Test("Someone back in the first vault gets their role in the team, in one call", arguments: [TeamRoleTag.member, .editor, .admin])
    func addsToTheFirstVault(role: TeamRoleTag) async {
        let fixture = firstVaultFixture(cy: role)
        await fixture.model.load()
        let draft = VaultDraft(usesTeamRoles: true)
        #expect(fixture.model.knowsPeople)
        #expect(draft.choices(from: fixture.model.candidates).map(\.person.account) == ["cy"])
        draft.add(draft.choices(from: fixture.model.candidates))

        #expect(await fixture.model.add(draft))
        #expect(fixture.service.calls == [.put(vault: TeamVaultFixtures.team.id, account: "cy", role: role)])
    }

    @Test("A role that changed on the web since is read again, so the next try goes through")
    func teamRoleChanged() async {
        let fixture = firstVaultFixture(cy: .member)
        await fixture.model.load()
        let draft = VaultDraft(usesTeamRoles: true)
        draft.add(draft.choices(from: fixture.model.candidates))
        fixture.service.update { state in
            state.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list(
                [TeamVaultFixtures.first()], team: [TeamVaultFixtures.teamPerson(Self.cy, .editor)]
            )
            state.failures["put cy"] = TeamKeysFixtures.failure("sync.first_vault")
        }

        #expect(await fixture.model.add(draft) == false)
        #expect(draft.entries.first?.refusal == "The role of Cy in the team changed just now. Try again.")
        #expect(draft.entries.first?.role == .editor)
    }

    @Test("Someone whose role in the team this version doesn't know isn't offered to the first vault, and is to any other")
    func unknownTeamRole() {
        let people = [TeamVaultFixtures.teamPerson(Self.cy, nil)]
        #expect(VaultDraft(usesTeamRoles: true).choices(from: people).isEmpty)
        #expect(VaultDraft().choices(from: people) == people)
    }

    @Test("While the member list isn't read, nobody without a known role is offered to the first vault")
    func unreadMemberList() async {
        let fixture = firstVaultFixture(cy: nil)
        fixture.service.update { state in
            let production = TeamVaultFixtures.production(people: [
                TeamVaultFixtures.member(TeamVaultFixtures.mina, .owner), TeamVaultFixtures.member(Self.cy, .admin)
            ])
            state.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list([TeamVaultFixtures.first(), production])
        }
        await fixture.model.load()

        #expect(!fixture.model.knowsPeople)
        #expect(fixture.model.candidates.map(\.person.account) == ["cy"])
        #expect(VaultDraft(usesTeamRoles: true).choices(from: fixture.model.candidates).isEmpty)
        #expect(VaultDraft().choices(from: fixture.model.candidates).map(\.person.account) == ["cy"])
    }

    @Test("A key read that fails alone says so, once, and goes when it works again")
    func failedKeyRead() async {
        let fixture = Fixture()
        fixture.keys.state.withLockUnchecked { $0.failures["teamKeys"] = TeamKeysFixtures.failure("sync.network") }
        await fixture.model.load()
        #expect(fixture.model.vault != nil)
        #expect(fixture.model.loadFailure == nil)
        #expect(fixture.model.keysFailure?.contains("couldn't reach the server") == true)

        fixture.service.update { $0.failures["teamVaults"] = TeamKeysFixtures.failure("sync.network") }
        await fixture.model.load()
        #expect(fixture.model.loadFailure != nil)
        #expect(fixture.model.keysFailure == nil)

        fixture.service.update { $0.failures = [:] }
        fixture.keys.state.withLockUnchecked { $0.failures = [:] }
        await fixture.model.load()
        #expect(fixture.model.loadFailure == nil)
        #expect(fixture.model.keysFailure == nil)
    }

    @Test("Adding, asking to leave, leaving and deleting each show as work until the server answers")
    func showsWork() async throws {
        let fixture = Fixture([TeamVaultFixtures.first(), TeamVaultFixtures.production(canDelete: true)])
        let model = try #require(fixture.model)
        await model.load()
        let draft = VaultDraft()
        draft.add([TeamVaultFixtures.teamPerson(TeamVaultFixtures.bo, .member)])

        try await holding("putVaultPerson", of: fixture, shows: .adding) { _ = await model.add(draft) }
        try await holding("onlyThisAccountHasVaultKey", of: fixture, shows: .leaving) { await model.askToLeave() }
        fixture.service.update { $0.failures["removeVaultPerson"] = TeamKeysFixtures.failure("sync.network") }
        try await holding("removeVaultPerson", of: fixture, shows: .leaving) {
            await model.leave(VaultPageModel.Leaving(unsent: 0, isOnlyHolder: false))
        }
        try await holding("deleteVault", of: fixture, shows: .deleting) { await model.delete() }
        #expect(model.isGone)
    }

    private func holding(
        _ call: String,
        of fixture: Fixture,
        shows work: VaultPageModel.Work,
        while act: @escaping @MainActor () async -> Void
    ) async throws {
        let gate = AsyncGate()
        fixture.service.update { $0.callGates[call] = gate }
        #expect(fixture.model.work == nil)
        let running = Task { await act() }
        try await waitUntil { fixture.model.work == work }
        await gate.open()
        await running.value
        #expect(fixture.model.work == nil)
    }

    @Test("A new role goes to the server and shows as the list gives it back; a refusal says why")
    func changesARole() async throws {
        let fixture = Fixture()
        await fixture.model.load()
        await fixture.model.setRole(.admin, of: try fixture.member(TeamKeysFixtures.ana))

        #expect(fixture.service.calls == [.put(vault: TeamVaultFixtures.vault, account: TeamKeysFixtures.ana, role: .admin)])
        #expect(try fixture.member(TeamKeysFixtures.ana).role == .admin)

        fixture.service.update { $0.failures["putVaultPerson"] = TeamKeysFixtures.failure("sync.vault_role_required") }
        await fixture.model.setRole(.member, of: try fixture.member(TeamKeysFixtures.ana))
        #expect(fixture.model.failure?.message == "Your role in this vault doesn't allow this.")
        #expect(fixture.model.work == nil)
    }

    @Test("Leaving asks first who else has the key and says how much was never sent, then closes the page")
    func leaves() async throws {
        let fixture = Fixture()
        fixture.unsent = 3
        fixture.service.update { $0.isOnlyHolder = true }
        await fixture.model.load()
        await fixture.model.askToLeave()

        #expect(fixture.model.pendingLeave == VaultPageModel.Leaving(unsent: 3, isOnlyHolder: true))
        #expect(fixture.service.calls.isEmpty)

        await fixture.model.leave(try #require(fixture.model.pendingLeave))
        #expect(fixture.service.calls == [.remove(vault: TeamVaultFixtures.vault, account: TeamKeysFixtures.you, knowing: true)])
        #expect(fixture.model.isGone)
    }

    @Test("Removing someone asks first what may be lost, sends nothing meanwhile, and asks nothing when that isn't known")
    func asksBeforeRemoving() async throws {
        let fixture = Fixture()
        await fixture.model.load()
        let ana = try fixture.member(TeamKeysFixtures.ana)
        await fixture.model.askToRemove(ana)
        #expect(fixture.model.pendingRemoval == VaultPageModel.Removal(member: ana, risk: nil))

        let risk = VaultRemovalRisk(confirmers: [TeamVaultFixtures.mina])
        fixture.service.update { $0.removalRisk = risk }
        await fixture.model.askToRemove(ana)
        #expect(fixture.model.pendingRemoval == VaultPageModel.Removal(member: ana, risk: risk))
        #expect(fixture.service.calls.isEmpty)

        fixture.model.pendingRemoval = nil
        fixture.service.update { $0.failures["removalRisk"] = TeamKeysFixtures.failure("sync.network") }
        await fixture.model.askToRemove(ana)
        #expect(fixture.model.pendingRemoval == nil)
        #expect(fixture.model.failure != nil)
        #expect(fixture.service.calls.isEmpty)
    }

    @Test("A risk that came up after the question asks again, and only a read warning goes through")
    func asksAgainWhenTheKeyIsAtRisk() async throws {
        let fixture = Fixture()
        await fixture.model.load()
        let ana = try fixture.member(TeamKeysFixtures.ana)
        await fixture.model.askToRemove(ana)
        let plain = try #require(fixture.model.pendingRemoval)
        fixture.model.pendingRemoval = nil

        let risk = VaultRemovalRisk(confirmers: [])
        fixture.service.update { $0.removalRisk = risk }
        await fixture.model.remove(plain)
        #expect(fixture.model.failure == nil)
        #expect(fixture.model.pendingRemoval == VaultPageModel.Removal(member: ana, risk: risk))
        #expect(throws: Never.self) { try fixture.member(TeamKeysFixtures.ana) }

        await fixture.model.remove(try #require(fixture.model.pendingRemoval))
        #expect(fixture.model.vault?.people.contains { $0.person.account == TeamKeysFixtures.ana } == false)

        fixture.service.update { $0.isOnlyHolder = true }
        await fixture.model.leave(VaultPageModel.Leaving(unsent: 0, isOnlyHolder: false))
        #expect(!fixture.model.isGone)
        #expect(fixture.model.pendingLeave?.isOnlyHolder == true)
        await fixture.model.leave(try #require(fixture.model.pendingLeave))
        #expect(fixture.model.isGone)
    }

    @Test("Without a seat a role gives nothing: no permission to change for them, and no change to make for yourself")
    func withoutASeat() async throws {
        let people = [
            TeamVaultFixtures.member(TeamVaultFixtures.mina, .owner), TeamVaultFixtures.member(TeamVaultFixtures.you, .admin),
            TeamVaultFixtures.member(TeamVaultFixtures.ana, .editor, hasSeat: false)
        ]
        let fixture = Fixture([TeamVaultFixtures.first(), TeamVaultFixtures.production(people: people)])
        await fixture.model.load()
        #expect(!fixture.model.canChangeRole(of: try fixture.member(TeamKeysFixtures.ana)))
        #expect(fixture.model.canRemove(try fixture.member(TeamKeysFixtures.ana)))
        #expect(fixture.model.takesChanges)

        let closed = Fixture([TeamVaultFixtures.production(people: [TeamVaultFixtures.member(TeamVaultFixtures.you, .admin, hasSeat: false)])])
        closed.service.update { $0.key = .reading }
        await closed.model.load()
        #expect(!closed.model.hasSeat)
        #expect(!closed.model.takesChanges)
        #expect(closed.model.note == nil)
        #expect(closed.model.canLeave)
        #expect(!closed.vaults.canMake(in: TeamVaultFixtures.team.id))
    }

    @Test("When nobody can say who else has the key, nothing is asked and nothing is left")
    func leavingNeedsTheAnswer() async {
        let fixture = Fixture()
        fixture.service.update { $0.failures["onlyThisAccountHasVaultKey"] = TeamKeysFixtures.failure("sync.network") }
        await fixture.model.load()
        await fixture.model.askToLeave()

        #expect(fixture.model.pendingLeave == nil)
        #expect(fixture.model.failure != nil)
    }

    @Test("A refused delete keeps the page")
    func refusedDelete() async {
        let fixture = Fixture([TeamVaultFixtures.first(), TeamVaultFixtures.production(role: .owner, canDelete: true)])
        fixture.service.update { $0.failures["deleteVault"] = TeamKeysFixtures.failure("sync.network") }
        await fixture.model.load()
        await fixture.model.delete()

        #expect(!fixture.model.isGone)
        #expect(fixture.model.failure?.title == "Couldn't Delete “Production”")

        fixture.service.update { $0.failures = [:] }
        await fixture.model.delete()
        #expect(fixture.model.isGone)
    }

    @Test("The page goes when someone else deletes the vault or takes this person out, and stays when a read fails")
    func goesWithTheVault() async {
        let fixture = Fixture()
        await fixture.model.load()
        fixture.service.update { $0.failures["teamVaults"] = TeamKeysFixtures.failure("sync.network") }
        await fixture.model.load()
        #expect(!fixture.model.isGone)
        #expect(fixture.model.vault != nil)
        #expect(fixture.model.loadFailure != nil)

        fixture.service.update { state in
            state.failures = [:]
            state.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list([TeamVaultFixtures.first()])
        }
        await fixture.model.load()
        #expect(fixture.model.isGone)
    }

    @Test("A rename keeps what is being typed through a pass, and shows the name the server kept")
    func renames() async {
        let fixture = Fixture()
        await fixture.model.load()
        #expect(fixture.model.name == "Production")
        #expect(!fixture.model.canRename)

        fixture.model.name = "  Prod EU "
        await fixture.model.load()
        #expect(fixture.model.name == "  Prod EU ")
        #expect(fixture.model.canRename)

        await fixture.model.rename()
        #expect(fixture.service.calls == [.rename(vault: TeamVaultFixtures.vault, name: "Prod EU")])
        #expect(fixture.model.name == "Prod EU")

        fixture.model.name = String(repeating: "a", count: 101)
        #expect(!fixture.model.canRename)
    }

    @Test("A change the server refuses as it stands blames the name only when a name was sent")
    func refusedAsItStands() async throws {
        let fixture = Fixture()
        await fixture.model.load()
        fixture.service.update { state in
            for call in ["renameVault", "putVaultPerson", "makeVault"] {
                state.failures[call] = TeamKeysFixtures.failure("sync.validation_failed")
            }
        }
        let general = "The server refused this change as it stands."

        await fixture.model.setRole(.member, of: try fixture.member(TeamKeysFixtures.ana))
        #expect(fixture.model.failure?.message == general)

        let draft = VaultDraft()
        draft.add([TeamVaultFixtures.teamPerson(TeamVaultFixtures.bo, .member)])
        #expect(await fixture.model.add(draft) == false)
        #expect(draft.entries.first?.refusal == general)

        fixture.model.name = "Prod EU"
        await fixture.model.rename()
        #expect(fixture.model.failure?.message == "A name has 1 to 100 characters.")

        let new = NewVaultModel(teams: [TeamVaultFixtures.team], teamID: TeamVaultFixtures.team.id, vaults: fixture.vaults)
        new.name = "Staging"
        #expect(await new.create() == false)
        #expect(new.failure == "A name has 1 to 100 characters.")
    }

    @Test("Creating the key asks the core once, and the page then says what it waits for")
    func startsTheKey() async {
        let fixture = Fixture()
        fixture.service.update { $0.key = .noKey(by: TeamVaultFixtures.you) }
        await fixture.model.load()
        #expect(fixture.model.note?.action == .start)

        await fixture.model.startKey()
        #expect(fixture.service.calls == [.requestKey(vault: TeamVaultFixtures.vault, owner: TeamVaultFixtures.mina)])
        #expect(fixture.model.note?.text.contains("next time it syncs") == true)
    }

    @Test("Once the Owner's words are compared the page stops asking for it, with no news from the core and no server")
    func comparedOwner() async throws {
        let fixture = Fixture()
        fixture.service.update { $0.key = .starting(wait: .compareOwner(owner: TeamVaultFixtures.mina)) }
        await fixture.model.load()
        #expect(fixture.model.note?.action == .compare(TeamVaultFixtures.mina))

        fixture.service.update { state in
            state.key = .starting(wait: .pass)
            state.failures["teamVaults"] = TeamKeysFixtures.failure("sync.network")
        }
        let keys = try #require(fixture.model.keys)
        let mina = TeamKeysFixtures.member("mina", name: "Mina", role: .owner, status: .awaitingConfirmation)
        let shown = FingerprintInfo(ik: "their-ik", words: TeamKeysFixtures.otherWords, qr: TeamKeysFixtures.qr)
        #expect(await keys.confirm(mina, shown: shown))
        #expect(fixture.model.note?.text.contains("next time it syncs") == true)
        #expect(fixture.model.note?.action == nil)
        #expect(fixture.model.loadFailure == nil)
    }

    @Test("Words compared from the key's note start the key under the Owner's name shown, and from anywhere else they don't", arguments: [
        VaultKeyWaitInfo.compareOwner(owner: TeamVaultFixtures.mina),
        .ownerKeysChanged(owner: TeamVaultFixtures.mina),
        .ownerWordsDiffer(owner: TeamVaultFixtures.mina)
    ])
    func startsTheKeyAfterTheNotesComparison(wait: VaultKeyWaitInfo) async {
        let fixture = Fixture()
        fixture.service.update { $0.key = .starting(wait: wait) }
        await fixture.model.load()

        await fixture.model.wordsMatched("mina")
        await fixture.model.askToCompare(TeamVaultFixtures.mina, keysChanged: false)
        fixture.model.endComparison()
        await fixture.model.wordsMatched("mina")
        await fixture.model.askToCompare(TeamVaultFixtures.ana, keysChanged: false)
        await fixture.model.wordsMatched(TeamKeysFixtures.ana)
        #expect(fixture.service.calls.isEmpty)

        await fixture.model.askToCompare(TeamVaultFixtures.mina, keysChanged: false)
        await fixture.model.wordsMatched("mina")
        #expect(fixture.service.calls == [.requestKey(vault: TeamVaultFixtures.vault, owner: TeamVaultFixtures.mina)])
    }

    @Test("An Owner on neither list is compared and gets no key, as the sheet says")
    func absentOwnerGetsNoKey() async {
        let fixture = Fixture()
        fixture.service.update { state in
            let people = [TeamVaultFixtures.member(TeamVaultFixtures.you, .admin)]
            state.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list(
                [TeamVaultFixtures.production(people: people)],
                team: [TeamVaultFixtures.teamPerson(TeamVaultFixtures.you, .admin)]
            )
            state.key = .starting(wait: .compareOwner(owner: TeamVaultFixtures.mina))
        }
        await fixture.model.load()

        await fixture.model.askToCompare(TeamVaultFixtures.mina, keysChanged: false)
        guard case .confirm(let member)? = fixture.model.keys?.sheet else {
            Issue.record("no sheet compares the words")
            return
        }
        #expect(member.absence == .team)
        await fixture.model.wordsMatched("mina")
        #expect(fixture.service.calls.isEmpty)
    }

    @Test("The key is asked for under the name the sheet compared, which can be newer than the note's")
    func asksUnderTheComparedName() async {
        let fixture = Fixture()
        fixture.service.update { $0.key = .starting(wait: .compareOwner(owner: TeamVaultFixtures.mina)) }
        let renamed = TeamKeysFixtures.member("mina", name: "Mina Pham", role: .owner, status: .awaitingConfirmation)
        fixture.keys.update { $0.snapshot = TeamKeysFixtures.snapshot(members: [renamed]) }
        await fixture.model.load()

        await fixture.model.askToCompare(TeamVaultFixtures.mina, keysChanged: false)
        await fixture.model.wordsMatched("mina")
        let compared = VaultPersonInfo(account: renamed.account, name: renamed.name, email: renamed.email, isSelf: false)
        #expect(compared.name == "Mina Pham")
        #expect(fixture.service.calls == [.requestKey(vault: TeamVaultFixtures.vault, owner: compared)])
    }

    @Test("Whoever has the key is told while the Owner hasn't, and can compare their words where that helps", arguments: [
        (MemberKeyStatusTag.noKeys, false), (.updateNeeded, false), (.awaitingConfirmation, true), (.alert, true),
    ])
    func ownerWithoutTheKey(status: MemberKeyStatusTag, compares: Bool) async {
        let fixture = Fixture()
        let mina = TeamKeysFixtures.member("mina", name: "Mina", role: .owner, status: status)
        fixture.service.update { $0.key = .held(newcomersWait: nil) }
        fixture.keys.update { $0.snapshot = TeamKeysFixtures.snapshot(members: [mina]) }
        await fixture.model.load()
        #expect(fixture.model.note?.text.hasPrefix("Mina owns the team and can't open this vault yet.") == true)
        #expect(fixture.model.note?.action == (compares ? .compare(TeamVaultFixtures.mina, keysChanged: status == .alert) : nil))

        fixture.keys.update { $0.snapshot = TeamKeysFixtures.snapshot(holder: false, members: [mina]) }
        await fixture.model.load()
        #expect(fixture.model.note == nil)

        fixture.keys.update {
            $0.snapshot = TeamKeysFixtures.snapshot(members: [TeamKeysFixtures.member("mina", name: "Mina", role: .owner, status: .holder)])
        }
        await fixture.model.load()
        #expect(fixture.model.note == nil)
    }

    @Test("A vault whose list names no Owner says so to whoever has the key")
    func unlistedOwner() async {
        let fixture = Fixture([TeamVaultFixtures.first(), TeamVaultFixtures.production(people: [
            TeamVaultFixtures.member(TeamVaultFixtures.you, .admin),
        ])])
        fixture.service.update { $0.key = .held(newcomersWait: nil) }
        fixture.keys.update { $0.snapshot = TeamKeysFixtures.snapshot() }
        await fixture.model.load()
        #expect(fixture.model.note == VaultText.unlistedOwnerNote)
    }

    @Test("Words that match once the plan ended start no key")
    func endedPlanStartsNoKey() async throws {
        let fixture = Fixture()
        fixture.service.update { $0.key = .starting(wait: .compareOwner(owner: TeamVaultFixtures.mina)) }
        await fixture.model.load()
        await fixture.model.askToCompare(TeamVaultFixtures.mina, keysChanged: false)
        fixture.vaults.follow([TeamVaultFixtures.scope(isPaused: true)])
        try await waitUntil { fixture.model.isPaused }

        await fixture.model.wordsMatched("mina")
        #expect(fixture.service.calls.isEmpty)
    }

    @Test("Only an Owner the key waits for has keys on the way")
    func ownersKeys() async {
        let fixture = Fixture()
        fixture.service.update { $0.key = .starting(wait: .ownerKeys(owner: TeamVaultFixtures.mina)) }
        await fixture.model.load()
        #expect(fixture.model.waitsForKeys(of: "mina"))
        #expect(!fixture.model.waitsForKeys(of: TeamKeysFixtures.ana))

        fixture.service.update { $0.key = .starting(wait: .compareOwner(owner: TeamVaultFixtures.mina)) }
        await fixture.model.load()
        #expect(!fixture.model.waitsForKeys(of: "mina"))
    }

    @Test("The key is asked for with the Owner from the note, whoever the list names once the words match")
    func asksWithTheOwnerOfTheNote() async {
        let fixture = Fixture()
        fixture.service.update { $0.key = .starting(wait: .compareOwner(owner: TeamVaultFixtures.mina)) }
        await fixture.model.load()
        await fixture.model.askToCompare(TeamVaultFixtures.mina, keysChanged: false)

        let people = [TeamVaultFixtures.member(TeamVaultFixtures.bo, .owner), TeamVaultFixtures.member(TeamVaultFixtures.you, .admin)]
        fixture.service.update { state in
            state.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list(
                [TeamVaultFixtures.first(), TeamVaultFixtures.production(people: people)]
            )
            state.key = .starting(wait: .compareOwner(owner: TeamVaultFixtures.bo))
        }
        await fixture.model.load()
        #expect(fixture.model.owner == TeamVaultFixtures.bo)

        await fixture.model.wordsMatched("mina")
        #expect(fixture.service.calls == [.requestKey(vault: TeamVaultFixtures.vault, owner: TeamVaultFixtures.mina)])
    }

    @Test("New keys the vault's key hangs on are compared, never only accepted, and that holds for this person alone")
    func mustCompare() async {
        let fixture = Fixture()
        fixture.service.update { $0.key = .keysChanged(person: TeamVaultFixtures.ana) }
        await fixture.model.load()
        #expect(fixture.model.note?.action == .compare(TeamVaultFixtures.ana, keysChanged: true))
        #expect(fixture.model.mustCompare(TeamKeysFixtures.ana))
        #expect(!fixture.model.mustCompare(TeamKeysFixtures.bo))

        fixture.service.update { $0.key = .held(newcomersWait: nil) }
        await fixture.model.load()
        #expect(!fixture.model.mustCompare(TeamKeysFixtures.ana))
    }

    // A first vault has no key state of its own.
    @Test("A vault whose newest key waits for someone's words names them, offers to compare and confirms nobody", arguments: [
        (true, false), (true, true), (false, false), (false, true),
    ])
    func newestKeyWaits(isFirst: Bool, wordsDiffer: Bool) async throws {
        let fixture = Fixture(vault: isFirst ? TeamVaultFixtures.team.id : TeamVaultFixtures.vault)
        fixture.service.update { $0.key = isFirst ? nil : .held(newcomersWait: nil) }
        let wait = TeamKeysFixtures.wait(for: TeamKeysFixtures.ana, name: "Ana", wordsDiffer: wordsDiffer)
        let bo = TeamKeysFixtures.member(TeamKeysFixtures.bo, name: "Bo", status: .awaitingConfirmation)
        let device = TeamKeysFixtures.stoppedDevice()
        fixture.keys.update {
            $0.snapshot = TeamKeysFixtures.snapshot(rotationDue: true, members: [bo], stoppedDevices: [device], newestKeyWait: wait)
        }
        await fixture.model.load()

        let note = try #require(fixture.model.note)
        #expect(note.text.hasPrefix("Ana's "))
        #expect(note.action == .compare(TeamVaultFixtures.ana, keysChanged: !wordsDiffer))
        #expect(fixture.model.mustCompare(TeamKeysFixtures.ana))
        let keys = try #require(fixture.model.keys)
        #expect(keys.action(for: bo) == nil)
        #expect(!keys.canReconfirm(device))
        #expect(keys.rotationWaitsFor.isEmpty)
    }

    @Test("Someone who left is still compared for the newest key of a vault, and is said to be gone")
    func newestKeyWaitsForSomeoneWhoLeft() async throws {
        let dan = TeamVaultFixtures.person("dan", "Dan")
        let fixture = Fixture()
        fixture.service.update { state in
            state.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list([TeamVaultFixtures.production()], team: [])
            state.key = .held(newcomersWait: .settleAlert(person: TeamVaultFixtures.ana))
        }
        fixture.keys.update {
            $0.snapshot = TeamKeysFixtures.snapshot(newestKeyWait: TeamNewestKeyWait(person: dan, wordsDiffer: false))
        }
        await fixture.model.load()

        #expect(fixture.model.note?.fullText.contains(TeamKeysPresentation.absenceText("Dan", from: .team)) == true)
        await fixture.model.askToCompare(dan, keysChanged: true)
        guard case .keyChange(let member) = fixture.model.keys?.sheet else {
            Issue.record("no sheet compares the new keys")
            return
        }
        #expect(member.absence == .team)
    }

    // Bo is still in the team, and Dan left it.
    @Test("Someone taken out since is still compared, and gets no key", arguments: [
        (TeamVaultFixtures.bo, TeamAbsence.vault), (TeamVaultFixtures.person("dan", "Dan"), .team),
    ])
    func comparesSomeoneTakenOut(person: VaultPersonInfo, absence: TeamAbsence) async throws {
        let fixture = Fixture()
        fixture.service.update { state in
            state.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list(
                [TeamVaultFixtures.production()],
                team: [TeamVaultFixtures.teamPerson(TeamVaultFixtures.bo, .member)]
            )
            state.key = .keysChanged(person: person)
        }
        fixture.keys.update { $0.snapshot = TeamKeysFixtures.snapshot(members: []) }
        await fixture.model.load()

        let note = try #require(fixture.model.note)
        #expect(note.fullText.contains(TeamKeysPresentation.absenceText(VaultText.name(person), from: absence)))
        #expect(note.action == .compare(person, keysChanged: true))

        let keys = try #require(fixture.model.keys)
        #expect(keys.canWrapCurrentVersion)
        await fixture.model.askToCompare(person, keysChanged: true)
        guard case .keyChange(let member) = keys.sheet else {
            Issue.record("no sheet compares the new keys")
            return
        }
        #expect(member.account == person.account)
        #expect(member.displayName == VaultText.name(person))
        #expect(member.absence == absence)
        #expect(!keys.sharesKey(with: member))

        #expect(await keys.acceptKeyChange(member, offeredIk: "new-ik", compared: true))
        #expect(await keys.confirm(member, shown: FingerprintInfo(ik: "ik", words: TeamKeysFixtures.words, qr: TeamKeysFixtures.qr)))
        #expect(fixture.keys.calls == [
            .accept(account: person.account, offeredIk: "new-ik", compared: true),
            .wordsMatch(account: person.account, ik: "ik", shownAs: member.shownAs),
        ])
    }

    @Test("The core says whether someone taken out has other keys to compare, and nobody is told to take them out", arguments: [true, false])
    func comparesWhatTheCoreOffers(offers: Bool) async throws {
        let fixture = Fixture()
        fixture.service.update { $0.key = .held(newcomersWait: .settleAlert(person: TeamVaultFixtures.bo)) }
        if offers {
            let words = FingerprintInfo(ik: "ik", words: TeamKeysFixtures.words, qr: TeamKeysFixtures.qr)
            fixture.keys.update {
                $0.keyChanges[TeamKeysFixtures.bo] = KeyChangeInfo(
                    account: TeamKeysFixtures.bo,
                    pinned: words,
                    offered: words,
                    offeredIk: "new-ik"
                )
            }
        }
        await fixture.model.load()
        #expect(fixture.model.note?.fullText.contains("never match") == false)

        await fixture.model.askToCompare(TeamVaultFixtures.bo, keysChanged: false)
        switch fixture.model.keys?.sheet {
        case .keyChange(let member):
            #expect(offers && member.status == .alert)
        case .confirm(let member):
            #expect(!offers && member.status == .wordsDiffer)
        default:
            Issue.record("no sheet compares the words")
        }
    }

    @Test("Whoever is still in the vault, and the Owner, is never said to be gone")
    func absence() async {
        let fixture = Fixture([TeamVaultFixtures.first(), TeamVaultFixtures.production(people: [
            TeamVaultFixtures.member(TeamVaultFixtures.you, .admin), TeamVaultFixtures.member(TeamVaultFixtures.ana, .editor),
        ])])
        #expect(fixture.model.absence(of: TeamVaultFixtures.bo) == nil)
        fixture.service.update { $0.key = .keysChanged(person: TeamVaultFixtures.ana) }
        await fixture.model.load()
        #expect(fixture.model.absence(of: TeamVaultFixtures.ana) == nil)
        #expect(fixture.model.absence(of: TeamVaultFixtures.you) == nil)
        #expect(fixture.model.absence(of: TeamVaultFixtures.mina) == nil)
        #expect(fixture.model.absence(of: TeamVaultFixtures.bo) == .vault)
        #expect(fixture.model.note?.fullText.contains("no longer") == false)

        await fixture.model.askToCompare(TeamVaultFixtures.ana, keysChanged: true)
        #expect(fixture.model.keys?.sheet.map { $0.id } == "key-change-\(TeamKeysFixtures.ana)")
    }

    @Test("Changes that wait on a key change come before what only holds up a newcomer")
    func waitingChangesComeFirst() async {
        let fixture = Fixture()
        fixture.service.update { $0.key = .held(newcomersWait: .confirm(person: TeamVaultFixtures.mina, by: [TeamVaultFixtures.you])) }
        await fixture.model.load()
        #expect(fixture.model.note?.action == .compare(TeamVaultFixtures.mina))

        fixture.keys.update { $0.snapshot = TeamKeysFixtures.snapshot(rotationDue: true) }
        await fixture.model.load()
        #expect(fixture.model.note?.text.contains("are waiting") == true)
    }
}

@MainActor
struct NewVaultModelTests {
    private func model(_ service: FakeTeamVaultsService) async throws -> NewVaultModel {
        let vaults = TeamVaults(service: service)
        _ = try await vaults.load(TeamVaultFixtures.team.id)
        return NewVaultModel(teams: [TeamVaultFixtures.team], teamID: TeamVaultFixtures.team.id, vaults: vaults)
    }

    @Test("The people to pick are the ones with a seat, without the Owner, who is in every vault, and yourself")
    func choices() async throws {
        let first = TeamVaultFixtures.first()
        var people = first.people
        people.append(TeamVaultFixtures.member(TeamVaultFixtures.person("cy", "Cy"), .member, hasSeat: false))
        let service = FakeTeamVaultsService([VaultInfo(
            id: first.id, name: first.name, isFirst: true, role: .admin, people: people, madeBy: nil, hasKey: true, canDelete: false
        )])
        let model = try await model(service)

        #expect(model.draft.choices(from: model.candidates).map(\.person.name) == ["Ana", "Bo"])
        model.draft.add([TeamVaultFixtures.teamPerson(TeamVaultFixtures.ana, .editor)])
        #expect(model.draft.entries.map(\.role) == [.member])
        #expect(model.draft.choices(from: model.candidates).map(\.person.name) == ["Bo"])
    }

    @Test("No vault is made while the list names no Owner, and Create turns on once it does", arguments: [
        nil, TeamVaultFixtures.teamPerson(TeamVaultFixtures.person("mina", nil), .owner),
    ])
    func unknownOwner(listed: TeamPerson?) async throws {
        let you = TeamVaultFixtures.teamPerson(TeamVaultFixtures.you, .admin)
        let service = FakeTeamVaultsService([])
        service.update { $0.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list([], team: [you] + [listed].compactMap { $0 }) }
        let model = try await model(service)
        model.name = "Staging"
        #expect(model.knowsPeople)
        #expect(model.missesOwner)
        #expect(!model.canCreate)
        #expect(await model.create() == false)
        #expect(service.calls.isEmpty)

        service.update {
            $0.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list(
                [], team: [you, TeamVaultFixtures.teamPerson(TeamVaultFixtures.mina, .owner)]
            )
        }
        await model.readPeople()
        #expect(model.knownOwner == TeamVaultFixtures.mina)
        #expect(!model.missesOwner)
        #expect(model.canCreate)
    }

    @Test("The Owner is said to be missing once the list was read or failed, not while it is on its way")
    func ownerOnTheWay() async {
        let service = FakeTeamVaultsService([])
        service.update { $0.failures["teamVaults"] = TeamKeysFixtures.failure("sync.network") }
        let vaults = TeamVaults(service: service)
        let model = NewVaultModel(teams: [TeamVaultFixtures.team], teamID: TeamVaultFixtures.team.id, vaults: vaults)
        model.name = "Staging"
        #expect(!model.missesOwner)
        #expect(!model.canCreate)

        await model.readPeople()
        #expect(model.missesOwner)
        #expect(!model.canCreate)
    }

    @Test("The Owner makes a vault whatever name the list has for them")
    func ownerWithoutAName() async throws {
        let you = TeamVaultFixtures.person(TeamKeysFixtures.you, nil, isSelf: true)
        let service = FakeTeamVaultsService([])
        service.update {
            $0.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list([], team: [TeamVaultFixtures.teamPerson(you, .owner)])
        }
        let model = try await model(service)
        model.name = "Staging"
        #expect(model.canCreate)
    }

    @Test("Someone who shares no vault with this person can be picked once the member list is read")
    func peopleOfTheTeam() async throws {
        let service = FakeTeamVaultsService([])
        let model = try await model(service)
        #expect(!model.knowsPeople)
        #expect(model.candidates.isEmpty)

        service.update { state in
            state.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list([], team: [
                TeamVaultFixtures.teamPerson(TeamVaultFixtures.mina, .owner),
                TeamVaultFixtures.teamPerson(TeamVaultFixtures.bo, .member),
                TeamVaultFixtures.teamPerson(TeamVaultFixtures.ana, .editor, hasSeat: false)
            ])
        }
        await model.readPeople()
        #expect(model.knowsPeople)
        #expect(model.owner == TeamVaultFixtures.mina)
        #expect(model.draft.choices(from: model.candidates).map(\.person.name) == ["Bo"])
    }

    @Test("A name of spaces or of more than 100 characters makes no vault")
    func names() async throws {
        let model = try await model(FakeTeamVaultsService())
        model.name = "   "
        #expect(!model.canCreate)
        model.name = String(repeating: "a", count: 101)
        #expect(!model.canCreate)
        model.name = " Production "
        #expect(model.canCreate)
        #expect(await model.create())
    }

    @Test("Someone the server refuses keeps the sheet open, and trying again makes no second vault")
    func retriesOnlyThePeople() async throws {
        let service = FakeTeamVaultsService()
        let model = try await model(service)
        model.name = "Production"
        model.draft.add([TeamVaultFixtures.teamPerson(TeamVaultFixtures.ana, .editor), TeamVaultFixtures.teamPerson(TeamVaultFixtures.bo, .member)])
        service.update { $0.failures["put \(TeamKeysFixtures.bo)"] = TeamKeysFixtures.failure("sync.person_needs_seat") }

        #expect(await model.create() == false)
        #expect(model.draft.entries.map(\.id) == [TeamKeysFixtures.bo])
        #expect(model.draft.entries.first?.refusal?.hasPrefix("Bo has no seat") == true)

        service.update { $0.failures = [:] }
        #expect(await model.create())
        let made = service.calls.filter { if case .make = $0 { true } else { false } }
        #expect(made == [.make(team: TeamVaultFixtures.team.id, name: "Production", owner: TeamVaultFixtures.mina)])
    }

    @Test("Making a vault shows as work until the server answers, and nothing can be sent twice meanwhile")
    func showsWork() async throws {
        let service = FakeTeamVaultsService()
        let gate = AsyncGate()
        service.update { $0.callGates["makeVault"] = gate }
        let model = try await model(service)
        model.name = "Production"
        #expect(!model.isWorking)

        let making = Task { await model.create() }
        try await waitUntil { model.isWorking }
        #expect(!model.canCreate)
        await gate.open()
        #expect(await making.value)
        #expect(!model.isWorking)
    }

    @Test("Someone in none of the team's vaults can make one from its page, unless the server or the plan takes none")
    func fromATeamWithNoVaultOfTheirs() async throws {
        let service = FakeTeamVaultsService([])
        let vaults = TeamVaults(service: service)
        _ = try await vaults.load(TeamVaultFixtures.team.id)
        #expect(vaults.offersVaults(TeamVaultFixtures.team.id))
        #expect(vaults.teamsToMakeIn.isEmpty)
        #expect(VaultSettings.newVaultRequest(in: TeamVaultFixtures.team, of: vaults)
            == NewVaultRequests.Request(teams: [TeamVaultFixtures.team], teamID: TeamVaultFixtures.team.id))

        service.update { $0.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list([], canMake: false) }
        _ = try await vaults.load(TeamVaultFixtures.team.id)
        #expect(VaultSettings.newVaultRequest(in: TeamVaultFixtures.team, of: vaults) == nil)

        let ended = TeamVaults(service: FakeTeamVaultsService([]), hasLibrary: { false })
        _ = try await ended.load(TeamVaultFixtures.team.id)
        #expect(VaultSettings.newVaultRequest(in: TeamVaultFixtures.team, of: ended) == nil)
    }

    @Test("After a lost answer the name and the team stay, and trying again asks for the same vault")
    func lostAnswer() async throws {
        let service = FakeTeamVaultsService()
        service.update { $0.failures["makeVault"] = TeamKeysFixtures.failure("sync.network") }
        let model = try await model(service)
        model.name = "Production"
        #expect(await model.create() == false)
        #expect(model.mayExist)
        #expect(model.failure?.contains("Trying again makes no second one.") == true)

        #expect(!model.canChange)

        model.name = "Staging"
        service.update { $0.failures["makeVault"] = TeamKeysFixtures.failure("sync.seat_required") }
        #expect(await model.create() == false)
        #expect(model.mayExist)

        service.update { $0.failures = [:] }
        #expect(await model.create())
        #expect(!model.mayExist)
        #expect(model.madeVault?.name == "Production")
        let made = service.calls.filter { if case .make = $0 { true } else { false } }
        #expect(!made.isEmpty && made.allSatisfy { $0 == .make(team: TeamVaultFixtures.team.id, name: "Production", owner: TeamVaultFixtures.mina) })
    }

    @Test("A refusal that leaves no vault frees the name", arguments: [
        "sync.not_found", "sync.validation_failed", "sync.too_many_vaults", "sync.seat_required",
    ])
    func refusalFreesTheName(code: String) async throws {
        let service = FakeTeamVaultsService()
        service.update { $0.failures["makeVault"] = TeamKeysFixtures.failure(code) }
        let model = try await model(service)
        model.name = "Production"
        #expect(await model.create() == false)
        #expect(model.canChange)
        #expect(model.failure?.contains("may be there already") == false)
    }

    @Test("A refused vault stays in the sheet with what was typed, and why")
    func refusedVault() async throws {
        let service = FakeTeamVaultsService()
        service.update { $0.failures["makeVault"] = TeamKeysFixtures.failure("sync.too_many_vaults") }
        let model = try await model(service)
        model.name = "Production"

        #expect(await model.create() == false)
        #expect(model.madeVault == nil)
        #expect(model.failure?.contains("as many vaults") == true)
    }
}
