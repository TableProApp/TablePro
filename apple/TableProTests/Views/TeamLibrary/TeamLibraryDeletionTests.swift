//
//  TeamLibraryDeletionTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct TeamLibraryDeletionTests {
    private nonisolated static let otherTeam = "team_01jbvh7pn9e3sv4bzq4rqk4kzj"

    private static func item(_ kind: TeamLibraryKindTag, _ id: String, team: String = TeamLibraryFixture.team) -> TeamLibraryDeletion.Request.Item {
        TeamLibraryDeletion.Request.Item(teamID: team, reference: TeamLibraryItemRef(kind: kind, id: id))
    }

    private static func unsent(_ id: String) -> UnsentTeamEditInfo {
        UnsentTeamEditInfo(
            teamId: TeamLibraryFixture.team, item: TeamLibraryItemRef(kind: .query, id: id), name: nil, deletion: false, state: .pending
        )
    }

    private static func fixture(answer: Result<TeamPublishInfo, CoreError>? = nil) async throws -> TeamLibraryFixture {
        let acme = TeamLibraryFixture.acme(role: .editor, items: [
            TeamLibraryFixture.connection("A1", name: "Prod"),
            TeamLibraryFixture.connection("b2", name: "Staging"),
            TeamLibraryFixture.item(.query, "q1", ["name": "Orders", "query": "SELECT 1"])
        ])
        let globex = TeamLibraryTeamInfo(
            teamId: otherTeam, name: "Globex", role: .admin, canWrite: true,
            items: [TeamLibraryFixture.connection("c3", name: "Billing")]
        )
        let engine = FakeTeamLibraryEngine(teams: [acme, globex])
        if let answer { engine.answerPublishes(with: answer) }
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        return fixture
    }

    @Test("A query of a team whose plan ended can't be deleted, though this account's role could")
    func endedPlanDeletesNothing() async throws {
        let fixture = try await Self.fixture()
        let row = TeamLibraryID.row(teamID: TeamLibraryFixture.team, id: "q1")
        #expect(TeamLibraryDeletion.Request.query(rowID: row, in: fixture.library)?.items == [Self.item(.query, "q1")])

        fixture.engine.hold(statuses: [TeamScopeStatusInfo(
            teamId: TeamLibraryFixture.team, lastSyncedMs: nil, pullOnly: true, writeForbidden: false, problem: nil
        )])
        await fixture.library.refresh()

        #expect(fixture.library.writableTeams.contains { $0.id == TeamLibraryFixture.team })
        #expect(TeamLibraryDeletion.Request.query(rowID: row, in: fixture.library) == nil)
    }

    @Test("Cancel deletes nothing")
    func cancelDeletesNothing() async throws {
        let fixture = try await Self.fixture()

        let outcomes = await TeamLibraryDeletion.delete([Self.item(.connection, "a1")], through: fixture.library) { false }

        #expect(outcomes.isEmpty)
        #expect(fixture.engine.removals.isEmpty)
    }

    @Test("Several connections go in one call per team, and leave the list")
    func deletesPerTeam() async throws {
        let fixture = try await Self.fixture()

        let outcomes = await TeamLibraryDeletion.delete(
            [
                Self.item(.connection, "a1"),
                Self.item(.connection, "c3", team: Self.otherTeam),
                Self.item(.connection, "b2")
            ],
            through: fixture.library
        ) { true }

        #expect(outcomes == [.finished(.published(1)), .finished(.published(1))])
        #expect(fixture.engine.removals.map(\.team).sorted() == [TeamLibraryFixture.team, Self.otherTeam].sorted())
        let acme = try #require(fixture.engine.removals.first { $0.team == TeamLibraryFixture.team })
        #expect(acme.items.map(\.id) == ["a1", "b2"])
        #expect(fixture.library.content.connections.isEmpty)
        #expect(fixture.library.content.queries.map(\.id) == ["q1"])
    }

    @Test("A saved query is deleted from the team that shares it")
    func deletesAQuery() async throws {
        let fixture = try await Self.fixture()
        let query = try #require(fixture.library.content.queries.first)
        let request = TeamLibraryDeletion.Request.query(query, teamName: { _ in "Acme" }, restores: { _ in false })

        let outcomes = await TeamLibraryDeletion.delete(request.items, through: fixture.library) { true }

        #expect(request.title.contains("Orders"))
        #expect(request.message.contains("everyone in Acme"))
        #expect(outcomes == [.finished(.published(1))])
        #expect(fixture.engine.removals.first?.items == [TeamLibraryItemRef(kind: .query, id: "q1")])
        #expect(fixture.library.content.queries.isEmpty)
    }

    @Test("A deletion the team refuses says so, and one it has yet to take says it waits")
    func failuresAreShown() async throws {
        let refused = try await Self.fixture(answer: .failure(TeamConflictFixture.failure("sync.team_library.not_writable")))
        let offline = try await Self.fixture(answer: .success(
            TeamPublishInfo(edits: 1, conflicts: 0, unsent: 1, problem: "sync.network")
        ))
        let items = [Self.item(.connection, "a1")]

        let forbidden = await TeamLibraryDeletion.delete(items, through: refused.library) { true }
        let waiting = await TeamLibraryDeletion.delete(items, through: offline.library) { true }

        #expect(forbidden == [.failed(.notWritable)])
        #expect(TeamLibraryDeletion.message(for: forbidden[0])?.isError == true)
        #expect(waiting == [.finished(.queued(.offline))])
        #expect(TeamLibraryDeletion.message(for: waiting[0])?.isError == false)
        #expect(TeamLibraryDeletion.message(for: .finished(.published(1))) == nil)
    }

    @Test("What several teams wait for shares one notice, and a failure keeps its own alert")
    func waitsShareOneNotice() {
        let messages = TeamLibraryDeletion.messages(for: [
            .finished(.queued(.offline)),
            .finished(.queued(.rateLimited)),
            .finished(.published(1)),
            .failed(.notWritable),
            .failed(.notWritable)
        ])

        #expect(messages.map(\.isError) == [false, true])
        #expect(messages[0].text.split(separator: "\n").count == 2)
    }

    @Test("A sign-in that ends while the question is open deletes nothing")
    func switchWhileConfirming() async throws {
        let fixture = try await Self.fixture()

        let outcomes = await TeamLibraryDeletion.delete([Self.item(.connection, "a1")], through: fixture.library) {
            await fixture.account.services.signOut()
            try? await fixture.account.signIn()
            try? await waitUntil { !fixture.library.writableTeams.isEmpty }
            return true
        }

        #expect(outcomes == [.failed(.failed(.signedOut))])
        #expect(fixture.engine.removals.isEmpty)
    }

    @Test("The question names one connection, counts several, and names the teams that lose them")
    func questionSaysWhoLosesIt() async throws {
        let fixture = try await Self.fixture()
        let connections = fixture.library.content.connections
        let names = [TeamLibraryFixture.team: "Acme"]
        let acme = connections.filter { $0.teamID == TeamLibraryFixture.team }

        let one = TeamLibraryDeletion.Request.connections([acme[0]], teamName: { names[$0] }, restores: { _ in false })
        let two = TeamLibraryDeletion.Request.connections(acme, teamName: { names[$0] }, restores: { _ in false })
        let three = TeamLibraryDeletion.Request.connections(connections, teamName: { names[$0] ?? "Zenith" }, restores: { _ in false })

        #expect(one.title.contains("Prod"))
        #expect(two.title.contains("2"))
        #expect(one.message.contains("everyone in Acme,"))
        #expect(two.message.contains("everyone in Acme,"))
        #expect(three.message.contains("Acme and Zenith"))
    }

    @Test("The question promises a restore only where every vault keeps deleted items, and never the passwords")
    func questionSaysWhatComesBack() async throws {
        let fixture = try await Self.fixture()
        let all = fixture.library.content.connections
        let acme = all.filter { $0.teamID == TeamLibraryFixture.team }
        func message(_ connections: [TeamLibraryConnection], _ restores: (TeamLibraryDeletion.Request.Item) -> Bool) -> String {
            TeamLibraryDeletion.Request.connections(connections, teamName: { _ in "Acme" }, restores: restores).message
        }

        #expect(message([acme[0]]) { _ in true }.hasSuffix("It can be restored from the vault’s deleted items, without its passwords."))
        #expect(message(acme) { _ in true }.hasSuffix("They can be restored from the vault’s deleted items, without their passwords."))
        #expect(message(all) { _ in true }.hasSuffix("They can be restored from each vault’s deleted items, without their passwords."))
        #expect(message(acme) { $0.reference.id == "b2" }.hasSuffix("This can’t be undone."))
        #expect(message(all) { $0.teamID == Self.otherTeam }.hasSuffix("This can’t be undone."))
        #expect(message([acme[0]]) { _ in false }.hasSuffix("This can’t be undone."))
    }

    @Test("A query can be restored only by someone who may, while the server has sealed copies and the plan takes changes")
    func queryComesBackWhereItCan() async throws {
        let fixture = try await Self.fixture()
        func encryption(_ state: TeamEncryptionState?, inTheClear: Int = 0) {
            fixture.engine.encryption.update {
                $0.statuses[TeamLibraryFixture.team] = TeamEncryptionStatus(state: state, access: .ready, waitingItems: inTheClear)
            }
        }
        encryption(.sealed)
        func undoable() async throws -> Bool {
            await fixture.library.refresh()
            let row = TeamLibraryID.row(teamID: TeamLibraryFixture.team, id: "q1")
            let message = try #require(TeamLibraryDeletion.Request.query(rowID: row, in: fixture.library)).message
            let isFinal = message.hasSuffix("This can’t be undone.")
            #expect(message.hasSuffix("It can be restored from the vault’s deleted items.") != isFinal)
            return !isFinal
        }

        #expect(try await undoable())
        for access: ItemHistoryAccessTag in [.available(canRestore: false, canClear: true, canClearVault: true), .unavailable, .unknown] {
            fixture.engine.versionBook.update { $0.access = access }
            #expect(try await !undoable())
        }

        fixture.engine.versionBook.update { $0.access = .available(canRestore: true, canClear: false, canClearVault: false) }
        encryption(.sealing)
        #expect(try await !undoable())
        encryption(.sealed, inTheClear: 1)
        #expect(try await !undoable())
        encryption(.sealed)
        #expect(try await undoable())

        fixture.engine.hold(unsent: [Self.unsent("Q1")])
        #expect(try await !undoable())
        fixture.engine.hold(unsent: [Self.unsent("q2")])
        #expect(try await undoable())
        fixture.engine.failUnsentReads(with: TeamConflictFixture.failure("sync.state.io"))
        #expect(try await !undoable())
        fixture.engine.failUnsentReads(with: nil)
        #expect(try await undoable())

        fixture.engine.hold(statuses: [TeamScopeStatusInfo(
            teamId: TeamLibraryFixture.team, lastSyncedMs: nil, pullOnly: true, writeForbidden: false, problem: nil
        )])
        await fixture.library.refresh()
        #expect(!fixture.library.restoresDeleted(TeamLibraryItemRef(kind: .query, id: "q1"), in: TeamLibraryFixture.team))
    }
}
