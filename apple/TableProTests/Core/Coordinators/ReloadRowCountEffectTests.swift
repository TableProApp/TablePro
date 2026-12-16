//
//  ReloadRowCountEffectTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

@MainActor
struct ReloadRowCountEffectTests {
    private static let threshold = 100_000

    private func filteredState() -> TabFilterState {
        var state = TabFilterState()
        state.filters = [TestFixtures.makeTableFilter()]
        state.applied = .checkedRows(of: state.filters, logicMode: .and)
        return state
    }

    private func tab(total: Int?, isApproximate: Bool = false, filterState: TabFilterState = TabFilterState()) -> QueryTab {
        var tab = QueryTab(title: "users", query: "SELECT * FROM users", tabType: .table, tableName: "users")
        tab.filterState = filterState
        tab.pagination.totalRowCount = total
        tab.pagination.isApproximateRowCount = isApproximate && total != nil
        return tab
    }

    private func effect(
        on tab: QueryTab,
        tableWasTruncated: Bool = false,
        threshold: Int? = ReloadRowCountEffectTests.threshold
    ) -> ReloadRowCountEffect {
        ReloadRowCountEffect.effect(
            on: tab, browseSearchIsSupported: false, tableWasTruncated: tableWasTruncated, countThreshold: threshold
        )
    }

    @Test("Where no count runs on its own, a total of any size stays and an empty one goes")
    func totalStaysWhereNothingCounts() {
        #expect(effect(on: tab(total: 12), threshold: nil) == .estimate)
        #expect(effect(on: tab(total: 0), threshold: nil) == .retire)
    }

    @Test("A total at or past the threshold stays as an estimate after a reload", arguments: [100_000, 200_000, 5_000_000])
    func largeTotalStaysAsAnEstimate(total: Int) {
        #expect(effect(on: tab(total: total)) == .estimate)
        #expect(effect(on: tab(total: total, isApproximate: true)) == .estimate)
    }

    @Test("A smaller total, or none, is counted again as before", arguments: [Int?.none, 0, 900, 99_999])
    func smallTotalIsRecounted(total: Int?) {
        #expect(effect(on: tab(total: total)) == .retire)
    }

    @Test("A filtered tab, a truncate of the tab's table, or Always count recounts, whatever the size")
    func filterTruncateOrAlwaysCountRecounts() {
        #expect(effect(on: tab(total: 5_000_000, filterState: filteredState())) == .retire)
        #expect(effect(on: tab(total: 5_000_000), tableWasTruncated: true) == .retire)
        #expect(effect(on: tab(total: 5_000_000), threshold: Int.max) == .retire)
    }

    @Test("A kept estimate is read again by the next count, and planned from without a capped count that would blank it")
    func keptEstimateSkipsTheCount() {
        var exact = PaginationState(totalRowCount: 200_000, pageSize: 1_000)
        exact.keepTotalAsEstimate()
        #expect(exact.totalRowCount == 200_000)
        #expect(exact.isApproximateRowCount)
        #expect(exact.settledRowCountScope == nil)
        #expect(exact.needsFreshEstimate)

        let plan = QueryExecutionCoordinator.rowCountPlan(
            isNonSQL: false,
            filterState: TabFilterState(),
            approximateRowCount: exact.totalRowCount,
            threshold: Self.threshold
        )
        #expect(plan == .skip)

        var empty = PaginationState()
        empty.keepTotalAsEstimate()
        #expect(!empty.isApproximateRowCount)
        #expect(!empty.needsFreshEstimate)

        exact.retireDerivedRowCount()
        #expect(!exact.needsFreshEstimate)
    }
}
