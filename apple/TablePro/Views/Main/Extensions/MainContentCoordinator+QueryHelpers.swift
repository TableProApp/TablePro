//
//  MainContentCoordinator+QueryHelpers.swift
//  TablePro
//

import AppKit
import Foundation
import os
import TableProPluginKit

extension MainContentCoordinator {
    /// The banner appears without the user doing anything, and macOS has no live region to mark it
    /// with, so an announcement is the only way VoiceOver hears about it. Announcements are
    /// app-scoped rather than window-scoped, so a background window has to stay quiet instead of
    /// talking over whatever the front one is doing.
    func announceQueryError(_ message: String) {
        guard contentWindow?.isKeyWindow == true else { return }
        AccessibilityAnnouncement.post(
            String(format: String(localized: "Query failed. %@"), message)
        )
    }

    // Stop ends the run before the driver answers, so a rollback the server did for it arrives on a settled claim. It is
    // shown on the tab unless the tab already runs something new.
    func reportStopRollback(_ error: Error, tabId: UUID) {
        guard error is PluginStopRolledBackTransaction, !tabExecution.isExecuting(tabId) else { return }
        tabManager.mutate(tabId: tabId) { $0.execution.errorMessage = error.localizedDescription }
    }

    /// A table tab's SELECT is the app's own, so it may follow a database switch it waited through
    /// onto a pooled connection. The choice belongs to the tab and never to the statement: an editor
    /// SELECT can read a temp table or sit inside the user's open transaction, and moving it to
    /// another connection would lose both.
    func withExecutionDriver<T: Sendable>(
        scope: DatabaseScope,
        isTableTab: Bool,
        lease: DriverLeaseOwner,
        _ body: @Sendable @escaping (DatabaseDriver) async throws -> T
    ) async throws -> T {
        guard isTableTab else {
            return try await services.databaseManager.withScopedDriver(
                scope: scope,
                route: services.databaseManager.executionRoute(for: scope),
                cancellation: .cancellableRead(lease),
                sessionWork: .statements,
                body
            )
        }
        return try await services.databaseManager.withTableReadDriver(
            scope: scope,
            cancellation: .cancellableRead(lease),
            body
        )
    }

    // True when the tab now shows the error.
    @discardableResult
    func finishFailedQuery(
        _ error: Error,
        tabId: UUID,
        sql: String,
        connection conn: DatabaseConnection,
        claim: TabExecutionClaim,
        isAutoLoad: Bool,
        trigger: TableLoadTrigger,
        traceToken: TableLoadTraceToken?,
        serverOutput: PluginServerOutput = .none,
        historySource: QueryHistorySource? = nil,
        origin: TabErrorOrigin = .statement(nil)
    ) -> Bool {
        guard tabExecution.settle(claim) else {
            reportStopRollback(error, tabId: tabId)
            traceStaleResultDropped(traceToken)
            return false
        }
        /// Ahead of every early return below. A cancellation leaves through the next line, and a
        /// disconnected auto-load through the one after, so clearing this alongside the error text
        /// would leave the two commonest failures reporting a load that is no longer running.
        tabManager.mutate(tabId: tabId) { tab in
            tab.pagination.isLoadingMore = false
            tab.pagination.isLoading = false
        }
        retireQueryTask(.claim(claim))
        traceExecutionFailed(traceToken, error: error)
        if DatabaseCancellationDiagnosis.isCancellation(error) || Task.isCancelled {
            reportEndedExecutions([
                EndedExecution(tabId: claim.tabId, startedAt: claim.startedAt, reason: .cancelledByUser)
            ])
            reportStopRollback(error, tabId: tabId)
            return false
        }
        if isAutoLoad, services.databaseManager.driver(for: connectionId)?.status != .connected {
            parkedTableLoad = ParkedTableLoad(tabId: tabId, trigger: trigger)
            return false
        }
        handleQueryExecutionError(
            error, sql: sql, tabId: tabId, connection: conn, serverOutput: serverOutput, trigger: trigger,
            historySource: historySource, origin: origin
        )
        reportQueryOperation(
            claim: claim, trigger: trigger, outcome: .failed(reason: error.localizedDescription)
        )
        return true
    }

    // Only a result that still owns its tab replaces it, and only that tab's edits go.
    func clearChangesIfCurrent(claim: TabExecutionClaim) {
        guard tabExecution.ownsContent(claim), !Task.isCancelled else { return }
        dropEdits(ofReplacedResultIn: claim.tabId)
    }

    func resolveRowCap(sql: String, tabType: TabType, bypassLimit: Bool = false) -> Int? {
        queryExecutionCoordinator.resolveRowCap(sql: sql, tabType: tabType, bypassLimit: bypassLimit)
    }

    func resolveStatement(sql: String, tabType: TabType, bypassLimit: Bool = false) -> LeadingRowsStatement {
        queryExecutionCoordinator.resolveStatement(sql: sql, tabType: tabType, bypassLimit: bypassLimit)
    }

    func parseSchemaMetadata(_ schema: FetchedTableSchema, tabId: UUID) -> ParsedSchemaMetadata {
        queryExecutionCoordinator.parseSchemaMetadata(schema, tabId: tabId)
    }

    func isMetadataCached(tabId: UUID, tableName: String) -> Bool {
        queryExecutionCoordinator.isMetadataCached(tabId: tabId, tableName: tableName)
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
        prepared: TableRows.PreparedRows? = nil,
        trigger: TableLoadTrigger = .userInitiated
    ) {
        queryExecutionCoordinator.applyPhase1Result(
            tabId: tabId,
            columns: columns,
            columnTypes: columnTypes,
            rows: rows,
            executionTime: executionTime,
            rowsAffected: rowsAffected,
            statusMessage: statusMessage,
            tableName: tableName,
            isEditable: isEditable,
            metadata: metadata,
            hasSchema: hasSchema,
            read: read,
            sql: sql,
            connection: conn,
            isTruncated: isTruncated,
            queryParameterValues: queryParameterValues,
            anchor: anchor,
            timing: timing,
            viewport: viewport,
            source: source,
            serverOutput: serverOutput,
            rowLocators: rowLocators,
            exportDocuments: exportDocuments,
            absentCells: absentCells,
            unloadedCells: unloadedCells,
            columnOrigins: columnOrigins,
            valueTypes: valueTypes,
            prepared: prepared,
            trigger: trigger
        )
    }

    func phase1RowShape(
        tabId: UUID,
        tableName: String?,
        sql: String,
        columns: [String],
        columnTypes: [ColumnType]
    ) -> TableRows.RowShape {
        queryExecutionCoordinator.phase1RowShape(
            tabId: tabId, tableName: tableName, sql: sql, columns: columns, columnTypes: columnTypes
        )
    }

    func preparedPhase1Rows(
        _ fetchResult: QueryFetchResult,
        tabId: UUID,
        tableName: String?,
        sql: String,
        isTableTab: Bool
    ) async -> TableRows.PreparedRows {
        await TableRows.preparing(
            fetchResult.rows,
            rowLocators: isTableTab ? fetchResult.rowLocators : nil,
            exportDocuments: fetchResult.exportDocuments,
            absentCells: fetchResult.absentCells,
            unloadedCells: fetchResult.unloadedCells,
            valueTypes: fetchResult.valueTypes,
            shape: phase1RowShape(
                tabId: tabId, tableName: tableName, sql: sql,
                columns: fetchResult.columns, columnTypes: fetchResult.columnTypes
            ),
            store: fetchResult.store
        )
    }

    func extractTableName(from sql: String) -> String? {
        tableNameReading.tableName(in: sql)
    }

    var tableNameReading: TableNameReading {
        TableNameReading(
            dialect: sqlDialect,
            readings: SQLLexicalResolver.readings(for: connection.type, connectionId: connectionId),
            browseSchema: services.databaseManager.session(for: connectionId)?.browseSchema
        )
    }

    func launchPhase2(
        tableName: String,
        tabId: UUID,
        connectionType: DatabaseType,
        needsMetadataFetch: Bool,
        schemaTask: Task<FetchedTableSchema, Error>?,
        traceToken: TableLoadTraceToken? = nil
    ) {
        guard needsMetadataFetch else {
            launchPhase2Count(
                tableName: tableName,
                tabId: tabId,
                connectionType: connectionType,
                traceToken: traceToken
            )
            return
        }
        launchPhase2Work(
            tableName: tableName,
            tabId: tabId,
            connectionType: connectionType,
            schemaTask: schemaTask,
            traceToken: traceToken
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
        queryExecutionCoordinator.launchPhase2Work(
            tableName: tableName,
            tabId: tabId,
            connectionType: connectionType,
            schemaTask: schemaTask,
            countsRows: countsRows,
            traceToken: traceToken
        )
    }

    func launchPhase2Count(
        tableName: String,
        tabId: UUID,
        connectionType: DatabaseType,
        traceToken: TableLoadTraceToken? = nil
    ) {
        queryExecutionCoordinator.launchPhase2Count(
            tableName: tableName,
            tabId: tabId,
            connectionType: connectionType,
            traceToken: traceToken
        )
    }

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
        queryExecutionCoordinator.handleQueryExecutionError(
            error,
            sql: sql,
            tabId: tabId,
            connection: conn,
            serverOutput: serverOutput,
            trigger: trigger,
            historySource: historySource,
            origin: origin
        )
    }
}
