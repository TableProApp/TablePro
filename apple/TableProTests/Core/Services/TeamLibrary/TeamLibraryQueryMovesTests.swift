//
//  TeamLibraryQueryMovesTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct TeamLibraryQueryMovesTests {
    private static let query = TeamLibraryItemRef(kind: .query, id: "q1")

    private static func status(
        _ id: String,
        _ state: QueryMoveStateTag,
        from: QueryPlaceTag = .myQueries,
        to: QueryPlaceTag = .team(teamId: TeamLibraryFixture.team),
        hasSource: Bool = true
    ) -> QueryMoveStatusInfo {
        QueryMoveStatusInfo(
            item: TeamLibraryItemRef(kind: .query, id: id),
            name: "Orders",
            from: from,
            to: to,
            hasSource: hasSource,
            state: state
        )
    }

    private static func request(_ ids: [String] = ["q1"]) -> QueryMoveRequest {
        QueryMoveRequest(
            items: ids.map {
                QueryMoveItem(
                    key: QueryItemKey(kind: .query, id: $0), name: "Orders", folderID: nil, queryCount: 0, connectionIDs: []
                )
            },
            from: .myQueries,
            to: .team(TeamLibraryFixture.team)
        )
    }

    @Test("A move hands this Mac's edits to the core first, and reads the library again after it")
    func moveHandsOverFirst() async throws {
        let fixture = try await TeamLibraryFixture()
        try await fixture.start()
        let destination = fixture.library.destination(TeamLibraryFixture.team)

        let answer = try await fixture.library.moveSavedQueries(Self.request(), as: destination)

        #expect(answer.moved == 1)
        #expect(fixture.engine.moveBook.moves == [
            FakeQueryMoves.Move(from: .myQueries, to: .team(teamId: TeamLibraryFixture.team), toFolder: nil, items: [Self.query])
        ])
        #expect(fixture.savedQueryPushes == 2)
        #expect(fixture.library.moves.running.isEmpty)
    }

    @Test("A move picked in another sign-in is not sent")
    func moveOfAnotherSignIn() async throws {
        let fixture = try await TeamLibraryFixture()
        let before = fixture.library.destination(TeamLibraryFixture.team)
        try await fixture.start()

        await #expect(throws: SavedQueryFailure.library(.signedOut)) {
            try await fixture.library.moveSavedQueries(Self.request(), as: before)
        }
        #expect(fixture.engine.moveBook.moves.isEmpty)
    }

    @Test("What the core answers with a code keeps that code")
    func refusalKeepsItsCode() async throws {
        let fixture = try await TeamLibraryFixture()
        fixture.engine.moveBook.answerMoves(with: .failure(TeamConflictFixture.failure("sync.team_library.pull_only")))
        try await fixture.start()
        let destination = fixture.library.destination(TeamLibraryFixture.team)

        await #expect(throws: SavedQueryFailure.code("sync.team_library.pull_only")) {
            try await fixture.library.moveSavedQueries(Self.request(), as: destination)
        }
    }

    @Test("A publish of everything leaves out what is waiting, blocked or asks, and sends what was refused or came back")
    func publishLeavesOutMoves() async throws {
        let copy = QueryCopyInfo(digest: "d", name: "Orders", query: "select 1", keyword: nil, connectionId: nil)
        let engine = FakeTeamLibraryEngine()
        let ids = (0..<5).map { _ in UUID() }
        engine.moveBook.hold(.success([
            Self.status(ids[0].uuidString.lowercased(), .waiting),
            Self.status(ids[1].uuidString.lowercased(), .blocked(code: "sync.team_library.pull_only")),
            Self.status(ids[2].uuidString.lowercased(), .differs(
                source: copy, target: copy, fields: ["query"],
                sourceChanged: true, targetChanged: true, keepsBoth: false, newerFields: false
            )),
            Self.status(ids[3].uuidString.lowercased(), .refused(code: "too_large", keptBoth: false))
        ]))
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        let favorites = ids.map { SQLFavorite(id: $0, name: "Orders", query: "select 1") }

        _ = try await fixture.library.publishSavedQueries(to: fixture.library.destination(TeamLibraryFixture.team)) {
            SavedQueryList(favorites: favorites)
        }

        let sent = try #require(engine.queryPublishes.first).queries.map { $0.id.lowercased() }
        #expect(sent == [ids[3], ids[4]].map { $0.uuidString.lowercased() })
    }

    @Test("A publish of everything sends nothing when the moves can't be read")
    func publishNeedsTheMoves() async throws {
        let fixture = try await TeamLibraryFixture()
        try await fixture.start()
        fixture.engine.moveBook.hold(.failure(TeamConflictFixture.failure("sync.adapter.store")))

        await #expect(throws: TeamLibraryPublishError.self) {
            _ = try await fixture.library.publishSavedQueries(to: fixture.library.destination(TeamLibraryFixture.team)) {
                SavedQueryList(favorites: [SQLFavorite(name: "Orders", query: "select 1")])
            }
        }
        #expect(fixture.engine.queryPublishes.isEmpty)
    }

    @Test("A publish waits for a move the core hasn't answered yet")
    func publishWaitsForRunningMoves() async throws {
        let fixture = try await TeamLibraryFixture()
        try await fixture.start()
        let gate = AsyncGate()
        fixture.engine.moveBook.holdNextMove(at: gate)
        let destination = fixture.library.destination(TeamLibraryFixture.team)
        let move = Task { try await fixture.library.moveSavedQueries(Self.request(), as: destination) }
        try await waitUntil { fixture.engine.moveBook.moves.count == 1 }
        #expect(fixture.library.moves.isRunning(QueryItemKey(Self.query), in: .myQueries))

        let wait = Task {
            await fixture.library.movesFinished()
            return fixture.library.moves.running.isEmpty
        }
        await gate.open()
        _ = try await move.value

        #expect(await wait.value)
    }

    @Test("A publish reads this Mac's list only once the team's keys exist, so a move that ended meanwhile sends no copy")
    func publishReadsAfterTheKeys() async throws {
        let engine = FakeTeamLibraryEngine()
        engine.encryption.update {
            $0.statuses[TeamLibraryFixture.team] = TeamEncryptionFixtures.status(.sealed, access: .noTeamKey)
        }
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        let moved = SQLFavorite(name: "Moved", query: "select 1")
        let kept = SQLFavorite(name: "Kept", query: "select 2")

        _ = try await fixture.library.publishSavedQueries(to: fixture.library.destination(TeamLibraryFixture.team)) {
            SavedQueryList(favorites: engine.encryption.calls == [.createKeys] ? [kept] : [moved, kept])
        }

        #expect(try #require(engine.queryPublishes.first).queries.map(\.name) == ["Kept"])
    }

    @Test("A move that starts while a publish reads the list makes it read again")
    func publishReadsAgain() async throws {
        let fixture = try await TeamLibraryFixture()
        try await fixture.start()
        let library = try #require(fixture.library)
        let moved = SQLFavorite(name: "Moved", query: "select 1")
        let places: Set<QueryItemPlace> = [QueryItemPlace(key: QueryItemKey(Self.query), place: .myQueries)]
        var reads = 0

        _ = try await library.publishSavedQueries(to: library.destination(TeamLibraryFixture.team)) {
            reads += 1
            guard reads == 1 else { return SavedQueryList() }
            library.beginMove(places)
            Task { library.endMove(places) }
            return SavedQueryList(favorites: [moved])
        }

        #expect(reads == 2)
        #expect(try #require(fixture.engine.queryPublishes.first).queries.isEmpty)
    }

    @Test("An undo that ends while its redo runs leaves the row marked as moving")
    func overlappingMoves() {
        let key = QueryItemKey(Self.query)
        let places: Set<QueryItemPlace> = [QueryItemPlace(key: key, place: .myQueries)]
        var moves = QueryMoveList()

        moves.begin(places)
        moves.begin(places)
        moves.end(places)
        #expect(moves.mark(for: key, in: .myQueries) == .moving)

        moves.end(places)
        #expect(moves.running.isEmpty)
    }

    @Test("Only a team that takes changes takes a move")
    func teamsThatTakeMoves() async throws {
        let engine = FakeTeamLibraryEngine()
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        try await waitUntil { fixture.library.moveTeams.count == 1 }
        #expect(fixture.library.ownedTeamIDs == [TeamLibraryFixture.team])

        engine.hold(statuses: [TeamScopeStatusInfo(
            teamId: TeamLibraryFixture.team, lastSyncedMs: nil, pullOnly: true, writeForbidden: false, problem: nil
        )])
        await fixture.library.refresh()

        #expect(fixture.library.moveTeams.isEmpty)
        #expect(fixture.library.editableTeamIDs.isEmpty)
        #expect(fixture.library.writableTeams.count == 1)
    }

    @Test("An edit of a team's query names it by its own id, with what the person saw when they opened it")
    func editKeepsTheID() async throws {
        let fixture = try await TeamLibraryFixture()
        try await fixture.start()
        let opened = TeamQueryArg(
            id: "q1", name: "Orders", query: "select 1", keyword: nil, folderId: nil, connectionId: nil, sortOrder: 0
        )
        var edited = opened
        edited.query = "select 2"

        let result = try await fixture.library.saveTeamQuery(
            edited, opened: opened, in: fixture.library.destination(TeamLibraryFixture.team)
        )

        #expect(result == .published(1))
        #expect(fixture.engine.moveBook.savedEdits == [TeamQueryEditArg(opened: opened, edited: edited)])
    }

    @Test("The same query in two teams is one row in each")
    func sameIDInTwoTeams() {
        let item = TeamLibraryFixture.item(.query, "q1", ["name": "Orders", "query": "select 1", "sort_order": 0])
        let content = TeamLibraryContent(teams: [
            TeamLibraryFixture.acme(items: [item]),
            TeamLibraryTeamInfo(teamId: "team_beta", name: "Beta", role: .member, canWrite: false, items: [item])
        ])

        #expect(Set(content.queries.map(\.teamID)) == [TeamLibraryFixture.team, "team_beta"])
        #expect(Set(content.queries.map(\.rowID)).count == 2)
    }
}
