//
//  TeamLibraryTests.swift
//  TableProTests
//

import Combine
import Foundation
import os
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct TeamLibraryTests {
    // MARK: - What shows

    @Test("Signed in, the library shows each team's connections and queries, the teams it writes, and the edits not taken")
    func showsWhatTheEngineHolds() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [
            TeamLibraryFixture.connection("C1", name: "Prod"),
            TeamLibraryFixture.item(.folder, "F1", ["name": "Reports", "sort_order": 0]),
            TeamLibraryFixture.item(.query, "q1", ["name": "Orders", "query": "select 1", "folder_client_id": "f1", "sort_order": 0])
        ])])
        engine.hold(unsent: [TeamLibraryFixture.unsent("Orders")])
        let fixture = try await TeamLibraryFixture(engine: engine)

        try await fixture.start()
        try await waitUntil { fixture.library.notUploadedCount == 1 }

        let connections = fixture.library.content.connections.map { $0.id }
        let queries = fixture.library.content.queries.map { "\($0.name) in \($0.folderName ?? "-")" }
        #expect(connections == ["c1"])
        #expect(queries == ["Orders in Reports"])
        #expect(fixture.library.writableTeams == [TeamLibraryTeam(id: TeamLibraryFixture.team, name: "Acme")])
        #expect(fixture.library.teamName(of: TeamLibraryFixture.team) == "Acme")
    }

    @Test("A team query knows who last changed it, or nobody when the pull names no one, and its folder; a conflict names that writer")
    func lastWriterShows() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [
            TeamLibraryFixture.item(.folder, "f1", ["name": "Reports", "sort_order": 0]),
            TeamLibraryFixture.item(.query, "q1", ["name": "Orders", "query": "select 1", "sort_order": 0], updatedBy: "Grace Hopper"),
            TeamLibraryFixture.item(.query, "q2", ["name": "Signups", "query": "select 2", "folder_client_id": "f1", "sort_order": 1], updatedBy: "  ")
        ])])
        engine.set([TeamConflictFixture.conflict("q1", scope: TeamLibraryFixture.team)])
        let fixture = try await TeamLibraryFixture(engine: engine)

        try await fixture.start()
        try await waitUntil { fixture.library.content.queries.count == 2 && fixture.library.conflicts.conflicts.count == 1 }

        let shown = fixture.library.content.queries.map { "\($0.name): \($0.lastWriter ?? "-"), \($0.folderID ?? "-")" }
        #expect(shown.sorted() == ["Orders: Grace Hopper, -", "Signups: -, f1"])
        let conflict = try #require(fixture.library.conflicts.conflicts.first)
        #expect(fixture.library.conflicts.writer(of: conflict.record) == "Grace Hopper")
    }

    @Test("A connection the core read as none is dropped, and one it read shows as the library connection it is")
    func pulledConnectionsShowAsTheCoreReadThem() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [
            TeamLibraryFixture.connection("c1", name: "Hostile", readable: false),
            TeamLibraryFixture.connection("c2", name: "Prod", additionalFields: ["connectTimeoutSeconds": "30"])
        ])])
        let fixture = try await TeamLibraryFixture(engine: engine)

        try await fixture.start()
        try await waitUntil { !fixture.library.content.connections.isEmpty }

        let names = fixture.library.content.connections.map { $0.connection.name }
        #expect(names == ["Prod"])
        let prod = try #require(fixture.library.content.connections.first)
        #expect(prod.connection.type == .postgresql)
        #expect(prod.connection.host == "db.internal")
        #expect(prod.connection.port == 5_432)
        #expect(prod.connection.additionalFields["connectTimeoutSeconds"] == "30")
    }

    @Test("A team's copy takes an id of its own, the same whatever case the team stores the item's id in")
    func teamCopyTakesItsOwnID() throws {
        let item = TeamLibraryFixture.connection("C9", name: "Prod")
        let published = try #require(item.connection.flatMap { UUID(uuidString: $0.connection.id) })

        let upper = try #require(TeamLibraryContent(teams: [TeamLibraryFixture.acme(items: [item])]).connections.first)
        let lower = try #require(TeamLibraryContent(teams: [TeamLibraryFixture.acme(items: [
            TeamLibraryFixture.connection("c9", name: "Prod")
        ])]).connections.first)

        #expect(upper.connection.id != published)
        #expect(upper.connection.id == lower.connection.id)
    }

    @Test("A team that only reads shows its items, and is not a team to publish to")
    func readerTeamIsNotWritable() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(role: .member, canWrite: false, items: [
            TeamLibraryFixture.connection("c1", name: "Prod")
        ])])
        let fixture = try await TeamLibraryFixture(engine: engine)

        fixture.library.start()
        try await waitUntil { !fixture.library.content.connections.isEmpty }

        #expect(fixture.library.writableTeams.isEmpty)
        let destination = fixture.library.destination(TeamLibraryFixture.team)
        await #expect(throws: TeamLibraryPublishError.notWritable) {
            try await fixture.library.publishConnections([DatabaseConnection(name: "Prod")], to: destination)
        }
        #expect(engine.connectionPublishes.isEmpty)
    }

    @Test("A failed read keeps what shows and says why in the header")
    func failedReadKeepsContent() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [TeamLibraryFixture.connection("c1", name: "Prod")])])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()

        engine.endSignIn()
        await fixture.library.refresh()

        let names = fixture.library.content.connections.map { $0.connection.name }
        #expect(names == ["Prod"])
        #expect(fixture.library.status == .failed(.signedOut))
    }

    @Test("A team past its license's grace reads as such, and the last sync's time shows otherwise")
    func statusFromTheTeams() {
        let synced = TeamScopeStatusInfo(teamId: "t1", lastSyncedMs: 1_700_000_000_000, pullOnly: false, writeForbidden: true, problem: nil)
        let lapsed = TeamScopeStatusInfo(teamId: "t2", lastSyncedMs: nil, pullOnly: true, writeForbidden: false, problem: nil)
        let offline = TeamScopeStatusInfo(teamId: "t3", lastSyncedMs: nil, pullOnly: false, writeForbidden: false, problem: "sync.network")

        #expect(TeamLibrary.status(of: [synced]) == .synced(Date(timeIntervalSince1970: 1_700_000_000)))
        #expect(TeamLibrary.status(of: [synced, lapsed]) == .failed(.licenseExpired))
        #expect(TeamLibrary.status(of: [synced, offline]) == .failed(.offline))
        #expect(TeamLibrary.status(of: []) == .idle)
    }

    @Test("The engine's signal reads the library and its conflicts again")
    func signalRefreshes() async throws {
        let fixture = try await TeamLibraryFixture()
        try await fixture.start()

        fixture.engine.hold(teams: [TeamLibraryFixture.acme(items: [TeamLibraryFixture.connection("c9", name: "New")])])
        fixture.engine.set([TeamConflictFixture.conflict(fields: ["query"])])
        fixture.source.signals.send()

        try await waitUntil { fixture.library.content.connections.count == 1 && fixture.library.conflicts.conflicts.count == 1 }
    }

    // A read of the new service while this one is held would wait for the state file it holds (E2E F17).
    @Test("A refresh reads the conflicts from the service it read the teams from, never one opened meanwhile")
    func refreshReadsOneService() async throws {
        let fixture = try await TeamLibraryFixture()
        try await fixture.start()
        let gate = AsyncGate()
        fixture.engine.holdNextTeamRead(at: gate)
        let replacement = FakeTeamLibraryEngine()
        let readsBefore = fixture.engine.reads

        let refreshing = Task { await fixture.library.refresh() }
        await gate.arrived(1)
        fixture.source.current = replacement
        await gate.open()
        await refreshing.value

        #expect(fixture.engine.reads == readsBefore + 1)
        #expect(replacement.reads == 0)
    }

    @Test("Edits to a vault this account lost stay listed under its name until they are discarded, and then a pass runs")
    func keepsWhatALostVaultNeverTook() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [])])
        engine.hold(unsent: [TeamLibraryFixture.unsent("Orders")])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        try await waitUntil { fixture.library.notUploadedCount == 1 }
        #expect(fixture.library.keptEdits.isEmpty)
        #expect(fixture.library.unsentCount(in: TeamLibraryFixture.team) == 1)

        engine.hold(teams: [], unsent: [TeamLibraryFixture.unsent("Orders", state: Self.lost)])
        await fixture.library.refresh()
        await fixture.library.refresh()
        let kept = try #require(fixture.library.keptEdits.first)
        #expect(kept.name == "Acme")
        #expect(kept.changes.map(\.name) == ["Orders"])
        #expect(engine.discards.isEmpty)

        try await fixture.library.copyKept(kept)
        try await fixture.library.copyKept(kept)
        #expect(engine.moveBook.copied == [TeamLibraryItemRef(kind: .query, id: "orders")])
        #expect(fixture.library.copiedKeptEdits == [kept.id])
        #expect(fixture.library.keptEdits == [kept])

        let passes = engine.passes
        try await fixture.library.discardKept(kept.id)
        #expect(fixture.library.keptEdits.isEmpty)
        #expect(engine.passes == passes + 1)
    }

    @Test("Without the only team, and without a plan, its unsent edit stays listed after a restart and can be copied and discarded")
    func keepsWhatTheOnlyTeamNeverTook() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [])])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        engine.hold(teams: [], unsent: [TeamLibraryFixture.unsent("Orders", state: Self.lost)])
        await fixture.account.server.set { $0.features = [] }
        _ = await fixture.account.services.refreshEntitlement()
        try await waitUntil { !fixture.library.keptEdits.isEmpty }

        fixture.relaunch()
        fixture.library.start()
        try await waitUntil { !fixture.library.keptEdits.isEmpty }
        let kept = try #require(fixture.library.keptEdits.first)
        #expect(fixture.library.vaultScopes.isEmpty)
        #expect(fixture.library.status == .idle)
        #expect(kept.name == nil)
        #expect(kept.changes.map(\.name) == ["Orders"])

        try await fixture.library.copyKept(kept)
        #expect(engine.moveBook.copied == [TeamLibraryItemRef(kind: .query, id: "orders")])
        try await fixture.library.discardKept(kept.id)
        #expect(fixture.library.keptEdits.isEmpty)
    }

    private static let lost = UnsentTeamEditTag.refused(code: "sync.team_library.unknown_team")

    @Test("Only queries and folders that are still there can be copied out of kept edits")
    func copyableKeptEdits() throws {
        func edit(_ kind: TeamLibraryKindTag, _ id: String, deletion: Bool = false) -> UnsentTeamEditInfo {
            UnsentTeamEditInfo(
                teamId: "v", item: TeamLibraryItemRef(kind: kind, id: id), name: nil, deletion: deletion,
                state: .refused(code: "sync.team_library.unknown_team")
            )
        }
        let edits = [edit(.query, "q"), edit(.folder, "f"), edit(.connection, "c"), edit(.query, "gone", deletion: true)]
        let kept = try #require(TeamLibraryKeptEdits.list(of: edits, names: [:]).first)
        #expect(kept.name == nil)
        #expect(kept.changes.count == 4)
        #expect(kept.copyable == [QueryItemKey(kind: .query, id: "q"), QueryItemKey(kind: .folder, id: "f")])
    }

    // MARK: - Sign-ins

    @Test("An involuntary sign-out hides the library and its conflicts at once and keeps the data for the same account")
    func involuntarySignOutKeepsTheData() async throws {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [TeamLibraryFixture.connection("c1", name: "Prod")])])
        engine.hold(unsent: [TeamLibraryFixture.unsent("Orders")])
        engine.set([TeamConflictFixture.conflict()])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        try await waitUntil { fixture.library.conflicts.conflicts.count == 1 }

        try await fixture.refuseRefresh()
        try await waitUntil { fixture.library.content == .empty }

        #expect(fixture.library.writableTeams.isEmpty)
        #expect(fixture.library.notUploadedCount == 0)
        #expect(fixture.library.conflicts.conflicts.isEmpty)
        #expect(engine.deletes == 0)
        #expect(engine.discards.isEmpty)

        try await fixture.account.signIn()
        try await waitUntil { fixture.library.notUploadedCount == 1 }
        #expect(fixture.source.keptOwners.last == TeamLibraryFixture.owner)
        #expect(fixture.discarded.isEmpty)
    }

    @Test("Another account's sign-in deletes what the last one left on this Mac and names the edits that went")
    func anotherAccountDeletesTheLastOne() async throws {
        let engine = FakeTeamLibraryEngine()
        engine.hold(unsent: [TeamLibraryFixture.unsent("Orders")])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        try await waitUntil { fixture.library.notUploadedCount == 1 }

        try await fixture.refuseRefresh()
        await fixture.account.server.set { $0.accountID = "acct_other" }
        engine.hold(unsent: [])
        try await fixture.account.signIn()

        try await waitUntil { fixture.discarded == [["Orders"]] }
        let other = TeamLibraryOwnerArg(apiOrigin: TeamLibraryFixture.owner.apiOrigin, accountId: "acct_other")
        #expect(fixture.source.keptOwners == [TeamLibraryFixture.owner, other])
    }

    private func endedPlan() async throws -> TeamLibraryFixture {
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [TeamLibraryFixture.connection("c1", name: "Prod")])])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()

        await fixture.account.server.set { $0.features = [] }
        _ = await fixture.account.services.refreshEntitlement()
        return fixture
    }

    @Test("Once the plan ended the library shows on and takes no change, also after a restart no team has answered yet")
    func endedPlanOnlyReads() async throws {
        let fixture = try await endedPlan()
        try await waitUntil { fixture.library.editableTeamIDs.isEmpty }
        await fixture.library.refresh()
        #expect(fixture.library.content.connections.map(\.connection.name) == ["Prod"])

        fixture.relaunch()
        fixture.library.start()
        try await waitUntil { !fixture.library.content.connections.isEmpty }
        #expect(fixture.library.editableTeamIDs.isEmpty)
        #expect(fixture.library.moveTeams.isEmpty)
        #expect(fixture.library.publishableTeams.isEmpty)
        #expect(fixture.library.isViewOnly(nil))
        #expect(fixture.library.vaultScopes.map(\.isPaused) == [true])
        #expect(fixture.library.status == .failed(.licenseExpired))

        await #expect(throws: TeamLibraryPublishError.failed(.licenseExpired)) {
            try await fixture.library.publishConnections(
                [DatabaseConnection(name: "New", type: .postgresql)],
                to: fixture.library.destination(TeamLibraryFixture.team)
            )
        }
        #expect(fixture.engine.connectionPublishes.isEmpty)

        await fixture.account.server.set { $0.features = ["team_library"] }
        _ = await fixture.account.services.refreshEntitlement()
        try await waitUntil { fixture.library.editableTeamIDs == [TeamLibraryFixture.team] }
        #expect(fixture.library.vaultScopes.map(\.isPaused) == [false])
    }

    @Test("Signed out after the plan ended, or signed in to another account, nothing of the library shows")
    func endedPlanShowsOnlyItsOwner() async throws {
        let fixture = try await endedPlan()
        await fixture.library.refresh()
        try #require(!fixture.library.content.connections.isEmpty)

        try await fixture.refuseRefresh()
        try await waitUntil { fixture.library.content == .empty }
        #expect(fixture.library.vaultScopes.isEmpty)

        fixture.relaunch()
        fixture.library.start()
        await fixture.library.refresh()
        #expect(fixture.library.content == .empty)

        // The core refuses a call for another owner than the one whose data it holds.
        await fixture.account.server.set { $0.accountID = "acct_other" }
        try await fixture.account.signIn()
        let other = TeamLibraryOwnerArg(apiOrigin: TeamLibraryFixture.owner.apiOrigin, accountId: "acct_other")
        try await waitUntil { fixture.source.keptOwners.last == other }
        await fixture.library.refresh()
        #expect(fixture.library.content == .empty)
        #expect(fixture.library.vaultScopes.isEmpty)
        #expect(fixture.library.status == .idle)
    }

    @Test("14 days without an answer hide the library, whatever the last one said, and the next answer shows it again", arguments: [
        [String](), ["team_library"]
    ])
    func tooLongOffline(lastAnswer: [String]) async throws {
        let start = Date()
        let clock = OSAllocatedUnfairLock(initialState: start)
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [TeamLibraryFixture.connection("c1", name: "Prod")])])
        let fixture = try await TeamLibraryFixture(engine: engine, now: { clock.withLock { $0 } })
        try await fixture.start()
        fixture.library.opened(try #require(fixture.library.content.connections.first).connection)
        await fixture.account.server.set { $0.features = lastAnswer }
        _ = await fixture.account.services.refreshEntitlement()
        await fixture.account.server.set { $0.isOffline = true }

        clock.withLock { $0 = start.addingTimeInterval(13 * 24 * 60 * 60) }
        _ = await fixture.account.services.refreshEntitlement()
        fixture.relaunch()
        fixture.library.start()
        try await waitUntil { !fixture.library.content.connections.isEmpty }
        #expect(fixture.library.editableTeamIDs.isEmpty == lastAnswer.isEmpty)

        clock.withLock { $0 = start.addingTimeInterval(15 * 24 * 60 * 60) }
        _ = await fixture.account.services.refreshEntitlement()
        try await waitUntil { fixture.library.content == .empty }
        engine.hold(scopes: ["personal"])
        fixture.relaunch()
        fixture.library.start()
        await fixture.library.refresh()
        #expect(fixture.library.content == .empty)
        #expect(engine.deletes == 0)
        #expect(fixture.purgedRows.isEmpty)

        engine.hold(scopes: ["personal", TeamLibraryFixture.team])
        await fixture.account.server.set { $0.isOffline = false }
        _ = await fixture.account.services.refreshEntitlement()
        try await waitUntil { !fixture.library.content.connections.isEmpty }
        #expect(fixture.library.editableTeamIDs.isEmpty == lastAnswer.isEmpty)
    }

    @Test("A plan that ended while this Mac was offline leaves the library to read until the 14 days are over, also after a restart")
    func endedWhileOffline() async throws {
        let start = Date()
        let clock = OSAllocatedUnfairLock(initialState: start)
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [TeamLibraryFixture.connection("c1", name: "Prod")])])
        let fixture = try await TeamLibraryFixture(engine: engine, now: { clock.withLock { $0 } })
        try await fixture.start()
        await fixture.account.server.set { $0.entitlementLifetime = 4 * 24 * 60 * 60 }
        _ = await fixture.account.services.refreshEntitlement()
        await fixture.account.server.set { $0.isOffline = true }

        clock.withLock { $0 = start.addingTimeInterval(6 * 24 * 60 * 60) }
        _ = await fixture.account.services.refreshEntitlement()
        fixture.relaunch()
        fixture.library.start()
        try await waitUntil { !fixture.library.content.connections.isEmpty }
        #expect(fixture.library.editableTeamIDs.isEmpty)

        clock.withLock { $0 = start.addingTimeInterval(15 * 24 * 60 * 60) }
        _ = await fixture.account.services.refreshEntitlement()
        try await waitUntil { fixture.library.content == .empty }
        #expect(engine.deletes == 0)
    }

    @Test("After the plan ended a team this account left shows nothing, though its unsent edit is kept and listed")
    func endedPlanHidesALeftTeam() async throws {
        let fixture = try await endedPlan()
        fixture.engine.hold(
            teams: [TeamLibraryFixture.acme(role: nil, canWrite: false, items: [TeamLibraryFixture.connection("c1", name: "Prod")])]
        )
        await fixture.library.refresh()
        #expect(fixture.library.content == .empty)
        #expect(fixture.library.vaultScopes.isEmpty)
        #expect(fixture.library.status == .idle)
        #expect(fixture.engine.deletes == 0)
    }

    @Test("A Mac over the device limit shows nothing of the library once its entitlement ran out, since no plan ended")
    func deviceLimitHidesTheLibrary() async throws {
        let start = Date()
        let clock = OSAllocatedUnfairLock(initialState: start)
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [TeamLibraryFixture.connection("c1", name: "Prod")])])
        let fixture = try await TeamLibraryFixture(engine: engine, now: { clock.withLock { $0 } })
        try await fixture.start()
        await fixture.account.server.set { $0.entitlementLifetime = 4 * 24 * 60 * 60 }
        _ = await fixture.account.services.refreshEntitlement()

        await fixture.account.server.set { $0.deviceLimitReached = true }
        _ = await fixture.account.services.refreshEntitlement()
        #expect(!fixture.library.content.connections.isEmpty)

        clock.withLock { $0 = start.addingTimeInterval(6 * 24 * 60 * 60) }
        _ = await fixture.account.services.refreshEntitlement()
        #expect(fixture.account.access.state.answerStands)
        try await waitUntil { fixture.library.content == .empty }
        #expect(engine.deletes == 0)
    }

    @Test("Without Team Library, the personal conflicts TablePro Sync holds still show, so the person can decide them")
    func personalConflictsShowWithoutTeamLibrary() async throws {
        let engine = FakeTeamLibraryEngine(teams: [])
        engine.set([TeamConflictFixture.conflict("c1", kind: "connection", scope: "personal")])
        let fixture = try await TeamLibraryFixture(engine: engine)
        await fixture.account.server.set { $0.features = [] }
        _ = await fixture.account.services.refreshEntitlement()
        fixture.library.start()

        await fixture.library.refresh()

        #expect(fixture.library.content == .empty)
        #expect(fixture.library.conflicts.conflicts.map { $0.record.scope } == ["personal"])

        // Signed out, the engine answers no read, so only the sign-out itself can end what shows.
        engine.failReads(with: TeamConflictFixture.failure("sync.signed_out"))
        await fixture.account.services.signOut()

        try await waitUntil { fixture.library.conflicts.conflicts.isEmpty }
    }

    @Test("A read that answers after the sign-in ended shows nothing of it")
    func lateReadShowsNothing() async throws {
        let engine = FakeTeamLibraryEngine()
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()

        let gate = AsyncGate()
        engine.hold(teams: [TeamLibraryFixture.acme(items: [TeamLibraryFixture.connection("c1", name: "Late")])])
        engine.holdNextTeamRead(at: gate)
        let late = Task { await fixture.library.refresh() }
        await gate.arrived(1)
        try await fixture.refuseRefresh()
        try await waitUntil { fixture.library.writableTeams.isEmpty }
        await gate.open()
        await late.value

        #expect(fixture.library.content == .empty)
    }

    @Test("Quitting asks nothing and drops nothing: the next launch lists the same unsent edits")
    func quitKeepsTheUnsentEdits() async throws {
        let engine = FakeTeamLibraryEngine()
        engine.hold(unsent: [TeamLibraryFixture.unsent("Orders")])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        try await waitUntil { fixture.library.notUploadedCount == 1 }

        fixture.relaunch()
        try await fixture.start()

        try await waitUntil { fixture.library.notUploadedCount == 1 }
        #expect(engine.discards.isEmpty)
        #expect(engine.deletes == 0)
    }

    // MARK: - Publishing

    @Test("Publishing sends each connection as the library record the core stores it as")
    func publishSendsConnections() async throws {
        let fixture = try await TeamLibraryFixture()
        try await fixture.start()
        var prod = DatabaseConnection(name: "Prod", type: .postgresql)
        prod.additionalFields["connectTimeoutSeconds"] = "30"
        let staging = DatabaseConnection(name: "Staging")

        let result = try await fixture.library.publishConnections(
            [prod, staging],
            to: fixture.library.destination(TeamLibraryFixture.team)
        )

        #expect(result == .published(1))
        let sent = try #require(fixture.engine.connectionPublishes.first)
        #expect(sent.team == TeamLibraryFixture.team)
        #expect(sent.connections == [prod, staging].map { LibraryRecordMapping.record($0, keeping: nil) })
        #expect(sent.connections.map { UUID(uuidString: $0.connection.id) } == [prod.id, staging.id])
    }

    @Test("Publishing saved queries sends every query and folder this Mac holds under lowercase ids")
    func publishSendsSavedQueries() async throws {
        let fixture = try await TeamLibraryFixture()
        try await fixture.start()
        let folder = SQLFavoriteFolder(id: UUID(), name: "Reports", parentId: nil, connectionId: nil, sortOrder: 2, createdAt: Date(), updatedAt: Date())
        let orders = TeamLibraryFixture.favorite(name: "Orders", folderID: folder.id)

        _ = try await fixture.library.publishSavedQueries(to: fixture.library.destination(TeamLibraryFixture.team)) {
            SavedQueryList(favorites: [orders], folders: [folder])
        }

        let sent = try #require(fixture.engine.queryPublishes.first)
        #expect(sent.folders == [TeamFolderArg(id: folder.id.uuidString.lowercased(), name: "Reports", parentId: nil, sortOrder: 2)])
        #expect(sent.queries == [TeamQueryArg(
            id: orders.id.uuidString.lowercased(), name: "Orders", query: "SELECT 1", keyword: nil,
            folderId: folder.id.uuidString.lowercased(), connectionId: nil, sortOrder: 0
        )])
    }

    @Test("A publish reads as conflicts, queued for a problem that passes, refused for one that does not, or unchanged")
    func publishResults() throws {
        #expect(try TeamLibrary.result(of: TeamPublishInfo(edits: 2, conflicts: 1, unsent: 1, problem: nil)) == .conflicts(1))
        #expect(try TeamLibrary.result(of: TeamPublishInfo(edits: 2, conflicts: 0, unsent: 2, problem: "sync.network")) == .queued(.offline))
        #expect(try TeamLibrary.result(of: TeamPublishInfo(edits: 0, conflicts: 0, unsent: 0, problem: nil)) == .unchanged)
        #expect(try TeamLibrary.result(of: TeamPublishInfo(edits: 3, conflicts: 0, unsent: 0, problem: nil)) == .published(3))
        #expect(throws: TeamLibraryPublishError.failed(.licenseExpired)) {
            try TeamLibrary.result(of: TeamPublishInfo(edits: 1, conflicts: 0, unsent: 1, problem: "sync.team_library.pull_only"))
        }
    }

    @Test("Every call names the owner of the sign-in shown")
    func callsNameTheShownOwner() async throws {
        let engine = FakeTeamLibraryEngine()
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()

        _ = try await fixture.library.publishConnections(
            [DatabaseConnection(name: "Prod")],
            to: fixture.library.destination(TeamLibraryFixture.team)
        )
        _ = await fixture.library.unsentChanges()
        _ = await fixture.library.signOut(session: fixture.account.access.state.sessionID) {
            [services = fixture.account.services] in await services.signOut()
        }

        #expect(!engine.namedOwners.isEmpty)
        #expect(engine.namedOwners.allSatisfy { $0 == TeamLibraryFixture.owner })
        #expect(engine.deletes == 1)
    }

    @Test("An engine of another owner shows nothing and takes no publish, which reads as signed out")
    func anotherOwnersEngineRefusesEverything() async throws {
        let other = TeamLibraryOwnerArg(apiOrigin: TeamLibraryFixture.owner.apiOrigin, accountId: "acct_other")
        let engine = FakeTeamLibraryEngine(
            teams: [TeamLibraryFixture.acme(items: [TeamLibraryFixture.connection("c1", name: "Theirs")])],
            owner: other
        )
        let fixture = try await TeamLibraryFixture(engine: engine)
        fixture.library.start()
        try await waitUntil { fixture.library.status == .failed(.signedOut) }

        await #expect(throws: TeamLibraryPublishError.self) {
            try await fixture.library.publishConnections(
                [DatabaseConnection(name: "Prod")],
                to: fixture.library.destination(TeamLibraryFixture.team)
            )
        }

        #expect(fixture.library.content == .empty)
        #expect(engine.connectionPublishes.isEmpty)
    }

    @Test("A publish the engine refuses for the role reads as not writable, and one after the sign-in ended as signed out")
    func publishRefusals() async throws {
        let fixture = try await TeamLibraryFixture()
        try await fixture.start()
        let destination = fixture.library.destination(TeamLibraryFixture.team)

        fixture.engine.answerPublishes(with: .failure(TeamConflictFixture.failure("sync.team_library.not_writable")))
        await #expect(throws: TeamLibraryPublishError.notWritable) {
            try await fixture.library.publishConnections([DatabaseConnection(name: "Prod")], to: destination)
        }

        fixture.engine.endSignIn()
        await #expect(throws: TeamLibraryPublishError.failed(.signedOut)) {
            try await fixture.library.publishConnections([DatabaseConnection(name: "Prod")], to: destination)
        }
    }

    // MARK: - Try Again

    @Test("Try Again after a failed sync runs a pass and reads the library again")
    func tryAgainRunsAPass() async throws {
        let engine = FakeTeamLibraryEngine()
        engine.hold(statuses: [Self.status(problem: "sync.network")])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        #expect(fixture.library.status == .failed(.offline))

        engine.hold(statuses: [Self.status(problem: nil)])
        await fixture.library.sync()

        #expect(engine.passes == 1)
        #expect(fixture.library.status == .synced(Date(timeIntervalSince1970: 1_700_000_000)))

        await fixture.library.sync()
        #expect(engine.passes == 1)
    }

    @Test("A sync tried again that fails says why again")
    func tryAgainThatFails() async throws {
        let engine = FakeTeamLibraryEngine()
        engine.hold(statuses: [Self.status(problem: "sync.network")])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()

        engine.answerPasses(with: TeamConflictFixture.failure("sync.server"))
        await fixture.library.sync()

        #expect(engine.passes == 1)
        #expect(fixture.library.status == .failed(.server))
    }

    private static func status(problem: String?) -> TeamScopeStatusInfo {
        TeamScopeStatusInfo(
            teamId: "t1", lastSyncedMs: 1_700_000_000_000, pullOnly: false, writeForbidden: false, problem: problem
        )
    }

    // MARK: - Sign Out

    @Test("Upload runs a pass and lists what the team still has not taken, with why")
    func uploadListsWhatIsLeft() async throws {
        let engine = FakeTeamLibraryEngine()
        engine.hold(unsent: [
            TeamLibraryFixture.unsent("Orders"),
            TeamLibraryFixture.unsent("Huge", state: .refused(code: "too_large"))
        ])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()

        let answer = await fixture.library.upload()

        #expect(engine.passes == 1)
        #expect((try? answer.unsent.get())?.names == [TeamLibraryUnsentChanges.refused("Huge", because: .refused)])
        #expect(answer.failure != nil)
    }

    @Test("Upload blames no connection for edits to a team this account lost")
    func uploadLeavesLostEdits() async throws {
        let engine = FakeTeamLibraryEngine()
        engine.hold(unsent: [TeamLibraryFixture.unsent("Orders"), TeamLibraryFixture.unsent("Old", state: Self.lost)])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        #expect((try? await fixture.library.unsentChanges().get())?.areAllLost == false)

        let answer = await fixture.library.upload()

        let left = try answer.unsent.get()
        #expect(left.names == [TeamLibraryUnsentChanges.refused("Old", because: .unreadable)])
        #expect(left.areAllLost)
        #expect(answer.failure == nil)
    }

    @Test("Sign Out lists the edits the engine holds once the plan ended")
    func signOutListsEditsOfAnEndedPlan() async throws {
        let engine = FakeTeamLibraryEngine()
        engine.hold(unsent: [TeamLibraryFixture.unsent("Orders")])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        await fixture.account.server.set { $0.features = [] }
        _ = await fixture.account.services.refreshEntitlement()
        try await waitUntil { fixture.library.editableTeamIDs.isEmpty }

        #expect((try? await fixture.library.unsentChanges().get())?.names == ["Orders"])

        engine.failUnsentReads(with: TeamConflictFixture.failure("sync.state.io"))
        #expect((try? await fixture.library.unsentChanges().get()) == nil)
    }

    @Test("Sign Out deletes the account's Team Library data once signed out, through the service of that sign-in")
    func signOutDeletesTheData() async throws {
        let engine = FakeTeamLibraryEngine()
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()

        let deleted = await fixture.library.signOut(session: fixture.account.access.state.sessionID) {
            [services = fixture.account.services] in
            engine.endSignIn()
            await services.signOut()
        }

        #expect(deleted == true)
        #expect(engine.deletes == 1)
        #expect(!fixture.account.access.state.isSignedIn)
    }

    @Test("A delete that fails after Sign Out says so")
    func failedDeleteSaysSo() async throws {
        let engine = FakeTeamLibraryEngine()
        engine.failDeletes(with: TeamConflictFixture.failure("sync.team_library.delete_failed"))
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()

        let deleted = await fixture.library.signOut(session: fixture.account.access.state.sessionID) {
            [services = fixture.account.services] in await services.signOut()
        }

        #expect(deleted == false)
    }

    @Test("A Sign Out for a sign-in that already ended signs nothing out and deletes nothing")
    func staleSignOutDoesNothing() async throws {
        let fixture = try await TeamLibraryFixture()
        try await fixture.start()
        var signedOut = false

        let deleted = await fixture.library.signOut(session: "a sign-in that ended") { signedOut = true }

        #expect(deleted == nil)
        #expect(!signedOut)
        #expect(fixture.engine.deletes == 0)
    }

    @Test("Each unsent edit is named, with why when the team refused it or changed it since")
    func unsentNames() {
        #expect(TeamLibrary.name(of: TeamLibraryFixture.unsent("Orders")) == "Orders")
        #expect(TeamLibrary.name(of: TeamLibraryFixture.unsent("Orders", state: .conflict)) == TeamLibraryUnsentChanges.conflicted("Orders"))
        #expect(TeamLibrary.name(of: TeamLibraryFixture.unsent("Orders", state: .refused(code: "role")))
            == TeamLibraryUnsentChanges.refused("Orders", because: .writeForbidden))
        let unnamed = UnsentTeamEditInfo(
            teamId: TeamLibraryFixture.team, item: TeamLibraryItemRef(kind: .folder, id: "f1"), name: nil, deletion: true, state: .pending
        )
        #expect(TeamLibrary.name(of: unnamed) == "f1")
    }
}
