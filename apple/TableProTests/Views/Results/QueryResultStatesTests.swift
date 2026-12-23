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
        #expect(content.primary == nil, "the toolbar's Run is the one prominent button")
        content.secondary.first?.perform()
        #expect(runs.value == 1)
    }

    @Test("Without a session the pane still explains itself, with nothing to press")
    func beforeFirstRunWithoutASession() {
        let content = StatePaneContent(QueryResultStates.beforeFirstRun(run: nil))
        #expect(content.actions.isEmpty)
        #expect(content.title == "Run a Query to See Results")
    }

    @Test("A query with no rows says so and how long it ran")
    func noRowsWording() {
        let content = StatePaneContent(QueryResultStates.noRows(executionTime: 0.012))
        #expect(content.kind == .empty)
        #expect(content.title == "No Rows")
        #expect(content.message == "Ran in 12 ms.")
        #expect(StatePaneContent(QueryResultStates.noRows(executionTime: nil)).message == nil)
    }

    @Test("A table whose load was canceled is an empty state with Load Table, not a failure")
    func notLoadedWording() {
        let loads = RunCount()
        let content = StatePaneContent(QueryResultStates.notLoaded(
            tableName: "orders", load: PaneAction("Load Table") { loads.value += 1 }
        ))
        #expect(content.kind == .empty)
        #expect(content.title == "Table Not Loaded")
        #expect(content.message == "Loading “orders” was canceled.")
        content.primary?.perform()
        #expect(loads.value == 1)
    }

    @Test("A failed table load leads with Try Again, then the filter and the details")
    func failedTableLoadSteps() {
        let steps = QueryFailureSteps(tryAgain: {}, editFilter: {}, showDetails: {})
        let content = StatePaneContent(QueryResultStates.failed(QueryFailure(message: "boom"), steps: steps))
        #expect(content.kind == .failed)
        #expect(content.primary?.title == "Try Again")
        #expect(content.secondary.map { $0.title } == ["Edit Filter", "Show Details"])
        #expect(content.messageIdentifier == "query-error-message")
    }

    @Test("Show in Editor is offered beside Fix with AI and is never the prominent button")
    func failedQuerySteps() {
        let withAI = QueryFailureSteps(fixWithAI: {}, showInEditor: {}, showDetails: {})
        #expect(withAI.all.map { $0.title } == ["Fix with AI", "Show in Editor", "Show Details"])
        #expect(withAI.all.count <= NoticeBarContent.maximumActions)

        let withoutAI = QueryFailureSteps(showInEditor: {}, showDetails: {})
        #expect(withoutAI.primary == nil)
        #expect(withoutAI.secondary.map { $0.title } == ["Show in Editor", "Show Details"])
    }

    @Test("The words about the previous result are their own line, so a long failure never cuts them off")
    func previousResultIsItsOwnLine() {
        let note = QueryResultStates.previousResult
        let content = NoticeBarContent(severity: .error, message: "Syntax Error", detail: "boom", note: note)
        #expect(content.detail == "boom")
        #expect(content.note == "Showing the previous result.")
        #expect(content.accessibilityLabel == "Error, Syntax Error, boom, Showing the previous result.")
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
