//
//  ResultStatusModelTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct ResultStatusModelTests {
    private func makeSnapshot(
        tabType: TabType? = .table,
        rowCount: Int = 0,
        fetchedRowCount: Int? = nil,
        displayRowCount: Int? = nil,
        isValueFiltered: Bool = false,
        hasColumns: Bool? = nil,
        hasTableName: Bool = true,
        pagination: PaginationState = PaginationState(),
        statusMessage: String? = nil
    ) -> StatusBarSnapshot {
        StatusBarSnapshot(
            tabId: UUID(),
            tabType: tabType,
            hasRows: rowCount > 0,
            hasColumns: hasColumns ?? (rowCount > 0),
            rowCount: rowCount,
            fetchedRowCount: fetchedRowCount,
            displayRowCount: displayRowCount,
            isValueFiltered: isValueFiltered,
            hasTableName: hasTableName,
            pagination: pagination,
            statusMessage: statusMessage
        )
    }

    private func model(
        _ snapshot: StatusBarSnapshot,
        viewMode: ResultsViewMode = .data,
        selected: Int = 0
    ) -> ResultStatusModel {
        ResultStatusModel(snapshot: snapshot, viewMode: viewMode, selectedRowCount: selected)
    }

    // MARK: - Readout

    @Test("An empty result still says so")
    func emptyResultReportsNoRows() {
        let snapshot = makeSnapshot(rowCount: 0, hasColumns: true)
        let result = model(snapshot)
        #expect(result.controls.showsReadout)
        #expect(result.readout == .noRows)
    }

    @Test("A tab with no result at all shows no readout")
    func unexecutedTabShowsNothing() {
        let snapshot = makeSnapshot(tabType: .query, rowCount: 0, hasColumns: false, hasTableName: false)
        let result = model(snapshot)
        #expect(!result.controls.showsReadout)
    }

    @Test("A query tab's first run offers the execution slot and no readout")
    func firstRunOffersTheExecutionSlotWithoutAReadout() {
        let result = model(queryTabSnapshot(hasResult: false, isFetching: true))
        #expect(!result.controls.showsReadout)
        #expect(result.controls.showsExecution)
    }

    @Test(
        "The execution slot is offered by the mode alone, with or without a result, running or idle",
        arguments: ResultsViewMode.allCases
    )
    func executionSlotFollowsTheModeAlone(mode: ResultsViewMode) {
        let offered = [false, true].flatMap { hasResult in
            [false, true].map { isFetching in
                model(queryTabSnapshot(hasResult: hasResult, isFetching: isFetching), viewMode: mode)
                    .controls.showsExecution
            }
        }
        #expect(offered == Array(repeating: mode != .structure, count: 4))
    }

    @Test("A running query with a result on screen keeps its readout beside the execution slot")
    func runWithAResultKeepsTheReadout() {
        let result = model(queryTabSnapshot(hasResult: true, isFetching: true))
        #expect(result.controls.showsReadout)
        #expect(result.controls.showsExecution)
    }

    @Test("Output mode offers the execution slot and no readout, running or idle")
    func outputModeOffersTheExecutionSlot() {
        for isFetching in [false, true] {
            let result = model(queryTabSnapshot(hasResult: true, isFetching: isFetching), viewMode: .output)
            #expect(!result.controls.showsReadout)
            #expect(result.controls.showsExecution)
        }
    }

    @Test("A query plan gives up the readout and still offers the execution slot, running or idle")
    func queryPlanOffersTheExecutionSlot() {
        for isFetching in [false, true] {
            let result = model(queryTabSnapshot(hasResult: true, isFetching: isFetching, isQueryPlan: true))
            #expect(!result.controls.showsReadout)
            #expect(result.controls.showsExecution)
        }
    }

    // The toolbar's Stop is hidden on a table tab, so its bar keeps the one button.
    @Test("The bar has a Stop on a table tab and none on a query tab, whose toolbar has it")
    func stopShowsOnlyWhereTheToolbarHasNone() {
        #expect(!model(queryTabSnapshot(hasResult: true, isFetching: true)).controls.showsStop)
        #expect(!model(queryTabSnapshot(hasResult: false, isFetching: true)).controls.showsStop)

        let tab = QueryTab(title: "users", query: "", tabType: .table, tableName: "users")
        let snapshot = StatusBarSnapshot(tab: tab, tableRows: Self.resultRows, isFetching: true)
        #expect(model(snapshot).controls.showsStop)
        #expect(!model(snapshot, viewMode: .structure).controls.showsStop)
    }

    @Test("A view that shows none of the table's rows offers no count and no pager, and keeps the execution slot")
    func withheldContentOffersNoReadout() {
        let tab = QueryTab(title: "users", query: "", tabType: .table, tableName: "users")
        let shown = model(StatusBarSnapshot(tab: tab, tableRows: Self.resultRows), viewMode: .chart)
        #expect(shown.controls.showsReadout)
        #expect(shown.controls.showsPagination)

        let withheld = model(
            StatusBarSnapshot(tab: tab, tableRows: Self.resultRows, isContentWithheld: true), viewMode: .chart
        )
        #expect(!withheld.controls.showsReadout)
        #expect(!withheld.controls.showsPagination)
        #expect(!withheld.controls.showsPageNavigation)
        #expect(withheld.controls.showsExecution)
    }

    @Test("Structure mode never offers the execution slot, running or idle")
    func structureModeNeverOffersTheExecutionSlot() {
        let tab = QueryTab(title: "users", query: "", tabType: .table, tableName: "users")
        for isFetching in [false, true] {
            let snapshot = StatusBarSnapshot(tab: tab, tableRows: Self.resultRows, isFetching: isFetching)
            #expect(!model(snapshot, viewMode: .structure).controls.showsExecution)
        }
    }

    @Test("A query tab that never ran reads the fetch the registry reports as loading")
    func neverRunQueryTabTakesTheFetchFromTheRegistry() {
        let tab = QueryTab(title: "Query 1", query: "SELECT 1", tabType: .query)
        #expect(!tab.pagination.isLoading)

        let snapshot = StatusBarSnapshot(tab: tab, tableRows: TableRows(), isFetching: true)
        let result = model(snapshot)

        #expect(snapshot.pagination.isLoading)
        #expect(result.readout == .loading)
    }

    private static let resultRows = TableRows.from(
        queryRows: [[.text("1")]],
        columns: ["id"],
        columnTypes: [.text(rawType: "INTEGER")]
    )

    private func queryTabSnapshot(hasResult: Bool, isFetching: Bool, isQueryPlan: Bool = false) -> StatusBarSnapshot {
        StatusBarSnapshot(
            tab: QueryTab(title: "Query 1", query: "SELECT 1", tabType: .query),
            tableRows: hasResult ? Self.resultRows : TableRows(),
            isFetching: isFetching,
            isQueryPlan: isQueryPlan
        )
    }

    @Test("A table with a known total reports the offset range")
    func tableReportsRange() {
        let snapshot = makeSnapshot(
            rowCount: 1_000,
            pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000, currentPage: 3, currentOffset: 2_000)
        )
        #expect(model(snapshot).readout == .range(start: 2_001, end: 3_000, total: 5_000, isEstimate: false))
    }

    @Test("An estimated total is marked as one")
    func estimatedTotalIsMarked() {
        var pagination = PaginationState(totalRowCount: 5_000_000, pageSize: 1_000, currentPage: 1)
        pagination.isApproximateRowCount = true
        let snapshot = makeSnapshot(rowCount: 1_000, pagination: pagination)
        #expect(model(snapshot).readout == .range(start: 1, end: 1_000, total: 5_000_000, isEstimate: true))
    }

    @Test("A row waiting for Save is in neither the range nor the total")
    func unsavedRowIsOutsideTheRange() throws {
        var pagination = PaginationState()
        pagination.totalRowCount = 10
        #expect(model(makeSnapshot(rowCount: 11, fetchedRowCount: 10, pagination: pagination)).readout
            == .range(start: 1, end: 10, total: 10, isEstimate: false))
        #expect(model(makeSnapshot(rowCount: 1, fetchedRowCount: 0, pagination: pagination)).readout == .rowCount(1))

        var rows = Self.resultRows
        let fetched = rows.rows.count
        rows.appendInsertedRow(values: Array(repeating: .null, count: rows.columns.count))
        #expect(rows.rows.count == fetched + 1)
        #expect(rows.fetchedRowCount == fetched)
        rows.remove(at: IndexSet(integer: fetched))
        #expect(rows.fetchedRowCount == fetched)
    }

    @Test("The range stops at the rows the page actually returned")
    func rangeFollowsLoadedRows() {
        var pagination = PaginationState(totalRowCount: 1_000_000, pageSize: 1_000, currentPage: 1)
        pagination.isApproximateRowCount = true
        let snapshot = makeSnapshot(rowCount: 12, pagination: pagination)
        #expect(model(snapshot).readout == .range(start: 1, end: 12, total: 1_000_000, isEstimate: true))
    }

    @Test("A paged table with no total reports only the range it knows")
    func unknownTotalReportsRangeOnly() {
        let snapshot = makeSnapshot(
            rowCount: 50,
            pagination: PaginationState(totalRowCount: nil, pageSize: 50, currentPage: 2, currentOffset: 50)
        )
        #expect(model(snapshot).readout == .rangeOfUnknownTotal(start: 51, end: 100))
    }

    @Test("A truncated query result reports a partial load")
    func truncatedQueryReportsPartialLoad() {
        var pagination = PaginationState(pageSize: 1_000)
        pagination.hasMoreRows = true
        pagination.setBaseQueryForMore("SELECT * FROM orders", parameterValues: nil)
        let snapshot = makeSnapshot(tabType: .query, rowCount: 1_000, pagination: pagination)
        let result = model(snapshot)
        #expect(result.readout == .partialLoad(1_000))
        #expect(result.controls.showsFetchAll)
    }

    @Test("A truncated result with no query to run again reports a partial load and offers no Fetch All")
    func truncatedResultWithoutReplayableQueryOffersNoFetchAll() {
        var pagination = PaginationState(pageSize: 1_000)
        pagination.hasMoreRows = true
        let snapshot = makeSnapshot(tabType: .query, rowCount: 1_000, pagination: pagination)
        let result = model(snapshot)
        #expect(result.readout == .partialLoad(1_000))
        #expect(!result.controls.showsFetchAll)
    }

    // MARK: - Selection

    @Test("Selecting every displayed row says so")
    func allSelected() {
        let snapshot = makeSnapshot(rowCount: 5)
        #expect(model(snapshot, selected: 5).readout == .allSelected(5))
    }

    @Test("A partial selection counts against displayed rows")
    func partialSelection() {
        let snapshot = makeSnapshot(rowCount: 5)
        #expect(model(snapshot, selected: 2).readout == .selection(selected: 2, of: 5))
    }

    // Selection indices are display positions: all three visible rows of a hundred loaded read "3 of 100".
    @Test("A value filter is the denominator for a selection, not the loaded page")
    func selectionCountsDisplayedRows() {
        let snapshot = makeSnapshot(rowCount: 100, displayRowCount: 3, isValueFiltered: true)
        #expect(model(snapshot, selected: 3).readout == .allSelected(3))
        #expect(model(snapshot, selected: 1).readout == .selection(selected: 1, of: 3))
    }

    @Test("A value filter replaces the server-side range")
    func valueFilterReplacesRange() {
        let snapshot = makeSnapshot(
            rowCount: 100,
            displayRowCount: 3,
            isValueFiltered: true,
            pagination: PaginationState(totalRowCount: 1_000, pageSize: 100)
        )
        #expect(model(snapshot).readout == .valueFiltered(shown: 3, loaded: 100))
    }

    @Test("A mode with no grid reports no selection")
    func selectionIgnoredWithoutAGrid() {
        let snapshot = makeSnapshot(rowCount: 5)
        #expect(model(snapshot, viewMode: .chart, selected: 2).readout == .rowCount(5))
    }

    // MARK: - Controls

    @Test("Exact count is offered only while the total is not exact")
    func exactCountOfferedOnEstimate() {
        var pagination = PaginationState(totalRowCount: 900_000, pageSize: 1_000)
        pagination.isApproximateRowCount = true
        let onEstimate = model(makeSnapshot(rowCount: 1_000, pagination: pagination))
        #expect(onEstimate.controls.showsExactCountAction)
        #expect(!onEstimate.controls.showsCountInProgress)

        let exact = model(makeSnapshot(
            rowCount: 1_000,
            pagination: PaginationState(totalRowCount: 900_000, pageSize: 1_000)
        ))
        #expect(!exact.controls.showsExactCountAction)
    }

    @Test("A running count replaces its own button")
    func countInProgressReplacesButton() {
        var pagination = PaginationState(totalRowCount: 900_000, pageSize: 1_000)
        pagination.isApproximateRowCount = true
        pagination.isCountingExact = true
        let result = model(makeSnapshot(rowCount: 1_000, pagination: pagination))
        #expect(result.controls.showsCountInProgress)
        #expect(!result.controls.showsExactCountAction)
    }

    @Test("Paging follows the modes that show a page of the result")
    func paginationByMode() {
        let pagination = PaginationState(totalRowCount: 5_000, pageSize: 1_000)
        let snapshot = makeSnapshot(rowCount: 1_000, pagination: pagination)

        for mode in [ResultsViewMode.data, .json] {
            #expect(model(snapshot, viewMode: mode).controls.showsPagination)
        }

        let chart = model(snapshot, viewMode: .chart)
        #expect(chart.controls.showsPagination, "a chart draws a page, so it needs the control that turns it")

        let structure = model(snapshot, viewMode: .structure)
        #expect(!structure.controls.showsReadout)
        #expect(!structure.controls.showsPagination)
    }

    // MARK: - Selection summary

    @Test("The selection summary is offered only where the data grid draws the result")
    func selectionSummaryFollowsTheDataGrid() {
        let table = makeSnapshot(rowCount: 10)
        #expect(model(table, viewMode: .data).controls.showsSelectionSummary)
        for mode in ResultsViewMode.allCases where mode != .data {
            #expect(!model(table, viewMode: mode).controls.showsSelectionSummary, "offered in \(mode)")
        }

        let query = makeSnapshot(tabType: .query, rowCount: 3, hasTableName: false)
        #expect(model(query, viewMode: .data).controls.showsSelectionSummary)
    }

    @Test("A tab with no result and a query plan offer no selection summary")
    func selectionSummaryNeedsAResult() {
        let noResult = makeSnapshot(tabType: .query, rowCount: 0, hasColumns: false, hasTableName: false)
        #expect(!model(noResult).controls.showsSelectionSummary)

        let plan = model(queryTabSnapshot(hasResult: true, isFetching: false, isQueryPlan: true))
        #expect(!plan.controls.showsSelectionSummary)
        #expect(!plan.selectionSummaryCoversLoadedRowsOnly)
    }

    @Test("A table's summary covers only the loaded rows while the table has more")
    func tableSummaryScopeFollowsTheTotal() {
        let paged = makeSnapshot(rowCount: 1_000, pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000))
        #expect(model(paged).selectionSummaryCoversLoadedRowsOnly)

        let whole = makeSnapshot(rowCount: 12, pagination: PaginationState(totalRowCount: 12, pageSize: 1_000))
        #expect(!model(whole).selectionSummaryCoversLoadedRowsOnly)

        let laterPageOfUnknownTotal = makeSnapshot(
            rowCount: 50,
            pagination: PaginationState(totalRowCount: nil, pageSize: 50, currentPage: 2, currentOffset: 50)
        )
        #expect(model(laterPageOfUnknownTotal).selectionSummaryCoversLoadedRowsOnly)

        let shortPageOfUnknownTotal = makeSnapshot(rowCount: 12, pagination: PaginationState(pageSize: 1_000))
        #expect(!model(shortPageOfUnknownTotal).selectionSummaryCoversLoadedRowsOnly)
    }

    // MySQL's `TABLE_ROWS` under-reports InnoDB, so an estimate below a full page says nothing about the rest.
    @Test("An estimated total is not trusted to say every row is loaded")
    func summaryScopeIgnoresAnEstimate() {
        var underReported = PaginationState(totalRowCount: 900, pageSize: 1_000)
        underReported.isApproximateRowCount = true
        #expect(model(makeSnapshot(rowCount: 1_000, pagination: underReported)).selectionSummaryCoversLoadedRowsOnly)

        var overReported = PaginationState(totalRowCount: 5_000_000, pageSize: 1_000)
        overReported.isApproximateRowCount = true
        #expect(!model(makeSnapshot(rowCount: 12, pagination: overReported)).selectionSummaryCoversLoadedRowsOnly)

        var laterPage = PaginationState(totalRowCount: 10, pageSize: 50, currentPage: 2, currentOffset: 50)
        laterPage.isApproximateRowCount = true
        #expect(model(makeSnapshot(rowCount: 7, pagination: laterPage)).selectionSummaryCoversLoadedRowsOnly)
    }

    @Test("A query's summary covers only the loaded rows while the row cap left some behind")
    func querySummaryScopeFollowsTheRowCap() {
        var truncated = PaginationState(pageSize: 1_000)
        truncated.hasMoreRows = true
        let capped = makeSnapshot(tabType: .query, rowCount: 1_000, hasTableName: false, pagination: truncated)
        #expect(model(capped).selectionSummaryCoversLoadedRowsOnly)

        let complete = makeSnapshot(tabType: .query, rowCount: 3, hasTableName: false)
        #expect(!model(complete).selectionSummaryCoversLoadedRowsOnly)
    }

    @Test("Only a mode that shows a summary says what it covers")
    func summaryScopeIsWithheldOutsideTheDataGrid() {
        let paged = makeSnapshot(rowCount: 1_000, pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000))
        #expect(!model(paged, viewMode: .json).selectionSummaryCoversLoadedRowsOnly)
        #expect(!model(paged, viewMode: .chart).selectionSummaryCoversLoadedRowsOnly)
    }

    @Test("A query tab never offers table-only controls")
    func queryTabHasNoTableControls() {
        var pagination = PaginationState(pageSize: 1_000)
        pagination.hasMoreRows = true
        let snapshot = makeSnapshot(tabType: .query, rowCount: 1_000, hasTableName: false, pagination: pagination)
        let result = model(snapshot)
        #expect(!result.controls.showsPagination)
        #expect(!result.controls.showsExactCountAction)
        #expect(!result.readoutActions.contains(.countExactly))
    }

    @Test("A status message rides with the readout")
    func statusMessageFollowsReadout() {
        let withReadout = model(makeSnapshot(rowCount: 5, statusMessage: "OK"))
        #expect(withReadout.statusMessage == "OK")

        let structure = model(makeSnapshot(rowCount: 5, statusMessage: "OK"), viewMode: .structure)
        #expect(structure.statusMessage == nil)
    }

    // MARK: - Readout text

    private static let english = Locale(identifier: "en_US")

    @Test("Each readout case reads as its sentence", arguments: [
        (ResultStatusReadout.noRows, "No rows"),
        (.rowCount(1), "1 row"),
        (.rowCount(1_250), "1,250 rows"),
        (.partialLoad(1_000), "Showing 1,000 rows"),
        (.range(start: 1, end: 1_000, total: 5_000, isEstimate: false), "1-1,000 of 5,000 rows"),
        (.range(start: 1, end: 1_000, total: 5_000, isEstimate: true), "1-1,000 of ~5,000 rows"),
        (.rangeOfUnknownTotal(start: 51, end: 100), "Rows 51-100"),
        (.valueFiltered(shown: 3, loaded: 100), "Filtered to 3 of 100 rows"),
        (.selection(selected: 2, of: 5), "2 of 5 rows selected"),
        (.allSelected(3), "All 3 rows selected"),
    ])
    func readoutText(readout: ResultStatusReadout, expected: String) {
        #expect(readout.text(locale: Self.english) == expected)
    }

    @Test("A loading readout has no sentence, so the spinner stands alone")
    func loadingReadoutHasNoText() {
        #expect(ResultStatusReadout.loading.text(locale: Self.english) == nil)
    }

    // MARK: - Readout offers

    @Test("An estimated total offers Count Exactly and says it is an estimate")
    func estimateOffersCountExactly() {
        var pagination = PaginationState(totalRowCount: 900_000, pageSize: 1_000)
        pagination.isApproximateRowCount = true
        let result = model(makeSnapshot(rowCount: 1_000, pagination: pagination))
        #expect(result.readoutOffers == [
            ResultReadoutOffer(action: .countExactly, note: String(localized: "The total is an estimate."))
        ])
        #expect(result.readoutActions == [.countExactly])
    }

    @Test("A table with no total offers Count Exactly and says it is uncounted")
    func uncountedTableOffersCountExactly() {
        let result = model(makeSnapshot(rowCount: 12, pagination: PaginationState(pageSize: 1_000)))
        #expect(result.readoutOffers == [
            ResultReadoutOffer(action: .countExactly, note: String(localized: "The total has not been counted."))
        ])
    }

    @Test("An exact total offers nothing, and neither does a running count")
    func settledOrCountingOffersNothing() {
        let exact = model(makeSnapshot(rowCount: 1_000, pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000)))
        #expect(exact.readoutOffers.isEmpty)

        var counting = PaginationState(totalRowCount: 900_000, pageSize: 1_000)
        counting.isApproximateRowCount = true
        counting.isCountingExact = true
        #expect(model(makeSnapshot(rowCount: 1_000, pagination: counting)).readoutOffers.isEmpty)
    }

    @Test("Fetch All is offered only when the row cap left rows behind and the query can run again")
    func fetchAllFollowsTheRowCap() {
        var capped = PaginationState(pageSize: 1_000)
        capped.hasMoreRows = true
        capped.setBaseQueryForMore("SELECT * FROM orders", parameterValues: nil)
        let truncated = model(makeSnapshot(tabType: .query, rowCount: 1_000, hasTableName: false, pagination: capped))
        #expect(truncated.readoutOffers == [
            ResultReadoutOffer(action: .fetchAll, note: String(localized: "The row limit stopped this result early."))
        ])

        let complete = model(makeSnapshot(tabType: .query, rowCount: 10, hasTableName: false))
        #expect(complete.readoutOffers.isEmpty)

        var loadingMore = capped
        loadingMore.isLoadingMore = true
        #expect(model(makeSnapshot(tabType: .query, rowCount: 1_000, hasTableName: false, pagination: loadingMore))
            .readoutOffers.isEmpty)
    }

    @Test("Structure mode offers nothing from the readout")
    func structureModeOffersNothing() {
        var pagination = PaginationState(totalRowCount: 900_000, pageSize: 1_000)
        pagination.isApproximateRowCount = true
        #expect(model(makeSnapshot(rowCount: 1_000, pagination: pagination), viewMode: .structure).readoutOffers.isEmpty)
    }

    @Test("Each readout action names its command and identifier")
    func readoutActionTitles() {
        #expect(ResultReadoutAction.countExactly.title == String(localized: "Count Rows Exactly"))
        #expect(ResultReadoutAction.fetchAll.title == String(localized: "Fetch All Rows"))
        #expect(ResultReadoutAction.countExactly.identifier == "result-status-count-exactly")
        #expect(ResultReadoutAction.fetchAll.identifier == "result-status-fetch-all")
    }

    // MARK: - Stability across a reload

    // The instants one sidebar click on another table passes through; a retarget empties the buffer and total first.
    private func makeReloadTimeline() -> [(name: String, snapshot: StatusBarSnapshot)] {
        var loading = PaginationState(pageSize: 1_000)
        loading.isLoading = true

        var counting = PaginationState(pageSize: 1_000)
        counting.isCountPending = true

        var estimated = PaginationState(totalRowCount: 4_000_000, pageSize: 1_000)
        estimated.isApproximateRowCount = true

        var timeline: [(name: String, snapshot: StatusBarSnapshot)] = []
        timeline.append((
            "settled on the outgoing table",
            makeSnapshot(rowCount: 1_000, pagination: PaginationState(totalRowCount: 5_000, pageSize: 1_000))
        ))
        timeline.append((
            "buffer cleared, load not yet claimed",
            makeSnapshot(rowCount: 0, hasColumns: false, pagination: loading)
        ))
        timeline.append((
            "rows landed, no total yet",
            makeSnapshot(rowCount: 1_000, pagination: counting)
        ))
        timeline.append((
            "estimated total posted",
            makeSnapshot(rowCount: 1_000, pagination: estimated)
        ))
        timeline.append((
            "exact total posted",
            makeSnapshot(rowCount: 1_000, pagination: PaginationState(totalRowCount: 3_812_004, pageSize: 1_000))
        ))
        return timeline
    }

    // Count Exactly is left out: `exactCountAppearsOnceAtTheEndOfAReload` pins it.
    private func framingControls(_ controls: ResultStatusControls) -> [Bool] {
        [
            controls.showsReadout,
            controls.showsPagination,
            controls.showsFetchAll,
            controls.showsSelectionSummary,
        ]
    }

    @Test("A table tab keeps the same framing controls at every instant of a reload")
    func controlSetIsInvariantAcrossAReload() {
        let timeline = makeReloadTimeline()
        guard let baseline = timeline.first else { return }
        let expected = framingControls(model(baseline.snapshot).controls)

        for step in timeline.dropFirst() {
            #expect(
                framingControls(model(step.snapshot).controls) == expected,
                "control set changed at: \(step.name)"
            )
        }
    }

    // The offer showed the moment the rows landed, with the total nulled, and left when the count arrived.
    @Test("Count Exactly appears once, at the end of a reload")
    func exactCountAppearsOnceAtTheEndOfAReload() {
        let offered = makeReloadTimeline().map { model($0.snapshot).controls.showsExactCountAction }
        #expect(offered == [false, false, false, true, false])
    }

    // Named, so a change that drops one from every step fails here rather than passing the invariance test.
    @Test("The controls a table tab keeps through a reload are the ones worth keeping")
    func reloadKeepsTheControlsThatMatter() {
        for step in makeReloadTimeline() {
            let controls = model(step.snapshot).controls
            #expect(controls.showsReadout, "readout missing at: \(step.name)")
            #expect(controls.showsPagination, "pagination missing at: \(step.name)")
        }
    }

    @Test("A reloading table never reports itself empty")
    func loadingIsNotAnEmptyResult() {
        var pagination = PaginationState(pageSize: 1_000)
        pagination.isLoading = true
        let snapshot = makeSnapshot(rowCount: 0, hasColumns: false, pagination: pagination)
        #expect(model(snapshot).readout == .loading)
    }

    @Test("A settled table with no rows still reports itself empty")
    func settledEmptyTableStillReportsNoRows() {
        let snapshot = makeSnapshot(rowCount: 0, hasColumns: true, pagination: PaginationState(totalRowCount: 0))
        #expect(model(snapshot).readout == .noRows)
    }

    // Offered while the total still resolves, it appears as the rows land and leaves when the count arrives.
    @Test("Count Exactly waits for the total to stop moving")
    func exactCountIsWithheldWhileTheTotalIsUnsettled() {
        var loading = PaginationState(pageSize: 1_000)
        loading.isLoading = true
        #expect(!model(makeSnapshot(rowCount: 0, hasColumns: false, pagination: loading)).controls.showsExactCountAction)

        var counting = PaginationState(pageSize: 1_000)
        counting.isCountPending = true
        #expect(!model(makeSnapshot(rowCount: 1_000, pagination: counting)).controls.showsExactCountAction)

        var settledEstimate = PaginationState(totalRowCount: 4_000_000, pageSize: 1_000)
        settledEstimate.isApproximateRowCount = true
        #expect(model(makeSnapshot(rowCount: 1_000, pagination: settledEstimate)).controls.showsExactCountAction)
    }

    // The reported sequence went spinner, "1,000 rows", then "1-1,000 of 1,000 rows": each step adds to the last.
    @Test("A reload's readout only ever gains information")
    func readoutOnlyGainsInformationAcrossAReload() {
        let readouts = makeReloadTimeline().map { model($0.snapshot).readout }

        #expect(readouts[1] == .loading, "rows not in yet, so nothing to describe")
        #expect(
            readouts[2] == .rangeOfUnknownTotal(start: 1, end: 1_000),
            "rows are in and the total is still being worked out, so report the range we know"
        )
        #expect(readouts[3] == .range(start: 1, end: 1_000, total: 4_000_000, isEstimate: true))
        #expect(readouts[4] == .range(start: 1, end: 1_000, total: 3_812_004, isEstimate: false))

        #expect(!readouts.contains(.rowCount(1_000)), "a bare row count is the sentence that gets replaced")
    }

    // A one-page table has no range to fall back on, so it regresses to a bare count if the pending mark is ignored.
    @Test("A single-page table reports its range while the total is pending")
    func singlePageTableReportsARangeWhilePending() {
        var pending = PaginationState(pageSize: 1_000)
        pending.isCountPending = true
        let snapshot = makeSnapshot(rowCount: 12, pagination: pending)

        #expect(model(snapshot).readout == .rangeOfUnknownTotal(start: 1, end: 12))
        #expect(!model(snapshot).controls.showsExactCountAction)
    }

    // The driver never returns a total, so the bar settles rather than keep reporting a pending one.
    @Test("A settled table with no total falls back to its row count")
    func settledTableWithNoTotalReportsRowCount() {
        let snapshot = makeSnapshot(rowCount: 12, pagination: PaginationState(pageSize: 1_000))
        #expect(model(snapshot).readout == .rowCount(12))
    }

    @Test("An unexecuted query tab is not given a table's controls")
    func queryTabKeepsItsContentGate() {
        let snapshot = makeSnapshot(tabType: .query, rowCount: 0, hasColumns: false, hasTableName: false)
        let controls = model(snapshot).controls
        #expect(!controls.showsReadout)
        #expect(!controls.showsPagination)
    }
}

struct ResultsModeAvailabilityTests {
    @Test("A table tab offers every mode")
    func tableTabOffersAllModes() {
        let modes = ResultsModeAvailability.modes(tabType: .table, hasTableName: true, hasColumns: true)
        #expect(modes == [.data, .structure, .json, .chart])
    }

    @Test("Output is offered only for a query result that printed something")
    func outputFollowsTheServerOutput() {
        #expect(ResultsModeAvailability.modes(
            tabType: .query,
            hasTableName: false,
            hasColumns: true,
            hasServerOutput: true
        ) == [.data, .json, .chart, .output])
        #expect(ResultsModeAvailability.modes(
            tabType: .query,
            hasTableName: false,
            hasColumns: false,
            hasServerOutput: true
        ).isEmpty)
        #expect(ResultsModeAvailability.modes(
            tabType: .table,
            hasTableName: true,
            hasColumns: true,
            hasServerOutput: true
        ) == [.data, .structure, .json, .chart])
    }

    @Test("A query result has no structure to show")
    func queryTabHasNoStructure() {
        let modes = ResultsModeAvailability.modes(tabType: .query, hasTableName: false, hasColumns: true)
        #expect(modes == [.data, .json, .chart])
    }

    // Map is the only mode gated on the result's contents rather than the kind of tab.
    @Test("Map is offered only when the result holds a spatial column")
    func mapFollowsTheSpatialColumn() {
        #expect(ResultsModeAvailability.modes(
            tabType: .query,
            hasTableName: false,
            hasColumns: true,
            hasSpatialColumn: true
        ) == [.data, .json, .chart, .map])

        #expect(ResultsModeAvailability.modes(
            tabType: .table,
            hasTableName: true,
            hasColumns: true,
            hasSpatialColumn: true
        ) == [.data, .structure, .json, .chart, .map])

        #expect(!ResultsModeAvailability.modes(
            tabType: .query,
            hasTableName: false,
            hasColumns: true,
            hasSpatialColumn: false
        ).contains(.map))
    }

    // A mode leaving the available set takes its segment and View menu items with it, so nothing is left to press.
    @Test("A mode outside the available set falls back to Data")
    func strandedModeReconcilesToData() {
        let afterNonSelect = ResultsModeAvailability.modes(
            tabType: .query,
            hasTableName: false,
            hasColumns: false
        )
        #expect(ResultsModeAvailability.reconcile(.map, availableModes: afterNonSelect) == .data)
        #expect(ResultsModeAvailability.reconcile(.chart, availableModes: afterNonSelect) == .data)

        let spatial = ResultsModeAvailability.modes(
            tabType: .query,
            hasTableName: false,
            hasColumns: true,
            hasSpatialColumn: true
        )
        #expect(ResultsModeAvailability.reconcile(.map, availableModes: spatial) == .map)

        let plain = ResultsModeAvailability.modes(tabType: .query, hasTableName: false, hasColumns: true)
        #expect(ResultsModeAvailability.reconcile(.map, availableModes: plain) == .data)
        #expect(ResultsModeAvailability.reconcile(.json, availableModes: plain) == .json)
    }

    @Test("A tab that has not produced columns offers nothing")
    func unexecutedQueryOffersNothing() {
        #expect(ResultsModeAvailability.modes(tabType: .query, hasTableName: false, hasColumns: false).isEmpty)
        #expect(ResultsModeAvailability.modes(tabType: nil, hasTableName: false, hasColumns: true).isEmpty)
    }

    @Test("Every mode has a name, and JSON keeps its own")
    func everyModeIsNamed() {
        for mode in ResultsViewMode.allCases {
            #expect(!mode.displayName.isEmpty)
        }
        #expect(ResultsViewMode.json.displayName == "JSON")
    }
}
