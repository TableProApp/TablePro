//
//  QueryResultStatesTests.swift
//  TableProTests
//

import Foundation
import Testing

@testable import TablePro

@MainActor
struct QueryResultStatesTests {
    private final class RunCount {
        var value = 0
    }

    @Test("Before the first run the pane offers Run and says tables open from the sidebar without a query")
    func beforeFirstRunOffersRun() {
        let runs = RunCount()
        let content = StatePaneContent(QueryResultStates.beforeFirstRun(
            run: PaneAction("Run", identifier: "results-run") { runs.value += 1 }
        ))

        #expect(content.kind == .empty)
        #expect(content.title == "Run a Query to See Results")
        #expect(content.message == "To browse a table without writing a query, click it in the sidebar.")
        content.primary?.perform()
        #expect(runs.value == 1)
    }

    @Test("Without a session the pane still explains itself, with nothing to press")
    func beforeFirstRunWithoutASession() {
        let content = StatePaneContent(QueryResultStates.beforeFirstRun(run: nil))
        #expect(content.primary == nil)
        #expect(content.title == "Run a Query to See Results")
    }

    @Test("A statement that ran says how many rows it changed and how long it took")
    func statementRanWording() {
        #expect(QueryResultStates.statementRanTitle == "Statement Ran")
        #expect(QueryResultStates.statementRanMessage(rowsAffected: 3, executionTime: 0.012) == "3 rows changed in 12 ms.")
        #expect(QueryResultStates.statementRanMessage(rowsAffected: 1, executionTime: 0.012) == "1 row changed in 12 ms.")
        #expect(QueryResultStates.statementRanMessage(rowsAffected: 2, executionTime: nil) == "2 rows changed.")
        #expect(QueryResultStates.statementRanMessage(rowsAffected: 1, executionTime: nil) == "1 row changed.")
        #expect(QueryResultStates.statementRanMessage(rowsAffected: 0, executionTime: 1.5) == "Ran in 1.50 s.")
        #expect(QueryResultStates.statementRanMessage(rowsAffected: 0, executionTime: nil) == nil)
    }
}
