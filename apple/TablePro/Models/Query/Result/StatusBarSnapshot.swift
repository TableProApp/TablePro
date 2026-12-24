//
//  StatusBarSnapshot.swift
//  TablePro
//

import Foundation

struct StatusBarSnapshot: Equatable {
    let tabId: UUID?
    let tabType: TabType?
    let hasRows: Bool
    let hasColumns: Bool
    /// Rows held in the loaded page buffer.
    let rowCount: Int
    /// Rows of the page that came from the server. Kept apart from `rowCount` because a row waiting for Save is in no
    /// total: counting it gave "1-11 of 10 rows".
    let fetchedRowCount: Int
    /// Rows the grid is actually showing, which a per-column value filter narrows without re-querying.
    ///
    /// Kept apart from `rowCount` because selection indices are display positions: counting a
    /// selection against the loaded buffer reported "3 of 100 rows selected" for a grid showing three.
    let displayRowCount: Int
    let isValueFiltered: Bool
    let hasTableName: Bool
    let pagination: PaginationState
    let statusMessage: String?
    let paginationCapability: PaginationCapability
    /// A query plan is a result set, so it is chosen and pinned from the bar like any other, but it
    /// has no rows and no pages. Without this the bar reports "No rows" under every plan.
    let isQueryPlan: Bool
    /// No row of the tab is on screen: the table was not loaded, or the plan keeps the view locked.
    let isContentWithheld: Bool

    init(
        tabId: UUID?,
        tabType: TabType?,
        hasRows: Bool,
        hasColumns: Bool,
        rowCount: Int,
        fetchedRowCount: Int? = nil,
        displayRowCount: Int? = nil,
        isValueFiltered: Bool = false,
        hasTableName: Bool,
        isQueryPlan: Bool = false,
        isContentWithheld: Bool = false,
        pagination: PaginationState,
        statusMessage: String?,
        paginationCapability: PaginationCapability = .offset
    ) {
        self.tabId = tabId
        self.tabType = tabType
        self.hasRows = hasRows
        self.hasColumns = hasColumns
        self.rowCount = rowCount
        self.fetchedRowCount = fetchedRowCount ?? rowCount
        self.displayRowCount = displayRowCount ?? rowCount
        self.isValueFiltered = isValueFiltered
        self.hasTableName = hasTableName
        self.isQueryPlan = isQueryPlan
        self.isContentWithheld = isContentWithheld
        self.pagination = pagination
        self.statusMessage = statusMessage
        self.paginationCapability = paginationCapability
    }

    /// `isFetching` is the caller's answer to "is an execution running for this tab", which the tab
    /// alone cannot give. `PaginationState.isLoading` covers the window a retarget opens before the
    /// execution is claimed; the registry covers every later path, such as a page turn or a sort,
    /// where the rows on screen stay put. Either one means the same thing to the bar, so they are
    /// unioned here rather than checked separately by each control.
    init(
        tab: QueryTab?,
        tableRows: TableRows?,
        displayRowCount: Int? = nil,
        isFetching: Bool = false,
        isQueryPlan: Bool = false,
        isContentWithheld: Bool = false,
        paginationCapability: PaginationCapability = .offset,
        activeResultStatusMessage: String? = nil
    ) {
        let loaded = tableRows?.rows.count ?? 0
        let displayed = displayRowCount ?? loaded
        var pagination = tab?.pagination ?? PaginationState()
        pagination.isLoading = pagination.isLoading || isFetching
        self.init(
            tabId: tab?.id,
            tabType: tab?.tabType,
            hasRows: !(tableRows?.rows.isEmpty ?? true),
            hasColumns: !(tableRows?.columns.isEmpty ?? true),
            rowCount: loaded,
            fetchedRowCount: tableRows?.fetchedRowCount,
            displayRowCount: displayed,
            isValueFiltered: displayed != loaded,
            hasTableName: tab?.tableContext.tableName != nil,
            isQueryPlan: isQueryPlan,
            isContentWithheld: isContentWithheld,
            pagination: pagination,
            // A run of several statements leaves each one's message on its own result, not on the tab.
            statusMessage: activeResultStatusMessage ?? tab?.execution.statusMessage,
            paginationCapability: paginationCapability
        )
    }

    /// Whether the tab is on a page of a larger set whose size nobody has reported.
    ///
    /// Only the readout asks. Whether the pagination CONTROLS appear is a question about the tab,
    /// not about the rows currently buffered, so it is answered by `ResultStatusModel` from the tab
    /// type alone; deriving it from loaded rows made the cluster leave the layout mid-reload.
    var isPagedWithUnknownTotal: Bool {
        pagination.currentPage > 1 || rowCount >= pagination.pageSize
    }
}
