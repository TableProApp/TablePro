//
//  RowEditingCoordinator+SaveChanges.swift
//  TablePro
//

import Combine
import Foundation
import os
import SwiftUI
import TableProPluginKit
import TableProSQLGrammar
import TableProUIModels

private let saveChangesLogger = Logger(subsystem: "com.TablePro", category: "RowEditingCoordinator")

// What the user staged, without the pre-images: a value loaded while a prompt is up completes those and edits nothing.
struct PlannedEdits: Equatable {
    private let changes: [RowChange]
    private let deletedRowIDs: Set<RowID>
    private let insertedRowIDs: Set<RowID>
    private let insertedRowData: [RowID: [PluginCellValue]]

    init(_ pending: PendingChanges) {
        changes = pending.changes.map { change in
            var change = change
            change.originalRow = nil
            return change
        }
        deletedRowIDs = pending.deletedRowIDs
        insertedRowIDs = pending.insertedRowIDs
        insertedRowData = pending.insertedRowData
    }
}

extension RowEditingCoordinator {
    /// The plan carries the scope it was built for, so it runs where its statements were
    /// generated however long the destructive-delete sheet and the authorization prompt stay
    /// open. Reading the selected tab's scope again at execution time is what let a queued drop
    /// land in whichever database the tab in front had moved to.
    func saveChanges(
        pendingTruncates: inout Set<DatabaseTreeTableRef>,
        pendingDeletes: inout Set<DatabaseTreeTableRef>,
        tableOperationOptions: inout [DatabaseTreeTableRef: TableOperationOptions]
    ) {
        endInspectorEditRun()
        // Taken now: the slot is a handoff, and a save still in flight keeps its own waiter when a second one starts.
        let waiter = parent.takeSaveCompletion()
        // The tab's own edits: they stay its own while another tab is shown, so the save follows them, not the selection.
        let savingManager = parent.changeManager
        let hasEditedCells = savingManager.hasChanges
        let hasPendingTableOps = !pendingTruncates.isEmpty || !pendingDeletes.isEmpty

        guard hasEditedCells || hasPendingTableOps else {
            waiter?.resume(returning: true)
            return
        }

        let savingTabId = parent.tabManager.selectedTabId
        // A second save in the window waits for the first. Say so: over a slow link a Save that silently
        // does nothing is indistinguishable from a broken one.
        guard beginSaveInFlight(tabId: savingTabId) else {
            saveChangesLogger.debug("Save already in flight, refusing the repeat")
            if let index = parent.tabManager.selectedTabIndex {
                parent.tabManager.mutate(at: index) {
                    $0.execution.errorMessage = String(localized: "A save is already running in this window.")
                }
            }
            waiter?.resume(returning: false)
            return
        }

        // With no tab the save is table operations staged from the sidebar, on the browse scope.
        let savingTab = savingTabId.flatMap { id in parent.tabManager.tabs.first { $0.id == id } }
        guard (savingTab.flatMap({ parent.scope(for: $0) }) ?? parent.browseScope) != nil else {
            failSave(message: String(localized: "Not connected to database"), tabId: savingTabId, waiter: waiter)
            return
        }

        let plan: DataWritePlan
        do {
            plan = try parent.buildDataWritePlan(
                pendingTruncates: pendingTruncates,
                pendingDeletes: pendingDeletes,
                tableOperationOptions: tableOperationOptions
            )
        } catch {
            failSave(
                message: [error.localizedDescription, (error as? DataWriteError)?.recoverySuggestion]
                    .compactMap { $0 }
                    .joined(separator: " "),
                tabId: savingTabId,
                waiter: waiter
            )
            return
        }

        guard !plan.isEmpty else {
            failSave(
                message: String(localized: "Could not generate SQL for changes."), tabId: savingTabId, waiter: waiter
            )
            return
        }

        let snapshotTruncates = pendingTruncates
        let snapshotDeletes = pendingDeletes
        let snapshotOptions = tableOperationOptions
        if hasPendingTableOps {
            pendingTruncates.removeAll()
            pendingDeletes.removeAll()
            for table in snapshotTruncates.union(snapshotDeletes) {
                tableOperationOptions.removeValue(forKey: table)
            }
        }
        let connId = parent.connection.id
        let kind: OperationKind = hasPendingTableOps ? .destructiveQuery : .writeQuery
        let deleteConfirmation = BulkDeleteConfirmation(
            deletedRowCount: savingManager.deletedRowIDs.count,
            tableName: plan.rowOperations.first(where: { $0.kind == .delete })?.target.table
        )
        let confirmingChanges = PlannedEdits(savingManager.pending)
        Task { [weak self, parent] in
            guard let self else {
                waiter?.resume(returning: false)
                return
            }

            if deleteConfirmation.isRequired {
                let preview = await previewCascade(of: plan, rowMatchPolicy: savingManager.rowMatchPolicy)
                // The window stays live while counting, and an edit made meanwhile is not in the plan.
                let planIsCurrent = PlannedEdits(savingManager.pending) == confirmingChanges
                var choice = BulkDeleteAlert.Choice.cancel
                if planIsCurrent {
                    choice = await BulkDeleteAlert.present(deleteConfirmation.with(preview), window: parent.contentWindow)
                }
                guard choice == .delete else {
                    if hasPendingTableOps {
                        restorePendingTableOperations(
                            connectionId: connId,
                            truncates: snapshotTruncates,
                            deletes: snapshotDeletes,
                            options: snapshotOptions
                        )
                    }
                    endSaveInFlight()
                    waiter?.resume(returning: false)
                    if !planIsCurrent, let index = parent.tabManager.tabs.firstIndex(where: { $0.id == savingTabId }) {
                        parent.tabManager.mutate(at: index) {
                            $0.execution.errorMessage = String(
                                localized: "The changes were edited while the save was checking other tables. Save again to include them."
                            )
                        }
                    }
                    if case .showRows(let line) = choice {
                        showCascadeRows(line, scope: plan.cascadeScope ?? plan.scope)
                    }
                    return
                }
            }

            /// The gate and the confirmation alert show the plan with its values written in.
            /// Approving `UPDATE "users" SET "email" = ? WHERE "id" = ?` is approving nothing:
            /// it names no row and no value.
            let decision = await parent.executionGate.authorize(
                OperationRequest(
                    connectionId: connId,
                    databaseType: parent.connection.type,
                    sql: plan.displaySQL,
                    kind: kind,
                    caller: .userInterface,
                    capabilities: .interactiveUser,
                    operationDescription: String(localized: "Save Changes")
                )
            )
            switch decision {
            case .authorized:
                // The approval prompt is not window-modal, and an edit made meanwhile is not in the plan.
                let editsAreCurrent = !hasEditedCells || PlannedEdits(savingManager.pending) == confirmingChanges
                guard editsAreCurrent else {
                    if hasPendingTableOps {
                        restorePendingTableOperations(
                            connectionId: connId,
                            truncates: snapshotTruncates,
                            deletes: snapshotDeletes,
                            options: snapshotOptions
                        )
                    }
                    failSave(
                        message: String(
                            localized: "The edits changed while the save waited for approval. Nothing was saved."
                        ),
                        tabId: savingTabId,
                        waiter: waiter
                    )
                    return
                }
                var truncs = snapshotTruncates
                var dels = snapshotDeletes
                var opts = snapshotOptions
                executeCommitPlan(
                    plan,
                    scope: plan.scope,
                    savingTabId: savingTabId,
                    waiter: waiter,
                    clearTableOps: hasPendingTableOps,
                    pendingTruncates: &truncs,
                    pendingDeletes: &dels,
                    tableOperationOptions: &opts
                )
            case .denied(let reason, _):
                if hasPendingTableOps {
                    restorePendingTableOperations(
                        connectionId: connId,
                        truncates: snapshotTruncates,
                        deletes: snapshotDeletes,
                        options: snapshotOptions
                    )
                }
                failSave(message: reason, tabId: savingTabId, waiter: waiter)
            }
        }
    }

    /// Every statement, the rollback and the foreign-key re-enable run inside one
    /// `withScopedDriver` lease, so they all reach the same handle on the tab's own
    /// database. Everything else stays outside it: the connection's driver gate is not
    /// reentrant, so refreshing or re-running a query from inside the body would deadlock.
    private func executeCommitPlan(
        _ plan: DataWritePlan,
        scope: DatabaseScope,
        savingTabId: UUID?,
        waiter: CheckedContinuation<Bool, Never>?,
        clearTableOps: Bool,
        pendingTruncates: inout Set<DatabaseTreeTableRef>,
        pendingDeletes: inout Set<DatabaseTreeTableRef>,
        tableOperationOptions: inout [DatabaseTreeTableRef: TableOperationOptions]
    ) {
        let validSteps = plan.steps.filter { !$0.statement.sql.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
        guard !validSteps.isEmpty else {
            endSaveInFlight()
            waiter?.resume(returning: true)
            return
        }

        let deletedTables = Set(pendingDeletes)
        let truncatedTables = Set(pendingTruncates)
        let conn = parent.connection

        var capturedOptions: [DatabaseTreeTableRef: TableOperationOptions] = [:]
        for table in deletedTables.union(truncatedTables) {
            capturedOptions[table] = tableOperationOptions[table]
        }

        if clearTableOps {
            pendingTruncates.removeAll()
            pendingDeletes.removeAll()
            for table in deletedTables.union(truncatedTables) {
                tableOperationOptions.removeValue(forKey: table)
            }
        }

        let route = DatabaseManager.shared.executionRoute(for: scope)
        let commitMode = DatabaseManager.shared.commitMode(for: conn.id)
        let serverOwned = serverOwnedColumns(of: savingTabId)
        let changeManager = savingTabId.flatMap(parent.existingChangeManager(forTab:))
        let columnTypeNames = changeManager?.columnTypeNames ?? [:]
        var readingPlan = plan
        // Through a view the rows are whatever its rule or trigger wrote.
        if keepsRewindRecords, plan.viewTarget == nil, !plan.rowOperations.isEmpty {
            readingPlan.storedRowRead = try? changeManager?.statementFactory()
                .storedRowRead(for: plan.rowOperations, identityColumns: serverOwned.identity)
        }
        let runPlan = readingPlan

        Task { [weak self, parent] in
            guard let self else {
                waiter?.resume(returning: false)
                return
            }
            let overallStartTime = Date()
            let operationStart = ContinuousClock.Instant.now

            do {
                let run = try await DatabaseManager.shared.withScopedDriver(
                    scope: scope,
                    route: route,
                    cancellation: .protectedWrite
                ) { driver in
                    try await DataWriteExecutor.run(runPlan, mode: .readWrite, commitMode: commitMode, on: driver)
                }

                let history = recordSuccessHistory(
                    steps: validSteps, results: run.results, connection: conn, scope: scope
                )
                recordSideStatementHistory(run.sideStatements, connection: conn, scope: scope)
                captureRewindRecord(
                    plan: plan,
                    operations: StoredRowRead.recording(
                        run.storedRows, in: plan.rowOperations.recording(valueTypes: run.valueTypes)
                    ),
                    history: history,
                    connection: conn,
                    serverOwned: serverOwned,
                    columnTypeNames: columnTypeNames
                )

                finishSuccessfulSave(
                    plan: plan,
                    savingTabId: savingTabId,
                    clearTableOps: clearTableOps,
                    deletedTables: deletedTables,
                    truncatedTables: truncatedTables
                )

                endSaveInFlight()
                waiter?.resume(returning: true)
                reportSaveFinished(
                    .succeeded(OperationSummary(rowsAffected: run.results.reduce(0) { $0 + $1.rowsAffected })),
                    connection: conn,
                    database: scope.database,
                    tabId: savingTabId,
                    startedAt: operationStart
                )
            } catch {
                let executionTime = Date().timeIntervalSince(overallStartTime)
                reportSaveFinished(
                    .failed(reason: error.localizedDescription),
                    connection: conn,
                    database: scope.database,
                    tabId: savingTabId,
                    startedAt: operationStart
                )

                let partial = error as? DataWritePartialCommitError
                recordFailureHistory(
                    steps: validSteps,
                    committed: partial?.committed ?? [],
                    connection: conn,
                    scope: scope,
                    executionTime: executionTime,
                    error: error
                )

                let failure = SaveFailureText(error)
                // The tab's notice bar carries a failed save, with Save still there to retry (HIG Alerts: "Avoid using an
                // alert merely to provide information"). Rows that were written and can't be taken back still interrupt,
                // as does a failure whose tab is gone.
                if let partial {
                    AlertHelper.showError(
                        ErrorPresentation(
                            title: String(localized: "Couldn't Save Every Change"),
                            message: [partial.errorDescription, partial.partialCommitMessage]
                            .compactMap { $0 }.joined(separator: "\n\n"),
                            recoverySuggestion: partial.recoverySuggestion
                        ),
                        window: parent.contentWindow
                    )
                } else if failure.wroteRows || !hasTab(savingTabId) {
                    AlertHelper.showError(
                        ErrorPresentation(
                            title: String(localized: "Couldn't Save Changes"),
                            message: failure.message,
                            recoverySuggestion: failure.recoverySuggestion
                        ),
                        window: parent.contentWindow
                    )
                }

                if clearTableOps {
                    // The executor throws every refusal before its first statement.
                    let ranNothing = error is any ManualCommitRefusing
                    // Where DDL commits as it runs a failed save may have emptied a table, and a requeued truncate empties it again.
                    let ddlRolledBack = DatabaseManager.shared.driver(for: conn.id)?.supportsTransactionalDDL ?? false
                    restorePendingTableOperations(
                        connectionId: conn.id,
                        truncates: ranNothing || ddlRolledBack ? truncatedTables : [],
                        deletes: deletedTables,
                        options: capturedOptions
                    )
                    if !ranNothing {
                        reconcileDropsAfterFailedSave(deletedTables, scope: scope)
                    }
                }

                failSave(
                    message: String(format: String(localized: "Save failed: %@"), failure.noticeText),
                    tabId: savingTabId,
                    waiter: waiter
                )
            }
        }
    }

    // The tab that started the save owns its outcome, whichever tab is selected when the write lands.
    private func finishSuccessfulSave(
        plan: DataWritePlan,
        savingTabId: UUID?,
        clearTableOps: Bool,
        deletedTables: Set<DatabaseTreeTableRef>,
        truncatedTables: Set<DatabaseTreeTableRef>
    ) {
        let savingTabIsSelected = savingTabId != nil && parent.tabManager.selectedTabId == savingTabId
        if let savingTabId {
            parent.existingChangeManager(forTab: savingTabId)?.clearChangesAndUndoHistory()
        }
        if #available(macOS 14.0, *) {
            FeatureTipSignals.changesSaved()
        }
        if let savingTabId, let index = parent.tabManager.tabs.firstIndex(where: { $0.id == savingTabId }) {
            parent.tabManager.mutate(at: index) { $0.execution.errorMessage = nil }
        }

        if clearTableOps, !deletedTables.isEmpty {
            parent.services.catalogChangeService.record(
                .tablesDropped(Array(deletedTables), connectionId: parent.connectionId)
            )
        }

        /// The saving tab reloads only when this save changed its rows: rows it wrote, or a truncate of
        /// the table it shows. A save of table operations alone used to re-run whatever the selected
        /// tab held, which on a query tab executed its statement again. A tab on a dropped table closes.
        /// A tab another change marked stale while it held these edits reloads now they are saved.
        let reloadIndex = parent.tabManager.selectedTabIndex.flatMap { index -> Int? in
            guard savingTabIsSelected, !tab(at: index, shows: deletedTables) else { return nil }
            let changedItsRows = plan.steps.contains(where: { $0.kind == .rowWrite })
                || tab(at: index, shows: truncatedTables)
                || parent.tabSessionRegistry.isStale(parent.tabManager.tabs[index].id)
            return changedItsRows ? index : nil
        }
        announceWrittenTables(
            plan: plan,
            truncatedTables: truncatedTables,
            reloadingTabId: reloadIndex.map { parent.tabManager.tabs[$0].id }
        )
        guard let savedTabIndex = reloadIndex else { return }

        let savedTabId = parent.tabManager.tabs[savedTabIndex].id
        // A retired total lets the reload's count replace a count the save made stale.
        parent.paginationCoordinator.carryRowCount(
            intoReloadOf: savedTabId,
            tableWasTruncated: tab(at: savedTabIndex, shows: truncatedTables)
        )
        parent.reloadActiveResult(onTab: savedTabId)
    }

    private func viewBaseTable(of plan: DataWritePlan) -> DataWriteTarget? {
        plan.viewTarget.map { target in
            DataWriteTarget(
                database: target.baseTable.database ?? plan.scope.database,
                schema: target.baseTable.schema ?? plan.scope.schema,
                table: target.baseTable.name
            )
        }
    }

    // The saving tab reloads itself and is left out.
    private func announceWrittenTables(
        plan: DataWritePlan,
        truncatedTables: Set<DatabaseTreeTableRef>,
        reloadingTabId: UUID?
    ) {
        let connectionId = parent.connectionId
        let adoption = catalogEditAdoption
        var written = Set(plan.steps.filter { $0.kind == .rowWrite }.compactMap { step in
            step.tableName.map { DataWriteTarget(database: plan.scope.database, schema: plan.scope.schema, table: $0) }
        })
        if let base = viewBaseTable(of: plan), plan.steps.contains(where: { $0.kind == .rowWrite }) {
            written.insert(base)
        }
        for ref in truncatedTables {
            guard let scope = adoption.objectScope(for: ref, connectionId: connectionId) else { continue }
            written.insert(DataWriteTarget(database: scope.database, schema: scope.schema, table: ref.table.name))
        }
        for target in written {
            AppCommands.shared.objectChanged.send(
                DatabaseObjectChange(
                    connectionId: connectionId,
                    scope: DatabaseScope(connectionId: connectionId, database: target.database, schema: target.schema),
                    name: target.table,
                    kind: .rows,
                    originTabId: reloadingTabId
                )
            )
        }
    }

    /// MySQL, MariaDB and Oracle commit each DROP as it runs, so a save that failed part way can
    /// already have dropped tables its rollback could not bring back. The refreshed catalog says
    /// which, and those are then treated as the drops they were: unstaged, and their tabs closed.
    private func reconcileDropsAfterFailedSave(_ drops: Set<DatabaseTreeTableRef>, scope: DatabaseScope) {
        guard !drops.isEmpty else { return }
        let connectionId = parent.connectionId
        let service = parent.services.catalogChangeService
        let adoption = catalogEditAdoption
        service.record(.changed(CatalogChange(connectionId: connectionId, database: scope.database, kinds: .tables)))
        Task { @MainActor in
            await service.waitUntilIdle(connectionId: connectionId)
            guard let catalog = adoption.loadedBrowseCatalog(connectionId: connectionId) else { return }
            let gone = catalog.staleRefs(in: drops)
            guard !gone.isEmpty else { return }
            service.record(.tablesDropped(Array(gone), connectionId: connectionId))
        }
    }

    /// Matched on the object rather than the bare name, so dropping `analytics.users` says nothing
    /// about a tab on `public.users`.
    private func tab(at index: Int, shows tables: Set<DatabaseTreeTableRef>) -> Bool {
        guard !tables.isEmpty,
              let identity = parent.tabManager.tabs[index].tableIdentity(browsing: parent.browseDatabaseName)
        else { return false }
        let adoption = catalogEditAdoption
        return tables.contains { ref in
            guard let scope = adoption.objectScope(for: ref, connectionId: parent.connectionId) else { return false }
            return TableTabIdentity(table: ref.table.name, database: scope.database, schema: scope.schema) == identity
        }
    }

    private var catalogEditAdoption: CatalogEditAdoption {
        CatalogEditAdoption(
            databaseManager: parent.services.databaseManager,
            schemaService: parent.services.schemaService
        )
    }

    /// Zipped against the steps that ran, not the steps that were planned: the executor drops
    /// blank statements, so pairing on the planned list shifts every later entry's timing and row
    /// count onto the wrong statement.
    private func recordSuccessHistory(
        steps: [DataWriteStep],
        results: [DataWriteStepResult],
        connection: DatabaseConnection,
        scope: DatabaseScope
    ) -> (id: UUID, stored: Task<Bool, Never>)? {
        var firstRowEdit: (id: UUID, stored: Task<Bool, Never>)?
        for (step, result) in zip(steps, results) {
            let historySQL = step.statement.sql.trimmingCharacters(in: .whitespacesAndNewlines)
            let request = QueryHistoryRecordRequest(
                query: historySQL.hasSuffix(";") ? historySQL : historySQL + ";",
                connectionId: connection.id,
                databaseName: scope.database,
                databaseType: connection.type,
                schemaName: scope.schema,
                source: .rowEdit,
                executionTime: result.executionTime,
                rowCount: result.rowsAffected,
                wasSuccessful: true
            )
            let task = parent.recordHistory(request)
            if firstRowEdit == nil, step.kind == .rowWrite {
                firstRowEdit = (id: request.id, stored: task)
            }
        }
        return firstRowEdit
    }

    /// The foreign-key toggles run outside the transaction, so they are not steps and would
    /// otherwise vanish from history even though they ran against the user's database.
    private func recordSideStatementHistory(
        _ statements: [String],
        connection: DatabaseConnection,
        scope: DatabaseScope
    ) {
        for statement in statements {
            let sql = statement.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !sql.isEmpty else { continue }
            parent.recordHistory(
                QueryHistoryRecordRequest(
                    query: sql.hasSuffix(";") ? sql : sql + ";",
                    connectionId: connection.id,
                    databaseName: scope.database,
                    databaseType: connection.type,
                    schemaName: scope.schema,
                    source: .rowEdit,
                    executionTime: 0,
                    rowCount: -1,
                    wasSuccessful: true
                )
            )
        }
    }

    /// A statement that committed before the failure is recorded as the success it was.
    ///
    /// Marking the whole batch failed is a lie on any engine without transactions, and it is the
    /// lie that makes the user press Save again and write those rows twice.
    private func recordFailureHistory(
        steps: [DataWriteStep],
        committed: [DataWriteStepResult],
        connection: DatabaseConnection,
        scope: DatabaseScope,
        executionTime: TimeInterval,
        error: any Error
    ) {
        for (offset, step) in steps.enumerated() {
            let sql = step.statement.sql.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !sql.isEmpty else { continue }
            /// Only the statement right after the committed ones is the one that failed. Anything
            /// past it never ran, so it is not history at all.
            if offset > committed.count { break }
            let didCommit = offset < committed.count
            parent.recordHistory(
                QueryHistoryRecordRequest(
                    query: sql.hasSuffix(";") ? sql : sql + ";",
                    connectionId: connection.id,
                    databaseName: scope.database,
                    databaseType: connection.type,
                    schemaName: scope.schema,
                    source: .rowEdit,
                    executionTime: didCommit ? committed[offset].executionTime : executionTime,
                    rowCount: didCommit ? committed[offset].rowsAffected : -1,
                    wasSuccessful: didCommit,
                    errorMessage: didCommit ? nil : error.localizedDescription
                )
            )
        }
    }

    /// Keeps what the rows looked like before this save, so it can be offered back.
    ///
    /// Written after the commit and before the change set is cleared, which is the only window
    /// where both the write is known to have happened and the pre-images still exist.
    ///
    /// `history_id` is a foreign key, so the snapshot waits for the history row to be confirmed
    /// written and carries nil when it was not. History capture can be paused, in which case there
    /// is no row to point at and every snapshot would otherwise be rejected outright.
    /// Read before the save is sent, because by the time it commits the user may be on another tab, and the record
    /// has to describe the table the save wrote.
    private func serverOwnedColumns(of tabId: UUID?) -> (generated: [String], identity: [String]) {
        let generated = Array(tabId.flatMap(parent.existingChangeManager(forTab:))?.generatedColumns ?? [])
        guard let tabId else { return (generated, []) }
        let identity = parent.tabSessionRegistry.tableRows(for: tabId).columnIdentity
            .filter { $0.value == .always }
            .map(\.key)
            .sorted()
        return (generated, identity)
    }

    private var keepsRewindRecords: Bool {
        parent.services.featureAccess.isAvailable(.dataRewind) && AppSettingsManager.shared.history.keepRewindHistory
    }

    private func captureRewindRecord(
        plan: DataWritePlan,
        operations: [RowWriteOperation],
        history: (id: UUID, stored: Task<Bool, Never>)?,
        connection: DatabaseConnection,
        serverOwned: (generated: [String], identity: [String]),
        columnTypeNames: [String: String]
    ) {
        guard keepsRewindRecords else { return }
        guard !operations.isEmpty, let target = operations.first?.target else { return }

        let storage = parent.services.queryHistoryManager
        let generatedColumns = serverOwned.generated
        let identityColumns = serverOwned.identity
        let databaseType = connection.type
        let connectionId = connection.id
        let capturedAt = Date()
        let writtenThroughView: Bool? = plan.viewTarget == nil ? nil : true
        let baseTable = viewBaseTable(of: plan)

        Task(priority: .utility) {
            var historyId: UUID?
            if let history, await history.stored.value {
                historyId = history.id
            }
            await storage.recordRewindSnapshot(
                RewindRecord(
                    id: UUID(),
                    historyId: historyId,
                    connectionId: connectionId,
                    databaseType: databaseType,
                    target: target,
                    capturedAt: capturedAt,
                    generatedColumns: generatedColumns,
                    identityColumns: identityColumns,
                    columnTypeNames: columnTypeNames,
                    operations: operations,
                    writtenThroughView: writtenThroughView,
                    viewBaseTable: baseTable
                )
            )
        }
    }

    private func previewCascade(of plan: DataWritePlan, rowMatchPolicy: RowMatchPolicy) async -> CascadeDeletePreview? {
        guard var root = CascadeDeleteRoot(operations: plan.rowOperations, rowMatchPolicy: rowMatchPolicy) else { return nil }
        guard let scope = plan.cascadeScope else { return CascadeDeletePreview(outcome: .unavailable) }
        root.columnTypeNames = plan.columnTypeNames
        if let target = plan.viewTarget { root = root.onBaseTable(of: target) }
        guard var environment = CascadeDeletePreviewer.Environment.live(
            scope: scope, databaseType: plan.databaseType, columnTypeNames: root.columnTypeNames
        ) else { return nil }
        // The only prologue a save carries turns foreign key checks off for "Ignore foreign key checks".
        environment.checksTurnedOffBySave = !plan.prologue.isEmpty
        return await CascadeDeletePreviewer.preview(of: root, in: scope, environment: environment)
    }

    // The save was cancelled first, so the staged deletes stay for the user to save after looking.
    private func showCascadeRows(_ line: BulkDeleteConfirmation.Line, scope: DatabaseScope) {
        guard let condition = line.filterCondition else { return }
        parent.promotePreviewTab()
        parent.openTabInNewWindow(
            parent.makeFKReferencePayload(
                filters: [TableFilter.rawCondition(condition)],
                referencedTable: line.table,
                databaseName: scope.database,
                schemaName: scope.schema
            )
        )
    }

    private func hasTab(_ tabId: UUID?) -> Bool {
        guard let tabId else { return false }
        return parent.tabManager.tabs.contains { $0.id == tabId }
    }

    // Written to the tab that started the save: the one in front may be another by the time it fails.
    private func failSave(message: String, tabId: UUID?, waiter: CheckedContinuation<Bool, Never>?) {
        endSaveInFlight()
        if let tabId {
            parent.tabManager.mutate(tabId: tabId) { tab in
                tab.execution.errorMessage = message
                // The notice sits at the top of the results pane, so a collapsed pane would hide the only sign the save failed.
                if tab.display.isResultsCollapsed {
                    tab.display.isResultsCollapsed = false
                }
            }
            if parent.tabManager.selectedTabId == tabId {
                parent.toolbarState.expandResults()
                parent.announceQueryError(message)
            }
        }
        waiter?.resume(returning: false)
    }

    private func restorePendingTableOperations(
        connectionId: UUID,
        truncates: Set<DatabaseTreeTableRef>,
        deletes: Set<DatabaseTreeTableRef>,
        options: [DatabaseTreeTableRef: TableOperationOptions]
    ) {
        DatabaseManager.shared.updateSession(connectionId) { session in
            session.restoreStagedTableOperations(truncates: truncates, deletes: deletes, options: options)
        }
    }
}

fileprivate extension RowEditingCoordinator {
    // Keyed on the tab that started the save, never the one in front when it lands.
    func reportSaveFinished(
        _ outcome: OperationOutcome,
        connection: DatabaseConnection,
        database: String?,
        tabId: UUID?,
        startedAt: ContinuousClock.Instant
    ) {
        guard let tabId else { return }
        parent.reportOperation(
            kind: .rowSave,
            tabId: tabId,
            startedAt: startedAt,
            databaseName: database,
            outcome: outcome
        )
    }
}

extension MainContentCoordinator {
    func takeSaveCompletion() -> CheckedContinuation<Bool, Never>? {
        defer { saveCompletionContinuation = nil }
        return saveCompletionContinuation
    }
}

// What a failed save says: the database's own words, then what to do where the app knows.
struct SaveFailureText {
    let message: String
    let recoverySuggestion: String?
    // Extra rows a statement matched were written, or wait in the user's own open transaction.
    let wroteRows: Bool

    init(_ error: any Error) {
        let writeError = error as? DataWriteError
        let diagnosis = DatabaseWriteRejectionDiagnosis.classify(error)
        message = writeError?.errorDescription ?? diagnosis?.errorDescription ?? error.localizedDescription
        recoverySuggestion = writeError?.recoverySuggestion ?? diagnosis?.recoverySuggestion
        switch writeError {
        case .tooManyRowsAffectedUnrecoverable, .tooManyRowsAffectedInSessionTransaction: wroteRows = true
        default: wroteRows = false
        }
    }

    var noticeText: String {
        [message, recoverySuggestion].compactMap { $0 }.joined(separator: "\n\n")
    }
}
