//
//  TeamQueryOriginTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct TeamQueryOriginTests {
    private static func tab(text: String = "select 1") -> QueryTab {
        var tab = QueryTab(title: "Orders", tabType: .query)
        tab.content.query = text
        tab.content.teamOrigin = TeamQueryOrigin(QueryMoveFixture.teamQuery("q1"))
        return tab
    }

    @Test("A tab on a team's query is dirty only once its SQL differs, and keeps the query's name")
    func dirtyAndNaming() {
        #expect(!Self.tab().content.isDocumentDirty)
        #expect(!Self.tab().showsUnsavedIndicator)
        #expect(Self.tab(text: "select 2").content.isDocumentDirty)
        #expect(Self.tab(text: "select 2").showsUnsavedIndicator)
        #expect(!Self.tab().canBeRenamed)
        #expect(!Self.tab(text: "").isBlankQueryTab)
    }

    @Test("The team's query a tab edits comes back with the saved tab, its unsaved SQL still unsaved")
    func persists() throws {
        let data = try JSONEncoder().encode(Self.tab(text: "select 2").toPersistedTab())
        let restored = QueryTab(from: try JSONDecoder().decode(PersistedTab.self, from: data), defaultPageSize: 1_000)

        #expect(restored.content.teamOrigin?.rowID == "team_acme/q1")
        #expect(restored.content.isTeamQueryDirty)
    }

    @Test("A restored tab that lost its long text lets go of the team's query, so Save can't empty it")
    func lostText() {
        var persisted = Self.tab(text: "").toPersistedTab()
        persisted.overflowFileName = "missing.sql"

        #expect(QueryTab(from: persisted, defaultPageSize: 1_000).content.teamOrigin == nil)
    }

    @Test("A teammate's version shows in a clean tab, and never over the person's own SQL")
    func followsTheTeam() throws {
        let origin = TeamQueryOrigin(QueryMoveFixture.teamQuery("q1"))
        let newer = QueryMoveFixture.teamQuery("q1", name: "All orders", query: "select 3")

        let followed = try #require(origin.following(newer, text: "select 1"))
        #expect(followed.text == "select 3")
        #expect(followed.origin.name == "All orders")
        #expect(origin.following(newer, text: "select 2") == nil)
        #expect(origin.following(newer, text: "select 3")?.origin.query == "select 3")
        #expect(origin.following(QueryMoveFixture.teamQuery("q1"), text: "select 1") == nil)
    }

    @Test("A save still waiting on this Mac isn't replaced by the team's old SQL, nor sent as what the team had")
    func waitingSave() {
        var origin = TeamQueryOrigin(QueryMoveFixture.teamQuery("q1"))
        origin.recordSave(of: "select 2", isSent: false)

        #expect(!origin.isDirty("select 2"))
        #expect(origin.argument.query == "select 1")
        #expect(origin.following(QueryMoveFixture.teamQuery("q1"), text: "select 2") == nil)

        origin.recordSave(of: "select 2", isSent: true)
        #expect(origin.argument.query == "select 2")
        #expect(origin.unsentQuery == nil)
    }

    @Test("Saving a query that left the team sends nothing, since that would bring it back")
    func queryThatLeft() async throws {
        let fixture = try await TeamLibraryFixture()
        try await fixture.start()
        let origin = TeamQueryOrigin(QueryMoveFixture.teamQuery("q1", team: TeamLibraryFixture.team))

        let outcome = await TeamQuerySaving.save(origin.argument, origin: origin, through: fixture.library, note: { _ in })

        #expect(outcome == .failed("This item isn't there anymore. Someone may have moved or deleted it."))
        #expect(fixture.engine.moveBook.savedEdits.isEmpty)
    }

    @Test("The sheet's edit changes only what the person changed")
    func draft() {
        let query = QueryMoveFixture.teamQuery("q1", folder: "f1", connection: "c1")
        let origin = TeamQueryOrigin(query)
        var draft = TeamQueryDraft(query)

        #expect(draft.applied(to: origin) == origin.argument)
        draft.name = "  Orders by day "
        #expect(draft.applied(to: origin).name == "Orders by day")
        draft.query = " \n"
        #expect(!draft.isValid)
    }
}
