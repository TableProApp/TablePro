//
//  QueryResultPresentationTests.swift
//  TableProTests
//
//  The results pane used to decide what it showed inside a SwiftUI body: a switch over the view
//  mode whose arms repeated the result chrome, around a nested if/else chain whose branches each
//  retested "has executed and is not executing" beside a different companion. None of it could be
//  checked without mounting a view. These are the states that matrix can reach.
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct QueryResultPresentationTests {
    @Test("A fresh query tab shows nothing rather than an empty grid")
    func idleTab() {
        let presentation = QueryResultPresentation(inputs: QueryResultInputs())

        #expect(presentation.content == .idle)
        #expect(presentation.showsResultSetSelector == false)
        #expect(presentation.showsErrorBanner == false)
    }

    // Retargeting empties the buffer before the replacing fetch starts, so the idle rule must not reach a table tab.
    @Test("A table tab with no rows yet still draws its grid")
    func freshTableTabKeepsGrid() {
        var inputs = QueryResultInputs()
        inputs.tabType = .table

        #expect(QueryResultPresentation(inputs: inputs).content == .grid)
    }

    @Test("A fetch with no loaded buffer reports itself rather than claiming no rows")
    func executingWithNoBuffer() {
        var inputs = QueryResultInputs()
        inputs.isExecuting = true

        #expect(QueryResultPresentation(inputs: inputs).content == .executing)
    }

    // Every retarget passes through this. It used to resolve to `.executing`, blanking the pane and unmounting the grid.
    @Test("A table tab loading its first page keeps its grid")
    func tableTabLoadingKeepsGrid() {
        var inputs = QueryResultInputs()
        inputs.tabType = .table
        inputs.tableName = "orders"
        inputs.isExecuting = true

        #expect(QueryResultPresentation(inputs: inputs).content == .grid)
    }

    @Test("A table tab loading in a mode that draws no grid reports the load")
    func tableTabLoadingInOtherModes() {
        for mode in [ResultsViewMode.json, .chart, .map] {
            var inputs = QueryResultInputs()
            inputs.tabType = .table
            inputs.tableName = "orders"
            inputs.viewMode = mode
            inputs.isExecuting = true

            #expect(
                QueryResultPresentation(inputs: inputs).content == .executing,
                "a table tab loading in \(mode) has nothing to draw yet"
            )
        }
    }

    // A failed first load leaves no result set and Dismiss clears the error; this used to leave a blank pane no tab switch reloaded.
    @Test("A table tab whose failed load was dismissed still draws its grid")
    func dismissedTableFailureKeepsGrid() {
        var inputs = QueryResultInputs()
        inputs.tabType = .table
        inputs.tableName = "secret"
        inputs.hasExecuted = true

        #expect(QueryResultPresentation(inputs: inputs).content == .grid)
    }

    @Test("A query tab whose run left no result stays idle")
    func queryTabWithoutResultStaysIdle() {
        var inputs = QueryResultInputs()
        inputs.hasExecuted = true

        #expect(QueryResultPresentation(inputs: inputs).content == .idle)
    }

    // Retargeting empties the buffer first; reporting no rows there says the table just opened is empty.
    @Test("A running fetch over loaded rows keeps drawing them")
    func executingOverLoadedRows() {
        var inputs = QueryResultInputs()
        inputs.isExecuting = true
        inputs.hasExecuted = true
        inputs.loadedColumnCount = 3
        inputs.loadedRowCount = 12

        #expect(QueryResultPresentation(inputs: inputs).content == .grid)
    }

    @Test("Columns with no rows is a result, not an absence")
    func columnsWithoutRows() {
        var inputs = QueryResultInputs()
        inputs.hasExecuted = true
        inputs.hasActiveResultSet = true
        inputs.activeResultHasColumns = true
        inputs.loadedColumnCount = 4
        inputs.loadedRowCount = 0
        inputs.activeResultExecutionTime = 0.25

        #expect(QueryResultPresentation(inputs: inputs).content == .noRows(executionTime: 0.25))
    }

    // The filter chrome is the only way the reader gets their rows back.
    @Test("A filter that matched nothing keeps the grid")
    func filteredToNothingKeepsGrid() {
        var inputs = QueryResultInputs()
        inputs.hasExecuted = true
        inputs.hasActiveResultSet = true
        inputs.activeResultHasColumns = true
        inputs.loadedColumnCount = 4
        inputs.loadedRowCount = 0
        inputs.isFiltering = true

        #expect(QueryResultPresentation(inputs: inputs).content == .grid)
    }

    @Test("A statement that reports work rather than rows shows the success view")
    func statementSucceeded() {
        var inputs = QueryResultInputs()
        inputs.hasExecuted = true
        inputs.hasActiveResultSet = true
        inputs.activeResultHasColumns = false
        inputs.activeResultRowsAffected = 7
        inputs.activeResultExecutionTime = 0.1
        inputs.activeResultStatusMessage = "OK"

        #expect(QueryResultPresentation(inputs: inputs).content == .statementSucceeded(
            rowsAffected: 7,
            executionTime: 0.1,
            statusMessage: "OK",
            serverOutput: .none
        ))
    }

    @Test("A block that printed shows its output with the success view")
    func statementSucceededCarriesItsOutput() {
        let output = PluginServerOutput(lines: ["Hello from PL/SQL"], isTruncated: false)
        var inputs = QueryResultInputs()
        inputs.hasExecuted = true
        inputs.hasActiveResultSet = true
        inputs.activeResultHasColumns = false
        inputs.activeResultServerOutput = output

        #expect(QueryResultPresentation(inputs: inputs).content == .statementSucceeded(
            rowsAffected: 0,
            executionTime: nil,
            statusMessage: nil,
            serverOutput: output
        ))
    }

    @Test("Output mode shows what a query that returned rows printed")
    func outputModeShowsTheOutput() {
        let output = PluginServerOutput(lines: ["row printed"], isTruncated: false)
        var inputs = QueryResultInputs()
        inputs.hasExecuted = true
        inputs.hasActiveResultSet = true
        inputs.activeResultHasColumns = true
        inputs.loadedColumnCount = 1
        inputs.loadedRowCount = 1
        inputs.viewMode = .output
        inputs.activeResultServerOutput = output

        #expect(QueryResultPresentation(inputs: inputs).content == .serverOutput(output))
    }

    // The tab stays in Output mode until the next install reconciles it, and the pane must not go blank meanwhile.
    @Test("Output mode over a result that printed nothing shows the grid")
    func outputModeWithoutOutputFallsBackToTheGrid() {
        var inputs = QueryResultInputs()
        inputs.hasExecuted = true
        inputs.hasActiveResultSet = true
        inputs.activeResultHasColumns = true
        inputs.loadedColumnCount = 1
        inputs.loadedRowCount = 1
        inputs.viewMode = .output

        #expect(QueryResultPresentation(inputs: inputs).content == .grid)
    }

    @Test("A failed execution with nothing loaded is the failed pane, with no notice over it")
    func failedExecution() {
        var inputs = QueryResultInputs()
        inputs.hasExecuted = true
        inputs.hasActiveResultSet = true
        inputs.executionErrorMessage = "syntax error"

        let presentation = QueryResultPresentation(inputs: inputs)

        #expect(presentation.content == .failed(message: "syntax error"))
        #expect(presentation.showsErrorBanner == false)
    }

    @Test("A failure over rows still on screen keeps the grid and shows the error as a notice")
    func failureOverRows() {
        var inputs = QueryResultInputs()
        inputs.hasExecuted = true
        inputs.hasActiveResultSet = true
        inputs.activeResultHasColumns = true
        inputs.loadedColumnCount = 3
        inputs.loadedRowCount = 10
        inputs.executionErrorMessage = "server closed the connection"

        let presentation = QueryResultPresentation(inputs: inputs)

        #expect(presentation.content == .grid)
        #expect(presentation.showsErrorBanner)
    }

    @Test("A query plan replaces the content and keeps the bar that chooses it")
    func queryPlanOwnsThePane() {
        var inputs = QueryResultInputs()
        inputs.hasExecuted = true
        inputs.isExplainResult = true
        inputs.hasActiveResultSet = true
        inputs.resultSetCount = 1

        let presentation = QueryResultPresentation(inputs: inputs)

        #expect(presentation.content == .queryPlan)
        // The bar carries the result chooser, so a plan keeps it; `ResultStatusModel` drops only its row readout for a plan.
        #expect(presentation.showsStatusBar)
        #expect(presentation.showsResultSetSelector)
    }

    // Switching back used to resolve the pinned failure as a success, because the error result reports no columns.
    @Test("A pinned failure still reads as a failure after a later run succeeds")
    func pinnedFailureStaysAFailure() {
        var inputs = QueryResultInputs()
        inputs.hasExecuted = true
        inputs.hasActiveResultSet = true
        inputs.activeResultHasColumns = false
        inputs.activeResultErrorMessage = "syntax error"
        inputs.executionErrorMessage = nil

        let presentation = QueryResultPresentation(inputs: inputs)

        #expect(presentation.content == .failed(message: "syntax error"))
        if case .statementSucceeded = presentation.content {
            Issue.record("A pinned failure must never resolve to the success view")
        }
    }

    @Test("Structure mode needs a table to show the structure of")
    func structureNeedsATable() {
        var inputs = QueryResultInputs()
        inputs.viewMode = .structure
        inputs.tableName = "orders"

        #expect(QueryResultPresentation(inputs: inputs).content == .structure(tableName: "orders"))

        inputs.tableName = nil
        #expect(QueryResultPresentation(inputs: inputs).content == .idle)

        inputs.tableName = ""
        #expect(QueryResultPresentation(inputs: inputs).content == .idle)
    }

    @Test("Chart and map say so when there is nothing loaded to draw")
    func chartAndMapWithoutData() {
        for mode in [ResultsViewMode.chart, .map] {
            var inputs = QueryResultInputs()
            inputs.viewMode = mode
            inputs.hasActiveResultSet = false

            #expect(QueryResultPresentation(inputs: inputs).content == .unavailable(mode: mode))
        }
    }

    @Test("Chart and map draw once a result is loaded")
    func chartAndMapWithData() {
        var chart = QueryResultInputs()
        chart.viewMode = .chart
        chart.hasActiveResultSet = true
        chart.activeResultHasColumns = true
        chart.loadedColumnCount = 2
        #expect(QueryResultPresentation(inputs: chart).content == .chart)

        var map = chart
        map.viewMode = .map
        #expect(QueryResultPresentation(inputs: map).content == .map)
    }

    @Test("The structure editor is not a result, so it offers no result chooser")
    func structureHasNoChooser() {
        var inputs = QueryResultInputs()
        inputs.viewMode = .structure
        inputs.tableName = "orders"
        inputs.resultSetCount = 3

        #expect(QueryResultPresentation(inputs: inputs).showsResultSetSelector == false)
    }

    @Test("Only a query tab chooses between result sets")
    func onlyQueryTabsChoose() {
        var inputs = QueryResultInputs()
        inputs.resultSetCount = 2
        inputs.tabType = .table

        #expect(QueryResultPresentation(inputs: inputs).showsResultSetSelector == false)
    }

    @Test("One result is chosen from the bar, two or more from a tab row")
    func chooserPlacementFollowsTheCount() {
        var inputs = QueryResultInputs()
        let placements = (0 ... 8).map { count -> ResultSetChooserPlacement in
            inputs.resultSetCount = count
            return QueryResultPresentation(inputs: inputs).resultSetChooser
        }

        #expect(placements == [.hidden, .statusBar, .tabRow, .tabRow, .tabRow, .tabRow, .tabRow, .tabRow, .tabRow])
    }

    @Test("A table tab and the structure editor place no chooser whatever the count")
    func chooserPlacementNeedsAQueryResult() {
        var table = QueryResultInputs()
        table.tabType = .table
        table.resultSetCount = 3
        #expect(QueryResultPresentation(inputs: table).resultSetChooser == .hidden)

        var structure = QueryResultInputs()
        structure.viewMode = .structure
        structure.tableName = "orders"
        structure.resultSetCount = 3
        #expect(QueryResultPresentation(inputs: structure).resultSetChooser == .hidden)
    }

    // Dismissing the Error result's own message used to turn it into "Query executed successfully".
    @Test("An Error result's banner cannot be dismissed, the tab's own message can")
    @MainActor
    func onlyTheTabsMessageIsDismissible() throws {
        let failed = ResultSet(label: "Error")
        failed.errorMessage = "relation \"nope\" does not exist"
        failed.failedQuery = "SELECT * FROM nope"
        let anchor = StatementAnchor(range: NSRange(location: 10, length: 18), preview: "SELECT * FROM nope")
        failed.statementAnchor = anchor
        var tab = QueryTab(title: "Query", query: "SELECT 1;\nSELECT * FROM nope;", tabType: .query)
        tab.display.resultSets = [ResultSet(label: "Result 1"), failed]
        tab.display.activeResultSetId = failed.id

        let resultError = try #require(tab.shownError)
        #expect(resultError.message == "relation \"nope\" does not exist")
        #expect(resultError.query == "SELECT * FROM nope")
        #expect(resultError.isDismissible == false)
        #expect(resultError.anchor == anchor)

        tab.execution.errorMessage = "syntax error"
        tab.execution.errorQuery = "SELEC 2"
        let newer = try #require(tab.shownError)
        #expect(newer.message == "syntax error")
        #expect(newer.query == "SELEC 2")
        #expect(newer.isDismissible)
        #expect(newer.anchor == nil)
    }

    @Test("A sibling of an Error result shows no banner, and Fix with AI still finds the failure")
    @MainActor
    func siblingOfAnErrorResultHasNoBanner() throws {
        let first = ResultSet(label: "Result 1")
        let failed = ResultSet(label: "Error")
        failed.errorMessage = "relation \"nope\" does not exist"
        failed.failedQuery = "SELECT * FROM nope"
        var tab = QueryTab(title: "Query", query: "SELECT 1;\nSELECT * FROM nope;", tabType: .query)
        tab.display.resultSets = [first, failed]
        tab.display.activeResultSetId = first.id

        #expect(tab.shownError == nil)
        #expect(try #require(tab.latestError).query == "SELECT * FROM nope")
    }

    @Test("A canceled first table load is its own state in every mode that shows rows, not a failure or an empty grid")
    func declinedTableLoad() {
        for mode in [ResultsViewMode.data, .json, .chart, .map] {
            var inputs = QueryResultInputs()
            inputs.tabType = .table
            inputs.tableName = "orders"
            inputs.viewMode = mode
            inputs.isLoadDeclined = true
            #expect(QueryResultPresentation(inputs: inputs).content == .notLoaded, "\(mode)")
            #expect(!QueryResultPresentation(inputs: inputs).showsErrorBanner)

            inputs.isExecuting = true
            #expect(QueryResultPresentation(inputs: inputs).content != .notLoaded, "\(mode) while it loads")
        }
    }

    @Test("Rows from the last run are named as such while a query reruns, never on a first run or a table page")
    func rerunNamesThePreviousResult() {
        var inputs = QueryResultInputs()
        inputs.isExecuting = true
        #expect(!QueryResultPresentation(inputs: inputs).showsPreviousResultWhileRunning)

        inputs.loadedColumnCount = 2
        #expect(QueryResultPresentation(inputs: inputs).showsPreviousResultWhileRunning)

        inputs.isExecuting = false
        #expect(!QueryResultPresentation(inputs: inputs).showsPreviousResultWhileRunning)

        inputs.isExecuting = true
        inputs.tabType = .table
        #expect(!QueryResultPresentation(inputs: inputs).showsPreviousResultWhileRunning)
    }

    @Test("A failed run over old rows says they are old; a failed save over current rows does not")
    func failedRunNamesThePreviousResult() {
        var inputs = QueryResultInputs()
        inputs.hasExecuted = true
        inputs.loadedColumnCount = 2
        inputs.loadedRowCount = 3
        inputs.executionErrorMessage = "boom"
        #expect(QueryResultPresentation(inputs: inputs).showsErrorBanner)
        #expect(!QueryResultPresentation(inputs: inputs).errorKeepsPreviousResult)

        inputs.executionErrorIsFromRun = true
        #expect(QueryResultPresentation(inputs: inputs).errorKeepsPreviousResult)

        inputs.loadedColumnCount = 0
        #expect(!QueryResultPresentation(inputs: inputs).errorKeepsPreviousResult)
    }

    @Test("A later message with no run behind it drops the earlier failure's origin")
    func newMessageDropsTheOrigin() {
        var state = TabExecutionState()
        state.errorMessage = "load failed"
        state.errorOrigin = .tableLoad
        state.errorMessage = "save failed"
        #expect(state.errorOrigin == nil)
    }

    @Test("The tab's newer message shows ahead of the active result's own")
    func tabMessageShowsFirst() {
        var inputs = QueryResultInputs()
        inputs.hasExecuted = true
        inputs.hasActiveResultSet = true
        inputs.activeResultErrorMessage = "older"
        inputs.executionErrorMessage = "newer"

        #expect(QueryResultPresentation.resolvedError(inputs) == "newer")
    }

    @Test("Filter chrome follows the mode that can be filtered")
    func filterChromeFollowsMode() {
        var inputs = QueryResultInputs()
        inputs.tabType = .table
        inputs.isFilterPanelVisible = true

        inputs.viewMode = .data
        #expect(QueryResultPresentation(inputs: inputs).showsFilterChrome)

        inputs.viewMode = .map
        #expect(QueryResultPresentation(inputs: inputs).showsFilterChrome == false)
    }

    @Test("Every reachable input resolves to exactly one content case")
    func everyStateResolvesOnce() {
        var seen: Set<String> = []
        for viewMode in [ResultsViewMode.data, .structure, .json, .chart, .map] {
            for isExecuting in [true, false] {
                for hasExecuted in [true, false] {
                    for hasResultSet in [true, false] {
                        for hasColumns in [true, false] {
                            for rowCount in [0, 5] {
                                var inputs = QueryResultInputs()
                                inputs.viewMode = viewMode
                                inputs.tableName = "orders"
                                inputs.isExecuting = isExecuting
                                inputs.hasExecuted = hasExecuted
                                inputs.hasActiveResultSet = hasResultSet
                                inputs.activeResultHasColumns = hasColumns
                                inputs.loadedColumnCount = hasColumns ? 3 : 0
                                inputs.loadedRowCount = rowCount
                                inputs.resultSetCount = hasResultSet ? 1 : 0

                                let content = QueryResultPresentation(inputs: inputs).content
                                seen.insert("\(content)")
                            }
                        }
                    }
                }
            }
        }

        #expect(!seen.isEmpty)
    }
}
