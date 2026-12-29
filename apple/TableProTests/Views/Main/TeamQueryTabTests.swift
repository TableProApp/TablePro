//
//  TeamQueryTabTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct TeamQueryTabTests {
    private struct Window {
        let fixture: TeamLibraryFixture
        let actions: MainContentCommandActions
        let coordinator: MainContentCoordinator
        let window: NSWindow

        @MainActor var tabs: [QueryTab] { coordinator.tabManager.tabs }

        @MainActor func type(_ text: String, inTab index: Int = 0) {
            coordinator.tabManager.mutate(tabId: tabs[index].id) { $0.content.query = text }
        }
    }

    private static func team(_ query: String = "select 1") -> TeamLibraryTeamInfo {
        TeamLibraryFixture.acme(items: [
            TeamLibraryFixture.item(.query, "q1", ["name": "Orders", "query": query, "sort_order": 0])
        ])
    }

    private static func teamQuery(_ query: String = "select 1") -> TeamLibraryQuery {
        QueryMoveFixture.teamQuery("q1", team: TeamLibraryFixture.team, query: query)
    }

    // A tab on the team's query, over a library that holds it.
    private static func open(_ query: String = "select 1") async throws -> Window {
        let fixture = try await TeamLibraryFixture(engine: FakeTeamLibraryEngine(teams: [team(query)]))
        try await fixture.start()
        return open(over: fixture)
    }

    private static func open(over fixture: TeamLibraryFixture) -> Window {
        let connection = TestFixtures.makeConnection(database: "db_a")
        let coordinator = SessionStateFactory.create(connection: connection, payload: nil).coordinator
        coordinator.teamLibrary = fixture.library
        let actions = MainContentCommandActions(
            coordinator: coordinator,
            connection: connection,
            selectedTables: .constant([]),
            pendingTruncates: .constant([]),
            pendingDeletes: .constant([]),
            tableOperationOptions: .constant([:]),
            trailingPaneState: TrailingPaneState()
        )
        let window = NSWindow()
        window.isReleasedWhenClosed = false
        coordinator.contentWindow = window
        actions.window = window
        coordinator.tabManager.addTab(
            initialQuery: "select 1", title: "Orders", databaseName: "db_a", teamOrigin: TeamQueryOrigin(teamQuery())
        )
        return Window(fixture: fixture, actions: actions, coordinator: coordinator, window: window)
    }

    // MARK: - Save

    @Test("A second save waits for the first and starts from its text")
    func savesOneAtATime() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let book = sut.fixture.engine.moveBook
        let id = sut.tabs[0].id
        let firstGate = AsyncGate()
        book.holdNextSave(at: firstGate)
        sut.type("select 2")
        let first = Task { await sut.actions.saveTeamQuery(onTab: id) }
        await firstGate.arrived(1)

        sut.type("select 3")
        let second = Task { await sut.actions.saveTeamQuery(onTab: id) }
        let secondGate = AsyncGate()
        book.holdNextSave(at: secondGate)
        sut.fixture.engine.hold(teams: [Self.team("select 2")])
        await firstGate.open()
        _ = await first.value
        try await waitUntil { book.savedEdits.count == 2 }
        sut.fixture.engine.hold(teams: [Self.team("select 3")])
        await secondGate.open()
        #expect(await second.value)

        #expect(book.savedEdits.map(\.edited.query) == ["select 2", "select 3"])
        #expect(book.savedEdits.map(\.opened?.query) == ["select 1", "select 2"])
        #expect(sut.tabs[0].content.query == "select 3")
    }

    @Test("A close that saves waits when the person typed on during the save")
    func typedDuringTheSave() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let gate = AsyncGate()
        sut.fixture.engine.moveBook.holdNextSave(at: gate)
        sut.type("select 2")
        let save = Task { await sut.actions.saveTeamQuery(onTab: sut.tabs[0].id) }
        await gate.arrived(1)

        sut.type("select 3")
        await gate.open()

        #expect(await save.value == false)
        #expect(sut.tabs[0].content.query == "select 3")
    }

    @Test("A conflict left undecided keeps the tab unsaved, also after a second Save, and its text in place")
    func undecidedConflict() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let engine = sut.fixture.engine
        engine.moveBook.answerSaves(with: .success(TeamPublishInfo(edits: 0, conflicts: 1, unsent: 0, problem: nil)))
        engine.hold(teams: [Self.team("select 9")], unsent: [TeamLibraryFixture.unsent("q1", state: .conflict)])
        sut.type("select 2")

        #expect(await sut.actions.saveTeamQuery(onTab: sut.tabs[0].id) == false)
        #expect(sut.coordinator.showsTeamLibraryConflicts)
        sut.coordinator.showsTeamLibraryConflicts = false

        engine.moveBook.answerSaves(with: .success(TeamPublishInfo(edits: 0, conflicts: 0, unsent: 0, problem: nil)))
        #expect(await sut.actions.saveTeamQuery(onTab: sut.tabs[0].id) == false)
        #expect(sut.coordinator.showsTeamLibraryConflicts)

        sut.coordinator.followTeamQueries()
        #expect(sut.tabs[0].content.query == "select 2")
        #expect(sut.tabs[0].content.isTeamQueryDirty)
    }

    @Test("A refused save keeps the tab unsaved though the library already shows its text")
    func refusedSave() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let engine = sut.fixture.engine
        var offers: [String] = []
        sut.actions.offerQueryCopy = { _, _, button, _ in
            offers.append(button)
            return false
        }
        engine.moveBook.answerSaves(with: .success(TeamPublishInfo(edits: 0, conflicts: 0, unsent: 1, problem: "too_large")))
        engine.hold(teams: [Self.team("select 2")], unsent: [TeamLibraryFixture.unsent("q1", state: .refused(code: "too_large"))])
        sut.type("select 2")

        #expect(await sut.actions.saveTeamQuery(onTab: sut.tabs[0].id) == false)
        sut.coordinator.followTeamQueries()

        #expect(sut.tabs[0].content.isTeamQueryDirty)
        #expect(offers == ["Save to My Queries…"])

        engine.moveBook.answerSaves(with: .success(TeamPublishInfo(edits: 1, conflicts: 0, unsent: 0, problem: nil)))
        sut.type("select 3")
        _ = await sut.actions.saveTeamQuery(onTab: sut.tabs[0].id)
        #expect(engine.moveBook.savedEdits.map(\.opened?.query) == ["select 1", "select 2"])
    }

    @Test("While the unsent changes can't be read, a tab stays unsaved though the library shows its text")
    func unknownSave() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let engine = sut.fixture.engine
        sut.actions.offerQueryCopy = { _, _, _, _ in false }
        engine.failUnsentReads(with: TeamConflictFixture.failure("sync.state.integrity"))
        engine.moveBook.answerSaves(with: .success(TeamPublishInfo(edits: 0, conflicts: 0, unsent: 0, problem: nil)))
        engine.hold(teams: [Self.team("select 2")])
        sut.type("select 2")

        #expect(await sut.actions.saveTeamQuery(onTab: sut.tabs[0].id) == false)
        sut.coordinator.followTeamQueries()
        #expect(sut.tabs[0].content.isTeamQueryDirty)
    }

    @Test("A query that moved away offers its text as it is now, and stays unsaved until that is a new query")
    func goneQuery() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let gate = AsyncGate()
        sut.fixture.engine.moveBook.depart("q1", .moved)
        sut.fixture.engine.moveBook.holdNextSave(at: gate)
        var offers: [String] = []
        sut.actions.offerQueryCopy = { _, _, button, _ in
            offers.append(button)
            return true
        }
        sut.type("select 2")
        let save = Task { await sut.actions.saveTeamQuery(onTab: sut.tabs[0].id) }
        await gate.arrived(1)
        sut.type("select 3")
        await gate.open()

        #expect(await save.value == false)
        #expect(offers == ["Save as New Query…"])
        let dialog = try #require(sut.coordinator.favoriteDialogQuery)
        #expect(dialog.query == "select 3")
        #expect(sut.tabs[0].content.isTeamQueryDirty)

        dialog.onSaved()
        #expect(sut.tabs[0].content.query == "select 3")
        #expect(sut.tabs[0].content.teamOrigin == nil)
        #expect(!sut.tabs[0].content.isDocumentDirty)
    }

    @Test("In a close of several tabs, a second query that is gone leaves the first one's dialog alone and stays open")
    func twoGoneQueries() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let second = QueryMoveFixture.teamQuery("q2", team: TeamLibraryFixture.team)
        sut.coordinator.tabManager.addTab(
            initialQuery: "select 1", title: "Users", databaseName: "db_a", teamOrigin: TeamQueryOrigin(second)
        )
        sut.coordinator.tabManager.addTab(initialQuery: "", databaseName: "db_a")
        sut.fixture.engine.moveBook.depart("q1", .moved)
        sut.fixture.engine.moveBook.depart("q2", .moved)
        sut.actions.confirmSaveChanges = { _, _ in .save }
        sut.actions.offerQueryCopy = { _, _, _, _ in true }
        sut.type("select 2")
        sut.type("select 3", inTab: 1)

        guard case .close(let closing) = await sut.actions.resolveUnsavedWork(in: sut.tabs) else {
            Issue.record("Nothing closes")
            return
        }

        #expect(closing == [sut.tabs[2].id])
        #expect(sut.coordinator.favoriteDialogQuery?.query == "select 2")
        #expect(sut.tabs[1].content.isTeamQueryDirty)
    }

    // MARK: - Close

    @Test("Save on closing a tab sends the team's query and lets it close, and a conflict keeps it open")
    func saveOnClose() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let engine = sut.fixture.engine
        sut.type("select 2")
        engine.hold(teams: [Self.team("select 2")])

        #expect(await sut.actions.saveSelectedTabWork())
        #expect(engine.moveBook.savedEdits.map(\.edited.query) == ["select 2"])

        sut.type("select 3")
        engine.moveBook.answerSaves(with: .success(TeamPublishInfo(edits: 0, conflicts: 1, unsent: 0, problem: nil)))
        #expect(await sut.actions.saveSelectedTabWork() == false)
    }

    @Test("Closing several tabs saves a team's query behind another tab, and keeps the one the team didn't take")
    func saveOnBulkClose() async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        let engine = sut.fixture.engine
        sut.actions.confirmSaveChanges = { _, _ in .save }
        sut.coordinator.tabManager.addTab(initialQuery: "", databaseName: "db_a")
        let teamTab = sut.tabs[0].id
        sut.type("select 2")
        engine.moveBook.answerSaves(with: .success(TeamPublishInfo(edits: 0, conflicts: 1, unsent: 0, problem: nil)))

        guard case .close(let kept) = await sut.actions.resolveUnsavedWork(in: sut.tabs) else {
            Issue.record("Nothing closes")
            return
        }
        #expect(!kept.contains(teamTab))

        engine.moveBook.answerSaves(with: .success(TeamPublishInfo(edits: 1, conflicts: 0, unsent: 0, problem: nil)))
        engine.hold(teams: [Self.team("select 2")])
        #expect(await sut.actions.resolveUnsavedWork(in: sut.tabs) == .close(Set(sut.tabs.map(\.id))))
    }

    @Test("Of three tabs saved together, one query that is gone keeps its tab, and the other two are saved one by one", arguments: [
        0, 2
    ])
    func oneGoneOfThree(gone: Int) async throws {
        let sut = try await Self.open()
        defer { sut.coordinator.teardown() }
        for id in ["q2", "q3"] {
            let query = QueryMoveFixture.teamQuery(id, team: TeamLibraryFixture.team)
            sut.coordinator.tabManager.addTab(
                initialQuery: "select 1", title: id, databaseName: "db_a", teamOrigin: TeamQueryOrigin(query)
            )
        }
        for index in 0..<3 {
            sut.type("select \(index + 2)", inTab: index)
        }
        let book = sut.fixture.engine.moveBook
        book.depart("q\(gone + 1)", .moved)
        sut.actions.confirmSaveChanges = { _, _ in .save }
        sut.actions.offerQueryCopy = { _, _, _, _ in true }

        guard case .close(let closing) = await sut.actions.resolveUnsavedWork(in: sut.tabs) else {
            Issue.record("Nothing closes")
            return
        }

        #expect(closing == Set(sut.tabs.indices.filter { $0 != gone }.map { sut.tabs[$0].id }))
        #expect(Set(book.savedEdits.map(\.edited.id)) == ["q1", "q2", "q3"])
        #expect(book.saveCalls == [1, 1, 1])
        #expect(sut.tabs[gone].content.query == "select \(gone + 2)")
        #expect(sut.tabs[gone].content.isTeamQueryDirty)
        #expect(sut.coordinator.favoriteDialogQuery?.query == "select \(gone + 2)")
    }

    @Test("Quitting with Save while a conflict is undecided keeps the app open and the text in the tab")
    func quitWithAnUndecidedConflict() async throws {
        let sut = try await Self.open()
        defer {
            sut.window.orderOut(nil)
            sut.coordinator.teardown()
        }
        let engine = sut.fixture.engine
        sut.actions.confirmSaveChanges = { _, _ in .save }
        sut.actions.runningWork = { _ in [] }
        engine.moveBook.answerSaves(with: .success(TeamPublishInfo(edits: 0, conflicts: 0, unsent: 0, problem: nil)))
        engine.hold(unsent: [TeamLibraryFixture.unsent("q1", state: .conflict)])
        sut.type("select 2")
        let windows = [QuitApproval.UnsavedWindow(actions: sut.actions, window: sut.window)]

        for _ in 0..<2 {
            #expect(await QuitApproval.reviewUnsavedWindows(windows, holdsTransactions: { false }) == false)
        }

        #expect(sut.coordinator.showsTeamLibraryConflicts)
        #expect(sut.tabs[0].content.query == "select 2")
        #expect(sut.tabs[0].content.isTeamQueryDirty)
    }

    // MARK: - Following

    @Test("A save in one window shows in another's clean tab, and leaves unsaved text in a third one alone")
    func severalWindows() async throws {
        let saving = try await Self.open()
        let clean = Self.open(over: saving.fixture)
        let edited = Self.open(over: saving.fixture)
        defer { [saving, clean, edited].forEach { $0.coordinator.teardown() } }
        let engine = saving.fixture.engine
        edited.type("select 9")
        saving.type("select 2")
        engine.hold(teams: [Self.team("select 2")])

        #expect(await saving.actions.saveTeamQuery(onTab: saving.tabs[0].id))

        try await waitUntil { clean.tabs[0].content.query == "select 2" }
        #expect(!clean.tabs[0].content.isTeamQueryDirty)
        #expect(edited.tabs[0].content.query == "select 9")
        #expect(edited.tabs[0].content.isTeamQueryDirty)

        _ = await edited.actions.saveTeamQuery(onTab: edited.tabs[0].id)
        #expect(engine.moveBook.savedEdits.last?.opened?.query == "select 1")
    }

    // Checked with no suspension in between, so the library's own event can't have brought the text.
    @Test("Opening a query whose tab is open shows what the team has now")
    func revealFollows() async throws {
        let sut = try await Self.open("select 5")
        defer { sut.coordinator.teardown() }
        sut.coordinator.hostedTabRouting = HostedTabRouting(
            coordinators: { _ in [] }, reveal: { _, _ in true }, allCoordinators: { [sut.coordinator] }
        )
        sut.type("select 1")
        sut.coordinator.tabManager.mutate(tabId: sut.tabs[0].id) {
            $0.content.teamOrigin = TeamQueryOrigin(Self.teamQuery())
        }

        sut.coordinator.openTeamQuery(Self.teamQuery("select 5"))

        #expect(sut.tabs.count == 1)
        #expect(sut.tabs[0].content.query == "select 5")
    }

    @Test("A restored tab shows what the team has now, and keeps text that wasn't saved")
    func restoreFollows() async throws {
        let sut = try await Self.open("select 5")
        defer { sut.coordinator.teardown() }
        var clean = QueryTab(title: "Orders", query: "select 1", tabType: .query)
        clean.content.teamOrigin = TeamQueryOrigin(Self.teamQuery())
        var dirty = QueryTab(title: "Orders", query: "select 2", tabType: .query)
        dirty.content.teamOrigin = TeamQueryOrigin(Self.teamQuery())
        sut.coordinator.tabManager.tabs = []

        await sut.coordinator.applyRestoredGroup([clean, dirty], selectedTabId: clean.id, loadTiming: .deferred)

        #expect(sut.tabs.map(\.content.query) == ["select 5", "select 2"])
    }
}
