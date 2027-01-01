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

    private static let answeredMove = QueryMoveInfo(moved: 1, waiting: 0, refused: [], keptBoth: [], problem: nil)

    private static func undoManager() -> UndoManager {
        let manager = UndoManager()
        manager.groupsByEvent = false
        return manager
    }

    @Test("An undo that fails can be undone again before the move under it, and leaves nothing to redo")
    func failedUndo() async throws {
        let asked = Asked()
        let (fixture, flow) = try await Self.setUp(asked)
        let undoManager = Self.undoManager()
        let book = fixture.engine.moveBook
        for id in ["q1", "q2"] {
            await flow.move(Self.request([QueryMoveFixture.item(id)]), shownConnectionID: nil, undoManager: undoManager, window: nil)
        }

        book.answerMoves(with: .failure(TeamConflictFixture.failure("sync.network")))
        undoManager.undo()
        try await waitUntil { asked.failures.count == 1 && !undoManager.canRedo }

        book.answerMoves(with: .success(Self.answeredMove))
        undoManager.undo()
        try await waitUntil { book.moves.count == 4 }
        #expect(book.moves.last?.items.map(\.id) == ["q2"])
        #expect(book.moves.last?.to == .myQueries)
        try await waitUntil { fixture.library.moves.running.isEmpty }
        undoManager.undo()
        try await waitUntil { book.moves.count == 5 }
        #expect(book.moves.last?.items.map(\.id) == ["q1"])
    }

    @Test("After an undo that one of two queries refused, the next undo takes back that one alone")
    func partlyFailedUndo() async throws {
        let asked = Asked()
        let (fixture, flow) = try await Self.setUp(asked)
        let undoManager = Self.undoManager()
        let book = fixture.engine.moveBook
        await flow.move(
            Self.request([QueryMoveFixture.item("q1"), QueryMoveFixture.item("q2")]),
            shownConnectionID: nil,
            undoManager: undoManager,
            window: nil
        )

        book.answerMoves(with: .success(QueryMoveInfo(
            moved: 1,
            waiting: 0,
            refused: [RefusedQueryMoveInfo(item: TeamLibraryItemRef(kind: .query, id: "q2"), code: "too_large")],
            keptBoth: [],
            problem: nil
        )))
        undoManager.undo()
        try await waitUntil { asked.failures.count == 1 && undoManager.canUndo }

        book.answerMoves(with: .success(Self.answeredMove))
        undoManager.undo()
        try await waitUntil { book.moves.count == 3 }
        #expect(book.moves.last?.items.map(\.id) == ["q2"])
    }

    @Test("A redo that fails leaves no undo for a move that didn't happen")
    func failedRedo() async throws {
        let asked = Asked()
        let (fixture, flow) = try await Self.setUp(asked)
        let undoManager = Self.undoManager()
        let book = fixture.engine.moveBook
        await flow.move(Self.request(), shownConnectionID: nil, undoManager: undoManager, window: nil)
        undoManager.undo()
        try await waitUntil { book.moves.count == 2 && fixture.library.moves.running.isEmpty }

        book.answerMoves(with: .failure(TeamConflictFixture.failure("sync.network")))
        undoManager.redo()

        try await waitUntil { asked.failures.count == 1 && !undoManager.canUndo }
    }

    @Test("Undo and Redo land at the top level when the folder is gone; a move into such a folder is refused")
    func goneFolder() async throws {
        let asked = Asked()
        let (fixture, flow) = try await Self.setUp(asked)
        let undoManager = Self.undoManager()
        let book = fixture.engine.moveBook
        var request = Self.request([QueryMoveFixture.item("q1", folder: "f1")])
        request.toFolder = "f2"
        await flow.move(request, shownConnectionID: nil, undoManager: undoManager, window: nil)
        book.loseFolder("f1")
        book.loseFolder("f2")

        undoManager.undo()
        try await waitUntil { book.moves.count == 3 && fixture.library.moves.running.isEmpty }
        #expect(book.moves.map(\.toFolder) == ["f2", "f1", nil])
        undoManager.redo()
        try await waitUntil { book.moves.count == 5 && fixture.library.moves.running.isEmpty }
        #expect(book.moves.suffix(2).map(\.toFolder) == ["f2", nil])
        #expect(asked.failures.isEmpty)

        await flow.move(request, shownConnectionID: nil, undoManager: nil, window: nil)
        #expect(book.moves.count == 6)
        #expect(asked.failures.map(\.title) == ["Couldn't Move “Orders”"])
    }

    // MARK: - Notices

    @Test("“Not Moved Yet” goes once the move arrived or needs a person, and stays while it is on its way", arguments: [
        (nil, false), (QueryMoveStateTag.blocked(code: "sync.locked"), false), (QueryMoveStateTag.waiting, true)
    ] as [(QueryMoveStateTag?, Bool)])
    func moveNoticeEnds(state: QueryMoveStateTag?, stays: Bool) async throws {
        let (fixture, _) = try await Self.setUp(Asked())
        let entry = QueryMoveFixture.entry("q1", .waiting, to: Self.team)
        fixture.engine.moveBook.hold(.success([Self.status(of: entry)]))
        await fixture.library.refresh()
        let notice = TeamLibraryPublishNotice(library: fixture.library)
        notice.message = QueryMoveText.waitingNotice(for: [entry.item], problem: "sync.locked", isOwner: true)
        #expect(notice.message != nil)

        fixture.engine.moveBook.hold(.success(state.map {
            [Self.status(of: QueryMoveFixture.entry("q1", $0, to: Self.team))]
        } ?? []))
        await fixture.library.refresh()

        #expect((notice.message != nil) == stays)
    }

    @Test("A notice about unsent changes goes once the team took or refused them, and one that waits for nothing stays")
    func editNoticeEnds() async throws {
        let (fixture, _) = try await Self.setUp(Asked())
        fixture.engine.hold(unsent: [TeamLibraryFixture.unsent("q1"), TeamLibraryFixture.unsent("q2")])
        await fixture.library.refresh()
        let save = TeamLibraryPublishNotice(library: fixture.library)
        save.message = TeamLibraryPublishing.Message(
            title: "Not Sent Yet",
            text: "",
            isError: false,
            wait: .save(teamID: TeamLibraryFixture.team, QueryItemKey(kind: .query, id: "Q1"))
        )
        let publish = TeamLibraryPublishNotice(library: fixture.library)
        publish.message = TeamLibraryPublishing.message(for: .queued(.offline))
        let news = TeamLibraryPublishNotice(library: fixture.library)
        news.message = QueryMoveText.keptBothNotice

        fixture.engine.hold(unsent: [
            TeamLibraryFixture.unsent("q1", state: .refused(code: "too_large")), TeamLibraryFixture.unsent("q2")
        ])
        await fixture.library.refresh()
        #expect(save.message == nil)
        #expect(publish.message != nil)

        fixture.engine.hold(unsent: [])
        await fixture.library.refresh()
        #expect(publish.message == nil)
        #expect(news.message == QueryMoveText.keptBothNotice)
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

    @Test("A copy says it shows with its own connection when this Mac lists that one, also inside a folder", arguments: [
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
        var listed: Set<UUID> = [connection]
        let flow = QueryMoveFlow(
            library: fixture.library, presenter: asked.presenter, listedConnectionIDs: { listed }
        )

        await flow.copyToMyQueries(
            [QueryItemKey(item)], teamID: TeamLibraryFixture.team, shownConnectionID: connection, window: nil
        )
        #expect(asked.notes.isEmpty)

        listed = []
        await flow.copyToMyQueries([QueryItemKey(item)], teamID: TeamLibraryFixture.team, shownConnectionID: UUID(), window: nil)
        #expect(asked.notes.isEmpty)

        listed = [connection]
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

    @Test("The question says which of a folder's queries the sidebar doesn't show", arguments: [
        ([QueryMoveFixture.item("f1", .folder, count: 12)], nil),
        ([QueryMoveFixture.item("f1", .folder, count: 1, hidden: 1)], "It's from another connection and isn't shown here."),
        (
            [QueryMoveFixture.item("f1", .folder, count: 12, hidden: 1)],
            "1 of them is from another connection and isn't shown here."
        ),
        (
            [QueryMoveFixture.item("f1", .folder, count: 9, hidden: 1), QueryMoveFixture.item("f2", .folder, count: 3, hidden: 2)],
            "3 of them are from other connections and aren't shown here."
        ),
        (
            [QueryMoveFixture.item("f1", .folder, count: 3, hidden: 3)],
            "3 of them are from other connections and aren't shown here."
        )
    ] as [([QueryMoveItem], String?)])
    func hiddenText(items: [QueryMoveItem], sentence: String?) {
        let request = Self.request(items)
        let text = QueryMoveText.consequence(request, createsKeys: false, names: QueryMoveText.Names { _ in "Acme" })

        #expect(QueryMoveText.hidden(request) == sentence)
        #expect(text.hasSuffix(sentence ?? "12 queries go with the folder."))
    }

    @Test("A move out of a vault that keeps versions says they stay there")
    func versionsStay() {
        let names = QueryMoveText.Names { _ in "Acme" }
        let query = Self.request([QueryMoveFixture.item("q1", .query, count: 0)])
        let folder = Self.request([QueryMoveFixture.item("f1", .folder, count: 2)])

        #expect(QueryMoveText.consequence(query, createsKeys: false, leavesVersions: true, names: names)
            .contains("Its earlier versions stay in"))
        #expect(QueryMoveText.consequence(folder, createsKeys: false, leavesVersions: true, names: names)
            .contains("Their earlier versions stay in"))
        #expect(!QueryMoveText.consequence(query, createsKeys: false, names: names).contains("versions"))
    }

    @Test("Someone who isn't the owner is sent to the owner for keys, and everyone reads words about a move")
    func reasonsFitTheReader() {
        let owner = QueryMoveText.reason(code: "sync.team_library.no_team_key", isOwner: true)
        let editor = QueryMoveText.reason(code: "sync.team_library.no_team_key", isOwner: false)

        #expect(owner == "This team has no keys yet. Create them on the team's page.")
        #expect(editor == "Ask the owner of this team to create its keys.")
        #expect(QueryMoveText.reason(code: "sync.seat_required", isOwner: true) == "You need a seat on this team to change its library.")
    }

    @Test("The question says where the item changed, or only that the copies differ", arguments: [
        (true, false, "It was changed in one place while it moved."),
        (false, true, "It was changed in one place while it moved."),
        (true, true, "It was changed in both places while it moved."),
        (false, false, "The two copies aren't the same.")
    ])
    func questionLead(sourceChanged: Bool, targetChanged: Bool, lead: String) throws {
        let state = QueryMoveFixture.differs(sourceChanged: sourceChanged, targetChanged: targetChanged)
        let question = QueryMoveQuestion(QueryMoveFixture.entry("q1", state), names: QueryMoveText.Names { _ in "Acme" })

        #expect(try #require(question).lead == lead)
    }

    @Test("While the server can't be reached or is busy, a move says it goes on by itself, and nothing to try again", arguments: [
        ("sync.network", "TablePro couldn't reach the server. It finishes the move by itself once it can."),
        ("sync.rate_limited", "The team library is busy right now. TablePro finishes the move by itself after that."),
        ("sync.server", "The team library had a problem on its side. TablePro finishes the move by itself after that.")
    ])
    func noticeWithoutServer(problem: String, text: String) throws {
        let key = QueryMoveFixture.entry("q1", .waiting).item
        let notice = try #require(QueryMoveText.waitingNotice(for: [key], problem: problem, isOwner: true))

        #expect(notice.text == text)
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
