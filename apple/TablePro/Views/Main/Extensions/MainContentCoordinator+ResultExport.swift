//
//  MainContentCoordinator+ResultExport.swift
//  TablePro
//

import Foundation
import TableProPluginKit

extension MainContentCoordinator {
    // `rowIDs` are the rows a row menu was opened on. Without them the grid's selection is offered but not chosen.
    func openExportQueryResultsDialog(rowIDs: [RowID]? = nil) {
        guard let tab = tabManager.selectedTab,
              !tabSessionRegistry.tableRows(for: tab.id).rows.isEmpty else { return }
        activeSheet = .exportQueryResults(resultExportRequest(for: tab, rowIDs: rowIDs))
    }

    func resultExportRequest(for tab: QueryTab, rowIDs: [RowID]? = nil) -> QueryResultExportRequest {
        let rows = exportedRows(of: tab)
        let fill = unloadedValueFill(for: tab)
        let selected = Set((rowIDs ?? activeDataGridModel?.selectedRowIDs ?? []).filter { rows.index(of: $0) != nil })
        let hasUnloadedRows = switch tab.tabType {
        case .query: tab.pagination.hasMoreRows || tab.display.activeResultSet?.isTruncated == true
        case .table: tab.pagination.hasUnloadedRows(loadedRowCount: rows.fetchedRowCount) || tab.pagination.hasPreviousPage
        default: false
        }
        let statement = hasUnloadedRows ? statementForEveryRow(of: tab) : nil

        var scopes: [QueryResultExportScope] = []
        if !selected.isEmpty, selected.count < rows.count {
            scopes.append(QueryResultExportScope(
                choice: ExportRowChoice(
                    id: QueryResultExportScopeID.selected,
                    title: String(format: String(localized: "Selected Rows (%@)"), selected.count.formatted()),
                    rowCount: selected.count
                ),
                source: .rows(rows, selected: selected, fillUnloaded: fill)
            ))
        }
        scopes.append(QueryResultExportScope(
            choice: ExportRowChoice(
                id: QueryResultExportScopeID.loaded,
                title: loadedRowsTitle(of: tab, count: rows.count, isPartial: hasUnloadedRows),
                rowCount: rows.count,
                notice: hasUnloadedRows && statement == nil
                    ? String(localized: "The result has more rows than are loaded. Only the loaded ones are exported.")
                    : nil
            ),
            source: .rows(rows, fillUnloaded: fill)
        ))
        if let statement {
            scopes.append(QueryResultExportScope(
                choice: everyRowChoice(of: tab),
                source: .streamingQuery(
                    statement, maskedAs: maskedTables(of: tab, rows: rows), generatedColumns: rows.generatedColumns
                )
            ))
        }
        if let resultSets = allResultSetsScope(of: tab) {
            scopes.append(resultSets)
        }

        return QueryResultExportRequest(
            connection: connectionAtBrowsedDatabase,
            executionScope: scope(for: tab),
            title: resultExportTitle(of: tab),
            suggestedFileName: tab.tableContext.tableName ?? "query_results",
            scopes: scopes,
            initialScopeId: initialScopeId(rowIDs: rowIDs, selected: selected, scopes: scopes),
            table: tab.tabType == .table ? tab.tableContext.tableName : nil,
            revealsMaskedValues: tab.revealsMaskedValues
        )
    }

    // A view or a function can hide which table a statement reads, so its rules also match by column name alone.
    private func maskedTables(of tab: QueryTab, rows: TableRows) -> [String?] {
        let table = rows.rowShape.exportTable
        return tab.tabType == .table || table == nil ? [table] : [table, nil]
    }

    // Export and import dialogs need the database the user switched to, not the saved one.
    var connectionAtBrowsedDatabase: DatabaseConnection {
        var current = connection
        if let database = services.databaseManager.session(for: connectionId)?.browseDatabase {
            current.database = database
        }
        return current
    }

    private func statementForEveryRow(of tab: QueryTab) -> String? {
        switch tab.tabType {
        case .query: exportsByRunningAgain(tab) ? tab.pagination.baseQueryForMore : nil
        case .table: filterCoordinator.viewSQL(for: tab)
        default: nil
        }
    }

    private func initialScopeId(rowIDs: [RowID]?, selected: Set<RowID>, scopes: [QueryResultExportScope]) -> String {
        let offered = scopes.map(\.choice.id)
        if rowIDs != nil, selected.count > 1 {
            return offered.contains(QueryResultExportScopeID.selected)
                ? QueryResultExportScopeID.selected
                : QueryResultExportScopeID.loaded
        }
        return offered.contains(QueryResultExportScopeID.all) ? QueryResultExportScopeID.all : QueryResultExportScopeID.loaded
    }

    private func loadedRowsTitle(of tab: QueryTab, count: Int, isPartial: Bool) -> String {
        guard isPartial else { return everyRowTitle(of: tab, count: count.formatted()) }
        let format = tab.tabType == .table
            ? String(localized: "Current Page (%@)")
            : String(localized: "Loaded Rows (%@)")
        return String(format: format, count.formatted())
    }

    private func everyRowTitle(of tab: QueryTab, count: String?) -> String {
        let isFiltered = tab.tabType == .table && tab.filterState.isFiltering
        guard let count else {
            return isFiltered ? String(localized: "Filtered Rows") : String(localized: "All Rows")
        }
        return String(
            format: isFiltered ? String(localized: "Filtered Rows (%@)") : String(localized: "All Rows (%@)"),
            count
        )
    }

    private func everyRowChoice(of tab: QueryTab) -> ExportRowChoice {
        let total = tab.pagination.totalRowCount
        let isExact = tab.pagination.hasExactRowCount
        var choice = ExportRowChoice(
            id: QueryResultExportScopeID.all,
            title: everyRowTitle(of: tab, count: total.map { (isExact ? "" : "~") + $0.formatted() }),
            rowCount: isExact ? total : nil
        )
        if existingChangeManager(forTab: tab.id)?.hasChanges == true {
            choice.notice = String(localized: "The rows are read from the server, so unsaved changes aren't exported.")
        } else if tab.tabType == .query {
            choice.notice = String(localized: "Runs the query again to read every row.")
            choice.noticeSeverity = .info
        }
        return choice
    }

    private func allResultSetsScope(of tab: QueryTab) -> QueryResultExportScope? {
        guard tab.tabType == .query else { return nil }
        let activeId = tab.display.activeResultSet?.id
        // The active set's rows live in the tab's buffer, and its own copy may be released.
        let sets = tab.display.resultSets
            .map { set in (set: set, rows: set.id == activeId ? exportedRows(of: tab) : set.tableRows) }
            .filter { !$0.rows.rows.isEmpty }
        guard sets.count > 1 else { return nil }
        let names = QueryResultExportRequest.uniqueSetNames(for: sets.map { $0.set.origin?.tableName?.nilIfEmpty })
        let named = zip(names, sets).map { name, entry in
            var rows = entry.rows
            rows.generatedColumns = []
            return QueryResultExportNamedSet(name: name, tableRows: rows)
        }
        let isPartial = sets.contains { $0.set.isTruncated || ($0.set.id == activeId && tab.pagination.hasMoreRows) }
        return QueryResultExportScope(
            choice: ExportRowChoice(
                id: QueryResultExportScopeID.allResultSets,
                title: String(format: String(localized: "All Result Sets (%@)"), named.count.formatted()),
                rowCount: named.reduce(0) { $0 + $1.tableRows.count },
                notice: isPartial
                    ? String(localized: "Some results have more rows than are loaded. Only the loaded ones are exported.")
                    : nil
            ),
            source: .resultSets(named)
        )
    }

    private func resultExportTitle(of tab: QueryTab) -> String {
        if tab.tabType == .table, let tableName = tab.tableContext.tableName { return tableName }
        let sets = tab.display.resultSets
        let labels = ResultSetMenuModel.displayLabels(for: sets.map(\.label))
        let active = sets.firstIndex { $0.id == tab.display.activeResultSet?.id }
        return active.flatMap { labels[$0].nilIfEmpty } ?? String(localized: "Query Results")
    }
}
