//
//  QueryExecutionCoordinator+Helpers.swift
//  TablePro
//

import AppKit
import Foundation
import os
import TableProPluginKit
import TableProSQLGrammar

private let helpersLogger = Logger(subsystem: "com.TablePro", category: "QueryExecutionCoordinator")

extension QueryExecutionCoordinator {
    func resolveRowCap(sql: String, tabType: TabType, bypassLimit: Bool = false) -> Int? {
        guard !bypassLimit,
              let cap = QueryExecutor.resolveRowCap(
                  sql: sql, tabType: tabType, databaseType: parent.connection.type, readings: parent.lexicalReadings
              )
        else {
            return nil
        }
        guard !SQLLimitDetector.hasExplicitRowLimit(
            sql,
            autoLimitStyle: PluginManager.shared.autoLimitStyle(for: parent.connection.type),
            grammar: parent.lexicalGrammar
        ) else {
            return nil
        }
        return cap
    }

    func resolveStatement(sql: String, tabType: TabType, bypassLimit: Bool = false) -> LeadingRowsStatement {
        LeadingRowsStatement.resolve(
            sql,
            rowCap: resolveRowCap(sql: sql, tabType: tabType, bypassLimit: bypassLimit),
            databaseType: parent.connection.type,
            readings: parent.lexicalReadings
        )
    }

    // Only a table tab's rows hold their FLOAT values in full; a typed query keeps the server's text for them.
    func parseSchemaMetadata(_ schema: FetchedTableSchema, tabId: UUID) -> ParsedSchemaMetadata {
        let isTableTab = parent.tabManager.tabs.first { $0.id == tabId }?.tabType == .table
        return QueryExecutor.parseSchemaMetadata(
            schema,
            rowMatchExcludedTypePrefixes: PluginManager.shared.rowMatchExcludedTypePrefixes(
                for: parent.connection.type
            ),
            rowMatchTextTypePrefixes: PluginManager.shared.rowMatchTextTypePrefixes(
                for: parent.connection.type
            ),
            readsWholeFloats: isTableTab
                && MySQLServerValues.sendsWholeFloats(parent.connection.type, server: parent.serverIdentity)
        )
    }

    // History belongs to the database the tab ran on, not wherever the sidebar points when the entry is written.
    func historyDatabaseName(tabId: UUID) -> String {
        guard let tab = parent.tabManager.tabs.first(where: { $0.id == tabId }) else {
            return parent.browseDatabaseName
        }
        return parent.scope(for: tab)?.database ?? parent.browseDatabaseName
    }

    func historySchemaName(tabId: UUID) -> String? {
        guard let tab = parent.tabManager.tabs.first(where: { $0.id == tabId }) else { return nil }
        return parent.scope(for: tab)?.schema
    }

    // A table tab's SQL is app-generated: recorded so the user can audit it, but not something they authored.
    func historySource(tabId: UUID) -> QueryHistorySource {
        guard let tab = parent.tabManager.tabs.first(where: { $0.id == tabId }) else { return .editor }
        return tab.tabType == .table ? .tableBrowse : .editor
    }

    // Never after a definition change: the cached keys, defaults, generated columns and match policy describe the old table.
    func isMetadataCached(tabId: UUID, tableName: String) -> Bool {
        guard let idx = parent.tabManager.tabs.firstIndex(where: { $0.id == tabId }),
              !parent.tabSessionRegistry.needsDefinition(tabId)
        else {
            return false
        }
        let tab = parent.tabManager.tabs[idx]
        let tableRows = parent.tabSessionRegistry.tableRows(for: tab.id)
        let enumSetColumnNames: [String] = tableRows.columns.enumerated().compactMap { i, name in
            guard i < tableRows.columnTypes.count,
                  tableRows.columnTypes[i].isEnumType || tableRows.columnTypes[i].isSetType else { return nil }
            return name
        }
        let enumsReady = enumSetColumnNames.allSatisfy { tableRows.columnEnumValues[$0] != nil }
        let cached = tab.tableContext.tableName == tableName
            && !tableRows.columnDefaults.isEmpty
            && (!tab.tableContext.primaryKeyColumns.isEmpty || tableRows.hasAuthoritativeSchema)
            && tableRows.foreignKeysFetched
            && enumsReady
        helpersLogger.info(
            "[fk] cache check table=\(tableName, privacy: .private(mask: .hash)) defaults=\(tableRows.columnDefaults.count) pks=\(tab.tableContext.primaryKeyColumns.count) fkFetched=\(tableRows.foreignKeysFetched) fks=\(tableRows.columnForeignKeys.count) enumsReady=\(enumsReady) cached=\(cached)"
        )
        return cached
    }

    // Leaves `foreignKeysFetched` unset: the prefetch covers only FK arrows, and claiming more lets `isMetadataCached` skip it.
    private func prefetchedForeignKeys(tabIndex: Int, tableName: String) -> [String: ForeignKeyInfo]? {
        guard tabIndex < parent.tabManager.tabs.count,
              let scope = parent.scope(for: parent.tabManager.tabs[tabIndex])
        else { return nil }
        if let cached = SchemaForeignKeyStore.shared.foreignKeysByColumn(for: scope, table: tableName) {
            return cached
        }
        parent.prefetchForeignKeys(scope: scope)
        return nil
    }

    struct ResolvedDisplayMetadata {
        var columnDefaults: [String: String?] = [:]
        var columnForeignKeys: [String: ForeignKeyInfo] = [:]
        var columnEnumValues: [String: [String]] = [:]
        var columnNullable: [String: Bool] = [:]
        var columnComments: [String: String] = [:]
        var columnIdentity: [String: IdentityKind] = [:]
        var columnDeclaredTypes: [String: String] = [:]
        var generatedColumns: Set<String> = []
        var rowMatchPolicy: RowMatchPolicy = .none
        var hasAuthoritativeSchema = false
        var foreignKeysFetched = false
    }

    // The caller's snapshot, never re-read: selecting a pinned result mid-rerun gave the rerun that result's identity.
    private func resolveDisplayMetadata(
        metadata: ParsedSchemaMetadata?,
        columns: [String],
        columnTypes: [ColumnType],
        tabIndex: Int,
        tableName: String?
    ) -> ResolvedDisplayMetadata {
        var resolved = ResolvedDisplayMetadata()
        for (index, colType) in columnTypes.enumerated() {
            if case .enumType(_, let values) = colType, let vals = values, index < columns.count {
                resolved.columnEnumValues[columns[index]] = vals
            }
        }

        if let metadata {
            resolved.columnDefaults = metadata.columnDefaults
            resolved.columnForeignKeys = metadata.columnForeignKeys ?? [:]
            resolved.columnNullable = metadata.columnNullable
            resolved.columnComments = metadata.columnComments
            resolved.columnIdentity = metadata.columnIdentity
            resolved.columnDeclaredTypes = metadata.columnDeclaredTypes
            resolved.generatedColumns = metadata.generatedColumns
            resolved.rowMatchPolicy = metadata.rowMatchPolicy
            resolved.hasAuthoritativeSchema = metadata.isAuthoritative
            resolved.foreignKeysFetched = metadata.columnForeignKeys != nil
            for (col, vals) in metadata.columnEnumValues {
                resolved.columnEnumValues[col] = vals
            }
        }

        if resolved.columnForeignKeys.isEmpty, !resolved.foreignKeysFetched, let tableName {
            resolved.columnForeignKeys = prefetchedForeignKeys(tabIndex: tabIndex, tableName: tableName) ?? [:]
        }
        return resolved
    }

    // Same-table keys carry over until phase 2 reports, but never across a definition change: they describe the old table.
    static func resolvedPrimaryKeys(
        reported: [String]?,
        engineDefault: String?,
        previous: [String],
        definitionChanged: Bool
    ) -> [String] {
        if let reported, !reported.isEmpty {
            return reported
        }
        if let engineDefault {
            return [engineDefault]
        }
        return definitionChanged ? [] : previous
    }

    private func storeKeys(_ keys: [String], viewRowEditing: PluginViewRowEditing?, sameRelation: Bool, at index: Int) {
        parent.tabManager.mutate(at: index) { tab in
            tab.tableContext.primaryKeyColumns = keys
            // Cached and inline metadata carry no answer, so the last one stands unless the relation changed.
            let kept = sameRelation ? tab.tableContext.viewRowEditing : nil
            tab.tableContext.adoptViewAnswer(viewRowEditing ?? kept, tabType: tab.tabType)
        }
        if parent.tabManager.tabs.indices.contains(index) {
            parent.releaseStructureSessionBuiltForAnotherKind(ofTab: parent.tabManager.tabs[index].id)
        }
    }

    // Read before and inside `applyPhase1Result`, so rows built off the main actor install as built. A Reveal stays only on its table.
    func phase1RowShape(
        tabId: UUID,
        tableName: String?,
        sql: String,
        columns: [String],
        columnTypes: [ColumnType]
    ) -> TableRows.RowShape {
        let tab = parent.tabManager.tabs.first { $0.id == tabId }
        let keepsReveal = tab?.revealsMaskedValues == true && tab?.tableContext.tableName == tableName
        let policy = keepsReveal ? MaskingPolicy.none : parent.maskingPolicy
        let maskingTables = tab?.tabType == .table
            ? [tableName]
            : parent.tableNameReading.maskingTables(in: sql, reading: tableName, by: policy)
        return TableRows.RowShape(
            columns: columns,
            masks: policy.columnMasks(tables: maskingTables, columns: columns, columnTypes: columnTypes),
            exportPolicy: policy,
            exportTable: tableName
        )
    }

    func applyPhase1Result( // swiftlint:disable:this function_parameter_count
        tabId: UUID,
        columns: [String],
        columnTypes: [ColumnType],
        rows: [[PluginCellValue]],
        executionTime: TimeInterval,
        rowsAffected: Int,
        statusMessage: String?,
        tableName: String?,
        isEditable: Bool,
        metadata: ParsedSchemaMetadata?,
        hasSchema: Bool,
        read: TableFreshness.Read,
        sql: String,
        connection conn: DatabaseConnection,
        isTruncated: Bool = false,
        queryParameterValues: [QueryParameter]? = nil,
        historySQL: String? = nil,
        anchor: StatementAnchor? = nil,
        timing: PluginQueryTiming? = nil,
        viewport: GridReloadIntent = .firstRow,
        source: ResultSourceChange = .newSource,
        serverOutput: PluginServerOutput = .none,
        rowLocators: [String?]? = nil,
        exportDocuments: [PluginExportDocument]? = nil,
        absentCells: [Int: Set<Int>] = [:],
        unloadedCells: [Int: [Int: Int]] = [:],
        columnOrigins: [PluginColumnOrigin?]? = nil,
        valueTypes: [Int: [String?]] = [:],
        unreadableColumn: String? = nil,
        store: StoredResult? = nil,
        prepared: TableRows.PreparedRows? = nil,
        trigger: TableLoadTrigger = .userInitiated
    ) {
        guard let idx = parent.tabManager.tabs.firstIndex(where: { $0.id == tabId }) else { return }

        if let routed = ExplainResultRouter.route(
            sql: sql,
            columns: columns,
            rows: rows,
            databaseType: conn.type,
            declaredVariants: conn.type.explainVariants,
            grammar: parent.lexicalGrammar
        ) {
            installExplainPlan(
                routed,
                onTab: tabId,
                executionTime: executionTime,
                rowCount: rows.count,
                resultSQL: sql,
                historySQL: historySQL ?? sql,
                connection: conn,
                queryParameterValues: queryParameterValues,
                anchor: anchor,
                timing: timing,
                serverOutput: serverOutput
            )
            return
        }

        let existingTabId = parent.tabManager.tabs[idx].id
        let resolved = resolveDisplayMetadata(
            metadata: metadata,
            columns: columns,
            columnTypes: columnTypes,
            tabIndex: idx,
            tableName: tableName
        )
        let generatedColumns = resolved.generatedColumns
        // A Reveal covers the table it was asked on, not the next one this tab opens.
        if parent.tabManager.tabs[idx].revealsMaskedValues, parent.tabManager.tabs[idx].tableContext.tableName != tableName {
            parent.tabManager.mutate(at: idx) { $0.revealsMaskedValues = false }
        }
        let shape = phase1RowShape(tabId: tabId, tableName: tableName, sql: sql, columns: columns, columnTypes: columnTypes)
        let builtRows = prepared.flatMap { $0.fits(shape) ? $0 : nil } ?? TableRows.prepare(
            rows,
            rowLocators: rowLocators,
            exportDocuments: exportDocuments,
            absentCells: absentCells,
            unloadedCells: unloadedCells,
            valueTypes: valueTypes,
            shape: shape,
            store: store
        )

        var newTableRows = TableRows.from(
            prepared: builtRows,
            columnTypes: columnTypes,
            columnDefaults: resolved.columnDefaults,
            columnForeignKeys: resolved.columnForeignKeys,
            columnEnumValues: resolved.columnEnumValues,
            columnNullable: resolved.columnNullable,
            columnComments: resolved.columnComments,
            columnIdentity: resolved.columnIdentity,
            columnDeclaredTypes: resolved.columnDeclaredTypes,
            generatedColumns: generatedColumns,
            rowMatchPolicy: resolved.rowMatchPolicy,
            hasAuthoritativeSchema: resolved.hasAuthoritativeSchema,
            foreignKeysFetched: resolved.foreignKeysFetched,
            columnOrigins: columnOrigins
        )
        newTableRows.unreadableColumn = unreadableColumn
        let previousTableName = parent.tabManager.tabs[idx].tableContext.tableName
        let definitionChanged = parent.tabSessionRegistry.needsDefinition(existingTabId)
        parent.flushBufferToActiveResult(tabId: existingTabId, pinnedOnly: true)
        parent.setActiveTableRows(newTableRows, for: existingTabId, viewport: viewport, source: source)
        // A pre-change count can land late with the old total; a kept total over the auto-count threshold stops this read's count.
        let answeredRowsChange = parent.tabSessionRegistry.recordRead(read, for: existingTabId)

        let browseSearchIsSupported = parent.filterCoordinator.usesBrowseSearch
        let countThreshold = parent.paginationCoordinator.automaticCountThreshold
        parent.tabManager.mutate(at: idx) { tab in
            tab.schemaVersion += 1
            tab.execution.executionTime = executionTime
            tab.execution.rowsAffected = rowsAffected
            tab.execution.statusMessage = statusMessage
            tab.execution.lastExecutedAt = Date()
            tab.tableContext.tableName = tableName
            tab.tableContext.isEditable = isEditable
            tab.pagination.isLoading = false

            if answeredRowsChange {
                tab.pagination.retireDerivedRowCount()
            }
            // On every landed page, not in the count: a tick never counts, and an engine counted only on request or a settled scope skips.
            tab.reconcileRowTotal(
                withPageOf: newTableRows.count,
                browseSearchIsSupported: browseSearchIsSupported,
                countThreshold: countThreshold
            )
            if hasSchema {
                tab.metadataVersion += 1
            }

            let rs = ResultSet(
                label: ResultSet.label(tableName: tableName, anchor: anchor, index: tab.display.pinnedResultCount),
                tableRows: newTableRows
            )
            rs.statementAnchor = anchor
            rs.executionTime = tab.execution.executionTime
            rs.rowsAffected = tab.execution.rowsAffected
            rs.statusMessage = tab.execution.statusMessage
            rs.isTruncated = isTruncated
            rs.baseQuery = sql
            rs.serverOutput = serverOutput

            if case .reread(let target) = source, let outgoingId = target.resultId,
               tab.display.resultSets.contains(where: { $0.id == outgoingId }) {
                tab.display.replaceResult(outgoingId, with: rs)
            } else {
                tab.display.replaceUnpinnedResults(with: [rs])
            }

            tab.pagination.followRead(isTruncated: isTruncated)
            tab.pagination.setBaseQueryForMore(sql, parameterValues: nil)

            if tab.display.isResultsCollapsed {
                tab.display.isResultsCollapsed = false
            }
        }
        if parent.tabManager.selectedTabId == tabId {
            parent.toolbarState.expandResults()
        }

        let resolvedPKs = Self.resolvedPrimaryKeys(
            reported: metadata?.primaryKeyColumns,
            engineDefault: PluginManager.shared.defaultPrimaryKeyColumn(for: conn.type),
            previous: tableName == previousTableName ? parent.tabManager.tabs[idx].tableContext.primaryKeyColumns : [],
            definitionChanged: definitionChanged
        )

        storeKeys(resolvedPKs, viewRowEditing: metadata?.viewRowEditing, sameRelation: tableName == previousTableName, at: idx)
        captureOrigin(
            tabIndex: idx,
            tabId: tabId,
            tableName: tableName,
            primaryKeyColumns: resolvedPKs,
            isEditable: isEditable
        )

        // The tab's own edits named rows of the result this replaces. The reload above drew the new rows, so only
        // marks it read from those edits are left to repaint.
        let changeManager = parent.changeManager(forTab: tabId)
        let hadStagedRows = !changeManager.changes.isEmpty || !changeManager.insertedRowIDs.isEmpty
        changeManager.configureForTable(
            tableName: tableName ?? "",
            schemaName: parent.tabManager.tabs[idx].tableContext.schemaName,
            columns: columns,
            primaryKeyColumns: resolvedPKs,
            databaseType: conn.type,
            generatedColumns: generatedColumns,
            rowMatchPolicy: resolved.rowMatchPolicy,
            columnTypeNames: newTableRows.columnTypeNames,
            triggerReload: hadStagedRows
        )

        if trigger.recordsHistory {
            recordSuccessfulRun(
                query: historySQL ?? sql, tabId: tabId,
                executionTime: executionTime, rowCount: newTableRows.count, timing: timing
            )
        }
    }

    private func recordSuccessfulRun(
        query: String,
        tabId: UUID,
        executionTime: TimeInterval,
        rowCount: Int,
        timing: PluginQueryTiming?
    ) {
        recordRunHistory(
            RunHistoryEntry(query: query, executionTime: executionTime, rowCount: rowCount, timing: timing),
            tabId: tabId
        )
    }

    // The one history writer for a tab's runs: every kind files under the tab's database and schema as the row is written.
    @discardableResult
    func recordRunHistory(_ entry: RunHistoryEntry, tabId: UUID) -> Task<Bool, Never> {
        let conn = parent.connection
        return recordHistory(
            QueryHistoryRecordRequest(
                id: entry.id,
                query: entry.terminates && !entry.query.hasSuffix(";") ? entry.query + ";" : entry.query,
                connectionId: conn.id,
                databaseName: historyDatabaseName(tabId: tabId),
                databaseType: conn.type,
                schemaName: historySchemaName(tabId: tabId),
                source: entry.source ?? historySource(tabId: tabId),
                executionTime: entry.executionTime,
                rowCount: entry.rowCount,
                wasSuccessful: entry.failure == nil,
                errorMessage: entry.failure,
                planCapture: entry.planCapture,
                timing: entry.timing
            )
        )
    }

    func launchPhase2Work(
        tableName: String,
        tabId: UUID,
        connectionType: DatabaseType,
        schemaTask: Task<FetchedTableSchema, Error>?,
        countsRows: Bool = true,
        traceToken: TableLoadTraceToken? = nil
    ) {
        let isNonSQL = PluginManager.shared.editorLanguage(for: connectionType) != .sql
        let contentEpoch = parent.tabExecution.contentEpoch(for: tabId)
        let tab = parent.tabManager.tabs.first { $0.id == tabId }
        let resultSetId = tab?.display.activeResultSetId
        let scope = tab.flatMap(parent.scope(for:))
        let workToken = UUID()
        TableLoadTracer.shared.beginPhase2(traceToken)
        let task = Task(priority: .utility) { [weak self, parent] in
            defer {
                parent.finishPhase2Work(workToken, forTab: tabId)
                TableLoadTracer.shared.endPhase2(traceToken)
            }
            // The caller marked the total pending; every exit that skips `resolveRowCount` must release it, or Count Exactly never returns.
            guard let self else {
                if countsRows { parent.releaseCountPending(for: tabId) }
                return
            }
            guard !parent.isTearingDown else { return }

            let schema = try? await schemaTask?.value
            // Whoever cancelled this work took the pending mark back, and the tab is on other rows now.
            guard !Task.isCancelled else { return }
            if schemaTask != nil, schema == nil {
                helpersLogger.error("[fk] phase2 schema fetch failed table=\(tableName, privacy: .private(mask: .hash))")
            }

            let countTask: Task<Void, Never>? = await MainActor.run { [weak self] in
                guard let self else {
                    if countsRows { parent.releaseCountPending(for: tabId) }
                    return nil
                }
                if let schema {
                    applySchemaMetadata(schema, tabId: tabId, tableName: tableName, resultSetId: resultSetId)
                }
                // A retarget or newer run owns the tab now with its own pending mark; clearing here would release the successor's.
                guard countsRows, parent.tabExecution.isSameContent(contentEpoch, for: tabId) else { return nil }
                resolveRowCount(
                    tableName: tableName,
                    tabId: tabId,
                    connectionType: connectionType,
                    readsEstimate: true
                )
                return parent.rowCountTasks[tabId]?.task
            }

            if !isNonSQL, let schema, !Task.isCancelled {
                let columnEnumValues = await parent.fetchEnumValues(
                    columnInfo: schema.columns,
                    tableName: tableName,
                    connectionType: connectionType,
                    scope: scope
                )
                if !columnEnumValues.isEmpty, !Task.isCancelled {
                    applyEnumValues(columnEnumValues, tabId: tabId, tableName: tableName, resultSetId: resultSetId)
                }
            }
            // Phase 2 ends with the last of its reads, and the count is one of them.
            await countTask?.value
        }
        parent.trackPhase2Work(
            MainContentCoordinator.Phase2Work(
                token: workToken,
                tableName: tableName,
                resultSetId: resultSetId,
                countsRows: countsRows,
                task: task,
                schemaTask: schemaTask
            ),
            forTab: tabId
        )
    }

    // `QueryTab.tableContext` tracks the newest run, so each result carries its own origin or edits hit whatever ran last (#2243).
    func captureOrigin(
        tabIndex: Int,
        tabId: UUID,
        tableName: String?,
        primaryKeyColumns: [String],
        isEditable: Bool
    ) {
        guard tabIndex < parent.tabManager.tabs.count else { return }
        let context = parent.tabManager.tabs[tabIndex].tableContext
        parent.tabManager.tabs[tabIndex].display.activeResultSet?.origin = ResultOrigin(
            tableName: tableName,
            schemaName: context.schemaName,
            databaseName: historyDatabaseName(tabId: tabId),
            primaryKeyColumns: primaryKeyColumns,
            isEditable: isEditable,
            isView: context.isView,
            objectType: context.objectType,
            keysResolved: true,
            viewRowEditing: context.viewRowEditing
        )
    }

    // Keyed on the result the fetch was for: keying on the tab's table name painted one table's FKs and keys onto another's rows.
    private func resultStillActive(_ tabId: UUID, _ resultSetId: UUID?) -> Bool {
        parent.tabManager.tabs.contains { $0.id == tabId && $0.display.activeResultSetId == resultSetId }
    }

    private func isActiveTab(_ tabId: UUID) -> Bool {
        guard let activeIdx = parent.tabManager.selectedTabIndex,
              activeIdx < parent.tabManager.tabs.count else { return false }
        return parent.tabManager.tabs[activeIdx].id == tabId
    }

    private func applySchemaMetadata(
        _ schema: FetchedTableSchema,
        tabId: UUID,
        tableName: String,
        resultSetId: UUID?
    ) {
        let parsed = parseSchemaMetadata(schema, tabId: tabId)
        guard resultStillActive(tabId, resultSetId) else {
            // Dropping it left the result with no account of server-owned columns, and nothing re-fetches on the way back.
            applyPhase2MetadataToInactiveResult(parsed: parsed, tabId: tabId, resultSetId: resultSetId)
            helpersLogger.info("[fk] phase2 applied to an inactive result table=\(tableName, privacy: .private(mask: .hash))")
            return
        }
        applyPhase2Metadata(parsed: parsed, tabId: tabId)
    }

    private func applyPhase2MetadataToInactiveResult(
        parsed: ParsedSchemaMetadata,
        tabId: UUID,
        resultSetId: UUID?
    ) {
        guard let resultSetId,
              let tab = parent.tabManager.tabs.first(where: { $0.id == tabId }),
              let resultSet = tab.display.resultSets.first(where: { $0.id == resultSetId })
        else { return }

        resultSet.tableRows.updateDisplayMetadata(
            columnDefaults: parsed.columnDefaults,
            columnForeignKeys: parsed.columnForeignKeys,
            columnNullable: parsed.columnNullable,
            columnComments: parsed.columnComments,
            columnIdentity: parsed.columnIdentity,
            columnDeclaredTypes: parsed.columnDeclaredTypes,
            generatedColumns: parsed.generatedColumns,
            rowMatchPolicy: parsed.rowMatchPolicy,
            hasAuthoritativeSchema: parsed.isAuthoritative
        )
        if !parsed.primaryKeyColumns.isEmpty {
            resultSet.origin?.primaryKeyColumns = parsed.primaryKeyColumns
            resultSet.origin?.keysResolved = true
        }
        // Phase 2 always read the schema afresh, so a nil answer replaces a stale one.
        resultSet.origin?.viewRowEditing = parsed.viewRowEditing
    }

    private func applyEnumValues(
        _ values: [String: [String]],
        tabId: UUID,
        tableName: String,
        resultSetId: UUID?
    ) {
        guard resultStillActive(tabId, resultSetId) else { return }
        let existing = parent.tabSessionRegistry.tableRows(for: tabId)
        let hasNewValues = values.contains { key, value in
            existing.columnEnumValues[key] != value
        }
        guard hasNewValues else { return }

        parent.mutateActiveTableRows(for: tabId) { rows in
            for (col, vals) in values {
                rows.columnEnumValues[col] = vals
            }
            return .columnMetadataChanged
        }
        parent.tabManager.mutate(tabId: tabId) { $0.metadataVersion += 1 }
    }

    private func applyPhase2Metadata(parsed: ParsedSchemaMetadata, tabId: UUID) {
        guard parent.tabManager.tabs.contains(where: { $0.id == tabId }) else { return }

        parent.mutateActiveTableRows(for: tabId) { rows in
            rows.updateDisplayMetadata(
                columnDefaults: parsed.columnDefaults,
                columnForeignKeys: parsed.columnForeignKeys,
                columnNullable: parsed.columnNullable,
                columnComments: parsed.columnComments,
                columnIdentity: parsed.columnIdentity,
                columnDeclaredTypes: parsed.columnDeclaredTypes,
                generatedColumns: parsed.generatedColumns,
                rowMatchPolicy: parsed.rowMatchPolicy,
                hasAuthoritativeSchema: parsed.isAuthoritative
            )
        }

        parent.tabManager.mutate(tabId: tabId) { tab in
            if !parsed.primaryKeyColumns.isEmpty {
                tab.tableContext.primaryKeyColumns = parsed.primaryKeyColumns
                tab.display.activeResultSet?.origin?.primaryKeyColumns = parsed.primaryKeyColumns
                tab.display.activeResultSet?.origin?.keysResolved = true
            }
            tab.tableContext.adoptViewAnswer(parsed.viewRowEditing, tabType: tab.tabType)
            tab.display.activeResultSet?.origin?.viewRowEditing = parsed.viewRowEditing
            tab.display.activeResultSet?.origin?.isView = tab.tableContext.isView
            tab.display.activeResultSet?.origin?.objectType = tab.tableContext.objectType
            tab.metadataVersion += 1
        }
        parent.releaseStructureSessionBuiltForAnotherKind(ofTab: tabId)

        let changeManager = parent.changeManager(forTab: tabId)
        if !parsed.primaryKeyColumns.isEmpty {
            changeManager.setPrimaryKeyColumns(parsed.primaryKeyColumns)
        }
        changeManager.setGeneratedColumns(parsed.generatedColumns)
        changeManager.setRowMatchPolicy(parsed.rowMatchPolicy)

        // The keys and generated columns above were set after the metadata delta drew the rows.
        let refreshed = isActiveTab(tabId)
        if refreshed {
            parent.existingGridModel(forTab: tabId)?.repaintAllRows()
        }
        helpersLogger.info(
            "[fk] phase2 applied tab=\(tabId, privacy: .public) fks=\(parsed.columnForeignKeys?.count ?? -1) defaults=\(parsed.columnDefaults.count) activeTabRefreshed=\(refreshed)"
        )
    }

    func launchPhase2Count(
        tableName: String,
        tabId: UUID,
        connectionType: DatabaseType,
        traceToken: TableLoadTraceToken? = nil
    ) {
        TableLoadTracer.shared.beginPhase2(traceToken)
        resolveRowCount(
            tableName: tableName,
            tabId: tabId,
            connectionType: connectionType,
            readsEstimate: false,
            traceToken: traceToken
        )
    }

    // Checks content identity, not the execution claim: the claim settles before phase 2 dispatches, so the count never landed.
    // `readsEstimate` is set where a definition read ran beside the rows; a reload that kept its estimate asks through the tab.
    func resolveRowCount(
        tableName: String,
        tabId: UUID,
        connectionType: DatabaseType,
        readsEstimate: Bool,
        traceToken: TableLoadTraceToken? = nil
    ) {
        let isNonSQL = PluginManager.shared.editorLanguage(for: connectionType) != .sql
        let countsAutomatically = PluginManager.shared.countsRowsAutomatically(for: connectionType)
        let contentEpoch = parent.tabExecution.contentEpoch(for: tabId)
        let token = UUID()
        let pagination = parent.tabManager.tabs.first { $0.id == tabId }?.pagination
        let needsFreshEstimate = pagination?.needsFreshEstimate == true
        let landed = parent.tabSessionRegistry.tableRows(for: tabId)
        let rowsReached = pagination?.rowsReached(byPageOf: landed.rows.count - landed.overlay.insertedCount) ?? 0
        let countThreshold = parent.paginationCoordinator.automaticCountThreshold
        // An engine whose plan reads the estimate itself would read it twice.
        let readsEstimateFirst = (readsEstimate || needsFreshEstimate) && !(isNonSQL && countsAutomatically)

        parent.tabManager.mutate(tabId: tabId) { $0.pagination.isCountPending = true }

        let task = Task(priority: .utility) { [weak self, parent] in
            defer { TableLoadTracer.shared.endPhase2(traceToken) }
            guard let self else { return }
            guard !parent.isTearingDown else { return }

            if readsEstimateFirst, let scope = await MainActor.run(body: { self.rowEstimateScope(tabId: tabId) }) {
                let estimate = try? await DatabaseManager.shared.withMetadataRead(scope: scope, workload: .interactive) { driver in
                    try await driver.fetchApproximateRowCount(table: tableName, schema: scope.schema)
                }
                await MainActor.run {
                    self.applyRowEstimate(
                        estimate, rowsReached: rowsReached, countThreshold: countThreshold, tabId: tabId, contentEpoch: contentEpoch
                    )
                }
            }

            typealias PreparedCount = (
                plan: RowCountPlan, count: ExactCountInput?, scope: DatabaseScope?, countScope: RowCountScope?
            )
            let prepared: PreparedCount = await MainActor.run {
                guard let tab = parent.tabManager.tabs.first(where: { $0.id == tabId }) else {
                    return (.skip, nil, nil, nil)
                }
                let scope = parent.scope(for: tab)
                let countScope = tab.rowCountScope(table: tableName)
                var plan = Self.rowCountPlan(
                    isNonSQL: isNonSQL,
                    filterState: tab.filterState,
                    // An exact total describes the filters it was counted under, not the table's size.
                    approximateRowCount: tab.pagination.isApproximateRowCount ? tab.pagination.totalRowCount : nil,
                    threshold: AppSettingsManager.shared.dataGrid.countRowsIfEstimateLessThan,
                    countsAutomatically: countsAutomatically,
                    browseSearch: parent.filterCoordinator.activeBrowseSearch(for: tab.filterState),
                    isSettled: tab.pagination.settledRowCountScope == countScope
                )
                guard let request = plan.countRequest else { return (plan, nil, scope, countScope) }
                let queryColumns = parent.queryColumns(for: tab)
                let applied = tab.filterState.applied
                let filters = request.filtered ? applied?.filters ?? [] : []
                let logicMode = applied?.logicMode ?? .and
                var sql = request.limit.flatMap { limit in
                    parent.queryBuilder.buildCappedCountQuery(
                        tableName: tableName,
                        schemaName: tab.tableContext.schemaName,
                        filters: filters,
                        logicMode: logicMode,
                        columns: queryColumns.columns,
                        columnTypes: queryColumns.columnTypes,
                        limit: limit
                    )
                }
                if sql == nil {
                    // An engine with no capped form it can run still gets the count it always had.
                    plan = .exactCount(filtered: request.filtered)
                    sql = parent.queryBuilder.buildFilteredCountQuery(
                        tableName: tableName,
                        schemaName: tab.tableContext.schemaName,
                        filters: filters,
                        logicMode: logicMode,
                        columns: queryColumns.columns,
                        columnTypes: queryColumns.columnTypes
                    )
                }
                let input = ExactCountInput(
                    sql: sql,
                    filters: filters,
                    logicMode: logicMode,
                    safeModeIsReadOnly: parent.runsAtReadOnly,
                    gate: parent.rawFilterNeedsReadOnlyGate(filters)
                        ? sql.map { parent.rawFilterRequest(sql: $0, canPrompt: false, scope: scope) }
                        : nil
                )
                return (plan, input, scope, countScope)
            }

            // Nobody asked for this count, so nothing may ask the user about it: a refusal leaves the total unknown.
            var plan = prepared.plan
            if let count = prepared.count, let gate = count.gate, !(await parent.executionGate.authorize(gate).isAuthorized) {
                plan = .clear
            }

            let outcome = await Self.rowCountOutcome(
                plan: plan,
                count: prepared.count,
                scope: prepared.scope,
                tableName: tableName
            )

            await MainActor.run {
                // Clears the running flag on every exit, but only for the slot's owner, or a superseded task releases its successor.
                let ownsCount = parent.clearRowCountTask(for: tabId, token: token)
                let isCurrent = parent.tabExecution.isSameContent(contentEpoch, for: tabId)
                parent.tabManager.mutate(tabId: tabId) { tab in
                    if ownsCount {
                        tab.pagination.isCountPending = false
                    }
                    guard isCurrent, let outcome else { return }
                    if let applied = outcome.appliedTotal {
                        if applied.isApproximate, let estimate = applied.total {
                            tab.pagination.applyRowEstimate(estimate, rowsReached: rowsReached, countThreshold: nil)
                        } else {
                            tab.pagination.applyDerivedRowCount(applied.total, isApproximate: applied.isApproximate)
                        }
                    }
                    // The total on screen belongs to other filters, and this count could not replace it.
                    if outcome == .failed, tab.pagination.hasExactRowCount {
                        tab.pagination.retireDerivedRowCount()
                    }
                    if outcome.settlesScope {
                        tab.pagination.settledRowCountScope = prepared.countScope
                    }
                }
            }
        }
        parent.setRowCountTask(task, token: token, for: tabId)
    }

    // A filtered tab shows no estimate, and an exact total refuses one, so neither sends the read.
    private func rowEstimateScope(tabId: UUID) -> DatabaseScope? {
        guard let tab = parent.tabManager.tabs.first(where: { $0.id == tabId }),
              !tab.filterState.narrowsRows(browseSearchIsSupported: parent.filterCoordinator.usesBrowseSearch),
              !tab.pagination.hasExactRowCount
        else { return nil }
        return parent.scope(for: tab)
    }

    private func applyRowEstimate(_ estimate: Int?, rowsReached: Int, countThreshold: Int?, tabId: UUID, contentEpoch: Int) {
        guard parent.tabExecution.isSameContent(contentEpoch, for: tabId) else { return }
        let usesBrowseSearch = parent.filterCoordinator.usesBrowseSearch
        parent.tabManager.mutate(tabId: tabId) { tab in
            // Asked once per reload: a read with no answer keeps the estimate on screen rather than asking on every page.
            tab.pagination.needsFreshEstimate = false
            guard let estimate, estimate > 0, !tab.filterState.narrowsRows(browseSearchIsSupported: usesBrowseSearch) else { return }
            tab.pagination.applyRowEstimate(estimate, rowsReached: rowsReached, countThreshold: countThreshold)
        }
    }

    // Split out so `resolveRowCount` has one exit that clears `isCountPending`.
    private static func rowCountOutcome(
        plan: RowCountPlan,
        count exactCount: ExactCountInput?,
        scope: DatabaseScope?,
        tableName: String
    ) async -> RowCountOutcome? {
        guard let scope else { return nil }

        switch plan {
        case .skip:
            return nil
        case .clear:
            return .clear
        case .approximate:
            guard let count = try? await DatabaseManager.shared.withMetadataRead(scope: scope, workload: .interactive, { driver in
                try await driver.fetchApproximateRowCount(table: tableName, schema: scope.schema)
            }) else { return nil }
            return .count(count, isApproximate: true)
        case let .filteredNonSQL(filters, logicMode):
            guard let count = try? await DatabaseManager.shared.withRowCountDriver(scope: scope, filtered: true, { driver in
                try await driver.fetchFilteredRowCount(table: tableName, filters: filters, logicMode: logicMode)
            }) else { return Task.isCancelled ? nil : .clear }
            return .count(count, isApproximate: false)
        case let .browseSearch(search, tableSizeLimit):
            do {
                let count = try await DatabaseManager.shared.withMetadataDriver(scope: scope, workload: .bulk) { driver in
                    try await ExactRowCounter.countBrowseSearch(
                        on: driver, table: tableName, schema: scope.schema, search: search, tableSizeLimit: tableSizeLimit
                    )
                }
                return count.map { RowCountOutcome.count($0, isApproximate: false) }
            } catch {
                helpersLogger.warning("Browse search count failed for \(tableName): \(error.localizedDescription)")
                return nil
            }
        case .exactCount:
            guard let exactCount, let sql = exactCount.sql else { return nil }
            do {
                let count = try await DatabaseManager.shared.withMetadataDriver(scope: scope, workload: .bulk) { driver in
                    try await ExactRowCounter.count(
                        on: driver,
                        table: tableName,
                        schema: scope.schema,
                        filters: exactCount.filters,
                        logicMode: exactCount.logicMode,
                        countSQL: sql,
                        safeModeIsReadOnly: exactCount.safeModeIsReadOnly
                    )
                }
                return count.map { RowCountOutcome.count($0, isApproximate: false) }
            } catch {
                helpersLogger.warning("COUNT query failed for \(tableName): \(error.localizedDescription)")
                return failedCountOutcome(error)
            }
        case let .cappedCount(_, limit):
            guard let exactCount, let sql = exactCount.sql else { return nil }
            do {
                let count = try await DatabaseManager.shared.withMetadataDriver(scope: scope, workload: .bulk) { driver in
                    try await ExactRowCounter.cappedCount(
                        on: driver, countSQL: sql, safeModeIsReadOnly: exactCount.safeModeIsReadOnly
                    )
                }
                return count.map { $0 >= limit ? .clear : .count($0, isApproximate: false) }
            } catch {
                helpersLogger.warning("Capped COUNT query failed for \(tableName): \(error.localizedDescription)")
                return failedCountOutcome(error)
            }
        }
    }

    // A cancelled count says nothing about the table, so it may run again.
    private static func failedCountOutcome(_ error: Error) -> RowCountOutcome? {
        DatabaseCancellationDiagnosis.isCancellation(error) || Task.isCancelled ? nil : .failed
    }

    // A browse search never takes the table estimate (it covers the whole database); not clearing keeps Count Exactly across pages.
    static func rowCountPlan(
        isNonSQL: Bool,
        filterState: TabFilterState,
        approximateRowCount: Int?,
        threshold: Int,
        countsAutomatically: Bool = true,
        browseSearch: BrowseSearchState? = nil,
        isSettled: Bool = false
    ) -> RowCountPlan {
        if isSettled { return .skip }
        if let browseSearch {
            return countsAutomatically ? .browseSearch(browseSearch, tableSizeLimit: threshold) : .skip
        }
        let applied = filterState.applied
        guard countsAutomatically else {
            return applied == nil ? .skip : .clear
        }
        if isNonSQL {
            guard let applied else { return .approximate }
            return .filteredNonSQL(filters: applied.filters, logicMode: applied.logicMode)
        }
        let isFiltered = applied != nil
        if (approximateRowCount ?? 0) >= threshold {
            return isFiltered ? .clear : .skip
        }
        // Int.max is Always count, which asked for the exact total however long it takes.
        guard approximateRowCount == nil, threshold < Int.max else { return .exactCount(filtered: isFiltered) }
        return .cappedCount(filtered: isFiltered, limit: threshold + 1)
    }

    // The caller settles the window's task handle and spinner before this runs, so nothing here touches them.
    func handleQueryExecutionError(
        _ error: Error,
        sql: String,
        tabId: UUID,
        connection conn: DatabaseConnection,
        serverOutput: PluginServerOutput = .none,
        trigger: TableLoadTrigger = .userInitiated,
        historySource: QueryHistorySource? = nil,
        origin: TabErrorOrigin = .statement(nil)
    ) {
        let diagnosis = DatabaseWriteRejectionDiagnosis.formatted(error)
        let message = ServerOutputCapture.failureMessage(diagnosis, output: serverOutput)
        helpersLogger.error(
            "Query failed on tab \(tabId, privacy: .public): \(error.publicLogShape, privacy: .public)"
        )
        let offer = ConnectionSettingOffer(error)
        presentTabFailure(message, announcing: diagnosis, onTab: tabId) { tab in
            tab.execution.errorQuery = sql
            tab.execution.errorOrigin = origin
            tab.execution.lastExecutedAt = Date()
            tab.execution.executionTime = nil
            tab.execution.settingOffer = offer
        }

        guard trigger.recordsHistory else { return }
        recordRunHistory(
            RunHistoryEntry(
                query: sql,
                source: historySource,
                executionTime: 0,
                rowCount: -1,
                failure: error.localizedDescription
            ),
            tabId: tabId
        )
    }
}

extension QueryExecutionCoordinator {
    // Records no history: a step failing before the tab's query (such as the database switch) leaves nothing for Fix with AI.
    func presentTabFailure(
        _ message: String,
        announcing diagnosis: String,
        onTab tabId: UUID,
        recordingExecution: (inout QueryTab) -> Void = { _ in }
    ) {
        let connectionIsLost = parent.connectionIsLost
        parent.tabManager.mutate(tabId: tabId) { tab in
            if connectionIsLost {
                tab.execution.failBecauseConnectionIsLost(message)
            } else {
                tab.execution.errorMessage = message
            }
            tab.pagination.isLoading = false
            recordingExecution(&tab)

            // The error banner sits at the top of the results pane, so a collapsed pane would hide the only sign the query failed.
            if tab.display.isResultsCollapsed {
                tab.display.isResultsCollapsed = false
            }
        }
        // The toolbar mirrors the selected tab, so a background tab's failure leaves the window chrome alone.
        if parent.tabManager.selectedTabId == tabId {
            parent.toolbarState.expandResults()
            parent.toolbarState.clearQueryTiming(forTab: tabId)
            parent.announceQueryError(diagnosis)
        }
    }
}

internal struct ExactCountInput: Sendable {
    internal let sql: String?
    internal let filters: [TableFilter]
    internal let logicMode: FilterLogicMode
    internal var safeModeIsReadOnly = false
    // What the gate is asked before a raw filter that calls a function runs at Read-Only.
    internal var gate: OperationRequest?
}

enum RowCountPlan: Equatable {
    case skip
    case clear
    case approximate
    case browseSearch(BrowseSearchState, tableSizeLimit: Int)
    case exactCount(filtered: Bool)
    // No estimate to judge the table by: a count that stops at `limit` rows.
    case cappedCount(filtered: Bool, limit: Int)
    case filteredNonSQL(filters: [TableFilter], logicMode: FilterLogicMode)

    var countRequest: (filtered: Bool, limit: Int?)? {
        switch self {
        case let .exactCount(filtered):
            return (filtered, nil)
        case let .cappedCount(filtered, limit):
            return (filtered, limit)
        default:
            return nil
        }
    }
}

enum RowCountOutcome: Equatable {
    case count(Int, isApproximate: Bool)
    case clear
    case failed

    // An estimate can move with the next read; anything else stands until the filters change or the tab refreshes.
    var settlesScope: Bool {
        if case .count(_, isApproximate: true) = self { return false }
        return true
    }

    // Nil is no answer, not zero: an estimate <= 0 is unknown (un-analyzed tables report 0 or -1), so phase 1's estimate stays.
    var appliedTotal: (total: Int?, isApproximate: Bool)? {
        switch self {
        case .clear:
            return (nil, false)
        case .failed:
            return nil
        case let .count(value, isApproximate):
            guard value > 0 || (value == 0 && !isApproximate) else { return nil }
            return (value, isApproximate)
        }
    }
}
