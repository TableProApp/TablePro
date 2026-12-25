//
//  ResultStatusModel.swift
//  TablePro
//

import Foundation

// Cases, not strings: `String(format:)` over flat keys rendered "1 rows" and could not pick a plural.
enum ResultStatusReadout: Equatable {
    // A fetch with nothing loaded yet; a retarget empties the buffer first, and "No rows" would claim a result.
    case loading
    case noRows
    case rowCount(Int)
    // A query result the row cap trimmed; Fetch All Rows completes it.
    case partialLoad(Int)
    case range(start: Int, end: Int, total: Int, isEstimate: Bool)
    // A paged table whose driver could not produce any total.
    case rangeOfUnknownTotal(start: Int, end: Int)
    // A per-column value filter narrows the loaded page without re-querying, so the server range no longer applies.
    case valueFiltered(shown: Int, loaded: Int)
    case selection(selected: Int, of: Int)
    case allSelected(Int)

    // The count the noun agrees with sits inside the inflect span; agreement reads only the number it encloses.
    func text(locale: Locale = .current) -> String? {
        let attributed: AttributedString
        switch self {
        case .loading:
            return nil
        case .noRows:
            return String(localized: "No rows")
        case let .rowCount(count):
            attributed = AttributedString(localized: "^[\(count) row](inflect: true)", locale: locale)
        case let .partialLoad(count):
            attributed = AttributedString(localized: "Showing ^[\(count) row](inflect: true)", locale: locale)
        case let .range(start, end, total, isEstimate):
            attributed = isEstimate
                ? AttributedString(localized: "\(start)-\(end) of ~^[\(total) row](inflect: true)", locale: locale)
                : AttributedString(localized: "\(start)-\(end) of ^[\(total) row](inflect: true)", locale: locale)
        case let .rangeOfUnknownTotal(start, end):
            attributed = AttributedString(localized: "Rows \(start)-\(end)", locale: locale)
        case let .valueFiltered(shown, loaded):
            attributed = AttributedString(localized: "Filtered to \(shown) of ^[\(loaded) row](inflect: true)", locale: locale)
        case let .selection(selected, total):
            attributed = AttributedString(localized: "\(selected) of ^[\(total) row](inflect: true) selected", locale: locale)
        case let .allSelected(count):
            attributed = AttributedString(localized: "All ^[\(count) row](inflect: true) selected", locale: locale)
        }
        return String(attributed.characters)
    }
}

// What the readout offers to settle a count it cannot state exactly; Data and Query carry the same two commands.
enum ResultReadoutAction: Equatable, CaseIterable, Identifiable {
    case countExactly
    case fetchAll

    var id: Self { self }

    var title: String {
        switch self {
        case .countExactly: String(localized: "Count Rows Exactly")
        case .fetchAll: String(localized: "Fetch All Rows")
        }
    }

    var identifier: String {
        switch self {
        case .countExactly: "result-status-count-exactly"
        case .fetchAll: "result-status-fetch-all"
        }
    }
}

struct ResultReadoutOffer: Equatable, Identifiable {
    let action: ResultReadoutAction
    let note: String

    var id: ResultReadoutAction { action }
}

struct ResultStatusControls: Equatable {
    var showsReadout = false
    var showsExecution = false
    // Only where the toolbar has no Stop: a query tab's toolbar carries it, a table tab's does not.
    var showsStop = false
    var showsLoadingMore = false
    var showsExactCountAction = false
    var showsCountInProgress = false
    var showsFetchAll = false
    var showsPagination = false
    // Previous, Next and the page number, which an engine that cannot skip rows has no use for. Rows per page stays.
    var showsPageNavigation = false
    // Only the data grid has cells to sum. JSON and Map report the row selection, not cells.
    var showsSelectionSummary = false
}

// Pure, so every branch the bar can take is decidable from these inputs without mounting a view.
struct ResultStatusModel: Equatable {
    let readout: ResultStatusReadout
    let controls: ResultStatusControls
    let statusMessage: String?
    // A picked column reaches only the rows the grid holds, so its summary is not the column's total while the server has more.
    let selectionSummaryCoversLoadedRowsOnly: Bool

    init(snapshot: StatusBarSnapshot, viewMode: ResultsViewMode, selectedRowCount: Int) {
        let selection = Self.reportedSelection(count: selectedRowCount, viewMode: viewMode)
        controls = Self.resolveControls(snapshot: snapshot, viewMode: viewMode)
        readout = Self.resolveReadout(snapshot: snapshot, selectedRowCount: selection)
        statusMessage = controls.showsReadout ? snapshot.statusMessage : nil
        selectionSummaryCoversLoadedRowsOnly = controls.showsSelectionSummary && Self.hasUnloadedRows(snapshot)
    }

    var readoutOffers: [ResultReadoutOffer] {
        var offers: [ResultReadoutOffer] = []
        if controls.showsExactCountAction {
            offers.append(ResultReadoutOffer(action: .countExactly, note: countNote))
        }
        if controls.showsFetchAll {
            offers.append(ResultReadoutOffer(
                action: .fetchAll,
                note: String(localized: "The row limit stopped this result early.")
            ))
        }
        return offers
    }

    var readoutActions: [ResultReadoutAction] {
        readoutOffers.map(\.action)
    }

    private var countNote: String {
        if case .range(_, _, _, true) = readout {
            return String(localized: "The total is an estimate.")
        }
        return String(localized: "The total has not been counted.")
    }

    // Nothing clears the grid's selection when the mode changes, so a carried-over count would describe rows nobody sees.
    private static func reportedSelection(count: Int, viewMode: ResultsViewMode) -> Int {
        viewMode.reportsRowSelection ? count : 0
    }

    private static func resolveControls(
        snapshot: StatusBarSnapshot,
        viewMode: ResultsViewMode
    ) -> ResultStatusControls {
        var controls = ResultStatusControls()
        guard snapshot.tabId != nil else { return controls }

        let pagination = snapshot.pagination
        let isTable = snapshot.tabType == .table

        controls.showsExecution = viewMode.reportsExecution
        controls.showsStop = controls.showsExecution && snapshot.tabType != .query

        // A plan keeps the bar so it stays choosable, and says nothing about rows: it has none. Nor does a view that shows none.
        guard !snapshot.isQueryPlan, !snapshot.isContentWithheld else { return controls }

        // A table tab is decided by what it is, never by its buffer, which a retarget empties before the refetch.
        let describesAResult = isTable ? snapshot.hasTableName : snapshot.hasColumns

        controls.showsReadout = viewMode.showsResultScope && describesAResult
        controls.showsLoadingMore = controls.showsReadout && pagination.isLoadingMore

        // Withheld while anything still resolves the total, or it appears and vanishes again as the count lands.
        if controls.showsReadout, isTable, !pagination.isLoadingMore, !pagination.hasExactRowCount {
            controls.showsCountInProgress = pagination.isCountingExact
            controls.showsExactCountAction = !pagination.isCountingExact
                && !pagination.isLoading
                && !pagination.isCountPending
        }

        controls.showsFetchAll = controls.showsReadout
            && snapshot.tabType == .query
            && pagination.hasMoreRows
            && pagination.baseQueryForMore != nil
            && !pagination.isLoadingMore

        controls.showsSelectionSummary = viewMode == .data && describesAResult
        controls.showsPagination = viewMode.showsResultScope && isTable && snapshot.hasTableName
        controls.showsPageNavigation = controls.showsPagination && snapshot.paginationCapability.allowsSeeking

        return controls
    }

    // An estimate under-reports, so only an exact total is trusted; without one this is the rule Next uses.
    private static func hasUnloadedRows(_ snapshot: StatusBarSnapshot) -> Bool {
        let pagination = snapshot.pagination
        if snapshot.tabType == .query {
            return pagination.hasMoreRows
        }
        guard snapshot.tabType == .table else { return false }
        if pagination.hasExactRowCount, let total = pagination.totalRowCount {
            return total > snapshot.fetchedRowCount
        }
        return pagination.hasPreviousPage || pagination.canGoToNextPage(loadedRowCount: snapshot.fetchedRowCount)
    }

    private static func resolveReadout(snapshot: StatusBarSnapshot, selectedRowCount: Int) -> ResultStatusReadout {
        let displayed = snapshot.displayRowCount

        if selectedRowCount > 0 {
            guard selectedRowCount < displayed else { return .allSelected(displayed) }
            return .selection(selected: selectedRowCount, of: displayed)
        }

        // Ahead of the empty case: an in-flight fetch with an emptied buffer looks like a table that returned nothing.
        guard !snapshot.pagination.isLoading || displayed > 0 else { return .loading }

        guard displayed > 0 else { return .noRows }

        if snapshot.isValueFiltered {
            return .valueFiltered(shown: displayed, loaded: snapshot.rowCount)
        }

        let pagination = snapshot.pagination

        if snapshot.tabType == .query, pagination.hasMoreRows {
            return .partialLoad(displayed)
        }

        // With nothing fetched, only unsaved rows are on screen and there is no range to name.
        if snapshot.tabType == .table, snapshot.fetchedRowCount > 0 {
            if let total = pagination.totalRowCount, total > 0 {
                return .range(
                    start: pagination.rangeStart,
                    end: pagination.rangeEnd(loadedRowCount: snapshot.fetchedRowCount),
                    total: total,
                    isEstimate: pagination.isApproximateRowCount
                )
            }
            // The range we know, not a bare count: "1,000 rows" reads as the whole answer and then blinks to a range.
            if snapshot.isPagedWithUnknownTotal || pagination.isCountPending {
                return .rangeOfUnknownTotal(
                    start: pagination.rangeStart,
                    end: pagination.rangeEnd(loadedRowCount: snapshot.fetchedRowCount)
                )
            }
        }

        return .rowCount(displayed)
    }
}
