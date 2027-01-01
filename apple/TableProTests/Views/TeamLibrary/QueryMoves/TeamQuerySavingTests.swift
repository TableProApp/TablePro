//
//  TeamQuerySavingTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct TeamQuerySavingTests {
    private static let origin = TeamQueryOrigin(QueryMoveFixture.teamQuery("q1", team: TeamLibraryFixture.team))

    private static func held(_ query: String = "select 1") -> TeamLibraryItemInfo {
        TeamLibraryFixture.item(.query, "q1", ["name": "Orders", "query": query, "sort_order": 0])
    }

    private static func save(
        _ query: String = "select 2",
        after refused: TeamQueryArg? = nil,
        through library: TeamLibrary
    ) async -> TeamQuerySaving.Outcome {
        var edited = origin.argument
        edited.query = query
        return await TeamQuerySaving.save(edited, origin: origin, refused: refused, through: library, note: { _ in })
    }

    private static func fixture(_ team: TeamLibraryTeamInfo = TeamLibraryFixture.acme(items: [held()])) async throws -> TeamLibraryFixture {
        try await TeamLibraryFixture(engine: FakeTeamLibraryEngine(teams: [team]))
    }

    private static func answer(edits: UInt32 = 0, conflicts: UInt32 = 0, unsent: UInt32 = 0, problem: String? = nil) -> TeamPublishInfo {
        TeamPublishInfo(edits: edits, conflicts: conflicts, unsent: unsent, problem: problem)
    }

    @Test("A save the core has nothing to do for counts as saved only when the team took the last one", arguments: [
        (nil, TeamQuerySaving.Outcome.saved),
        (UnsentTeamEditTag.pending, TeamQuerySaving.Outcome.saved),
        (UnsentTeamEditTag.conflict, TeamQuerySaving.Outcome.conflicts),
        (UnsentTeamEditTag.refused(code: "too_large"), TeamQuerySaving.Outcome.refused("This item is too large for the team library."))
    ] as [(UnsentTeamEditTag?, TeamQuerySaving.Outcome)])
    func unchanged(state: UnsentTeamEditTag?, outcome: TeamQuerySaving.Outcome) async throws {
        let fixture = try await Self.fixture()
        fixture.engine.hold(unsent: state.map { [TeamLibraryFixture.unsent("Q1", state: $0)] } ?? [])
        fixture.engine.moveBook.answerSaves(with: .success(Self.answer()))
        try await fixture.start()

        #expect(await Self.save(through: fixture.library) == outcome)
    }

    @Test("A save of a field an open conflict asks about opens the conflicts")
    func inConflict() async throws {
        let fixture = try await Self.fixture()
        fixture.engine.moveBook.answerSaves(with: .failure(TeamConflictFixture.failure("sync.team_library.in_conflict")))
        try await fixture.start()

        #expect(await Self.save(through: fixture.library) == .conflicts)
    }

    @Test("A query that moved away is gone, and a change of one a teammate deleted asks which to keep", arguments: [
        (FakeQueryMoves.Departure.moved, TeamQuerySaving.Outcome.gone(
            "This item isn't there anymore. Someone may have moved or deleted it."
        )),
        (FakeQueryMoves.Departure.deleted, TeamQuerySaving.Outcome.conflicts),
        (FakeQueryMoves.Departure(isPublished: true, isInMyQueries: true), TeamQuerySaving.Outcome.conflicts),
        (FakeQueryMoves.Departure(isPublished: true, isInMyQueries: true, isInAnotherTeam: true), TeamQuerySaving.Outcome.gone(
            "This item isn't there anymore. Someone may have moved or deleted it."
        ))
    ])
    func departed(departure: FakeQueryMoves.Departure, outcome: TeamQuerySaving.Outcome) async throws {
        let fixture = try await Self.fixture(TeamLibraryFixture.acme())
        fixture.engine.moveBook.depart("q1", departure)
        try await fixture.start()

        #expect(await Self.save(through: fixture.library) == outcome)
    }

    @Test("When the unsent changes can't be read, a save the core has nothing to do for isn't called saved")
    func unknownHold() async throws {
        let fixture = try await Self.fixture()
        fixture.engine.failUnsentReads(with: TeamConflictFixture.failure("sync.state.integrity"))
        fixture.engine.moveBook.answerSaves(with: .success(Self.answer()))
        try await fixture.start()

        #expect(await Self.save(through: fixture.library) == .refused(TeamLibraryPublishing.failureText(.stateUnreadable)))
    }

    @Test("A save the team took is saved, also when the list of unsent changes can't be read after it")
    func savedThoughTheListFails() async throws {
        let fixture = try await Self.fixture()
        fixture.engine.failUnsentReads(with: TeamConflictFixture.failure("sync.state.integrity"))
        try await fixture.start()

        #expect(await Self.save(through: fixture.library) == .saved)
    }

    @Test("After a refusal the next save starts from the refused text this Mac holds, also when the list of unsent changes can't be read", arguments: [
        true, false
    ])
    func saveAfterARefusal(readsList: Bool) async throws {
        let refused = TeamLibraryFixture.item(.query, "q1", ["name": "All orders", "query": "select 2", "sort_order": 0])
        let fixture = try await Self.fixture(TeamLibraryFixture.acme(items: [refused]))
        fixture.engine.hold(unsent: [TeamLibraryFixture.unsent("q1", state: .refused(code: "too_large"))])
        if !readsList {
            fixture.engine.failUnsentReads(with: TeamConflictFixture.failure("sync.state.integrity"))
        }
        try await fixture.start()
        var sentFirst = Self.origin.argument
        sentFirst.query = "select 2"

        #expect(await Self.save("select 3", after: sentFirst, through: fixture.library) == .saved)

        let sent = try #require(fixture.engine.moveBook.savedEdits.first)
        #expect(sent.opened?.query == "select 2")
        #expect(sent.edited.query == "select 3")
        // The same in both, so the team's own name stays.
        #expect(sent.opened?.name == "Orders")
        #expect(sent.edited.name == "Orders")
    }

    @Test("A teammate's text nobody saw here is never what a save starts from, after a refusal or a discarded edit", arguments: [
        [TeamLibraryFixture.unsent("q1", state: .refused(code: "too_large"))], []
    ])
    func unseenText(unsent: [UnsentTeamEditInfo]) async throws {
        let held = TeamLibraryFixture.item(.query, "q1", ["name": "Too long", "query": "select 9", "sort_order": 0])
        let fixture = try await Self.fixture(TeamLibraryFixture.acme(items: [held]))
        fixture.engine.hold(unsent: unsent)
        try await fixture.start()
        var refused = Self.origin.argument
        refused.name = "Too long"
        refused.query = "select 2"

        _ = await Self.save("select 3", after: refused, through: fixture.library)

        let sent = try #require(fixture.engine.moveBook.savedEdits.first)
        #expect(sent.opened?.query == "select 1")
        #expect(sent.opened?.name == "Too long")
    }

    @Test("After a refusal nothing is sent until the library was read again, so the save starts from what it holds")
    func refusalThenUnreadLibrary() async throws {
        let fixture = try await Self.fixture()
        try await fixture.start()
        let book = fixture.engine.moveBook
        book.answerSaves(with: .success(Self.answer(unsent: 1, problem: "too_large")))
        fixture.engine.hold(teams: [TeamLibraryFixture.acme(items: [Self.held("select 2")])])
        fixture.engine.failTeamReads(with: TeamConflictFixture.failure("sync.state.integrity"))
        guard case .refused = await Self.save("select 2", through: fixture.library) else {
            Issue.record("The refused save wasn't told apart")
            return
        }
        var refused = Self.origin.argument
        refused.query = "select 2"

        #expect(await Self.save("select 3", after: refused, through: fixture.library)
            == .failed(TeamLibraryPublishing.failureText(.stateUnreadable)))
        #expect(book.savedEdits.count == 1)

        fixture.engine.failTeamReads(with: nil)
        _ = await Self.save("select 3", after: refused, through: fixture.library)
        #expect(book.savedEdits.map(\.opened?.query) == ["select 1", "select 2"])
    }

    @Test("Edit… can take back a field the team refused")
    func sheetTakesBackARefusedField() async throws {
        let held = TeamLibraryFixture.item(.query, "q1", ["name": "Too long", "query": "select 1", "sort_order": 0])
        let fixture = try await Self.fixture(TeamLibraryFixture.acme(items: [held]))
        fixture.engine.hold(unsent: [TeamLibraryFixture.unsent("q1", state: .refused(code: "too_large"))])
        try await fixture.start()
        var refused = Self.origin.argument
        refused.name = "Too long"

        _ = await TeamQuerySaving.save(
            Self.origin.argument, origin: Self.origin, refused: refused, through: fixture.library, note: { _ in }
        )

        let sent = try #require(fixture.engine.moveBook.savedEdits.first)
        #expect(sent.opened?.name == "Too long")
        #expect(sent.edited.name == "Orders")
    }

    @Test("Two blocked saves share one read of the library")
    func blockedSavesShareARead() async throws {
        let fixture = try await Self.fixture(TeamLibraryFixture.acme(role: .member, canWrite: false, items: [Self.held()]))
        let library = try #require(fixture.library)
        library.start()
        try await waitUntil { library.isContentCurrent }
        let before = fixture.engine.teamReads
        let gate = AsyncGate()
        fixture.engine.holdNextTeamRead(at: gate)

        let first = Task { await library.saveBlock(of: TeamLibraryFixture.team) }
        let second = Task { await library.saveBlock(of: TeamLibraryFixture.team) }
        await gate.arrived(1)
        await gate.open()

        #expect(await first.value == .viewer)
        #expect(await second.value == .viewer)
        #expect(fixture.engine.teamReads == before + 1)
    }

    @Test("A save before the library was read reads it first")
    func saveBeforeTheFirstRead() async throws {
        let fixture = try await Self.fixture()
        let gate = AsyncGate()
        fixture.engine.holdNextTeamRead(at: gate)
        fixture.library.start()
        await gate.arrived(1)
        #expect(fixture.library.writableTeams.isEmpty)

        #expect(await Self.save(through: fixture.library) == .saved)
        await gate.open()
    }

    @Test("Someone signed out, without a seat, or who only views reads which one it is")
    func blockedSaves() async throws {
        let signedOut = try await TeamLibraryFixture(signedIn: false)
        signedOut.library.start()
        #expect(await Self.save(through: signedOut.library) == .failed("Sign in to your TablePro account to save this query."))

        let left = FakeTeamLibraryEngine(teams: [])
        let noSeat = try await TeamLibraryFixture(engine: left)
        noSeat.library.start()
        #expect(await Self.save(through: noSeat.library) == .failed("You need a seat on this team to save this query."))

        let viewer = try await Self.fixture(TeamLibraryFixture.acme(role: .member, canWrite: false, items: [Self.held()]))
        viewer.library.start()
        #expect(await Self.save(through: viewer.library) == .failed("You can view this query, not change it."))

        let paused = try await Self.fixture()
        paused.engine.hold(statuses: [TeamScopeStatusInfo(
            teamId: TeamLibraryFixture.team, lastSyncedMs: nil, pullOnly: true, writeForbidden: false, problem: nil
        )])
        paused.library.start()
        guard case .failed(let reason) = await Self.save(through: paused.library) else {
            Issue.record("A team whose plan ended took a save")
            return
        }
        #expect(reason.contains("until it's renewed"))
        #expect(paused.engine.moveBook.savedEdits.isEmpty)
    }

    @Test("What the core plans nothing for is found under the item's own team only")
    func holdIsPerTeam() async throws {
        let fixture = try await Self.fixture()
        fixture.engine.hold(unsent: [TeamLibraryFixture.unsent("q1", state: .conflict)])
        try await fixture.start()

        #expect(fixture.library.hold(teamID: TeamLibraryFixture.team, queryID: "Q1") == .conflict)
        #expect(fixture.library.hold(teamID: "team_beta", queryID: "q1") == nil)
        #expect(fixture.library.hold(teamID: TeamLibraryFixture.team, queryID: "q2") == nil)
    }
}
