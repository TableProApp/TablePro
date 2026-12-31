//
//  QueryMoveRulesTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import Testing

struct QueryMoveRulesTests {
    private typealias Fixture = QueryMoveFixture

    private static let rules = QueryMoveRules(teams: Fixture.teams)

    private static func own(_ favorite: SQLFavorite) -> FavoritesOutlineNode.Kind {
        .query(.favorite(favorite))
    }

    // MARK: - Selection

    @Test("What sits in a selected folder goes with it, not on its own")
    func folderTakesItsContents() throws {
        let inside = Fixture.query("q1", folder: "f1")
        let selection = try #require(QueryMoveSelection([
            .team(Fixture.folder("f1", children: [Fixture.folder("f2", children: [inside])])), .team(inside), .team(Fixture.query("q2"))
        ]))

        #expect(selection.place == .team(Fixture.acme))
        #expect(selection.items.map(\.key) == [QueryItemKey(kind: .folder, id: "f1"), QueryItemKey(kind: .query, id: "q2")])
    }

    @Test("Rows of two places, a linked folder and a header are no move")
    func selectionsThatDontMove() {
        let favorite = SQLFavorite(name: "Orders", query: "select 1")
        let linked = LinkedSQLFolder(path: "~/queries")

        #expect(QueryMoveSelection([Self.own(favorite), .team(Fixture.query("q1"))]) == nil)
        #expect(QueryMoveSelection([.team(Fixture.query("q1")), .team(Fixture.query("q1", team: Fixture.beta))]) == nil)
        #expect(QueryMoveSelection([.query(.linkedFolder(linked, children: []))]) == nil)
        #expect(QueryMoveSelection([.header("My Queries")]) == nil)
        #expect(QueryMoveSelection([]) == nil)
    }

    // MARK: - Where to

    @Test("A query of this person's goes to each team that takes moves, and a team's to My Queries and the other team")
    func destinations() throws {
        let own = try #require(QueryMoveSelection([Self.own(SQLFavorite(name: "Orders", query: "select 1"))]))
        let team = try #require(QueryMoveSelection([.team(Fixture.query("q1"))]))

        #expect(Self.rules.requests(for: own).map(\.request.to) == [.team(Fixture.acme), .team(Fixture.beta)])
        #expect(Self.rules.requests(for: team).map(\.request.to) == [.myQueries, .team(Fixture.beta)])
    }

    @Test("Nothing leaves a team this account can't write")
    func readOnlyTeam() throws {
        let team = try #require(QueryMoveSelection([.team(Fixture.query("q1"))]))
        let rules = QueryMoveRules(teams: [Fixture.teams[1]])

        #expect(rules.requests(for: team).isEmpty)
    }

    @Test("An item on its way starts no other move, and one whose move is over does", arguments: [
        (QueryMoveStateTag.waiting, false),
        (QueryMoveStateTag.blocked(code: "sync.team_library.pull_only"), false),
        (QueryMoveFixture.differs(), false),
        (QueryMoveStateTag.refused(code: "too_large", keptBoth: false), true),
        (QueryMoveStateTag.cameBack, true)
    ])
    func itemsOnTheirWay(state: QueryMoveStateTag, moves: Bool) throws {
        let list = QueryMoveList(entries: [Fixture.entry("q1", state, from: .team(Fixture.acme), to: .myQueries)])
        let selection = try #require(QueryMoveSelection([.team(Fixture.query("q1"))]))

        #expect(QueryMoveRules(moves: list, teams: Fixture.teams).canLeave(selection) == moves)
    }

    // MARK: - Drops

    @Test("A drop in a folder lands in it, one in the same place does nothing")
    func drops() throws {
        let selection = try #require(QueryMoveSelection([Self.own(SQLFavorite(name: "Orders", query: "select 1"))]))
        let folder = QueryMoveDropResolver.Target(place: .team(Fixture.acme), folderID: "f1")
        let same = QueryMoveDropResolver.Target(place: .myQueries, folderID: nil)

        #expect(QueryMoveDropResolver.resolve(selection, on: folder, rules: Self.rules)?.toFolder == "f1")
        #expect(QueryMoveDropResolver.resolve(selection, on: same, rules: Self.rules) == nil)
    }

    @Test("A folder of one connection takes only that connection's queries; the rest land at the top level")
    func dropInAConnectionsFolder() throws {
        let target = QueryMoveDropResolver.Target(place: .myQueries, folderID: "f1", folderConnectionID: "c1")
        let node = TeamLibraryNode(content: .query(Fixture.teamQuery("q1", connection: "C1")), canEdit: true)
        let fits = try #require(QueryMoveSelection([.team(node)]))
        let global = try #require(QueryMoveSelection([.team(Fixture.query("q2"))]))

        #expect(QueryMoveDropResolver.resolve(fits, on: target, rules: Self.rules)?.toFolder == "f1")
        let request = try #require(QueryMoveDropResolver.resolve(global, on: target, rules: Self.rules))
        #expect(request.toFolder == nil)
    }

    // MARK: - Undo

    @Test("Undo puts each item back in the folder it came from")
    func undoing() {
        let request = QueryMoveRequest(
            items: [Fixture.item("q1", folder: "f1"), Fixture.item("q2"), Fixture.item("q3", folder: "f1")],
            from: .myQueries,
            to: .team(Fixture.acme),
            toFolder: "t1"
        )
        let back = request.undoing

        #expect(back.map(\.toFolder) == [nil, "f1"])
        #expect(back.map { $0.items.map(\.key.id) } == [["q2"], ["q1", "q3"]])
        #expect(back.allSatisfy { $0.from == .team(Fixture.acme) && $0.to == .myQueries })
    }

    @Test("What was refused is no part of the undo, and nothing moved is no undo")
    func refusedItems() {
        let request = QueryMoveRequest(items: [Fixture.item("q1"), Fixture.item("q2")], from: .myQueries, to: .team(Fixture.acme))

        #expect(request.without([QueryItemKey(kind: .query, id: "Q1")])?.items.map(\.key.id) == ["q2"])
        #expect(request.without(Set(request.items.map(\.key))) == nil)
    }

    @Test("A folder counts the queries at every depth, whichever connection they belong to")
    func counting() throws {
        let request = QueryMoveRequest(
            items: [Fixture.item("f1", .folder), Fixture.item("q9")], from: .myQueries, to: .team(Fixture.acme)
        ).counting(
            folders: [
                QueryMoveRequest.Folder(id: "f1", parentID: nil, connectionID: nil),
                QueryMoveRequest.Folder(id: "f2", parentID: "f1", connectionID: nil),
                QueryMoveRequest.Folder(id: "f3", parentID: nil, connectionID: nil)
            ],
            queries: [
                QueryMoveRequest.Query(folderID: "f1", connectionID: nil),
                QueryMoveRequest.Query(folderID: "f2", connectionID: "C1"),
                QueryMoveRequest.Query(folderID: "f3", connectionID: nil)
            ],
            shownConnectionID: nil
        )

        #expect(request.items.map(\.queryCount) == [2, 0])
        #expect(try #require(request.items.first).connectionIDs == ["c1"])
    }

    @Test("A folder of My Queries counts what other connections have in it at every depth as hidden, and a team's hides nothing", arguments: [
        (QueryPlace.myQueries, [String?](), 0),
        (QueryPlace.myQueries, ["C1", nil], 0),
        (QueryPlace.myQueries, ["c1", nil, "c2"], 1),
        (QueryPlace.myQueries, ["c2", "c3", "c1", "c2"], 3),
        (QueryPlace.myQueries, ["c2", "c3"], 2),
        (QueryPlace.team(QueryMoveFixture.acme), ["c2", "c3"], 0)
    ])
    func hiddenQueries(from: QueryPlace, connections: [String?], hidden: Int) throws {
        for folder in ["f1", "f3"] {
            let request = QueryMoveRequest(
                items: [Fixture.item("f1", .folder)], from: from, to: .team(Fixture.beta)
            ).counting(
                folders: [
                    QueryMoveRequest.Folder(id: "f1", parentID: nil, connectionID: nil),
                    QueryMoveRequest.Folder(id: "f2", parentID: "f1", connectionID: nil),
                    QueryMoveRequest.Folder(id: "f3", parentID: "f2", connectionID: nil)
                ],
                queries: connections.map { QueryMoveRequest.Query(folderID: folder, connectionID: $0) },
                shownConnectionID: "C1"
            )

            let item = try #require(request.items.first)
            #expect(item.queryCount == connections.count)
            #expect(item.hiddenCount == hidden)
        }
    }
}

@MainActor
struct TeamLibraryTreeTests {
    private typealias Fixture = QueryMoveFixture

    private static func sections(
        _ content: TeamLibraryContent,
        moves: QueryMoveList = QueryMoveList(),
        moveTeams: [TeamLibraryTeam] = [],
        search: String = ""
    ) -> [TeamLibrarySection] {
        TeamLibraryTree.sections(TeamLibraryTree.Input(
            content: content,
            moves: moves,
            moveTeams: moveTeams,
            editableTeamIDs: [Fixture.acme],
            searchText: search,
            teamName: { id in Fixture.teams.first { $0.id == id }?.name }
        ))
    }

    @Test("Folders hold their queries, and a query whose folder is gone shows at the top level")
    func folders() throws {
        let content = TeamLibraryContent(
            connections: [],
            queries: [Fixture.teamQuery("q1", folder: "f1"), Fixture.teamQuery("q2", folder: "gone")],
            folders: [Fixture.teamFolder("f1")]
        )
        let section = try #require(Self.sections(content).first)

        #expect(section.title == String(localized: "Team Library"))
        #expect(section.nodes.map(\.key.id) == ["f1", "q2"])
        #expect(try #require(section.nodes.first).children.map(\.key.id) == ["q1"])
    }

    @Test("Folders that hold each other show at the top level instead of nowhere")
    func loopingFolders() {
        let content = TeamLibraryContent(
            connections: [],
            queries: [],
            folders: [Fixture.teamFolder("f1", parent: "f2"), Fixture.teamFolder("f2", parent: "f1")]
        )

        #expect(Self.sections(content).flatMap(\.nodes).map(\.key.id) == ["f1", "f2"])
    }

    @Test("A row names who last changed the query, and where its move stands while it has one")
    func rowDetail() {
        let query = TeamLibraryQuery(
            id: "q1", name: "Orders", query: "select 1", keyword: nil, folderName: "Reports", lastWriter: "Grace Hopper",
            teamID: Fixture.acme, canWrite: true
        )

        #expect(TeamLibraryNode(content: .query(query), canEdit: true).detail == "Grace Hopper")
        #expect(TeamLibraryNode(content: .query(query), canEdit: true, mark: .paused).detail == "Move paused")
        #expect(Fixture.query("q1").detail == nil)
    }

    @Test("Two teams are two sections with their names, and an empty one shows only while nothing is searched")
    func twoTeams() {
        let content = TeamLibraryContent(connections: [], queries: [Fixture.teamQuery("q1")])

        #expect(Self.sections(content, moveTeams: Fixture.teams).map(\.title) == ["Acme", "Beta"])
        #expect(Self.sections(content, moveTeams: Fixture.teams, search: "orders").count == 1)
        #expect(Self.sections(content, moveTeams: Fixture.teams, search: "nothing").isEmpty)
    }

    @Test("A waiting move hides the copy it leaves, and marks the one that arrives")
    func waitingMove() {
        let content = TeamLibraryContent(connections: [], queries: [Fixture.teamQuery("q1"), Fixture.teamQuery("q1", team: Fixture.beta)])
        let moves = QueryMoveList(entries: [Fixture.entry("q1", .waiting, from: .team(Fixture.acme), to: .team(Fixture.beta))])
        let nodes = Self.sections(content, moves: moves).flatMap(\.nodes)

        #expect(nodes.map(\.teamID) == [Fixture.beta])
        #expect(nodes.map(\.mark) == [.moving])
    }

    @Test("A blocked move shows both copies")
    func blockedMove() {
        let content = TeamLibraryContent(connections: [], queries: [Fixture.teamQuery("q1"), Fixture.teamQuery("q1", team: Fixture.beta)])
        let moves = QueryMoveList(entries: [
            Fixture.entry("q1", .blocked(code: "sync.locked"), from: .team(Fixture.acme), to: .team(Fixture.beta))
        ])
        let nodes = Self.sections(content, moves: moves).flatMap(\.nodes)

        #expect(nodes.count == 2)
        #expect(nodes.allSatisfy { $0.mark == .paused })
    }

    @Test("A folder on its way out of a team stays while a query in it does, and goes with the last one")
    func teamFolderOnItsWay() throws {
        let content = TeamLibraryContent(
            connections: [], queries: [Fixture.teamQuery("q1", folder: "f1")], folders: [Fixture.teamFolder("f1")]
        )
        func nodes(_ state: QueryMoveStateTag) -> [TeamLibraryNode] {
            Self.sections(content, moves: QueryMoveList(entries: [
                Fixture.entry("f1", .waiting, kind: .folder, from: .team(Fixture.acme), to: .myQueries),
                Fixture.entry("q1", state, from: .team(Fixture.acme), to: .myQueries)
            ])).flatMap(\.nodes)
        }

        let folder = try #require(nodes(.blocked(code: "sync.locked")).first)
        #expect(folder.key.id == "f1")
        #expect(folder.mark == .moving)
        #expect(folder.children.map(\.mark) == [.paused])
        #expect(nodes(.waiting).isEmpty)
    }

    @Test("A folder on its way out of My Queries stays while anything in it does")
    func ownFolderOnItsWay() {
        let folder = SQLFavoriteFolder(name: "Reports")
        let stays = FavoriteNode.favorite(SQLFavorite(name: "Orders", query: "select 1"))
        let moves = QueryMoveList(entries: [Fixture.entry(folder.id.uuidString, .waiting, kind: .folder)])

        #expect(moves.visible([.folder(folder, children: [stays])]).first?.children?.map(\.id) == [stays.id])
        #expect(moves.visible([.folder(folder, children: [])]).isEmpty)
        #expect(QueryMoveList().visible([.folder(folder, children: [stays])]).count == 1)
    }
}
