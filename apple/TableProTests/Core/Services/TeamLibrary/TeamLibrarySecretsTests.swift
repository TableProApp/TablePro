//
//  TeamLibrarySecretsTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct TeamLibrarySecretsTests {
    @Test("Each team connection names its team and whether the core's role for this account writes that team's library")
    func connectionsCarryTheirTeamAndRole() async throws {
        let editor = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(role: .editor, items: [
            TeamLibraryFixture.connection("c1", name: "Prod", updatedBy: "Grace Hopper", updatedAtMs: 1_795_800_000_000)
        ])])
        let member = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(role: .member, canWrite: false, items: [
            TeamLibraryFixture.connection("c1", name: "Prod")
        ])])

        let writes = try await TeamLibraryFixture(engine: editor)
        try await writes.start()
        try await waitUntil { !writes.library.content.connections.isEmpty }
        let reads = try await TeamLibraryFixture(engine: member)
        reads.library.start()
        try await waitUntil { !reads.library.content.connections.isEmpty }

        let written = try #require(writes.library.content.connections.first)
        #expect(written.teamID == TeamLibraryFixture.team)
        #expect(written.canWrite)
        #expect(written.lastWriter == "Grace Hopper")
        #expect(written.lastChangedAt == Date(timeIntervalSince1970: 1_795_800_000))
        #expect(reads.library.content.connections.first?.canWrite == false)
        #expect(reads.library.content.connections.first?.lastWriter == nil)
        #expect(writes.library.content.connection(rowID: written.connection.id) == written)
    }

    @Test("A team connection's secrets come back by the item they stand for, and a kind this Mac keeps none of is left out")
    func secretsComeBackByItem() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [
            TeamLibraryFixture.connection("c1", name: "Prod")
        ])])
        engine.hold(secrets: [
            TeamSecretArg(kind: "password", value: "s3cret"),
            TeamSecretArg(kind: "ssh_password", value: "tunnel"),
            TeamSecretArg(kind: "plugin.token", value: "kept elsewhere"),
            TeamSecretArg(kind: "ssh_key_passphrase", value: "an older build's")
        ], for: "c1")
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        try await waitUntil { !fixture.library.content.connections.isEmpty }
        let connection = try #require(fixture.library.content.connections.first)

        let secrets = await fixture.library.secrets(for: connection)

        #expect(secrets == [.password: "s3cret", .sshPassword: "tunnel"])
    }

    @Test("A row the team moved since reads no secret, so none goes where it was not sealed for")
    func movedRowReadsNothing() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [
            TeamLibraryFixture.connection("c1", name: "Prod")
        ])])
        engine.hold(secrets: [TeamSecretArg(kind: "password", value: "for db.internal")], for: "c1")
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        try await waitUntil { !fixture.library.content.connections.isEmpty }
        let held = try #require(fixture.library.content.connections.first)
        var stale = held.connection
        stale.host = "db.old"

        let secrets = await fixture.library.secrets(
            for: TeamLibraryConnection(id: held.id, connection: stale, teamID: held.teamID, canWrite: held.canWrite)
        )

        #expect(secrets == nil)
        #expect(await fixture.library.secrets(for: held) == [.password: "for db.internal"])
    }

    @Test("A publish names passwords left out even when only a password changed and no library item did")
    func passwordOnlyChangeLeftOutIsNamed() throws {
        let info = TeamPublishInfo(
            edits: 0, conflicts: 0, unsent: 0, problem: nil, secretsLeftOut: "sync.team_library.passwords_off"
        )

        #expect(try TeamLibrary.result(of: info) == .publishedWithoutPasswords(0, .off))
    }

    @Test("An edit goes to its team under the team's id naming only the secrets set or cleared, and never a key passphrase")
    func editPublishesUnderTheTeamsId() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(role: .editor, items: [
            TeamLibraryFixture.connection("c1", name: "Prod")
        ])])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        try await waitUntil { !fixture.library.content.connections.isEmpty }
        let original = try #require(fixture.library.content.connections.first)
        var edited = original.connection
        edited.port = 5_433

        let destination = fixture.library.destination(TeamLibraryFixture.team)
        let result = try await fixture.library.publishConnectionEdit(
            edited,
            of: original,
            secretChanges: [.password: "rotated", .sshPassword: "", .sshKeyPassphrase: "key file"],
            to: destination
        )
        _ = try await fixture.library.publishConnectionEdit(edited, of: original, secretChanges: [:], to: destination)

        #expect(result == .published(1))
        let first = try #require(engine.connectionEdits.first)
        #expect(first.team == TeamLibraryFixture.team)
        #expect(first.connection.connection.id == "c1")
        #expect(first.connection.connection.port == 5_433)
        #expect(first.changes.map { "\($0.kind)=\($0.value ?? "cleared")" } == ["password=rotated", "ssh_password=cleared"])
        #expect(engine.connectionEdits.last.map { $0.changes.isEmpty } == true)
    }

    @Test("A member's edit is refused before it reaches the engine")
    func memberCannotEdit() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(role: .member, canWrite: false, items: [
            TeamLibraryFixture.connection("c1", name: "Prod")
        ])])
        let fixture = try await TeamLibraryFixture(engine: engine)
        fixture.library.start()
        try await waitUntil { !fixture.library.content.connections.isEmpty }
        let original = try #require(fixture.library.content.connections.first)

        await #expect(throws: TeamLibraryPublishError.notWritable) {
            try await fixture.library.publishConnectionEdit(
                original.connection,
                of: original,
                secretChanges: [:],
                to: fixture.library.destination(TeamLibraryFixture.team)
            )
        }
        #expect(engine.connectionEdits.isEmpty)
    }

    @Test("A connection a teammate deletes takes the password this Mac opened for it, and the others keep theirs")
    func deletedConnectionForgetsItsSecrets() async throws {
        let kept = TeamLibraryFixture.connection("c2", name: "Staging")
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [
            TeamLibraryFixture.connection("c1", name: "Prod"), kept
        ])])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        try await waitUntil { fixture.library.content.connections.count == 2 }
        let deleted = try #require(fixture.library.content.connections.first { $0.id == "c1" })
        #expect(fixture.forgottenRows.isEmpty)

        engine.hold(teams: [TeamLibraryFixture.acme(items: [kept])])
        await fixture.library.refresh()

        #expect(fixture.forgottenRows == [deleted.connection.id])
    }

    @Test("What an opened team connection left here goes once its team is read without it, after a relaunch too")
    func deletedConnectionTakesItsLocalState() async throws {
        let (first, second) = (TeamLibraryFixture.connection("c1", name: "Prod"), TeamLibraryFixture.connection("c2", name: "Staging"))
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [first, second])])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        try await waitUntil { fixture.library.content.connections.count == 2 }
        let rows = fixture.library.content.connections
        rows.forEach { fixture.library.opened($0.connection) }
        let deleted = try #require(rows.first { $0.id == "c1" })

        fixture.relaunch()
        engine.hold(teams: [TeamLibraryFixture.acme(items: [second])])
        engine.hold(scopes: ["personal", TeamLibraryFixture.team])
        try await fixture.start()
        #expect(fixture.purgedRows.isEmpty)

        engine.hold(statuses: [TeamScopeStatusInfo(
            teamId: TeamLibraryFixture.team, lastSyncedMs: 1_700_000_000_000, pullOnly: false, writeForbidden: false, problem: nil
        )])
        await fixture.library.refresh()

        #expect(fixture.purgedRows == [deleted.connection.id])
    }

    @Test("A team is left once the server's answer no longer names it, not while no answer came")
    func leftTeamTakesItsLocalState() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [TeamLibraryFixture.connection("c1", name: "Prod")])])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        let row = try #require(fixture.library.content.connections.first)
        fixture.library.opened(row.connection)

        // As after a sync reset: the core lists no team until the server answers.
        engine.hold(teams: [])
        await fixture.library.refresh()
        #expect(fixture.purgedRows.isEmpty)

        engine.hold(scopes: ["personal"])
        await fixture.library.refresh()
        #expect(fixture.purgedRows == [row.connection.id])
    }

    @Test("A sign-out takes what every opened team connection left here")
    func signOutTakesLocalState() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [TeamLibraryFixture.connection("c1", name: "Prod")])])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        let row = try #require(fixture.library.content.connections.first)
        fixture.library.opened(row.connection)

        let services = fixture.account.services
        _ = await fixture.library.signOut(session: services.access.state.sessionID) { await services.signOut() }

        #expect(fixture.purgedRows == [row.connection.id])
    }

    @Test("Another account's rows go, and this account's stay")
    func anotherAccountsRowsGo() throws {
        let suite = try EphemeralDefaults()
        var purged: Set<UUID> = []
        let ledger = TeamConnectionLedger(defaults: suite.defaults) { purged.formUnion($0) }
        let mine = TeamConnectionLedger.Row(id: UUID(), account: "origin|ann", team: "team_a")
        let theirs = TeamConnectionLedger.Row(id: UUID(), account: "origin|ben", team: "team_a")
        ledger.record(mine)
        ledger.record(theirs)

        ledger.forget { $0.account != "origin|ann" }

        #expect(purged == [theirs.id])
        #expect(ledger.rows == [mine])
    }

    @Test("A sign-out forgets every team secret this Mac opened")
    func signOutForgetsSecrets() async throws {
        let fixture = try await TeamLibraryFixture()
        var forgotten = 0
        let library = TeamLibrary(
            source: fixture.source,
            account: fixture.account.services,
            legacy: fixture.legacy,
            reportDiscarded: { _ in },
            forgetSecrets: { forgotten += 1 }
        )
        library.start()
        try await waitUntil { !library.writableTeams.isEmpty }
        let before = forgotten

        await fixture.account.services.signOut()
        try await waitUntil { library.writableTeams.isEmpty }

        #expect(forgotten > before)
    }
}
