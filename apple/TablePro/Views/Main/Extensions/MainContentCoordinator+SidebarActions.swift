//
//  MainContentCoordinator+SidebarActions.swift
//  TablePro
//
//  Sidebar context menu actions for MainContentCoordinator.
//

import AppKit
import Foundation
import TableProPluginKit
import TableProUIModels

extension MainContentCoordinator {
    // MARK: - Result Set Operations

    var canPinActiveResultSet: Bool {
        guard let tab = tabManager.selectedTab else { return false }
        return ResultSetPolicy.canPin(tabType: tab.tabType, display: tab.display)
    }

    var isActiveResultSetPinned: Bool {
        tabManager.selectedTab?.display.activeResultSet?.isPinned == true
    }

    func togglePinResultSet(id: UUID) {
        guard let tabIdx = tabManager.selectedTabIndex else { return }
        tabManager.mutate(at: tabIdx) { $0.display.togglePin(resultSetId: id) }
    }

    // Closing and stepping need what pinning needs: a query tab showing a result, not the structure editor.
    var canCloseActiveResultSet: Bool {
        guard canPinActiveResultSet, let active = tabManager.selectedTab?.display.activeResultSet else { return false }
        return !active.isPinned
    }

    func canStepActiveResultSet(by offset: Int) -> Bool {
        guard canPinActiveResultSet, let tab = tabManager.selectedTab,
              let activeId = tab.display.activeResultSet?.id,
              let index = tab.display.resultSets.firstIndex(where: { $0.id == activeId }) else { return false }
        return tab.display.resultSets.indices.contains(index + offset)
    }

    // A table tab's one result is its rows; closing it would blank the table until a reload.
    func closeResultSet(id: UUID) {
        guard let (tab, tabIdx) = tabManager.selectedTabAndIndex, tab.tabType == .query,
              tab.display.resultSets.contains(where: { $0.id == id && !$0.isPinned }) else { return }
        removeResultSets([id], at: tabIdx) { display in
            // The result that slides into the closed one's place, as with editor tabs.
            guard let index = display.resultSets.firstIndex(where: { $0.id == id }) else { return display.activeResultSet?.id }
            let remaining = display.resultSets.filter { $0.id != id }
            return remaining.indices.contains(index) ? remaining[index].id : remaining.last?.id
        }
    }

    // One removal rather than a close per result, so the active result is replaced once and by the one kept.
    func closeOtherResultSets(keeping keptId: UUID) {
        guard let (tab, tabIdx) = tabManager.selectedTabAndIndex, tab.tabType == .query,
              tab.display.resultSets.contains(where: { $0.id == keptId }) else { return }
        let closing = Set(tab.display.resultSets.filter { $0.id != keptId && !$0.isPinned }.map(\.id))
        guard !closing.isEmpty else { return }
        removeResultSets(closing, at: tabIdx) { _ in keptId }
    }

    private func removeResultSets(
        _ ids: Set<UUID>,
        at tabIdx: Int,
        replacement: @escaping (TabDisplayState) -> UUID?
    ) {
        let tabId = tabManager.tabs[tabIdx].id
        let activeId = tabManager.tabs[tabIdx].display.activeResultSet?.id
        guard let activeId, ids.contains(activeId) else {
            tabManager.mutate(at: tabIdx) { tab in
                tab.display.resultSets.removeAll { ids.contains($0.id) && !$0.isPinned }
                tab.display.activeResultSetId = activeId
            }
            return
        }
        // The active result's unsaved edits leave with it, so this asks first, as switching does.
        confirmDiscardChangesIfNeeded(forTab: tabId, action: .resultClose) { [weak self] confirmed in
            guard confirmed, let self,
                  let tabIdx = self.tabManager.tabs.firstIndex(where: { $0.id == tabId }) else { return }
            let replacementId = replacement(self.tabManager.tabs[tabIdx].display)
            self.tabManager.mutate(at: tabIdx) { tab in
                tab.display.resultSets.removeAll { ids.contains($0.id) && !$0.isPinned }
            }
            if self.tabManager.tabs[tabIdx].display.resultSets.isEmpty {
                self.clearEmptiedResults(at: tabIdx)
            } else {
                self.applyResultSetSwitch(to: replacementId, in: tabId)
            }
        }
    }

    private func clearEmptiedResults(at tabIdx: Int) {
        setActiveTableRows(TableRows(), for: tabManager.tabs[tabIdx].id)
        tabManager.mutate(at: tabIdx) { tab in
            tab.display.activeResultSetId = nil
            tab.execution.errorMessage = nil
            tab.execution.rowsAffected = 0
            tab.execution.executionTime = nil
            tab.execution.statusMessage = nil
            tab.schemaVersion += 1
            tab.display.isResultsCollapsed = true
        }
        toolbarState.isResultsCollapsed = true
    }

    var canClearActiveQueryResults: Bool {
        guard let tab = tabManager.selectedTab, tab.tabType == .query else { return false }
        // With only pinned results left, a failed run's message over them is all there is to clear.
        if !tab.display.resultSets.isEmpty, tab.display.resultSets.allSatisfy(\.isPinned) {
            return tab.execution.errorMessage != nil
        }
        return !tabSessionRegistry.tableRows(for: tab.id).rows.isEmpty || tab.execution.lastExecutedAt != nil
    }

    // A pinned result on screen stays; any other goes with its unsaved edits, so that case asks first.
    func clearActiveQueryResults() {
        guard let tab = tabManager.selectedTab else { return }
        let tabId = tab.id
        guard tab.display.activeResultSet?.isPinned != true else {
            clearUnpinnedResults(in: tabId)
            return
        }
        confirmDiscardChangesIfNeeded(forTab: tabId, action: .clearResults) { [weak self] confirmed in
            if confirmed { self?.clearUnpinnedResults(in: tabId) }
        }
    }

    private func clearUnpinnedResults(in tabId: UUID) {
        guard let tabIdx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else { return }
        let display = tabManager.tabs[tabIdx].display

        if let lastPinned = display.resultSets.last(where: \.isPinned) {
            let keepsActive = display.activeResultSet?.isPinned == true
            if !keepsActive {
                applyResultSetSwitch(to: lastPinned.id, in: tabId)
            }
            tabManager.mutate(at: tabIdx) { tab in
                tab.display.removeUnpinnedResults(keepingActive: keepsActive)
                // A failed run's message sits on the tab, and would otherwise stay over the pinned result.
                tab.execution.errorMessage = nil
                tab.execution.errorQuery = nil
            }
            return
        }

        setActiveTableRows(TableRows(), for: tabId)
        tabManager.mutate(at: tabIdx) { tab in
            tab.display.removeUnpinnedResults()
            tab.execution.errorMessage = nil
            tab.execution.rowsAffected = 0
            tab.execution.executionTime = nil
            tab.execution.statusMessage = nil
            tab.execution.lastExecutedAt = nil
            tab.schemaVersion += 1
            tab.display.isResultsCollapsed = true
        }
        toolbarState.isResultsCollapsed = true
    }

    // MARK: - Database Operations

    func createDatabase() {
        guard !safeModeLevel.blocksAllWrites,
              services.pluginManager.supportsContainerSwitching(for: connection.type)
        else { return }
        activeSheet = .createDatabase
    }

    // MARK: - Table Operations

    // The ER diagram names its own database and schema, which the sidebar may have moved away from.
    func createNewTable(databaseName: String? = nil, schemaName: String? = nil) {
        guard !safeModeLevel.blocksAllWrites,
              CreateTableEligibility.canCreateTable(with: DatabaseManager.shared.driver(for: connection.id)) else {
            return
        }

        let database = databaseName ?? browseDatabaseName
        if tabManager.tabs.isEmpty {
            tabManager.addCreateTableTab(databaseName: database, schemaName: schemaName)
        } else {
            let payload = EditorTabPayload(
                connectionId: connection.id,
                tabType: .createTable,
                databaseName: database,
                schemaName: schemaName
            )
            WindowManager.shared.openTab(payload: payload)
        }
    }

    // MARK: - View Operations

    func createView() {
        guard !safeModeLevel.blocksAllWrites,
              let template = DatabaseManager.shared.driver(for: connection.id)?.createViewTemplate()
        else { return }

        let payload = EditorTabPayload(
            connectionId: connection.id,
            tabType: .query,
            databaseName: browseDatabaseName,
            initialQuery: template
        )
        WindowManager.shared.openTab(payload: payload)
    }

    func createSequence() {
        guard !safeModeLevel.blocksAllWrites,
              let template = DatabaseManager.shared.driver(for: connection.id)?.createSequenceTemplate()
        else { return }

        WindowManager.shared.openTab(payload: EditorTabPayload(
            connectionId: connection.id,
            tabType: .query,
            databaseName: browseDatabaseName,
            initialQuery: template
        ))
    }

    /// Reads the view the row names, in the database and schema the row names, and opens the query
    /// tab there. It used to read through the browse scope with the name alone, so a view selected
    /// in another schema opened the definition of a same-named view in the browsed one, and running
    /// it replaced that other view.
    ///
    /// The fallback template comes from the driver pinned to the view's schema, because a driver
    /// that qualifies the template, as SQL Server must, names the schema it is pinned to.
    /// Not for a view in an attached database: its definition is read and written back without the
    /// database's name, which reaches the main file.
    func editViewDefinition(_ ref: DatabaseTreeTableRef) {
        guard !ref.isInAttachedDatabase(of: connection.type), let target = objectTarget(for: ref) else { return }
        let viewName = ref.table.name
        let schema = target.schema
        Task {
            let lineComment = self.services.pluginManager.editorLanguage(for: self.connection.type).lineCommentMarker
            let query: String
            do {
                let read = try await DatabaseManager.shared.withMetadataDriver(scope: target.scope) { driver in
                    do {
                        return ViewDefinitionRead.definition(try await driver.fetchViewDefinition(view: viewName, schema: schema))
                    } catch PluginObjectSourceError.notForEditor(let definition, let reason) {
                        return ViewDefinitionRead.notForEditor(definition: definition, reason: reason)
                    } catch {
                        return ViewDefinitionRead.unreadable(
                            error, template: driver.editViewFallbackTemplate(viewName: viewName)
                        )
                    }
                }
                switch read {
                case .definition(let definition):
                    query = definition
                case .notForEditor(let definition, let reason):
                    await self.offerCopy(of: definition, viewName: viewName, reason: reason)
                    return
                case .unreadable(let error, let template):
                    query = Self.viewDefinitionFallback(
                        viewName: viewName, error: error, template: template, lineComment: lineComment
                    )
                }
            } catch {
                query = Self.viewDefinitionFallback(
                    viewName: viewName,
                    error: error,
                    template: DatabaseManager.shared.driver(for: self.connection.id)?
                        .editViewFallbackTemplate(viewName: viewName),
                    lineComment: lineComment
                )
            }
            WindowManager.shared.openTab(payload: EditorTabPayload(
                connectionId: connection.id,
                tabType: .query,
                databaseName: target.scope.database,
                schemaName: target.scope.schema,
                initialQuery: query
            ))
        }
    }

    private func offerCopy(of definition: String, viewName: String, reason: String) async {
        let copies = await AlertHelper.confirm(
            title: String(format: String(localized: "Couldn't Open “%@” in the Editor"), viewName),
            message: reason,
            confirmButton: String(localized: "Copy Definition"),
            window: contentWindow
        )
        if copies { ClipboardService.shared.writeText(definition) }
    }

    /// Every line of the error is commented out in the tab's own language, and a line ends wherever
    /// the engine or the editor's scanner ends one. A MongoDB tab runs JavaScript, where `--` is the
    /// decrement operator, and an error naming a view with a carriage return in it ended the comment
    /// partway through the name. A language with no line comment gets the template alone.
    static func viewDefinitionFallback(viewName: String, error: Error, template: String?, lineComment: String) -> String {
        let template = template ?? "CREATE OR REPLACE VIEW \(viewName) AS\nSELECT * FROM table_name;"
        guard !lineComment.isEmpty else { return template }
        let reason = error.localizedDescription.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline)
        let comments = ([String(localized: "Could not fetch the view definition:")] + reason.map(String.init))
            .map { "\(lineComment) \($0)" }
        return (comments + [template]).joined(separator: "\n")
    }

    // MARK: - Export/Import

    func openExportDialog(preselection: ExportPreselection? = nil, formatId: String? = nil) {
        exportPreselection = preselection
        exportFormatId = formatId
        activeSheet = .exportDialog
    }

    // One export reads one database: several drivers ignore the database a table is listed under, so ticking a table
    // of another one would write the browsed database's rows under its name.
    var selectedTablesForExport: Set<DatabaseTreeTableRef> {
        let selection = windowSidebarState.selectedTables
        guard Set(selection.map { CatalogName($0.database ?? "") }).count > 1 else { return selection }
        return selection.filter { CatalogName.same($0.database, browseDatabaseName) }
    }

    func exportPreselection(of tables: Set<DatabaseTreeTableRef>) -> ExportPreselection {
        .tables(
            fromSidebarSelection: tables,
            grouping: PluginManager.shared.databaseGroupingStrategy(for: connection.type),
            browsedSchema: browseSchemaName
        )
    }

    // The dialog lists the browsed database, which a table picked elsewhere is not in, so the window goes there first.
    @discardableResult
    func openExportDialogForSelection(formatId: String? = nil) -> Task<Void, Never> {
        let selection = windowSidebarState.selectedTables
        guard let database = selection.first?.database, database != browseDatabaseName,
              selection.allSatisfy({ CatalogName.same($0.database, database) })
        else {
            openExportDialog(formatId: formatId)
            return Task {}
        }
        let scopes = ExportPreselection.tables(
            fromSidebarSelection: selection,
            grouping: PluginManager.shared.databaseGroupingStrategy(for: connection.type)
        ).tableScopes
        let schema = scopes.count == 1 ? scopes.first?.schema : nil
        return Task { @MainActor in
            guard await switchContainers(database: database, schema: schema), admitsSheetCommand() else { return }
            openExportDialog(preselection: exportPreselection(of: selection), formatId: formatId)
        }
    }

    func openExportDialog(containers: [DatabaseContainerRef]) {
        guard !containers.isEmpty else { return }
        exportPreselection = .containers(containers)
        exportFormatId = nil
        activeSheet = .exportDialog
    }

    // The grid's own set also holds identity and read-only view columns, whose values an INSERT writes. It answers for a
    // table whose column read a refresh elsewhere has cleared. A query's result is written with every column it chose.
    func exportedRows(of tab: QueryTab) -> TableRows {
        var rows = tabSessionRegistry.tableRows(for: tab.id)
        guard tab.tabType == .table else {
            rows.generatedColumns = []
            return rows
        }
        if let schema = cachedSchemaColumns(for: tab) {
            rows.generatedColumns = schema.generatedColumns
        } else if tab.tableContext.isView {
            rows.generatedColumns = []
        } else {
            let identity = rows.columnIdentity
            rows.generatedColumns = rows.generatedColumns.filter { identity[$0] == nil }
        }
        return rows
    }

    func exportableRows(of resultSet: ResultSet, in tab: QueryTab, activeResultSetId: UUID?) -> TableRows {
        guard activeResultSetId == resultSet.id else { return resultSet.tableRows }
        return exportedRows(of: tab)
    }

    func hasExportableRows(of resultSet: ResultSet, in tab: QueryTab, activeResultSetId: UUID?) -> Bool {
        guard activeResultSetId == resultSet.id else { return !resultSet.tableRows.rows.isEmpty }
        return !tabSessionRegistry.tableRows(for: tab.id).rows.isEmpty
    }

    func openExportQueryResultsDialog(selectedRowIDs: [RowID]? = nil, preferSelected: Bool = false) {
        guard let tab = tabManager.selectedTab,
              !tabSessionRegistry.tableRows(for: tab.id).rows.isEmpty else { return }
        pendingResultExportSelection = (rowIDs: selectedRowIDs, preferSelected: preferSelected)
        activeSheet = .exportQueryResults
    }

    func makeQueryResultExportRequest(
        for tab: QueryTab,
        connection: DatabaseConnection,
        explicitSelectedRowIDs: [RowID]? = nil,
        preferSelected: Bool = false
    ) -> QueryResultExportRequest {
        let tableRows = exportedRows(of: tab)
        let fillUnloaded = unloadedValueFill(for: tab)
        let rawSelected = explicitSelectedRowIDs ?? (activeGridModel?.selectedRowIDs ?? [])
        let selectedSet = Set(rawSelected.filter { tableRows.index(of: $0) != nil })

        let hasUnloadedRows: Bool = switch tab.tabType {
        case .query:
            tab.pagination.hasMoreRows
        case .table:
            tab.pagination.hasUnloadedRows(loadedRowCount: tableRows.fetchedRowCount)
                || tab.pagination.currentPage > 1
        default:
            false
        }

        let streamingQuery: String?
        if hasUnloadedRows {
            switch tab.tabType {
            case .query:
                streamingQuery = exportsByRunningAgain(tab) ? tab.pagination.baseQueryForMore : nil
            case .table:
                streamingQuery = filterCoordinator.viewSQL(for: tab)
            default:
                streamingQuery = nil
            }
        } else {
            streamingQuery = nil
        }

        var scopes: [QueryResultExportScope] = []
        if !selectedSet.isEmpty, selectedSet.count < tableRows.count {
            let count = selectedSet.count
            let title = count == 1
                ? String(format: String(localized: "Selected row (%@)"), count.formatted())
                : String(format: String(localized: "Selected rows (%@)"), count.formatted())
            scopes.append(QueryResultExportScope(
                id: QueryResultExportScopeID.selected,
                title: title,
                rowCount: count,
                source: .rows(tableRows: tableRows, selectedRowIDs: selectedSet, fillUnloaded: fillUnloaded)
            ))
        }

        let loadedCount = tableRows.count
        let loadedTitle: String
        if hasUnloadedRows {
            loadedTitle = tab.tabType == .table
                ? String(format: String(localized: "Current page (%@)"), loadedCount.formatted())
                : String(format: String(localized: "Loaded rows (%@)"), loadedCount.formatted())
        } else {
            loadedTitle = String(format: String(localized: "All rows (%@)"), loadedCount.formatted())
        }
        let partialNotice: String? = (hasUnloadedRows && streamingQuery == nil)
            ? String(localized: "The result has more rows than are loaded. Only the loaded ones are exported.")
            : nil
        scopes.append(QueryResultExportScope(
            id: QueryResultExportScopeID.loaded,
            title: loadedTitle,
            rowCount: loadedCount,
            notice: partialNotice,
            noticeSeverity: .warning,
            source: .rows(tableRows: tableRows, selectedRowIDs: nil, fillUnloaded: fillUnloaded)
        ))

        if let streamingQuery {
            let isFilteredTable = tab.tabType == .table && tab.filterState.isFiltering
            let rowCount: Int?
            let isApproximate: Bool
            let allTitle: String
            if tab.pagination.hasExactRowCount, let exactTotal = tab.pagination.totalRowCount {
                rowCount = exactTotal
                isApproximate = false
                allTitle = isFilteredTable
                    ? String(format: String(localized: "All matching rows (%@)"), exactTotal.formatted())
                    : String(format: String(localized: "All rows (%@)"), exactTotal.formatted())
            } else if let approxTotal = tab.pagination.totalRowCount {
                rowCount = approxTotal
                isApproximate = true
                allTitle = isFilteredTable
                    ? String(format: String(localized: "All matching rows (~%@)"), approxTotal.formatted())
                    : String(format: String(localized: "All rows (~%@)"), approxTotal.formatted())
            } else {
                rowCount = nil
                isApproximate = false
                allTitle = isFilteredTable
                    ? String(localized: "All matching rows")
                    : String(localized: "All rows")
            }
            scopes.append(QueryResultExportScope(
                id: QueryResultExportScopeID.all,
                title: allTitle,
                rowCount: rowCount,
                isApproximateRowCount: isApproximate,
                notice: String(localized: "Re-runs the query on the server to stream every row."),
                noticeSeverity: .info,
                source: .streamingQuery(
                    query: streamingQuery,
                    sourceTableName: tab.tabType == .table
                        ? tab.tableContext.tableName
                        : tab.display.activeResultSet?.origin?.tableName,
                    generatedColumns: tableRows.generatedColumns
                )
            ))
        }

        if tab.tabType == .query, let combined = makeAllResultSetsScope(for: tab) {
            scopes.append(combined)
        }

        let hasSelectedScope = scopes.contains { $0.id == QueryResultExportScopeID.selected }
        let initialScopeId: String
        if preferSelected, selectedSet.count > 1 {
            initialScopeId = hasSelectedScope ? QueryResultExportScopeID.selected : QueryResultExportScopeID.loaded
        } else if streamingQuery != nil {
            initialScopeId = QueryResultExportScopeID.all
        } else {
            initialScopeId = QueryResultExportScopeID.loaded
        }

        let title: String
        if tab.tabType == .table, let tableName = tab.tableContext.tableName {
            title = tab.filterState.isFiltering
                ? String(format: String(localized: "%@ · Filtered"), tableName)
                : tableName
        } else if tab.display.resultSets.count > 1, let active = tab.display.activeResultSet,
                  let activeIndex = tab.display.resultSets.firstIndex(where: { $0.id == active.id }) {
            let labels = ResultSetMenuModel.displayLabels(for: tab.display.resultSets.map(\.label))
            title = labels.indices.contains(activeIndex) ? labels[activeIndex] : String(localized: "Query Results")
        } else if let label = tab.display.activeResultSet?.label.nilIfEmpty {
            title = label
        } else {
            title = String(localized: "Query Results")
        }

        let defaultName = tab.tableContext.tableName ?? "query_results"
        return QueryResultExportRequest(
            connection: connection,
            executionScope: scope(for: tab),
            title: title,
            suggestedFileName: defaultName,
            defaultSQLTableName: defaultName,
            scopes: scopes,
            initialScopeId: initialScopeId
        )
    }

    private func makeAllResultSetsScope(for tab: QueryTab) -> QueryResultExportScope? {
        let activeId = tab.display.activeResultSet?.id
        let exportableSets = tab.display.resultSets.compactMap { resultSet -> (resultSet: ResultSet, rows: TableRows)? in
            let rows = exportableRows(of: resultSet, in: tab, activeResultSetId: activeId)
            guard !rows.rows.isEmpty else { return nil }
            return (resultSet: resultSet, rows: rows)
        }
        guard exportableSets.count > 1 else { return nil }
        // Display labels can contain SQL literals and comments that must not leave the editor.
        let origins = exportableSets.map { $0.resultSet.origin?.tableName?.nilIfEmpty }
        let names = QueryResultExportRequest.uniqueSetNames(for: origins)
        let namedSets = zip(names, exportableSets).map { name, entry in
            var rows = entry.rows
            rows.generatedColumns = []
            return QueryResultExportNamedSet(name: name, tableRows: rows)
        }
        let hasTruncatedSet = exportableSets.contains { entry in
            entry.resultSet.id == activeId
                ? (entry.resultSet.isTruncated || tab.pagination.hasMoreRows)
                : entry.resultSet.isTruncated
        }
        let totalSetRows = namedSets.reduce(0) { $0 + $1.tableRows.count }
        return QueryResultExportScope(
            id: QueryResultExportScopeID.allResultSets,
            title: String(format: String(localized: "All result sets (%@)"), namedSets.count.formatted()),
            rowCount: totalSetRows,
            notice: hasTruncatedSet
                ? String(localized: "Some result sets have more rows than are loaded. Only the loaded rows are exported.")
                : nil,
            noticeSeverity: .warning,
            source: .resultSets(namedSets)
        )
    }

    // Whether Import Data has anywhere to go, asked without the refusal alert the panel itself raises.
    var canImportData: Bool {
        !safeModeLevel.blocksAllWrites && importFormatLookup.supportsImport(connection.type)
            && !importFormatLookup.offeredFormats(connection.type).isEmpty
    }

    // In a tab of its own: the import sheet's Open Table is a deliberate open, not a preview.
    func openImportedTable(_ imported: DatabaseObjectChange) {
        openTableTab(
            imported.name,
            schema: imported.scope.schema,
            database: imported.scope.database.nilIfEmpty,
            forceNonPreview: true
        )
    }

    // The file decides the format: resolving one first made the command a permanent alias for SQL (#3047).
    // A target table, from an empty table's Import Data, is where a file of rows lands unless the user picks another.
    func openImportPanel(target: ImportTableTarget? = nil) {
        guard let options = offeredImportFormats() else { return }
        if let target {
            openImportPanel(into: target, options: options)
            return
        }
        let lookup = importFormatLookup
        let readsRows: (String) -> Bool = { lookup.requiresTargetTable($0) == true }
        Task { @MainActor [weak self] in
            guard let self else { return }
            let urls = await ImportFilePanel.presentFiles(
                matching: options,
                readsRows: readsRows,
                message: String(localized: "Select files or a folder to import"),
                in: self.contentWindow
            )
            if urls.count == 1, let url = urls.first, !ImportBatchFiles.isDirectory(url) {
                guard case .format(let formatId) = ImportFileFormatResolver.match(url, among: options) else { return }
                self.presentImportSheet(fileURL: url, formatId: formatId, target: target)
                return
            }
            guard !urls.isEmpty else { return }
            self.presentRowImportBatch(ImportBatchFiles.resolve(urls, among: options, readsRows: readsRows))
        }
    }

    // One file for one table: several files or a folder would each make a table of their own.
    private func openImportPanel(into target: ImportTableTarget, options: [ImportFormatOption]) {
        Task { @MainActor [weak self] in
            guard let self else { return }
            let url = await ImportFilePanel.present(
                matching: options,
                message: String(format: String(localized: "Select a file to import into %@"), target.name),
                in: self.contentWindow
            )
            guard let url, case .format(let formatId) = ImportFileFormatResolver.match(url, among: options) else { return }
            self.presentImportSheet(fileURL: url, formatId: formatId, target: target)
        }
    }

    /// One named format, from the Import Data From list or the object browser's own menu. The user
    /// has already said what the file holds, so every file is offered and nothing is read off the
    /// extension: this is the route for a CSV called `orders.txt`.
    func openImportDialog(formatId: String) {
        guard let options = offeredImportFormats(),
              let option = options.first(where: { $0.id == formatId }) else { return }
        Task { @MainActor [weak self] in
            guard let self else { return }
            let url = await ImportFilePanel.presentForNamedFormat(
                message: String(format: String(localized: "Select %@ file to import"), option.name),
                in: self.contentWindow
            )
            guard let url else { return }
            self.presentImportSheet(fileURL: url, formatId: formatId)
        }
    }

    /// The formats this connection imports from, or nil when it imports from none. An empty list is
    /// nil too: a panel that enables every file and then refuses all of them is a dead end.
    private func offeredImportFormats() -> [ImportFormatOption]? {
        guard !safeModeLevel.blocksAllWrites else { return nil }
        guard importFormatLookup.supportsImport(connection.type) else {
            reportImportRefusal(.importNotSupported(connection.type))
            return nil
        }
        let options = importFormatLookup.offeredFormats(connection.type)
        return options.isEmpty ? nil : options
    }

    private func presentImportSheet(fileURL: URL, formatId: String, target: ImportTableTarget? = nil) {
        guard let requiresTargetTable = importFormatLookup.requiresTargetTable(formatId) else { return }
        importFile = ImportFileHandoff(url: fileURL, ownsFile: false, target: target)
        switch ImportRouting.route(formatId: formatId, requiresTargetTable: requiresTargetTable) {
        case .statement(let id): activeSheet = .importDialog(formatId: id)
        case .rowMapping(let id): activeSheet = .rowImport(formatId: id)
        }
    }

    // MARK: - Maintenance

    func maintenanceOperations() -> [PluginMaintenanceOperation] {
        guard let driver = DatabaseManager.shared.driver(for: connectionId) else { return [] }
        return driver.maintenanceOperations() ?? []
    }

    func showMaintenanceSheet(
        operation: PluginMaintenanceOperation,
        tableName: String,
        database: String? = nil,
        schema: String? = nil,
        isTemporary: Bool = false
    ) {
        activeSheet = .maintenance(
            operation: operation, tableName: tableName, database: database, schema: schema, isTemporary: isTemporary
        )
    }

    /// The statements the confirmation sheet shows, built by the driver that will run them.
    ///
    /// Synchronous and pure, so the sheet can call it from `body` on every toggle. It used to write
    /// its own SQL instead, which disagreed with what ran: `REINDEX orders`, not valid SQL, where
    /// `REINDEX TABLE "orders"` runs.
    func maintenancePreview(
        operation: PluginMaintenanceOperation,
        tableName: String?,
        schema: String?,
        options: [String: String]
    ) -> [String] {
        guard let driver = DatabaseManager.shared.driver(for: connectionId) else { return [] }
        return driver.maintenanceStatements(
            operation: operation.name,
            table: operation.target(tableName),
            schema: schema,
            options: options
        ) ?? []
    }

    // On a connection of its own where one reaches the database, as a structure change is: a long run would hold every
    // query on the session behind it. A temporary table, like SQLite's temp schema, exists only on the session's.
    nonisolated static func maintenanceScope(_ scope: DatabaseScope, isTemporary: Bool) -> DatabaseScope {
        let isInTemporarySchema = scope.schema?.caseInsensitiveCompare("temp") == .orderedSame
        return isTemporary || isInTemporarySchema ? scope.sessionBound : scope
    }

    // A scoped lease on the object's own database: a cross-database tab can pin the shared handle elsewhere.
    func runMaintenance(
        operation: PluginMaintenanceOperation,
        tableName: String?,
        options: [String: String],
        database: String? = nil,
        schema: String? = nil,
        isTemporary: Bool = false
    ) async -> MaintenanceOutcome {
        let statements = maintenancePreview(
            operation: operation, tableName: tableName, schema: schema, options: options
        )
        let failureTitle = String(format: String(localized: "Couldn't Run %@"), operation.name)
        // Only a command that names no database falls back to where the browser is pointing.
        guard !statements.isEmpty,
              let scope = services.databaseManager.resolvedScope(
                  database: database, schema: schema, for: connectionId
              ) ?? browseScope
        else {
            return .failed(ErrorPresentation(title: failureTitle, message: DatabaseObjectCommandError.notConnected.localizedDescription))
        }
        let decision = await executionGate.authorize(
            OperationRequest(
                connectionId: connectionId,
                databaseType: connection.type,
                sql: statements.joined(separator: "\n"),
                kind: .maintenance,
                caller: .userInterface,
                capabilities: .interactiveUser,
                operationDescription: operation.name
            )
        )
        guard case .authorized = decision else {
            guard let reason = decision.deniedReason else { return .cancelled }
            return .failed(ErrorPresentation(title: failureTitle, message: reason))
        }
        guard !Task.isCancelled else { return .cancelled }
        let started = ContinuousClock.now
        do {
            var results: [QueryResult] = []
            let runScope = Self.maintenanceScope(scope, isTemporary: isTemporary)
            let route = DatabaseManager.shared.schemaChangeRoute(for: runScope)
            for sql in statements {
                try Task.checkCancellation()
                // Stop is the person's choice, confirmed with what it can cost, so it cancels on the server too.
                let result = try await DatabaseManager.shared.withCancellableRead(
                    scope: runScope,
                    route: route,
                    workload: .bulk
                ) { scopedDriver in
                    try await scopedDriver.execute(query: sql)
                }
                results.append(result)
            }
            if Task.isCancelled, MaintenanceResultNote.reportsError(results) {
                return .stopped
            }
            AccessibilityAnnouncement.post(String(format: String(localized: "%@ completed"), operation.name))
            return .succeeded(note: MaintenanceResultNote.note(from: results), duration: started.duration(to: .now))
        } catch {
            guard !Task.isCancelled else { return .stopped }
            return .failed(
                ErrorPresentationMapper.presentation(for: error, title: failureTitle)
                    ?? ErrorPresentation(title: failureTitle, message: error.localizedDescription)
            )
        }
    }
}

// MySQL and MariaDB answer with Msg_text rows and SQLite's integrity_check with one row per problem.
// A plain "OK" carries nothing the person has to read.
internal enum MaintenanceResultNote {
    private static let noteColumns: Set<String> = ["msg_text", "integrity_check", "quick_check"]

    static func note(from results: [QueryResult]) -> String? {
        let notes = results.flatMap(noteLines(in:))
        return notes.isEmpty ? nil : notes.joined(separator: "\n")
    }

    // MySQL and MariaDB answer a killed OPTIMIZE or REPAIR with an error row rather than an error.
    static func reportsError(_ results: [QueryResult]) -> Bool {
        results.contains { result in
            guard let column = result.columns.firstIndex(where: { $0.lowercased() == "msg_type" }) else { return false }
            return result.rows.contains { row in
                column < row.count && row[column].asText?.caseInsensitiveCompare("error") == .orderedSame
            }
        }
    }

    private static func noteLines(in result: QueryResult) -> [String] {
        var notes: [String] = []
        if let status = result.statusMessage.map(trimmed), !isPlainOK(status) {
            notes.append(status)
        }
        guard let column = result.columns.firstIndex(where: { noteColumns.contains($0.lowercased()) }) else {
            return notes
        }
        for row in result.rows where column < row.count {
            guard let text = row[column].asText.map(trimmed), !isPlainOK(text) else { continue }
            notes.append(text)
        }
        return notes
    }

    private static func trimmed(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private static func isPlainOK(_ text: String) -> Bool {
        text.isEmpty || text.caseInsensitiveCompare("OK") == .orderedSame
    }
}

private enum ViewDefinitionRead: Sendable {
    case definition(String)
    case notForEditor(definition: String, reason: String)
    case unreadable(any Error, template: String?)
}
