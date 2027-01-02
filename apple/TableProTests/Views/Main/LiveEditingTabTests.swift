//
//  LiveEditingTabTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct LiveEditingTabTests {
    private struct Window {
        let fixture: TeamLibraryFixture
        let coordinator: MainContentCoordinator
        let id: UUID

        @MainActor var live: FakeLiveEditing { fixture.engine.live }
        @MainActor var queries: LiveQueries { coordinator.liveQueries }
        @MainActor var tab: QueryTab? { coordinator.tabManager.tabs.first { $0.id == id } }

        @MainActor func type(_ text: String) {
            coordinator.tabManager.mutate(tabId: id) { $0.content.query = text }
        }
    }

    private static func team(_ query: String) -> TeamLibraryTeamInfo {
        TeamLibraryFixture.acme(items: [
            TeamLibraryFixture.item(.query, "q1", ["name": "Orders", "query": query, "sort_order": 0])
        ])
    }

    private static func open(_ text: String = "select 1", offered: Bool = true) async throws -> Window {
        let engine = FakeTeamLibraryEngine(teams: [team("select 1")])
        if offered { engine.live.offer([TeamLibraryFixture.team]) }
        let fixture = try await TeamLibraryFixture(engine: engine)
        try await fixture.start()
        let connection = TestFixtures.makeConnection(database: "db_a")
        let coordinator = SessionStateFactory.create(connection: connection, payload: nil).coordinator
        coordinator.teamLibrary = fixture.library
        coordinator.tabManager.addTab(
            initialQuery: text, title: "Orders", databaseName: "db_a",
            teamOrigin: TeamQueryOrigin(QueryMoveFixture.teamQuery("q1", team: TeamLibraryFixture.team, query: "select 1"))
        )
        let id = try #require(coordinator.tabManager.selectedTabId)
        return Window(fixture: fixture, coordinator: coordinator, id: id)
    }

    // The same query in a second window, as a restore can leave it.
    private static func second(of first: Window) throws -> Window {
        let connection = TestFixtures.makeConnection(database: "db_b")
        let coordinator = SessionStateFactory.create(connection: connection, payload: nil).coordinator
        coordinator.teamLibrary = first.fixture.library
        coordinator.tabManager.addTab(
            initialQuery: "select 1", title: "Orders", databaseName: "db_b",
            teamOrigin: TeamQueryOrigin(QueryMoveFixture.teamQuery("q1", team: TeamLibraryFixture.team, query: "select 1"))
        )
        let id = try #require(coordinator.tabManager.selectedTabId)
        return Window(fixture: first.fixture, coordinator: coordinator, id: id)
    }

    private static func failure(_ code: String) -> CoreError { TeamConflictFixture.failure(code) }

    private func join(_ sut: Window) async throws {
        sut.coordinator.editTogether(sut.id)
        try await waitUntil { sut.queries.session(for: sut.id) != nil }
    }

    @Test("Nothing shows, and the core isn't asked, where queries can't be edited together")
    func notOffered() async throws {
        let sut = try await Self.open(offered: false)
        defer { sut.coordinator.teardown() }
        let tab = try #require(sut.tab)
        #expect(sut.coordinator.liveFooter(forTab: tab) == nil)
        #expect(sut.coordinator.liveHeader(forTab: tab) == nil)
        sut.coordinator.editTogether(sut.id)
        #expect(sut.live.opened.isEmpty)
    }

    @Test("Edit Together sends the library's text and the tab's")
    func joins() async throws {
        let sut = try await Self.open("select 1, 2")
        defer { sut.coordinator.teardown() }
        #expect(sut.coordinator.liveFooter(forTab: try #require(sut.tab)) != nil)
        try await join(sut)
        let asked = try #require(sut.live.opened.first)
        #expect(asked.query == "q1")
        #expect(asked.saved == "select 1")
        #expect(asked.text == "select 1, 2")
    }

    @Test("What was typed while it joined is the person's first edit")
    func typedMeanwhile() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let (gate, query) = (AsyncGate(), FakeLiveQuery("select 1"))
        sut.live.answer(.success(query))
        sut.live.holdNextOpen(at: gate)
        sut.coordinator.editTogether(sut.id)
        await gate.arrived(1)
        #expect(sut.queries.joining == [sut.id])
        sut.type("select 1, 2")
        await gate.open()
        try await waitUntil { sut.queries.session(for: sut.id) != nil }
        #expect(query.text == "select 1, 2")
        #expect(sut.tab?.content.query == "select 1, 2")
    }

    @Test("Where the others have another text, unsaved text goes to a tab of its own and this one takes theirs")
    func anotherText() async throws {
        let sut = try await Self.open("select mine")
        defer { sut.coordinator.teardown() }
        sut.live.answer(.success(FakeLiveQuery("select theirs")))
        try await join(sut)
        #expect(sut.tab?.content.query == "select theirs")
        #expect(sut.coordinator.tabManager.tabs.map(\.content.query) == ["select theirs", "select mine"])
        #expect(sut.coordinator.tabManager.selectedTabId == sut.id)
        #expect(sut.coordinator.tabManager.tabs.last?.content.teamOrigin == nil)
        #expect(sut.queries.notices[sut.id] == .textMoved)
    }

    @Test("A tab as it was saved just takes the text of the others")
    func cleanTab() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        sut.live.answer(.success(FakeLiveQuery("select theirs")))
        try await join(sut)
        #expect(sut.tab?.content.query == "select theirs")
        #expect(sut.coordinator.tabManager.tabs.count == 1)
    }

    @Test("A second tab of the query brings the one that is edited together to the front")
    func oneSession() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let other = try Self.second(of: sut)
        defer { other.coordinator.teardown() }
        try await join(sut)
        var shown: [UUID] = []
        other.coordinator.hostedTabRouting = HostedTabRouting(
            coordinators: { _ in [] },
            reveal: { _, tabId in
                shown.append(tabId)
                return true
            },
            allCoordinators: { [sut.coordinator, other.coordinator] }
        )
        other.coordinator.editTogether(other.id)
        #expect(shown == [sut.id])
        #expect(other.queries.joining.isEmpty)
        #expect(sut.live.opened.count == 1)

        sut.queries.leave(sut.id)
        other.coordinator.editTogether(other.id)
        try await waitUntil { other.queries.session(for: other.id) != nil }
        #expect(shown == [sut.id])
    }

    @Test("Closing the tab leaves, also while it is joining")
    func closes() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let (gate, query) = (AsyncGate(), FakeLiveQuery("select 1"))
        sut.live.answer(.success(query))
        sut.live.holdNextOpen(at: gate)
        sut.coordinator.editTogether(sut.id)
        await gate.arrived(1)
        sut.coordinator.tabManager.closeTab(id: sut.id)
        sut.coordinator.cleanupTabCaches(openTabIds: [])
        await gate.open()
        try await waitUntil { query.calls == ["leave"] }
        #expect(sut.queries.sessions.isEmpty)
    }

    @Test("A tab that closes while it is edited together leaves")
    func closesJoined() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let query = FakeLiveQuery("select 1")
        sut.live.answer(.success(query))
        try await join(sut)
        sut.coordinator.tabManager.closeTab(id: sut.id)
        sut.coordinator.cleanupTabCaches(openTabIds: [])
        try await waitUntil { query.calls.last == "leave" }
        #expect(sut.queries.sessions.isEmpty)
    }

    @Test("When it ends for good, the tab keeps its text and says so, and can join again")
    func ends() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let query = FakeLiveQuery("select 1")
        sut.live.answer(.success(query))
        try await join(sut)
        query.put(FakeLiveEditing.state(.stopped(code: "sync.live.split", canJoinAgain: false)))
        sut.live.listeners[0].liveQueryChanged()
        let end = LiveNotice.ended(LiveEditingEnd(code: "sync.live.split", hadJoined: true))
        try await waitUntil { sut.queries.notices[sut.id] == end }
        #expect(sut.queries.sessions.isEmpty)
        #expect(sut.tab?.content.query == "select 1")
        sut.live.answer(.success(FakeLiveQuery("select 1")))
        try await join(sut)
        #expect(sut.queries.notices[sut.id] == nil)
    }

    @Test("A query that can't be joined says why")
    func refused() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        sut.live.answer(.failure(Self.failure("sync.live.snapshot")))
        sut.coordinator.editTogether(sut.id)
        let end = LiveEditingEnd(code: "sync.live.snapshot", hadJoined: false)
        try await waitUntil { sut.queries.notices[sut.id] == .ended(end) }
        #expect(sut.queries.joining.isEmpty)
        let owner = LiveQueryText.notice(.ended(end), query: "Orders", canStartOver: true) { $0 }
        let editor = LiveQueryText.notice(.ended(end), query: "Orders", canStartOver: false) { $0 }
        #expect(owner.detail != editor.detail)
        #expect(owner.title == "Couldn't Start Editing Together")
    }

    @Test("A save tells the session first, and the library's news never replace the open text")
    func saves() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let query = FakeLiveQuery("select 1, 2")
        sut.live.answer(.success(query))
        try await join(sut)
        sut.fixture.engine.hold(teams: [Self.team("select saved")])
        await sut.fixture.library.refresh()
        sut.coordinator.followTeamQueries()
        #expect(sut.tab?.content.query == "select 1, 2")
        #expect(sut.tab?.content.teamOrigin?.query == "select saved")
        try await waitUntil { query.calls.contains("savedChanged") }
    }

    @Test("Run goes on by itself when nobody touched the statement")
    func runs() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        sut.live.answer(.success(FakeLiveQuery("select 1")))
        try await join(sut)
        var ran = 0
        sut.coordinator.confirmLiveRun(onTab: sut.id, of: nil) { ran += 1 }
        #expect(ran == 1)
    }

    @Test("Start Over asks the server once, then joins")
    func startsOver() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let origin = try #require(sut.coordinator.liveOrigin(ofTab: sut.id))
        await sut.queries.startOver(sut.id, origin)
        #expect(sut.live.startedOver == ["q1"])
        #expect(sut.queries.session(for: sut.id) != nil)
    }
}
