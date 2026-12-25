//
//  QueryResultPresentation.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// One value instead of conditionals in the view body, so the states stay exclusive and testable without mounting SwiftUI.
enum QueryResultContent: Equatable {
    case idle
    // In flight with no loaded buffer to draw under it.
    case executing
    // The user canceled the table's first load, so nothing failed and nothing was read.
    case notLoaded
    case structure(tableName: String)
    case queryPlan
    case chart
    case map
    case json
    case grid
    // Columns but no rows: a result, not an absence.
    case noRows(executionTime: TimeInterval?)
    // INSERT, UPDATE, DDL. The server output is usually the point of running a PL/SQL block.
    case statementSucceeded(
        rowsAffected: Int,
        executionTime: TimeInterval?,
        statusMessage: String?,
        serverOutput: PluginServerOutput
    )
    // What a statement that returned rows printed on the server, shown alone in Output mode.
    case serverOutput(PluginServerOutput)
    // The mode draws the loaded buffer, and the buffer is empty.
    case unavailable(mode: ResultsViewMode)
    // A failure with nothing loaded: the pane is the failed state, not a notice over an empty grid.
    case failed(message: String)
}

extension QueryResultContent {
    var isFailure: Bool {
        guard case .failed = self else { return false }
        return true
    }
}

// Where the result sets are chosen: the bar's pull-down for one, a tab row above the result for more.
enum ResultSetChooserPlacement: Equatable {
    case hidden
    case statusBar
    case tabRow
}

// A plain struct, not a `QueryTab`, so tests reach every state without a tab manager, coordinator or session registry.
struct QueryResultInputs: Equatable {
    var tabType: TabType = .query
    var viewMode: ResultsViewMode = .data
    var tableName: String?
    var isExecuting = false
    var hasExecuted = false
    var isExplainResult = false
    var hasActiveResultSet = false
    var resultSetCount = 0
    // A result with no columns is a statement that did work.
    var activeResultHasColumns = false
    var activeResultRowsAffected = 0
    var activeResultExecutionTime: TimeInterval?
    var activeResultStatusMessage: String?
    var activeResultServerOutput: PluginServerOutput = .none
    // Outlives the tab's message: pin a failure, run something that works, and only `executionErrorMessage` is cleared.
    var activeResultErrorMessage: String?
    var loadedColumnCount = 0
    var loadedRowCount = 0
    var executionErrorMessage: String?
    // Whether the tab's message is about the run that would have replaced what is on screen.
    var executionErrorIsFromRun = false
    var isLoadDeclined = false
    var executionRowsAffected = 0
    var executionTime: TimeInterval?
    var executionStatusMessage: String?
    var isFiltering = false
    var isFilterPanelVisible = false
}

// Pure: every branch is decidable from `QueryResultInputs` alone, like `ResultStatusModel` and `ResultSetPolicy`.
struct QueryResultPresentation: Equatable {
    let content: QueryResultContent
    let resultSetChooser: ResultSetChooserPlacement
    let showsFilterChrome: Bool
    // Always: a plan without the bar can't be switched away from or pinned. Its row readout hides via `StatusBarSnapshot.isQueryPlan`.
    let showsStatusBar: Bool
    let showsErrorBanner: Bool
    // A query rerun is going over the last run's result.
    let showsPreviousResultWhileRunning: Bool
    // The banner is about the run that failed to replace what is under it.
    let errorKeepsPreviousResult: Bool

    var showsResultSetSelector: Bool { resultSetChooser != .hidden }

    init(inputs: QueryResultInputs) {
        content = Self.resolveContent(inputs)
        resultSetChooser = Self.resolveResultSetChooser(inputs)
        showsFilterChrome = Self.resolvesFilterChrome(inputs)
        showsStatusBar = true
        showsErrorBanner = Self.resolvedError(inputs) != nil && !content.isFailure
        let hasResult = inputs.viewMode != .structure && (inputs.loadedColumnCount > 0 || inputs.isExplainResult)
        showsPreviousResultWhileRunning = hasResult && inputs.tabType == .query && inputs.isExecuting
        errorKeepsPreviousResult = hasResult && inputs.executionErrorMessage != nil && inputs.executionErrorIsFromRun
    }

    // Same order as `QueryTab.shownError`: the tab's message is the newer failure.
    static func resolvedError(_ inputs: QueryResultInputs) -> String? {
        inputs.executionErrorMessage ?? inputs.activeResultErrorMessage
    }

    private static func resolveContent(_ inputs: QueryResultInputs) -> QueryResultContent {
        if inputs.viewMode == .structure {
            guard let tableName = inputs.tableName, !tableName.isEmpty else { return .idle }
            return .structure(tableName: tableName)
        }

        if inputs.isExplainResult { return .queryPlan }

        if inputs.isLoadDeclined, inputs.tabType == .table, !inputs.isExecuting, !inputs.hasExecuted,
           inputs.loadedRowCount == 0, resolvedError(inputs) == nil {
            return .notLoaded
        }

        // A table's grid stays mounted while its first page loads: dropping it on a retarget blanked the pane and took first responder.
        if inputs.isExecuting, inputs.loadedColumnCount == 0, !Self.keepsGridWhileLoading(inputs) {
            return .executing
        }

        if inputs.viewMode == .output, !inputs.isExecuting, !inputs.activeResultServerOutput.isEmpty {
            return .serverOutput(inputs.activeResultServerOutput)
        }

        // Before the idle rule: Chart and Map say why they are empty, so a reader who switched before running is told to run something.
        if inputs.viewMode == .chart || inputs.viewMode == .map {
            guard inputs.hasActiveResultSet else { return .unavailable(mode: inputs.viewMode) }
        }

        // Gated on tab type, not the buffer: a table tab describes its table whether or not its rows have arrived.
        if inputs.tabType == .query,
           !inputs.hasExecuted,
           inputs.loadedColumnCount == 0,
           inputs.resultSetCount == 0 {
            return .idle
        }

        if let settled = resolveSettledResult(inputs) { return settled }

        switch inputs.viewMode {
        case .chart:
            return .chart
        case .map:
            return .map
        case .json:
            return .json
        case .data:
            return .grid
        case .structure:
            return .idle
        default:
            return .grid
        }
    }

    // One place for the three non-grid outcomes, so they stay mutually exclusive.
    private static func resolveSettledResult(_ inputs: QueryResultInputs) -> QueryResultContent? {
        guard inputs.hasExecuted, !inputs.isExecuting else { return nil }

        if inputs.hasActiveResultSet, !inputs.activeResultHasColumns, resolvedError(inputs) == nil {
            return .statementSucceeded(
                rowsAffected: inputs.activeResultRowsAffected,
                executionTime: inputs.activeResultExecutionTime,
                statusMessage: inputs.activeResultStatusMessage,
                serverOutput: inputs.activeResultServerOutput
            )
        }

        guard inputs.loadedColumnCount == 0 else { return resolveEmptyRows(inputs) }
        // Rows still on screen keep the grid with the error as a notice over it.
        if let error = resolvedError(inputs) { return .failed(message: error) }
        // A failed table load leaves no result set and dismissing its banner clears the error, so this is an unloaded table.
        guard inputs.resultSetCount > 0 else { return inputs.tabType == .table ? nil : .idle }

        return .statementSucceeded(
            rowsAffected: inputs.executionRowsAffected,
            executionTime: inputs.executionTime,
            statusMessage: inputs.executionStatusMessage,
            serverOutput: .none
        )
    }

    private static func keepsGridWhileLoading(_ inputs: QueryResultInputs) -> Bool {
        inputs.tabType == .table && inputs.viewMode == .data
    }

    // A filtered table that filtered everything away keeps the grid: the filter chrome is how the reader gets rows back.
    private static func resolveEmptyRows(_ inputs: QueryResultInputs) -> QueryResultContent? {
        guard inputs.tabType == .query else { return nil }
        guard inputs.loadedRowCount == 0, !inputs.isFiltering else { return nil }
        return .noRows(executionTime: inputs.activeResultExecutionTime ?? inputs.executionTime)
    }

    // One result still gets the pull-down: Pin, Unpin and Close live in its menu, and it costs no height inside the bar.
    private static func resolveResultSetChooser(_ inputs: QueryResultInputs) -> ResultSetChooserPlacement {
        guard inputs.tabType == .query, inputs.viewMode != .structure else { return .hidden }
        switch inputs.resultSetCount {
        case 0: return .hidden
        case 1: return .statusBar
        default: return .tabRow
        }
    }

    private static func resolvesFilterChrome(_ inputs: QueryResultInputs) -> Bool {
        guard inputs.isFilterPanelVisible, inputs.tabType == .table else { return false }
        return inputs.viewMode.showsRowFilters
    }
}
