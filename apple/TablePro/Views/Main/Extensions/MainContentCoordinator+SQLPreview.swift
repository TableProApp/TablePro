//
//  MainContentCoordinator+SQLPreview.swift
//  TablePro
//
//  Building the plan for a save, and showing it.
//

import Foundation
import TableProPluginKit

extension MainContentCoordinator {
    // MARK: - Review Changes

    // A Structure view with nothing staged previews the grid edits, which is what its Save would write.
    func handlePreviewSQL(
        pendingTruncates: Set<DatabaseTreeTableRef>,
        pendingDeletes: Set<DatabaseTreeTableRef>,
        tableOperationOptions: [DatabaseTreeTableRef: TableOperationOptions]
    ) {
        if let tab = tabManager.selectedTab, tab.tabType == .erDiagram {
            guard let diagram = erDiagramModels[tab.id] else { return }
            Task { await diagram.previewStagedEdits(coordinator: self) }
            return
        }
        if let tabId = tabManager.selectedTabId, userTypeEditors[tabId]?.hasChanges == true {
            previewUserTypeChanges(tabId: tabId)
        } else if tabManager.selectedTab?.tabType == .createTable {
            activeCreateTableDraft?.previewSQL(coordinator: self)
        } else if let session = activeStructureSession, session.hasChanges {
            session.previewChanges()
        } else {
            generatePreviewSQL(
                pendingTruncates: pendingTruncates,
                pendingDeletes: pendingDeletes,
                tableOperationOptions: tableOperationOptions
            )
        }
    }

    func generatePreviewSQL(
        pendingTruncates: Set<DatabaseTreeTableRef>,
        pendingDeletes: Set<DatabaseTreeTableRef>,
        tableOperationOptions: [DatabaseTreeTableRef: TableOperationOptions]
    ) {
        do {
            let plan = try buildDataWritePlan(
                pendingTruncates: pendingTruncates,
                pendingDeletes: pendingDeletes,
                tableOperationOptions: tableOperationOptions
            )
            let review = plan.changeReview(followedBy: stagedObjectStatements(), cells: changeReviewCells())
            presentChangeReview(review.statements, changes: review.holdsRows ? review : nil)
        } catch {
            presentChangeReview([], failure: error.localizedDescription)
        }
    }

    // All are written each time, so one review's failure or rows never show with the next one's statements.
    func presentChangeReview(
        _ statements: [String],
        changes: ChangeReview? = nil,
        warning: String? = nil,
        failure: String? = nil
    ) {
        toolbarState.previewStatements = statements
        toolbarState.previewChanges = changes
        toolbarState.previewWarning = warning
        toolbarState.previewFailure = failure
        activeSheet = .sqlPreview
    }

    private func changeReviewCells() -> ChangeReviewCells {
        guard let tabId = tabManager.selectedTab?.id else { return ChangeReviewCells() }
        return ChangeReviewCells(tabSessionRegistry.tableRows(for: tabId))
    }

    // A table using what the catalog queries miss is better rebuilt by hand than by a button that reports success.
    // Opened on the plan's scope: the script names no database, so elsewhere it rebuilds a same-named table.
    func openTableRebuildScriptInEditor(_ request: TableRebuildReviewRequest) {
        let script = request.scriptStatements.joined(separator: "\n\n")
        WindowManager.shared.openTab(
            payload: EditorTabPayload(
                connectionId: request.scope.connectionId,
                tabType: .query,
                databaseName: request.scope.database,
                schemaName: request.scope.schema,
                initialQuery: script,
                skipAutoExecute: true,
                tabTitle: String(format: String(localized: "Reorder %@"), request.tableName)
            )
        )
        tableRebuildRequest = nil
        activeSheet = nil
    }

    // Save and Review Changes both read this, so what the user is shown is what runs.
    func buildDataWritePlan(
        pendingTruncates: Set<DatabaseTreeTableRef>,
        pendingDeletes: Set<DatabaseTreeTableRef>,
        tableOperationOptions: [DatabaseTreeTableRef: TableOperationOptions]
    ) throws -> DataWritePlan {
        let dbType = connection.type
        let hasPendingTableOps = !pendingTruncates.isEmpty || !pendingDeletes.isEmpty
        var steps: [DataWriteStep] = []

        // Prologue and epilogue, not steps: `PRAGMA foreign_keys` is a no-op inside the transaction on SQLite engines.
        let needsDisableFK = PluginManager.shared.supportsForeignKeyDisable(for: dbType)
            && pendingTruncates.union(pendingDeletes).contains { ref in
                tableOperationOptions[ref]?.ignoreForeignKeys == true
            }
        let prologue = needsDisableFK ? fkDisableStatements(for: dbType) : []
        let epilogue = needsDisableFK ? fkEnableStatements(for: dbType) : []

        let scope = try writeScope(
            stagedTables: pendingTruncates.union(pendingDeletes),
            includesRowEdits: changeManager.hasChanges
        )

        var rowOperations: [RowWriteOperation] = []
        var rowTable: RowWriteTable?
        let viewTarget = changeManager.hasChanges ? activeViewWriteTarget : nil
        if changeManager.hasChanges {
            // The scope's schema, not the tab's: a record stored under one spelling is never found under the other.
            let rowWrite = try changeManager.buildRowWrites(
                database: scope.database,
                schema: scope.schema,
                containsTableOperation: hasPendingTableOps,
                rowsWithUnloadedValues: rowsWithUnloadedValues(),
                writesThroughView: viewTarget != nil,
                rowLocators: activeRowLocators()
            )
            steps.append(contentsOf: rowWrite.steps)
            rowOperations = rowWrite.operations
            rowTable = rowWrite.table
        }

        if hasPendingTableOps {
            let tableOpStatements = try generateTableOperationSQL(
                truncates: pendingTruncates,
                deletes: pendingDeletes,
                options: tableOperationOptions,
                includeFKHandling: false
            )
            steps.append(contentsOf: tableOpStatements.map {
                DataWriteStep(kind: .tableOperation, statement: ParameterizedStatement(sql: $0, parameters: []))
            })
        }

        var plan = DataWritePlan(
            scope: scope,
            databaseType: dbType,
            steps: steps,
            rowOperations: rowOperations,
            prologue: prologue,
            epilogue: epilogue
        )
        plan.viewTarget = viewTarget
        plan.rowTable = rowTable
        plan.columnTypeNames = changeManager.columnTypeNames
        if services.featureAccess.isAvailable(.dataRewind) {
            plan.valueTypeReads = RewindExecutor.valueTypeReads(
                for: rowOperations, columnTypeNames: changeManager.columnTypeNames, databaseType: dbType, scope: scope
            )
        }
        plan.sessionLexicalState = services.databaseManager.sessionDriver(holding: scope)?.sessionLexicalState
        return plan
    }

    // Read when the plan is built: no reload replaces a tab's rows while it holds unsaved changes.
    func activeRowLocators() -> [RowID: String] {
        guard let tabId = tabManager.selectedTab?.id else { return [:] }
        return tabSessionRegistry.tableRows(for: tabId).rowLocators
    }

    private func writeScope(
        stagedTables: Set<DatabaseTreeTableRef>,
        includesRowEdits: Bool
    ) throws -> DatabaseScope {
        try StagedWriteScope.resolve(
            tabScope: selectedTabScope ?? DatabaseScope(connectionId: connection.id, database: "", schema: nil),
            browseDatabase: browseDatabaseName,
            stagedDatabases: Set(stagedTables.compactMap(\.database)),
            includesRowEdits: includesRowEdits
        )
    }

    // In execution order.
    func assemblePendingStatements(
        pendingTruncates: Set<DatabaseTreeTableRef>,
        pendingDeletes: Set<DatabaseTreeTableRef>,
        tableOperationOptions: [DatabaseTreeTableRef: TableOperationOptions]
    ) throws -> [ParameterizedStatement] {
        try buildDataWritePlan(
            pendingTruncates: pendingTruncates,
            pendingDeletes: pendingDeletes,
            tableOperationOptions: tableOperationOptions
        ).statements
    }
}
