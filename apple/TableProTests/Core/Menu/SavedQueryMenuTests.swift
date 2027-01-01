//
//  SavedQueryMenuTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

@MainActor
struct SavedQueryMenuTests {
    @Test("Query > Saved Query lists every command, one move per team, for whichever list has the keyboard")
    func listsEveryCommand() {
        let menu = NSMenu()
        SavedQueryMenuDelegate(teams: { QueryMoveFixture.teams }).menuNeedsUpdate(menu)
        let items = menu.items.filter { !$0.isSeparatorItem }

        #expect(items.map(\.title) == [
            "Edit…", "Show History", "Copy to My Queries", "Move to My Queries", "Move to Acme", "Move to Beta",
            "Show Move Status…", "Cancel Move",
        ])
        #expect(items.allSatisfy { $0.target == nil && $0.action != nil })
        #expect(items.compactMap { ($0.representedObject as? SavedQueryDestination)?.place } == [
            .myQueries, .team(QueryMoveFixture.acme), .team(QueryMoveFixture.beta)
        ])
    }

    @Test("With no list behind it, no command can run")
    func dimsWithoutASelection() {
        let menu = NSMenu()
        SavedQueryMenuDelegate(teams: { QueryMoveFixture.teams }).menuNeedsUpdate(menu)
        let outlineView = FavoritesNSOutlineView()

        #expect(menu.items.filter { !$0.isSeparatorItem }.allSatisfy { !outlineView.validateUserInterfaceItem($0) })
    }
}
