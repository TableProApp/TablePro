//
//  PaginationStateTests.swift
//  TableProTests
//
//  Created on 2026-02-17.
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

struct PaginationStateTests {
    @Test("Total pages with nil total returns 1")
    func totalPagesWithNilTotal() {
        let state = PaginationState(totalRowCount: nil, pageSize: 100)
        #expect(state.totalPages == 1)
    }

    @Test("Total pages with zero total returns 1")
    func totalPagesWithZeroTotal() {
        let state = PaginationState(totalRowCount: 0, pageSize: 100)
        #expect(state.totalPages == 1)
    }

    @Test("Total pages with exact page boundary")
    func totalPagesExactBoundary() {
        let state = PaginationState(totalRowCount: 10, pageSize: 10)
        #expect(state.totalPages == 1)
    }

    @Test("Total pages with one row over boundary")
    func totalPagesOverBoundary() {
        let state = PaginationState(totalRowCount: 11, pageSize: 10)
        #expect(state.totalPages == 2)
    }

    @Test("Total pages with multiple pages")
    func totalPagesMultiple() {
        let state = PaginationState(totalRowCount: 100, pageSize: 10)
        #expect(state.totalPages == 10)
    }

    @Test("Has next page when on first page of multiple pages")
    func hasNextPageOnFirstPage() {
        let state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 1)
        #expect(state.hasNextPage == true)
    }

    @Test("Has no next page when on last page")
    func hasNoNextPageOnLastPage() {
        let state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 10)
        #expect(state.hasNextPage == false)
    }

    @Test("Has no previous page when on first page")
    func hasNoPreviousPageOnFirstPage() {
        let state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 1)
        #expect(state.hasPreviousPage == false)
    }

    @Test("Has previous page when on second page")
    func hasPreviousPageOnSecondPage() {
        let state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 2)
        #expect(state.hasPreviousPage == true)
    }

    @Test("Go to next page updates current page and offset")
    func goToNextPage() {
        var state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 1)
        state.goToNextPage()
        #expect(state.currentPage == 2)
        #expect(state.currentOffset == 10)
    }

    @Test("Go to previous page updates current page and offset")
    func goToPreviousPage() {
        var state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 2, currentOffset: 10)
        state.goToPreviousPage()
        #expect(state.currentPage == 1)
        #expect(state.currentOffset == 0)
    }

    @Test("Go to first page resets to page 1")
    func goToFirstPage() {
        var state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 5, currentOffset: 40)
        state.goToFirstPage()
        #expect(state.currentPage == 1)
        #expect(state.currentOffset == 0)
    }

    @Test("Go to last page navigates to final page")
    func goToLastPage() {
        var state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 1)
        state.goToLastPage()
        #expect(state.currentPage == 10)
        #expect(state.currentOffset == 90)
    }

    @Test("Go to valid page updates state")
    func goToValidPage() {
        var state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 1)
        state.goToPage(5)
        #expect(state.currentPage == 5)
        #expect(state.currentOffset == 40)
    }

    @Test("Go to invalid page zero does not update state")
    func goToInvalidPageZero() {
        var state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 1)
        state.goToPage(0)
        #expect(state.currentPage == 1)
        #expect(state.currentOffset == 0)
    }

    @Test("Go to page beyond total does not update state")
    func goToPageBeyondTotal() {
        var state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 1)
        state.goToPage(15)
        #expect(state.currentPage == 1)
        #expect(state.currentOffset == 0)
    }

    @Test("Range start calculation")
    func rangeStart() {
        let state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 2, currentOffset: 10)
        #expect(state.rangeStart == 11)
    }

    @Test("Range end calculation on middle page")
    func rangeEndMiddlePage() {
        let state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 2, currentOffset: 10)
        #expect(state.rangeEnd(loadedRowCount: 10) == 20)
    }

    @Test("Range end calculation on last page with partial data")
    func rangeEndLastPagePartial() {
        let state = PaginationState(totalRowCount: 95, pageSize: 10, currentPage: 10, currentOffset: 90)
        #expect(state.rangeEnd(loadedRowCount: 5) == 95)
    }

    @Test("Reset returns to first page")
    func reset() {
        var state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 5, currentOffset: 40)
        state.reset()
        #expect(state.currentPage == 1)
        #expect(state.currentOffset == 0)
    }

    @Test("Update page size recalculates current page")
    func updatePageSize() {
        var state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 5, currentOffset: 40)
        state.updatePageSize(20)
        #expect(state.pageSize == 20)
        #expect(state.currentPage == 3)
        #expect(state.currentOffset == 40)
    }

    @Test("Update page size ignores zero or negative values")
    func updatePageSizeIgnoresInvalid() {
        var state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 1)
        state.updatePageSize(0)
        #expect(state.pageSize == 10)
        state.updatePageSize(-5)
        #expect(state.pageSize == 10)
    }

    @Test("Update offset recalculates current page")
    func updateOffset() {
        var state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 1, currentOffset: 0)
        state.updateOffset(40)
        #expect(state.currentOffset == 40)
        #expect(state.currentPage == 5)
    }

    @Test("Update offset ignores negative values")
    func updateOffsetIgnoresNegative() {
        var state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 5, currentOffset: 40)
        state.updateOffset(-10)
        #expect(state.currentOffset == 40)
        #expect(state.currentPage == 5)
    }

    @Test("Single page of data")
    func singlePageData() {
        let state = PaginationState(totalRowCount: 5, pageSize: 10, currentPage: 1)
        #expect(state.totalPages == 1)
        #expect(state.hasNextPage == false)
        #expect(state.hasPreviousPage == false)
        #expect(state.rangeStart == 1)
        #expect(state.rangeEnd(loadedRowCount: 5) == 5)
    }

    @Test("Last page is known when total row count is set")
    func isLastPageKnownWithTotal() {
        let state = PaginationState(totalRowCount: 100, pageSize: 10)
        #expect(state.isLastPageKnown == true)
    }

    @Test("Last page is unknown when total row count is nil")
    func isLastPageUnknownWithNilTotal() {
        let state = PaginationState(totalRowCount: nil, pageSize: 10)
        #expect(state.isLastPageKnown == false)
    }

    @Test("Range end with unknown total counts the rows the page returned")
    func rangeEndWithNilTotal() {
        let state = PaginationState(totalRowCount: nil, pageSize: 10, currentPage: 2, currentOffset: 10)
        #expect(state.rangeEnd(loadedRowCount: 10) == 20)
    }

    @Test("Range end never claims rows the page did not return")
    func rangeEndFollowsLoadedRows() {
        var state = PaginationState(totalRowCount: 1_000_000, pageSize: 1_000, currentPage: 1)
        state.isApproximateRowCount = true
        #expect(state.rangeEnd(loadedRowCount: 12) == 12)
    }

    @Test("Changing page size keeps the offset on a page boundary")
    func updatePageSizeKeepsOffsetConsistent() {
        var state = PaginationState(totalRowCount: 500, pageSize: 20, currentPage: 3, currentOffset: 40)
        state.updatePageSize(100)
        #expect(state.pageSize == 100)
        #expect(state.currentPage == 1)
        #expect(state.currentOffset == 0)
        #expect(state.currentOffset == (state.currentPage - 1) * state.pageSize)
        #expect(state.hasPreviousPage == false)
    }

    @Test("Total pages survives a page size large enough to overflow a sum")
    func totalPagesDoesNotOverflow() {
        var state = PaginationState(totalRowCount: 25, pageSize: 10)
        state.updatePageSize(Int.max)
        #expect(state.totalPages == 1)
    }

    @Test("An estimated total never bounds navigation")
    func estimatedTotalKeepsNextPageReachable() {
        var state = PaginationState(totalRowCount: 420, pageSize: 100, currentPage: 5, currentOffset: 400)
        state.isApproximateRowCount = true
        #expect(state.hasExactRowCount == false)
        #expect(state.hasRowCountTotal == true)
        #expect(state.isLastPageKnown == false)
        #expect(state.canGoToNextPage(loadedRowCount: 100) == true)
        #expect(state.canGoToNextPage(loadedRowCount: 40) == false)
    }

    @Test("Last page is refused while the total is only an estimate")
    func lastPageRefusedOnEstimate() {
        var state = PaginationState(totalRowCount: 420, pageSize: 100, currentPage: 6, currentOffset: 500)
        state.isApproximateRowCount = true
        state.goToLastPage()
        #expect(state.currentPage == 6)
        #expect(state.currentOffset == 500)
    }

    @Test("A page past an estimated last page is still reachable")
    func goToPageBeyondEstimate() {
        var state = PaginationState(totalRowCount: 420, pageSize: 100, currentPage: 1)
        state.isApproximateRowCount = true
        state.goToPage(9)
        #expect(state.currentPage == 9)
        #expect(state.currentOffset == 800)
    }

    @Test("A page past a known last page is refused")
    func goToPageBeyondExactTotal() {
        var state = PaginationState(totalRowCount: 420, pageSize: 100, currentPage: 1)
        state.goToPage(9)
        #expect(state.currentPage == 1)
    }

    @Test("An exact total still bounds navigation")
    func exactTotalBoundsNavigation() {
        let state = PaginationState(totalRowCount: 420, pageSize: 100, currentPage: 5, currentOffset: 400)
        #expect(state.hasExactRowCount == true)
        #expect(state.isLastPageKnown == true)
        #expect(state.canGoToNextPage(loadedRowCount: 100) == false)
    }

    @Test("Can go to next page with a known total mid-range")
    func canGoToNextPageKnownTotal() {
        let state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 1)
        #expect(state.canGoToNextPage(loadedRowCount: 10) == true)
    }

    @Test("Cannot go to next page on the last known page")
    func cannotGoToNextPageOnLastKnownPage() {
        let state = PaginationState(totalRowCount: 100, pageSize: 10, currentPage: 10)
        #expect(state.canGoToNextPage(loadedRowCount: 10) == false)
    }

    @Test("Can go to next page with unknown total and a full page loaded")
    func canGoToNextPageUnknownTotalFullPage() {
        let state = PaginationState(totalRowCount: nil, pageSize: 10, currentPage: 1)
        #expect(state.canGoToNextPage(loadedRowCount: 10) == true)
    }

    @Test("Cannot go to next page with unknown total and a partial page loaded")
    func cannotGoToNextPageUnknownTotalPartialPage() {
        let state = PaginationState(totalRowCount: nil, pageSize: 10, currentPage: 1)
        #expect(state.canGoToNextPage(loadedRowCount: 7) == false)
    }

    @Test("Go to next page with loaded count advances when total is unknown")
    func goToNextPageLoadedCountAdvancesUnknownTotal() {
        var state = PaginationState(totalRowCount: nil, pageSize: 10, currentPage: 1)
        state.goToNextPage(loadedRowCount: 10)
        #expect(state.currentPage == 2)
        #expect(state.currentOffset == 10)
    }

    @Test("Go to next page with loaded count does nothing on a partial unknown-total page")
    func goToNextPageLoadedCountNoOpOnPartialPage() {
        var state = PaginationState(totalRowCount: nil, pageSize: 10, currentPage: 1)
        state.goToNextPage(loadedRowCount: 4)
        #expect(state.currentPage == 1)
        #expect(state.currentOffset == 0)
    }

    @Test("Go to page does nothing when total is unknown")
    func goToPageNoOpWithNilTotal() {
        var state = PaginationState(totalRowCount: nil, pageSize: 10, currentPage: 1)
        state.goToPage(3)
        #expect(state.currentPage == 1)
        #expect(state.currentOffset == 0)
    }

    @Test("Reset load more clears the query and the values it ran with")
    func resetLoadMoreClearsTheQueryAndItsValues() {
        var state = PaginationState()
        state.hasMoreRows = true
        state.setBaseQueryForMore("SELECT * FROM t WHERE id = ?", parameterValues: [TypedParameterValue(text: "1", kind: .text)])

        state.resetLoadMore()

        #expect(state.baseQueryForMore == nil)
        #expect(state.baseQueryParameterValues == nil)
        #expect(state.hasMoreRows == false)
    }

    // MARK: - Derived row counts

    @Test("An estimate never replaces a count the user asked for")
    func estimateDoesNotOverwriteAnExactCount() {
        var state = PaginationState(pageSize: 1_000)
        state.totalRowCount = 3_812_004
        state.isApproximateRowCount = false

        state.applyDerivedRowCount(4_000_000, isApproximate: true)

        #expect(state.totalRowCount == 3_812_004)
        #expect(state.hasExactRowCount)
    }

    @Test("An estimate replaces another estimate")
    func estimateReplacesAnEstimate() {
        var state = PaginationState(pageSize: 1_000)
        state.applyDerivedRowCount(4_000_000, isApproximate: true)
        state.applyDerivedRowCount(4_100_000, isApproximate: true)

        #expect(state.totalRowCount == 4_100_000)
        #expect(state.isApproximateRowCount)
    }

    @Test("A derived exact count replaces an estimate")
    func exactCountReplacesAnEstimate() {
        var state = PaginationState(pageSize: 1_000)
        state.applyDerivedRowCount(4_000_000, isApproximate: true)
        state.applyDerivedRowCount(3_812_004, isApproximate: false)

        #expect(state.totalRowCount == 3_812_004)
        #expect(state.hasExactRowCount)
    }

    /// Flagging the count approximate without dropping it left a real count wearing a tilde that
    /// nothing could remove: past the count threshold the automatic plan skips, so the number stayed
    /// and `Last page` stayed disabled.
    @Test("Retiring a count clears the number, not just its exactness")
    func retiringACountClearsTheNumber() {
        var state = PaginationState(pageSize: 1_000)
        state.applyDerivedRowCount(4_873_221, isApproximate: false)

        state.retireDerivedRowCount()

        #expect(state.totalRowCount == nil)
        #expect(!state.isApproximateRowCount)
        #expect(!state.hasExactRowCount)
    }

    @Test("A retired count lets the next estimate land")
    func retiredCountAcceptsAnEstimate() {
        var state = PaginationState(pageSize: 1_000)
        state.applyDerivedRowCount(4_873_221, isApproximate: false)
        state.retireDerivedRowCount()

        state.applyDerivedRowCount(5_000_000, isApproximate: true)

        #expect(state.totalRowCount == 5_000_000)
        #expect(state.isApproximateRowCount)
    }

    @Test("Setting the base query clears the previous run's bindings")
    func setBaseQueryForMoreClearsStaleBindings() {
        var state = PaginationState()
        state.setBaseQueryForMore("SELECT * FROM orders WHERE id = $1", parameterValues: [TypedParameterValue(text: "42", kind: .text)])

        state.setBaseQueryForMore("SELECT * FROM events", parameterValues: nil)

        #expect(state.baseQueryForMore == "SELECT * FROM events")
        #expect(state.baseQueryParameterValues == nil)
    }

    @Test("Setting the base query carries its own bindings")
    func setBaseQueryForMoreCarriesBindings() {
        var state = PaginationState()

        let bound = TypedParameterValue(text: "7", kind: .integer)
        state.setBaseQueryForMore("SELECT * FROM orders WHERE id = $1", parameterValues: [bound])

        #expect(state.baseQueryForMore == "SELECT * FROM orders WHERE id = $1")
        #expect(state.baseQueryParameterValues == [bound])
    }

    @Test("Busy covers every kind of pending work")
    func busyCoversEveryPendingKind() {
        #expect(!PaginationState().isBusy)

        for mutate in [
            { (state: inout PaginationState) in state.isLoading = true },
            { (state: inout PaginationState) in state.isLoadingMore = true },
            { (state: inout PaginationState) in state.isCountingExact = true },
            { (state: inout PaginationState) in state.isCountPending = true },
        ] {
            var state = PaginationState()
            mutate(&state)
            #expect(state.isBusy)
        }
    }

    @Test("Retiring the total also forgets which filters it answered for")
    func retiringForgetsTheSettledScope() {
        var state = PaginationState(totalRowCount: 12, pageSize: 10)
        state.settledRowCountScope = QueryTab(title: "t", query: "", tabType: .table, tableName: "t").rowCountScope(table: "t")

        state.retireDerivedRowCount()

        #expect(state.totalRowCount == nil)
        #expect(state.settledRowCountScope == nil)
    }
}

@MainActor
struct ContradictedRowTotalTests {
    private func tab(total: Int, isApproximate: Bool = false, settledFiltered: Bool = false) -> QueryTab {
        var tab = QueryTab(title: "users", query: "SELECT * FROM users", tabType: .table, tableName: "users")
        var counted = tab
        if settledFiltered {
            counted.filterState.filters = [TestFixtures.makeTableFilter()]
            counted.filterState.applied = .checkedRows(of: counted.filterState.filters, logicMode: .and)
        }
        tab.pagination.totalRowCount = total
        tab.pagination.isApproximateRowCount = isApproximate
        tab.pagination.settledRowCountScope = counted.rowCountScope(table: "users")
        return tab
    }

    // A filter commit resets the page and leaves the filtered total on screen.
    @Test("An exact total counted under filters the tab no longer applies is retired")
    func totalOfOtherFiltersIsRetired() {
        var cleared = tab(total: 12, settledFiltered: true)

        cleared.reconcileRowTotal(withPageOf: 100, browseSearchIsSupported: false, countThreshold: 100_000)

        #expect(cleared.pagination.totalRowCount == nil)
        #expect(cleared.pagination.settledRowCountScope == nil)
    }

    @Test("An exact total of the tab's own filters stands until a read reaches past it")
    func totalStandsUntilARowPassesIt() {
        var counted = tab(total: 12)
        counted.reconcileRowTotal(withPageOf: 12, browseSearchIsSupported: false, countThreshold: 100_000)
        #expect(counted.pagination.totalRowCount == 12)

        counted.reconcileRowTotal(withPageOf: 13, browseSearchIsSupported: false, countThreshold: 100_000)
        #expect(counted.pagination.totalRowCount == nil)
        #expect(counted.pagination.settledRowCountScope == nil)
    }

    @Test("A page past the table's end keeps the exact total when it is empty and retires it when it holds a row")
    func emptyPagePastTheEndKeepsTheTotal() {
        var shrunk = tab(total: 12)
        shrunk.pagination.currentPage = 50
        shrunk.pagination.currentOffset = 4_900
        shrunk.reconcileRowTotal(withPageOf: 0, browseSearchIsSupported: false, countThreshold: 100_000)
        #expect(shrunk.pagination.totalRowCount == 12)

        shrunk.reconcileRowTotal(withPageOf: 1, browseSearchIsSupported: false, countThreshold: 100_000)
        #expect(shrunk.pagination.totalRowCount == nil)
    }

    @Test("A total past the threshold that a page passes stays as an estimate of the rows the page proves")
    func passedLargeTotalBecomesAnEstimate() {
        var grown = tab(total: 100_010)
        grown.pagination.currentOffset = 100_000
        grown.reconcileRowTotal(withPageOf: 20, browseSearchIsSupported: false, countThreshold: 100_000)

        #expect(grown.pagination.totalRowCount == 100_020)
        #expect(grown.pagination.isApproximateRowCount)
        #expect(grown.pagination.settledRowCountScope == nil)
    }

    @Test("An estimate ignores the scope a count settled last, and rises to the rows a page proves")
    func estimateRisesToTheRowsRead() {
        var estimated = tab(total: 5_000_000, isApproximate: true, settledFiltered: true)
        estimated.reconcileRowTotal(withPageOf: 1_000, browseSearchIsSupported: false, countThreshold: 100_000)
        #expect(estimated.pagination.totalRowCount == 5_000_000)

        estimated.reconcileRowTotal(withPageOf: 6_000_000, browseSearchIsSupported: false, countThreshold: 100_000)
        #expect(estimated.pagination.totalRowCount == 6_000_000)
        #expect(estimated.pagination.isApproximateRowCount)
    }

    @Test("Where no count runs on its own, a passed total stays as an estimate at any size")
    func passedTotalStaysWhereNothingCounts() {
        var counted = tab(total: 12)
        counted.reconcileRowTotal(withPageOf: 100, browseSearchIsSupported: false, countThreshold: nil)
        #expect(counted.pagination.totalRowCount == 100)
        #expect(counted.pagination.isApproximateRowCount)
    }
}

@MainActor
struct RowEstimateTests {
    private func applying(_ estimate: Int, kept: Int? = nil, rowsReached: Int, countThreshold: Int? = 100_000) -> PaginationState {
        var state = PaginationState(totalRowCount: kept, pageSize: 1_000)
        state.isApproximateRowCount = kept != nil
        state.applyRowEstimate(estimate, rowsReached: rowsReached, countThreshold: countThreshold)
        return state
    }

    @Test("An estimate that covers the rows a page read replaces the kept one")
    func coveringEstimateIsTaken() {
        #expect(applying(4_000_000, kept: 5_000_000, rowsReached: 1_000).totalRowCount == 4_000_000)
        #expect(applying(12, kept: 5_000_000, rowsReached: 12).totalRowCount == 12)
    }

    @Test("An estimate short of the rows a page read leaves the kept one")
    func staleEstimateLeavesTheKeptOne() {
        let state = applying(900, kept: 5_000_000, rowsReached: 1_000)
        #expect(state.totalRowCount == 5_000_000)
        #expect(state.isApproximateRowCount)
    }

    @Test("With no kept estimate the rows themselves stand in past the threshold, and nothing does under it")
    func rowsStandInPastTheThreshold() {
        let restored = applying(190_000, rowsReached: 201_000)
        #expect(restored.totalRowCount == 201_000)
        #expect(restored.isApproximateRowCount)
        #expect(applying(900, rowsReached: 1_000).totalRowCount == nil)
        #expect(applying(900, rowsReached: 1_000, countThreshold: nil).totalRowCount == 1_000)
    }

    @Test("Rejecting an estimate keeps the settled scope, so the next page does not count again")
    func rejectedEstimateKeepsTheSettledScope() {
        let tab = QueryTab(title: "users", query: "SELECT * FROM users", tabType: .table, tableName: "users")
        var state = PaginationState(totalRowCount: nil, pageSize: 1_000)
        state.settledRowCountScope = tab.rowCountScope(table: "users")
        state.applyRowEstimate(900, rowsReached: 1_000, countThreshold: 100_000)
        #expect(state.totalRowCount == nil)
        #expect(state.settledRowCountScope == tab.rowCountScope(table: "users"))
    }

    @Test("An estimate never replaces an exact total")
    func exactTotalStands() {
        var state = PaginationState(totalRowCount: 500, pageSize: 1_000)
        state.applyRowEstimate(900, rowsReached: 500, countThreshold: 100)
        #expect(state.totalRowCount == 500)
        #expect(state.hasExactRowCount)
    }
}

struct PaginationSeekTests {
    @Test("Moving to a page by number drops the seek that reached the page before")
    func pageNumberDropsSeek() {
        var state = PaginationState(totalRowCount: 1_000, pageSize: 100, currentPage: 4, currentOffset: 300)
        state.seek = .after(["400"])
        state.goToPage(2)
        #expect(state.seek == nil)
        state.seek = .last
        state.updatePageSize(50)
        #expect(state.seek == nil)
        state.seek = .before(["1"])
        state.reset()
        #expect(state.seek == nil)
    }

    @Test("The last page holds the rows past the pages before it")
    func lastPageRowCount() {
        #expect(PaginationState(totalRowCount: 2_500, pageSize: 1_000).lastPageRowCount == 500)
        #expect(PaginationState(totalRowCount: 2_000, pageSize: 1_000).lastPageRowCount == 1_000)
        var estimated = PaginationState(totalRowCount: 2_500, pageSize: 1_000)
        estimated.isApproximateRowCount = true
        #expect(estimated.lastPageRowCount == nil)
    }
}
