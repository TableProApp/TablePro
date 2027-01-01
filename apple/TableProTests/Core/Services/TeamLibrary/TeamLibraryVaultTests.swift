//
//  TeamLibraryVaultTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct TeamLibraryVaultTests {
    private static let vault = "team_01jbvh7pn9e3sv4bzq4rqk4kzz"

    private static func first(_ items: [TeamLibraryItemInfo] = [], role: TeamRoleTag = .owner) -> TeamLibraryTeamInfo {
        var team = TeamLibraryFixture.acme(role: role, items: items)
        team.vaultName = "Everyone"
        return team
    }

    private static func production(_ items: [TeamLibraryItemInfo] = [], role: TeamRoleTag = .owner) -> TeamLibraryTeamInfo {
        var team = TeamLibraryTeamInfo(teamId: vault, name: "Acme", role: role, canWrite: role != .member, items: items)
        team.vaultOf = TeamLibraryFixture.team
        team.vaultName = "Production"
        return team
    }

    @Test("A team with one vault has none to show apart, and keeps its team's name")
    func oneVaultIsTheTeamLibrary() async throws {
        let fixture = try await TeamLibraryFixture(engine: FakeTeamLibraryEngine(teams: [Self.first()]))
        try await fixture.start()

        #expect(fixture.library.vaults.isEmpty)
        #expect(fixture.library.writableTeams.map(\.name) == ["Acme"])
        #expect(fixture.library.teamName(of: TeamLibraryFixture.team) == "Acme")
    }

    @Test("With a second vault each goes by its own name, with its team's once there are two teams")
    func vaultNames() {
        let two = TeamLibraryVault.list(of: [Self.production(), Self.first()])
        #expect(two.map(\.title) == ["Everyone", "Production"])
        #expect(two.map(\.isFirst) == [true, false])
        #expect(two.map(\.teamID) == [TeamLibraryFixture.team, TeamLibraryFixture.team])

        let globex = TeamLibraryTeamInfo(teamId: "team_globex", name: "Globex", role: .member, canWrite: false, items: [])
        let three = TeamLibraryVault.list(of: [Self.production(), Self.first(), globex])
        #expect(three.map(\.title) == ["Everyone, Acme", "Globex", "Production, Acme"])
    }

    @Test("Vaults that share a name are numbered by id, after the team's first, and never with a name another one has")
    func sharedNames() {
        func titles(_ vaults: [(String, String, Bool)]) -> [String: String] {
            VaultTitles.of(vaults.map { (id: $0.0, name: $0.1, isFirst: $0.2) })
        }
        #expect(titles([("b", "Production", false), ("a", "Production", false)]) == ["a": "Production", "b": "Production (2)"])
        #expect(titles([("a", "production", false), ("t", "Production", true)]) == ["t": "Production", "a": "production (2)"])
        #expect(titles([("a", "Prod", false), ("b", "Prod", false), ("c", "Prod (2)", false)])
            == ["a": "Prod", "b": "Prod (3)", "c": "Prod (2)"])
        #expect(titles([("a", "Prod", false), ("b", "Staging", false)]) == ["a": "Prod", "b": "Staging"])

        var twin = Self.production()
        twin.teamId = "team_01jbvh7pn9e3sv4bzq4rqk4kzy"
        #expect(TeamLibraryVault.list(of: [Self.production(), twin, Self.first()]).map(\.title) == ["Everyone", "Production", "Production (2)"])
        #expect(TeamLibraryScope.list(of: [Self.production(), twin]).map(\.name) == ["Production (2)", "Production"])
    }

    @Test("A vault whose plan ended takes no connection, whatever the role")
    func endedPlanTakesNothing() {
        let vaults = TeamLibraryVault.list(of: [Self.production(), Self.first()], paused: [Self.vault])
        #expect(vaults.map(\.canWrite) == [true, false])
    }

    @Test("With one of two teams paused, its vaults alone are marked, and only the other team is offered to publish to")
    func onePausedTeam() async throws {
        let globex = TeamLibraryTeamInfo(teamId: "team_globex", name: "Globex", role: .owner, canWrite: true, items: [])
        let engine = FakeTeamLibraryEngine(teams: [Self.first(), Self.production(), globex])
        engine.hold(statuses: [TeamLibraryFixture.team, Self.vault].map {
            TeamScopeStatusInfo(teamId: $0, lastSyncedMs: nil, pullOnly: true, writeForbidden: false, problem: nil)
        })
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()

        #expect(fixture.library.isViewOnly(TeamLibraryFixture.team))
        #expect(fixture.library.isViewOnly(Self.vault))
        #expect(!fixture.library.isViewOnly("team_globex"))
        #expect(!fixture.library.isViewOnly(nil))
        #expect(fixture.library.publishableTeams.map(\.id) == ["team_globex"])
    }

    @Test("A connection in two vaults shows in both, and the first vault's keeps the row it had alone")
    func sameConnectionInTwoVaults() async throws {
        let shared = TeamLibraryFixture.connection("C1", name: "Prod")
        let alone = TeamLibraryContent(teams: [Self.first([shared])])
        let both = TeamLibraryContent(teams: [Self.production([shared]), Self.first([shared])])

        #expect(both.connections.count == 2)
        #expect(Set(both.connections.map(\.connection.id)).count == 2)
        let first = try #require(both.connections.first { $0.teamID == TeamLibraryFixture.team })
        #expect(first.connection.id == alone.connections.first?.connection.id)
        let reordered = TeamLibraryContent(teams: [Self.first([shared]), Self.production([shared])])
        #expect(reordered == both)
    }

    @Test("A connection's passwords are read from the vault its row is in")
    func secretsOfTheRowsVault() async throws {
        let one = TeamLibraryFixture.connection("c1", name: "Prod")
        let engine = FakeTeamLibraryEngine(teams: [Self.first([one]), Self.production([one])])
        engine.hold(secrets: [TeamSecretArg(kind: "password", value: "s3cret")], for: "c1")
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        let held = try #require(fixture.library.content.connections.first { $0.teamID == Self.vault })

        #expect(await fixture.library.secrets(for: held)?[.password] == "s3cret")

        engine.hold(teams: [Self.first([one]), Self.production()])
        #expect(await fixture.library.secrets(for: held) == nil)
    }

    @Test("Publishing to a vault with no key creates no team keys, and sends the person to the vault's page")
    func publishCreatesNoTeamKeys() async throws {
        let engine = FakeTeamLibraryEngine(teams: [Self.first(), Self.production()])
        engine.encryption.update { $0.statuses[Self.vault] = TeamEncryptionFixtures.status(.sealed, access: .noTeamKey) }
        engine.hold(vaultKeys: [Self.vault: .noKey(by: TeamVaultFixtures.you)])
        engine.answerPublishes(with: .success(TeamPublishInfo(
            edits: 1, conflicts: 0, unsent: 1, problem: "sync.team_library.no_team_key"
        )))
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        try await waitUntil { !fixture.library.waits.isEmpty }

        #expect(fixture.library.writableTeams.allSatisfy { !$0.createsKeys })
        let wait = try #require(fixture.library.waits.first)
        #expect(wait.reason == .vaultKey(.noKey(by: TeamVaultFixtures.you)))
        let notice = TeamLibraryWaitPresentation(wait)
        #expect(notice.title.contains("“Production” has no key yet"))
        #expect(notice.action == .openVault(id: Self.vault, name: "Production", teamID: TeamLibraryFixture.team))

        let result = try await fixture.library.publishConnections(
            [DatabaseConnection(name: "New", type: .postgresql)],
            to: fixture.library.destination(Self.vault)
        )
        #expect(result == .queued(.noVaultKey))
        #expect(engine.encryption.calls.isEmpty)
    }

    @Test("A vault's own key state replaces only the reasons that name the team's owner and admins or leave out whom to compare")
    func waitReasons() {
        func reason(_ access: TeamLibraryAccess, _ key: VaultKeyInfo?) -> TeamLibraryWait.Reason? {
            TeamLibraryWait.reason(
                status: TeamEncryptionFixtures.status(.sealed, access: access), role: .editor, problem: nil, vaultKey: key
            )
        }
        #expect(reason(.waitingForConfirmation, .reading) == .vaultKey(.reading))
        #expect(reason(.waitingForConfirmation, nil) == .notConfirmed)
        #expect(reason(.approvalNeeded, .reading) == .approvalNeeded)
        #expect(reason(.keyEnded, .stopped) == .keyEnded)
        let changed = VaultKeyInfo.keysChanged(person: TeamVaultFixtures.ana)
        #expect(reason(.compareWords, changed) == .vaultKey(changed))
        #expect(reason(.compareWords, nil) == .compareWords)
        #expect(reason(.keyStopped(.unknown), changed) == .vaultKey(changed))
        #expect(reason(.restartHeld, .wordsDiffer(person: TeamVaultFixtures.ana)) == .vaultKey(.wordsDiffer(person: TeamVaultFixtures.ana)))
        #expect(reason(.keyStopped(.unknown), .stopped) == .keyStopped(.unknown))
        #expect(reason(.ready, .held(newcomersWait: .keyLost)) == nil)
    }
}

@MainActor
struct TeamVaultsTests {
    @Test("A server that keeps vaults closed answers not found, and nothing of vaults shows")
    func closed() async throws {
        let service = FakeTeamVaultsService()
        service.update { $0.lists = [:] }
        let vaults = TeamVaults(service: service)

        #expect(try await vaults.load(TeamVaultFixtures.team.id) == nil)
        #expect(!vaults.offersVaults(TeamVaultFixtures.team.id))
        #expect(vaults.lists.isEmpty)
    }

    @Test("Vaults show once there are two or the person may make one")
    func offers() async throws {
        let service = FakeTeamVaultsService([TeamVaultFixtures.first()], canMake: false)
        let vaults = TeamVaults(service: service)
        _ = try await vaults.load(TeamVaultFixtures.team.id)
        #expect(!vaults.offersVaults(TeamVaultFixtures.team.id))

        service.update { $0.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list([TeamVaultFixtures.first()]) }
        _ = try await vaults.load(TeamVaultFixtures.team.id)
        #expect(vaults.offersVaults(TeamVaultFixtures.team.id))

        service.update { state in
            state.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list([TeamVaultFixtures.first(), TeamVaultFixtures.production()], canMake: false)
        }
        _ = try await vaults.load(TeamVaultFixtures.team.id)
        #expect(vaults.offersVaults(TeamVaultFixtures.team.id))
    }

    @Test("Once the plan ended no vault can be made, and a team with one vault looks as it did before vaults")
    func endedPlan() async throws {
        let service = FakeTeamVaultsService([TeamVaultFixtures.first()])
        let vaults = TeamVaults(service: service)
        vaults.follow([TeamVaultFixtures.scope(isPaused: true)])
        _ = try await vaults.load(TeamVaultFixtures.team.id)
        #expect(!vaults.canMake(in: TeamVaultFixtures.team.id))
        #expect(!vaults.offersVaults(TeamVaultFixtures.team.id))
        #expect(vaults.teamsToMakeIn.isEmpty)

        vaults.follow([TeamVaultFixtures.scope(isPaused: false)])
        #expect(vaults.teamsToMakeIn == [TeamVaultFixtures.team])
    }

    @Test("A list that was never read says why only for a team known to have vaults, until a read works or the sign-in ends")
    func unreadList() async throws {
        let team = TeamVaultFixtures.team
        let service = FakeTeamVaultsService()
        service.update { $0.failures["teamVaults"] = TeamKeysFixtures.failure("sync.http_500") }
        let vaults = TeamVaults(service: service)
        await #expect(throws: CoreError.self) { try await vaults.load(team.id) }
        #expect(vaults.listFailure(of: team.id) == nil)

        let first = TeamVaultFixtures.scope(isPaused: false)
        let production = TeamLibraryScope(id: "vault", teamID: team.id, name: "Production", teamName: team.name, isPaused: false)
        vaults.follow([first, production])
        #expect(vaults.listFailure(of: team.id) != nil)

        service.update { $0.failures = [:] }
        _ = try await vaults.load(team.id)
        #expect(vaults.listFailure(of: team.id) == nil)

        service.update { $0.failures["teamVaults"] = TeamKeysFixtures.failure("sync.http_500") }
        await #expect(throws: CoreError.self) { try await vaults.load(team.id) }
        #expect(vaults.lists[team.id] != nil)
        #expect(vaults.listFailure(of: team.id) == nil)

        vaults.follow([])
        #expect(vaults.failures.isEmpty)
    }

    @Test("Without the library no vault can be made, and the ones there are still show, to leave or delete")
    func noLibrary() async throws {
        let vaults = TeamVaults(service: FakeTeamVaultsService(), hasLibrary: { false })
        _ = try await vaults.load(TeamVaultFixtures.team.id)
        #expect(vaults.isPaused(TeamVaultFixtures.team.id))
        #expect(!vaults.canMake(in: TeamVaultFixtures.team.id))
        #expect(vaults.offersVaults(TeamVaultFixtures.team.id))
    }

    @Test("A license key's sign-in is offered no vaults, since the server lets it change none")
    func licenseKeySignIn() async throws {
        let vaults = TeamVaults(service: FakeTeamVaultsService(), signedInWithLicenseKey: { true })
        _ = try await vaults.load(TeamVaultFixtures.team.id)
        #expect(!vaults.offersVaults(TeamVaultFixtures.team.id))
        #expect(!vaults.canMake(in: TeamVaultFixtures.team.id))
    }

    @Test("A slow answer never replaces a newer one, and whoever asked for it still gets it")
    func slowAnswer() async throws {
        let service = FakeTeamVaultsService([TeamVaultFixtures.first()])
        let vaults = TeamVaults(service: service)
        let gate = AsyncGate()
        service.update { $0.listGate = gate }
        let slow = Task { try await vaults.load(TeamVaultFixtures.team.id) }
        try await waitUntil { service.read(\.reads) == 1 }

        service.update { state in
            state.lists[TeamVaultFixtures.team.id] = TeamVaultFixtures.list([TeamVaultFixtures.first(), TeamVaultFixtures.production()])
        }
        _ = try await vaults.load(TeamVaultFixtures.team.id)
        await gate.open()
        #expect(try await slow.value?.vaults.count == 1)
        #expect(vaults.lists[TeamVaultFixtures.team.id]?.vaults.count == 2)
    }

    @Test("Signed in, it reads each team's vaults, and a sign-out leaves nothing of them")
    func followsTheLibrary() async throws {
        let fixture = try await TeamLibraryFixture()
        let service = FakeTeamVaultsService()
        service.update { $0.lists[TeamLibraryFixture.team] = TeamVaultFixtures.list([TeamVaultFixtures.first(), TeamVaultFixtures.production()]) }
        let vaults = TeamVaults(service: service)
        vaults.start(following: fixture.library)
        try await fixture.start()
        try await waitUntil { vaults.lists[TeamLibraryFixture.team] != nil }
        #expect(vaults.teams == [VaultTeam(id: TeamLibraryFixture.team, name: "Acme")])

        try await fixture.refuseRefresh()
        try await waitUntil { vaults.lists.isEmpty }
        #expect(vaults.teams.isEmpty)
    }
}
