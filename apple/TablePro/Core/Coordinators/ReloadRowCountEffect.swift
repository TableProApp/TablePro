//
//  ReloadRowCountEffect.swift
//  TablePro
//

import Foundation

// What a reload does to its tab's row total: one at or past the count threshold stays as an estimate the next count skips, as a capped recount would blank it.
enum ReloadRowCountEffect: Equatable {
    case estimate
    case retire

    static func effect(
        on tab: QueryTab,
        browseSearchIsSupported: Bool,
        tableWasTruncated: Bool,
        countThreshold: Int?
    ) -> Self {
        guard !tab.filterState.narrowsRows(browseSearchIsSupported: browseSearchIsSupported),
              !tableWasTruncated,
              let total = tab.pagination.totalRowCount, total >= countThreshold ?? 1 else {
            return .retire
        }
        return .estimate
    }
}

extension QueryTab {
    mutating func carryRowTotalIntoReload(browseSearchIsSupported: Bool, tableWasTruncated: Bool = false, countThreshold: Int?) {
        // First, since a total of other filters kept as an estimate would pass for the table's size.
        retireRowTotalOfOtherFilters()
        let effect = ReloadRowCountEffect.effect(
            on: self,
            browseSearchIsSupported: browseSearchIsSupported,
            tableWasTruncated: tableWasTruncated,
            countThreshold: countThreshold
        )
        switch effect {
        case .estimate: pagination.keepTotalAsEstimate()
        case .retire: pagination.retireDerivedRowCount()
        }
    }

    // A page past the total shows the table grew. An estimate rises to the rows the page proves; an exact total carries on
    // from them as a reload's would.
    mutating func reconcileRowTotal(withPageOf pageRows: Int, browseSearchIsSupported: Bool, countThreshold: Int?) {
        retireRowTotalOfOtherFilters()
        let rowsReached = pagination.rowsReached(byPageOf: pageRows)
        guard let total = pagination.totalRowCount, rowsReached > total else { return }
        let wasExact = pagination.hasExactRowCount
        pagination.totalRowCount = rowsReached
        guard wasExact else { return }
        carryRowTotalIntoReload(browseSearchIsSupported: browseSearchIsSupported, countThreshold: countThreshold)
    }
}
