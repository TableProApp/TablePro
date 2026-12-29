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

        let followed = try #require(origin.following(newer, text: "select 1", hold: nil))
        #expect(followed.text == "select 3")
        #expect(followed.origin.name == "All orders")
        #expect(origin.following(newer, text: "select 2", hold: nil) == nil)
        #expect(origin.following(newer, text: "select 3", hold: nil)?.origin.query == "select 3")
        #expect(origin.following(QueryMoveFixture.teamQuery("q1"), text: "select 1", hold: nil) == nil)
    }

    @Test("A second save starts from the first one's text, sent or not, so it never contests itself")
    func secondSave() {
        var origin = TeamQueryOrigin(QueryMoveFixture.teamQuery("q1"))
        origin.recordSave(of: "select 2")

        #expect(!origin.isDirty("select 2"))
        #expect(origin.argument.query == "select 2")
    }

    @Test("What the team refused comes back with the saved tab, until a save goes through")
    func refusedText() throws {
        var tab = Self.tab(text: "select 2")
        tab.content.teamOrigin?.recordRefusal(of: "select 2")
        let data = try JSONEncoder().encode(tab.toPersistedTab())
        var origin = try #require(try JSONDecoder().decode(PersistedTab.self, from: data).teamOrigin)

        #expect(origin.refusedArgument?.query == "select 2")
        #expect(origin.argument.query == "select 1")
        origin.recordSave(of: "select 3")
        #expect(origin.refusedArgument == nil)
    }

    @Test("While the team doesn't have the last save, the library's text changes nothing in the tab", arguments: [
        TeamQueryHold.conflict, TeamQueryHold.refused(code: "too_large"), TeamQueryHold.unknown(.stateUnreadable)
    ])
    func heldSave(hold: TeamQueryHold) {
        let origin = TeamQueryOrigin(QueryMoveFixture.teamQuery("q1"))

        #expect(origin.following(QueryMoveFixture.teamQuery("q1", query: "select 2"), text: "select 2", hold: hold) == nil)
        #expect(origin.following(QueryMoveFixture.teamQuery("q1", query: "select 3"), text: "select 1", hold: hold) == nil)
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
