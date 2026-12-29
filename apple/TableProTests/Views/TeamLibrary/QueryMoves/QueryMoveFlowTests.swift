//
//  QueryMoveFlowTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct QueryMoveFlowTests {
    @MainActor
    private final class Asked {
        var confirms = true
        var chooses = true
        var questions: [(title: String, message: String)] = []
        var failures: [(title: String, message: String)] = []
        var notes: [TeamLibraryPublishing.Message] = []

        var presenter: QueryMoveFlow.Presenter {
            QueryMoveFlow.Presenter(
                confirm: { title, message, _, _ in
                    self.questions.append((title, message))
                    return self.confirms
                },
                choose: { title, message, _, _ in
                    self.questions.append((title, message))
                    return self.chooses
                },
                fail: { title, message, _ in self.failures.append((title, message)) },
                note: { self.notes.append($0) }
            )
        }
    }

    private static let team = QueryPlace.team(TeamLibraryFixture.team)

    private static func status(of entry: QueryMoveEntry) -> QueryMoveStatusInfo {
        QueryMoveStatusInfo(
            item: entry.item.reference,
            name: entry.name,
            from: entry.from.tag,
            to: entry.to.tag,
            hasSource: entry.hasSource,
            state: entry.state
        )
    }

    private static func request(_ items: [QueryMoveItem] = [QueryMoveFixture.item("q1")]) -> QueryMoveRequest {
        QueryMoveRequest(items: items, from: .myQueries, to: team)
    }

    private static func setUp(_ asked: Asked) async throws -> (fixture: TeamLibraryFixture, flow: QueryMoveFlow) {
        let fixture = try await TeamLibraryFixture()
        try await fixture.start()
        return (fixture, QueryMoveFlow(library: fixture.library, presenter: asked.presenter))
    }

    @Test("A move asks once and says who gains and loses the query")
    func moveAsks() async throws {
        let asked = Asked()
        let (fixture, flow) = try await Self.setUp(asked)

        await flow.move(Self.request(), shownConnectionID: nil, undoManager: nil, window: nil)

        #expect(asked.questions.map(\.title) == ["Move “Orders” to Acme?"])
        #expect(asked.questions.map(\.message) == [
            "Everyone in Acme can see it, and editors can change it. It leaves My Queries."
        ])
        #expect(fixture.engine.moveBook.moves.count == 1)
        #expect(asked.failures.isEmpty)
    }

    @Test("Cancel moves nothing and leaves nothing to undo")
    func declined() async throws {
        let asked = Asked()
        asked.confirms = false
        let (fixture, flow) = try await Self.setUp(asked)
        let undoManager = UndoManager()

        await flow.move(Self.request(), shownConnectionID: nil, undoManager: undoManager, window: nil)

        #expect(fixture.engine.moveBook.moves.isEmpty)
        #expect(!undoManager.canUndo)
    }

    @Test("Undo moves it back to its folder without asking, and Redo moves it again")
    func undoAndRedo() async throws {
        let asked = Asked()
        let (fixture, flow) = try await Self.setUp(asked)
        let undoManager = UndoManager()
        undoManager.groupsByEvent = false
        let book = fixture.engine.moveBook

        await flow.move(
            Self.request([QueryMoveFixture.item("q1", folder: "f1")]),
            shownConnectionID: nil,
            undoManager: undoManager,
            window: nil
        )
        #expect(undoManager.undoActionName == "Move to Acme")

        undoManager.undo()
        try await waitUntil { book.moves.count == 2 }
        #expect(book.moves.last == FakeQueryMoves.Move(
            from: .team(teamId: TeamLibraryFixture.team),
            to: .myQueries,
            toFolder: "f1",
            items: [TeamLibraryItemRef(kind: .query, id: "q1")]
        ))
        #expect(undoManager.canRedo)

        try await waitUntil { fixture.library.moves.running.isEmpty }
        undoManager.redo()
        try await waitUntil { book.moves.count == 3 }
        #expect(book.moves.last?.to == .team(teamId: TeamLibraryFixture.team))
        #expect(undoManager.canUndo)
        #expect(asked.questions.count == 1)
    }

    @Test("A refused query is named with the reason, and only what moved can be undone")
    func refused() async throws {
        let asked = Asked()
        let (fixture, flow) = try await Self.setUp(asked)
        fixture.engine.moveBook.answerMoves(with: .success(QueryMoveInfo(
            moved: 0,
            waiting: 0,
            refused: [RefusedQueryMoveInfo(item: TeamLibraryItemRef(kind: .query, id: "Q1"), code: "too_large")],
            keptBoth: [],
            problem: nil
        )))
        let undoManager = UndoManager()

        await flow.move(Self.request(), shownConnectionID: nil, undoManager: undoManager, window: nil)

        #expect(asked.failures.map(\.title) == ["Couldn't Move “Orders”"])
        #expect(asked.failures.map(\.message) == ["This item is too large for the team library."])
        #expect(!undoManager.canUndo)
    }

    @Test("A move that waits says why and can still be undone")
    func waiting() async throws {
        let asked = Asked()
        let (fixture, flow) = try await Self.setUp(asked)
        fixture.engine.moveBook.answerMoves(with: .success(QueryMoveInfo(
            moved: 0, waiting: 1, refused: [], keptBoth: [], problem: "sync.locked"
        )))
        let undoManager = UndoManager()

        await flow.move(Self.request(), shownConnectionID: nil, undoManager: undoManager, window: nil)

        #expect(asked.notes.map(\.title) == ["Not Moved Yet"])
        #expect(asked.failures.isEmpty)
        #expect(undoManager.canUndo)
    }

    @Test("A query of another connection says where it went when it comes out of a team")
    func otherConnection() async throws {
        let asked = Asked()
        let (_, flow) = try await Self.setUp(asked)
        let shown = UUID()
        let items = [QueryMoveFixture.item("q1", connections: ["another"])]

        await flow.move(
            QueryMoveRequest(items: items, from: Self.team, to: .myQueries),
            shownConnectionID: shown,
            undoManager: nil,
            window: nil
        )

        #expect(asked.notes == [QueryMoveText.movedToOtherConnectionNotice])
    }

    @Test("Nothing says a query of another connection arrived while it waits or was kept twice", arguments: [
        QueryMoveInfo(moved: 0, waiting: 1, refused: [], keptBoth: [], problem: "sync.locked"),
        QueryMoveInfo(moved: 1, waiting: 0, refused: [], keptBoth: [TeamLibraryItemRef(kind: .query, id: "q2")], problem: nil)
    ])
    func unsettledMove(answer: QueryMoveInfo) async throws {
        let asked = Asked()
        let (fixture, flow) = try await Self.setUp(asked)
        fixture.engine.moveBook.answerMoves(with: .success(answer))
        let items = [
            QueryMoveFixture.item("q1", connections: ["another"]), QueryMoveFixture.item("q2", connections: ["another"])
        ]

        await flow.move(
            QueryMoveRequest(items: items, from: Self.team, to: .myQueries),
            shownConnectionID: UUID(),
            undoManager: nil,
            window: nil
        )

        #expect(asked.notes.map(\.title) == [answer.waiting > 0 ? "Not Moved Yet" : "Kept in Both Places"])
    }

    @Test("A copy says it shows with its own connection when that isn't the window's, also inside a folder", arguments: [
        TeamLibraryItemRef(kind: .query, id: "q1"), TeamLibraryItemRef(kind: .folder, id: "f1")
    ])
    func copyOfAnotherConnection(item: TeamLibraryItemRef) async throws {
        let asked = Asked()
        let connection = UUID()
        let fields: [String: Any] = [
            "name": "Orders", "query": "select 1", "sort_order": 0, "folder_client_id": "f1",
            "connection_client_id": connection.uuidString.lowercased()
        ]
        let engine = FakeTeamLibraryEngine(teams: [TeamLibraryFixture.acme(items: [
            TeamLibraryFixture.item(.folder, "f1", ["name": "Reports", "sort_order": 0]),
            TeamLibraryFixture.item(.query, "q1", fields)
        ])])
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        let flow = QueryMoveFlow(library: fixture.library, presenter: asked.presenter)

        await flow.copyToMyQueries(
            [QueryItemKey(item)], teamID: TeamLibraryFixture.team, shownConnectionID: connection, window: nil
        )
        #expect(asked.notes.isEmpty)

        await flow.copyToMyQueries([QueryItemKey(item)], teamID: TeamLibraryFixture.team, shownConnectionID: UUID(), window: nil)
        #expect(asked.notes == [QueryMoveText.copiedToOtherConnectionNotice])
    }

    @Test("Stop Trying isn't offered for a cancel that failed, that finished, or that belongs to an earlier move")
    func cancelStartsOver() async throws {
        let asked = Asked()
        let (fixture, flow) = try await Self.setUp(asked)
        let book = fixture.engine.moveBook
        let entry = QueryMoveFixture.entry("q1", .blocked(code: "sync.locked"), to: Self.team)
        book.hold(.success([Self.status(of: entry)]))

        book.answerAnswers(with: .failure(TeamConflictFixture.failure("sync.network")))
        await flow.cancel(entry, window: nil)
        book.answerAnswers(with: .success(false))
        await flow.showStatus(of: entry, window: nil)
        #expect(book.dismissed.isEmpty)

        await flow.move(Self.request(), shownConnectionID: nil, undoManager: nil, window: nil)
        await flow.showStatus(of: entry, window: nil)
        #expect(book.dismissed.isEmpty)

        book.hold(.success([]))
        await flow.cancel(entry, window: nil)
        await flow.showStatus(of: entry, window: nil)
        #expect(book.dismissed.isEmpty)
    }

    @Test("Cancel Move keeps the copy it started from; a second one that still can't stops trying")
    func cancelThenStop() async throws {
        let asked = Asked()
        let (fixture, flow) = try await Self.setUp(asked)
        let entry = QueryMoveFixture.entry("q1", .blocked(code: "sync.locked"), to: Self.team)
        fixture.engine.moveBook.hold(.success([Self.status(of: entry)]))

        await flow.showStatus(of: entry, window: nil)
        #expect(fixture.engine.moveBook.answers.map(\.copy) == [.source])
        #expect(fixture.engine.moveBook.dismissed.isEmpty)

        await flow.showStatus(of: entry, window: nil)
        #expect(fixture.engine.moveBook.answers.count == 1)
        #expect(fixture.engine.moveBook.dismissed == [TeamLibraryItemRef(kind: .query, id: "q1")])
    }

    @Test("A move that is over is read once, then cleared")
    func overMoves() async throws {
        let asked = Asked()
        let (fixture, flow) = try await Self.setUp(asked)

        await flow.showStatus(of: QueryMoveFixture.entry("q1", .cameBack, to: Self.team), window: nil)

        #expect(asked.failures.map(\.title) == ["“Orders” Was Put Back"])
        #expect(fixture.engine.moveBook.dismissed.count == 1)
    }

    @Test("An answer about copies that changed asks to look again, without an error")
    func answerOfChangedCopies() async throws {
        let asked = Asked()
        let (fixture, flow) = try await Self.setUp(asked)
        fixture.engine.moveBook.answerAnswers(with: .failure(TeamConflictFixture.failure("sync.changed")))
        let entry = QueryMoveFixture.entry("q1", QueryMoveFixture.differs(), to: Self.team)

        let isSettled = await flow.answer(
            entry, seen: QueryMoveSeenArg(source: "s", target: "t"), keeping: .target, window: nil
        )

        #expect(!isSettled)
        #expect(asked.failures.isEmpty)
    }

    // MARK: - Texts

    @Test("A folder says how many queries go with it", arguments: [
        ([QueryMoveFixture.item("f1", .folder, name: "Reports", count: 12)], "12 queries go with the folder."),
        ([QueryMoveFixture.item("f1", .folder, name: "Reports", count: 1)], "1 query goes with the folder.")
    ])
    func folderText(items: [QueryMoveItem], sentence: String) {
        let names = QueryMoveText.Names { _ in "Acme" }
        let text = QueryMoveText.consequence(Self.request(items), createsKeys: false, names: names)

        #expect(text.hasSuffix(sentence))
    }

    @Test("Someone who isn't the owner is sent to the owner for keys, and everyone reads words about a move")
    func reasonsFitTheReader() {
        let owner = QueryMoveText.reason(code: "sync.team_library.no_team_key", isOwner: true)
        let editor = QueryMoveText.reason(code: "sync.team_library.no_team_key", isOwner: false)

        #expect(owner == "This team has no keys yet. Create them on the team's page.")
        #expect(editor == "Ask the owner of this team to create its keys.")
        #expect(QueryMoveText.reason(code: "sync.seat_required", isOwner: true) == "You need a seat on this team to change its library.")
    }

    @Test("Keeping one says when the other place keeps its copy too")
    func questionNotes() throws {
        let names = QueryMoveText.Names { _ in "Acme" }
        let entry = QueryMoveFixture.entry("q1", QueryMoveFixture.differs(keepsBoth: true))
        let question = try #require(QueryMoveQuestion(entry, names: names))

        #expect(question.source.place == "My Queries")
        #expect(question.target.place == "Acme")
        #expect(question.notes == ["If you keep the one in My Queries, Acme keeps its copy too."])
        #expect(QueryMoveQuestion(QueryMoveFixture.entry("q1", .waiting), names: names) == nil)
    }
}
