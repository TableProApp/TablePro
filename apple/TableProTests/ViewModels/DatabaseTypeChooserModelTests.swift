//
//  DatabaseTypeChooserModelTests.swift
//  TableProTests
//
//  The chooser's filter matches taglines and category names as well as driver names, so the first
//  row on screen is routinely not the best answer. Arming it would let Return commit a driver the
//  user never looked at, and on an existing connection a type change resets its credentials, SSL,
//  driver options and transport.
//

import Foundation
import Testing

@testable import TablePro

@MainActor
struct DatabaseTypeChooserModelTests {
    /// Named explicitly rather than taken from `PluginManager`, which loads no plugins under XCTest.
    private func model() -> DatabaseTypeChooserModel {
        DatabaseTypeChooserModel(types: [.postgresql, .cockroachdb, .pglite, .mysql, .mariadb, .sqlite])
    }

    @Test("a query naming a driver exactly lists and arms that driver ahead of a tagline hit")
    func exactNameOutranksATaglineMatch() {
        let model = model()
        model.searchText = "PostgreSQL"

        #expect(
            model.orderedTypes.contains(.cockroachdb),
            "CockroachDB's tagline mentions PostgreSQL, so it is still a visible result"
        )
        #expect(model.orderedTypes.first == .postgresql, "The named driver lists first, ahead of CockroachDB")
        #expect(model.highlightedType == .postgresql, "The armed row must be the driver that was named")
    }

    // "p" armed PGlite, and "post" kept it because PGlite's tagline says Postgres, so Return opened PGlite.
    @Test("typing on past a prefix moves the highlight to the best match")
    func typingOnArmsTheBestMatch() {
        let model = model()
        model.searchText = "p"
        #expect(model.highlightedType == .pglite, "Both names start with p, and PGlite sorts first")

        for query in ["po", "pos", "post"] {
            model.searchText = query
            #expect(model.highlightedType == .postgresql, "\(query) begins only PostgreSQL's name")
            #expect(model.orderedTypes.first == .postgresql)
        }
    }

    @Test("a name match lists ahead of matches on the tagline or category")
    func nameMatchesListFirst() {
        let model = model()
        model.searchText = "sql"
        let rows = model.orderedTypes
        let named = rows.prefix { $0.rawValue.lowercased().contains("sql") }
        #expect(named.count == rows.filter { $0.rawValue.lowercased().contains("sql") }.count)
        #expect(model.highlightedType == .sqlite, "A name that begins with the query outranks one that holds it")
    }

    @Test("MySQL is armed over MariaDB, whose tagline names it")
    func exactNameOutranksAForkTagline() {
        let model = model()
        model.searchText = "MySQL"
        #expect(model.highlightedType == .mysql)
    }

    @Test("a prefix arms the driver it begins")
    func prefixArmsTheDriver() {
        let model = model()
        model.searchText = "postgre"
        #expect(model.highlightedType == .postgresql)
    }

    @Test("a sole match is armed even when only its tagline matched")
    func soleTaglineMatchIsArmed() {
        let model = model()
        model.searchText = "Distributed"

        #expect(model.orderedTypes == [.cockroachdb], "Only CockroachDB's tagline says Distributed")
        #expect(
            model.highlightedType == .cockroachdb,
            "One row is unambiguous, which is the whole point of arming it"
        )
    }

    @Test("several matches with no driver-name hit arm nothing")
    func ambiguousNonNameMatchArmsNothing() {
        let model = model()
        model.searchText = DatabaseCategory.relational.displayName

        #expect(model.orderedTypes.count > 1, "Every relational driver matches on category alone")
        #expect(
            model.orderedTypes.allSatisfy {
                !$0.rawValue.lowercased().contains(DatabaseCategory.relational.displayName.lowercased())
            },
            "None of them matched on its own name"
        )
        #expect(
            model.highlightedType == nil,
            "No row is a defensible default among many, so Continue stays dimmed"
        )
    }

    @Test("filtering to a single result arms it")
    func soleMatchIsArmed() {
        let model = model()
        model.searchText = "SQLite"
        #expect(model.orderedTypes == [.sqlite])
        #expect(model.highlightedType == .sqlite)
    }

    @Test("a query matching nothing clears the highlight")
    func noMatchClearsTheHighlight() {
        let model = model()
        model.searchText = "SQLite"
        #expect(model.highlightedType == .sqlite)

        model.searchText = "nothing matches this"
        #expect(model.orderedTypes.isEmpty)
        #expect(model.highlightedType == nil)
    }

    @Test("a highlight the query still shows survives further typing")
    func visibleHighlightSurvives() {
        let model = model()
        model.highlightedType = .postgresql
        model.searchText = "postgres"
        #expect(model.highlightedType == .postgresql)
    }

    @Test("clearing the query keeps the driver the user had narrowed to")
    func clearingKeepsAVisibleHighlight() {
        let model = model()
        model.searchText = "SQLite"
        #expect(model.highlightedType == .sqlite)

        model.searchText = ""
        #expect(
            model.highlightedType == .sqlite,
            "Every driver is visible again and this one still is, so the choice stands"
        )
    }

    @Test("a fresh model with no query arms nothing")
    func emptyQueryOnOpenArmsNothing() {
        let model = model()
        model.searchText = ""
        #expect(model.highlightedType == nil, "Opening the chooser must not pre-arm a driver")
    }

    @Test("arrowing walks the rows in the order the list draws them")
    func arrowingFollowsDisplayOrder() {
        let model = model()
        let rows = model.orderedTypes
        #expect(rows.count > 2)

        model.moveHighlight(by: 1)
        #expect(model.highlightedType == rows.first)

        model.moveHighlight(by: 1)
        #expect(model.highlightedType == rows[1])

        model.moveHighlight(by: -1)
        #expect(model.highlightedType == rows.first)
    }

    @Test("arrowing stops at the ends rather than wrapping")
    func arrowingClampsAtTheEnds() {
        let model = model()
        let rows = model.orderedTypes

        model.highlightedType = rows.first
        model.moveHighlight(by: -1)
        #expect(model.highlightedType == rows.first)

        model.highlightedType = rows.last
        model.moveHighlight(by: 1)
        #expect(model.highlightedType == rows.last)
    }

    @Test("arrowing up from nothing arms the last row")
    func arrowingUpFromNothingArmsTheLast() {
        let model = model()
        model.moveHighlight(by: -1)
        #expect(model.highlightedType == model.orderedTypes.last)
    }

    @Test("preselecting an initial type is left alone by the filter it still matches")
    func preselectSurvivesAMatchingFilter() {
        let model = model()
        model.preselect(.mariadb)
        model.searchText = "Maria"
        #expect(model.highlightedType == .mariadb)
    }

    @Test("each engine is listed once, SQLite under Files")
    func eachEngineOnce() {
        let model = model()
        let rows = model.orderedTypes
        #expect(rows.count == Set(rows).count)
        #expect(model.groups.first { $0.engines.contains { $0.type == .sqlite } }?.section == .files)
    }

    @Test("a URL typed or pasted into the search field is detected and narrows the list to its engine")
    func urlInTheSearchFieldIsDetected() {
        let model = model()
        model.searchText = "postgres://ada@db.example.com/billing"

        #expect(model.detectedURL?.type == .postgresql)
        #expect(model.detectedEngineName == "PostgreSQL")
        #expect(model.orderedTypes == [.postgresql])
        #expect(model.highlightedType == .postgresql)
    }

    @Test("dismissing a URL that came through the search field clears the field")
    func dismissingClearsTheSearchURL() {
        let model = model()
        model.searchText = "mysql://root@localhost/shop"
        model.dismissDetectedURL()

        #expect(model.detectedURL == nil)
        #expect(model.searchText.isEmpty)
        #expect(model.orderedTypes.count == 6)
    }

    @Test("a paste outside the search field selects the URL's engine and keeps the query")
    func pasteOutsideTheFieldKeepsTheQuery() {
        let model = model()
        #expect(model.receivePaste("mariadb://app@db.internal:3306/orders\n"))

        #expect(model.detectedURL?.type == .mariadb)
        #expect(model.searchText.isEmpty)
        #expect(model.highlightedType == .mariadb)
        #expect(model.orderedTypes.count == 6, "The list is not narrowed by a paste it did not receive as a query")
    }

    @Test("a paste that is no connection URL changes nothing")
    func pasteOfPlainTextIsIgnored() {
        let model = model()
        model.preselect(.mysql)
        #expect(!model.receivePaste("just some words"))
        #expect(model.detectedURL == nil)
        #expect(model.highlightedType == .mysql)
    }

    @Test("typing after a paste drops the notice the paste raised")
    func typingDropsAPastedURL() {
        let model = model()
        model.receivePaste("postgresql://host/db")
        model.searchText = "my"
        #expect(model.detectedURL == nil)
    }

    @Test("a waiting Continue is dropped when the selection moves to another engine")
    func pendingContinueFollowsTheSelection() {
        let model = model()
        model.preselect(.postgresql)
        model.continueAfterInstall(.postgresql)
        #expect(model.pendingContinue == .postgresql)

        model.highlightedType = .mysql
        #expect(model.pendingContinue == nil)
        #expect(!model.takePendingContinue(for: .postgresql))
    }

    @Test("a waiting Continue is taken once, for the engine it waits on")
    func pendingContinueIsTakenOnce() {
        let model = model()
        model.preselect(.mysql)
        model.continueAfterInstall(.mysql)

        #expect(!model.takePendingContinue(for: .postgresql))
        #expect(model.takePendingContinue(for: .mysql))
        #expect(!model.takePendingContinue(for: .mysql))
    }

    @Test("leaving the step drops a waiting Continue, so a late install does not move it on")
    func droppedContinueIsNotTaken() {
        let model = model()
        model.preselect(.mysql)
        model.continueAfterInstall(.mysql)
        model.dropPendingContinue()

        #expect(!model.takePendingContinue(for: .mysql))
    }
}
