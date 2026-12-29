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

    private static func save(_ query: String = "select 2", through library: TeamLibrary) async -> TeamQuerySaving.Outcome {
        var edited = origin.argument
        edited.query = query
        return await TeamQuerySaving.save(edited, origin: origin, through: library, note: { _ in })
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
        (UnsentTeamEditTag.refused(code: "too_large"), TeamQuerySaving.Outcome.failed("This item is too large for the team library."))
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

    @Test("A query that left the team is told apart, whether this Mac knows it or the core says so")
    func gone() async throws {
        let reason = "This item isn't there anymore. Someone may have moved or deleted it."
        let known = try await Self.fixture(TeamLibraryFixture.acme())
        try await known.start()
        #expect(await Self.save(through: known.library) == .gone(reason))
        #expect(known.engine.moveBook.savedEdits.isEmpty)

        let refused = try await Self.fixture()
        refused.engine.moveBook.answerSaves(with: .failure(TeamConflictFixture.failure("sync.team_library.item_gone")))
        try await refused.start()
        #expect(await Self.save(through: refused.library) == .gone(reason))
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
