//
//  MainContentCoordinator+UnloadedValues.swift
//  TablePro
//

import AppKit
import Foundation
import os
import TableProPluginKit
import TableProUIModels

private let unloadedValuesLog = Logger(subsystem: "com.TablePro", category: "UnloadedValues")

extension MainContentCoordinator {
    func unloadedValueReader(for tab: QueryTab, lease: DriverLeaseOwner = DriverLeaseOwner()) -> UnloadedValueReader? {
        guard tab.tabType == .table,
              let tableName = tab.tableContext.tableName,
              !tab.tableContext.primaryKeyColumns.isEmpty,
              let scope = scope(for: tab) else { return nil }
        let builder = queryBuilder
        // A view can call a function that writes, so the value is read the way the browse was.
        let safeModeIsReadOnly = runsAtReadOnly
        return UnloadedValueReader(
            tableName: tableName,
            schemaName: tab.tableContext.schemaName,
            keyColumns: tab.tableContext.primaryKeyColumns,
            databaseType: connection.type,
            parameterStyle: PluginMetadataRegistry.shared.snapshot(for: connection.type)?.parameterStyle ?? .questionMark,
            quote: { builder.quoteIdentifier($0) },
            run: { [weak self] statement in
                guard let self else { throw CancellationError() }
                return try await self.withExecutionDriver(
                    scope: scope,
                    isTableTab: true,
                    lease: lease
                ) { driver in
                    guard let context = driver.readOnlyRunContext(safeModeIsReadOnly: safeModeIsReadOnly) else {
                        return try await driver.executeUserQuery(
                            query: statement.sql,
                            rowCap: nil,
                            parameters: statement.parameters
                        ).rows
                    }
                    return try await driver.executeUserQuery(
                        query: statement.sql,
                        rowCap: nil,
                        parameters: statement.parameters,
                        context: context
                    ).rows
                }
            }
        )
    }

    // False while the rows' unloaded values load; `retry` runs once every one has arrived.
    func unloadedValuesAreLoaded(
        rowIDs: [RowID],
        columns: IndexSet? = nil,
        retry: @escaping @MainActor () -> Void
    ) -> Bool {
        unloadedValuesAreLoaded(rowIDs: rowIDs, columns: columns, whenLoading: { retry })
    }

    // `whenLoading` gives the retry, and is asked only once a load begins.
    func unloadedValuesAreLoaded(
        rowIDs: [RowID],
        columns: IndexSet? = nil,
        whenLoading: () -> @MainActor () -> Void
    ) -> Bool {
        guard let tab = tabManager.selectedTab else { return true }
        let rows = tabSessionRegistry.tableRows(for: tab.id)
        let ids = rowIDs.filter { id in
            rows.unloadedColumns(of: id).keys.contains { columns?.contains($0) ?? true }
        }
        guard !ids.isEmpty else { return true }
        let tabId = tab.id
        // Row ids are positional per page, so a new buffer makes the same ids name other rows.
        let epoch = tabSessionRegistry.session(for: tabId)?.bufferEpoch
        let retry = whenLoading()
        Task { @MainActor [weak self] in
            guard let self else { return }
            let loaded = await self.loadUnloadedValues(tabId: tabId, rowIDs: ids, columns: columns)
            guard loaded, self.tabManager.selectedTabId == tabId,
                  self.tabSessionRegistry.session(for: tabId)?.bufferEpoch == epoch else {
                NSSound.beep()
                return
            }
            retry()
        }
        return false
    }

    // A failure stays in the inspector: an alert per selected row stacked a sheet for every arrow key press.
    func loadInspectorRowValues(tabId: UUID, rowID: RowID) async {
        let inspector = trailingPaneState?.inspector
        let epoch = tabExecution.contentEpoch(for: tabId)
        let hasUnloaded = tabManager.selectedTabId == tabId
            && tabSessionRegistry.tableRows(for: tabId).hasUnloadedValues(rowID)
        // A failure about other rows, or about a row that now has nothing to load, is not this row's.
        if let failure = inspector?.valueReadFailure,
           failure.tabId != tabId || failure.rowID != rowID || failure.contentEpoch != epoch || !hasUnloaded {
            inspector?.valueReadFailure = nil
        }
        guard hasUnloaded else { return }
        let loaded = await loadUnloadedValues(tabId: tabId, rowIDs: [rowID]) { presentation in
            inspector?.valueReadFailure = InspectorValueReadFailure(
                tabId: tabId,
                rowID: rowID,
                contentEpoch: epoch,
                presentation: presentation.offeringRetry()
            )
        }
        if loaded, let failure = inspector?.valueReadFailure, failure.tabId == tabId, failure.rowID == rowID {
            inspector?.valueReadFailure = nil
        }
    }

    @discardableResult
    func loadUnloadedValues(
        tabId: UUID,
        rowIDs: [RowID],
        columns: IndexSet? = nil,
        reportFailure: (@MainActor (ErrorPresentation) -> Void)? = nil
    ) async -> Bool {
        guard let tab = tabManager.tabs.first(where: { $0.id == tabId }) else { return false }
        let tableRows = tabSessionRegistry.tableRows(for: tabId)
        let rows = rowIDs.compactMap { tableRows.unloadedRow(withID: $0) }
        guard !rows.isEmpty else { return true }
        let lease = DriverLeaseOwner()
        guard let reader = unloadedValueReader(for: tab, lease: lease) else { return false }

        let epoch = tabExecution.contentEpoch(for: tabId)
        let resultId = tab.display.activeResultSetId
        let workToken = tabExecution.beginUnclaimedWork(for: tabId)
        defer { tabExecution.endUnclaimedWork(workToken, for: tabId) }

        // Installed as the tab's query task, unless a page load holds it, so Stop cancels the read.
        let outcome = UnloadedValueReadOutcome()
        let readTask = Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                outcome.result = .success(try await self.readUnloadedValues(
                    of: rows, columns: columns, tableColumns: tableRows.columns, reader: reader
                ))
            } catch {
                outcome.result = .failure(error)
            }
        }
        let owner = TabQueryTaskOwner.unclaimedWork(tabId: tabId, token: workToken)
        let ownsStop = !queryTasks.hasTask(for: tabId)
        if ownsStop { installQueryTask(readTask, owner: owner, lease: lease) }
        await withTaskCancellationHandler {
            await readTask.value
        } onCancel: {
            readTask.cancel()
            Task { @MainActor [weak self] in
                guard let self, ownsStop, self.queryTasks.task(for: tabId) == readTask else { return }
                self.cancelQueryTask(for: tabId, delivery: .background)
            }
        }
        if ownsStop { retireQueryTask(owner) }

        let read: UnloadedValueRead
        do {
            guard let result = outcome.result, !readTask.isCancelled else { return false }
            read = try result.get()
        } catch {
            unloadedValuesLog.error("Loading values failed: \(error.publicLogShape, privacy: .public)")
            guard let presentation = ErrorPresentationMapper.presentation(
                for: error,
                title: String(localized: "Couldn't Load the Value")
            ) else { return false }
            if let reportFailure {
                reportFailure(presentation)
            } else {
                AlertHelper.showError(presentation, window: contentWindow) { [connection] action in
                    RecoveryActionPerformer.perform(action, connection: connection)
                }
            }
            return false
        }

        guard tabExecution.isSameContent(epoch, for: tabId),
              tabManager.tabs.first(where: { $0.id == tabId })?.display.activeResultSetId == resultId else {
            return false
        }
        mutateActiveTableRows(for: tabId) { $0.fillUnloaded(read.values) }
        changeManager(forTab: tabId).adoptLoadedValues(read.values)
        inspectorRowSourceRevision &+= 1
        return read.isComplete
    }

    // Reads values without putting them in the grid, for Export Results, which streams them out.
    func unloadedValueFill(for tab: QueryTab) -> UnloadedValueFill? {
        guard let reader = unloadedValueReader(for: tab) else { return nil }
        let tableColumns = tabSessionRegistry.tableRows(for: tab.id).columns
        return { [weak self] rows in
            guard let self else { throw CancellationError() }
            let read = try await self.readUnloadedValues(
                of: rows, columns: nil, tableColumns: tableColumns, reader: reader
            )
            guard read.isComplete else { throw UnloadedValueError.rowsNotFound }
            return read.values
        }
    }

    private func readUnloadedValues(
        of rows: [UnloadedRow],
        columns: IndexSet?,
        tableColumns: [String],
        reader: UnloadedValueReader
    ) async throws -> UnloadedValueRead {
        let pending = rows.compactMap { unloaded -> (row: Row, byteCounts: [Int: Int], columns: [Int])? in
            let wanted = unloaded.columns.keys.filter { columns?.contains($0) ?? true }.sorted()
            return wanted.isEmpty ? nil : (unloaded.row, unloaded.columns, wanted)
        }
        guard !pending.isEmpty else { return UnloadedValueRead() }

        let keyIndices = reader.keyColumns.compactMap { tableColumns.firstIndex(of: $0) }
        guard keyIndices.count == reader.keyColumns.count else { return UnloadedValueRead(isComplete: false) }
        let wanted = Array(Set(pending.flatMap(\.columns))).sorted()

        var requests: [UnloadedValueReader.Request] = []
        var keyByRow: [RowID: [PluginCellValue]] = [:]
        for entry in pending {
            let key = keyIndices.map { storedValue(of: entry.row, column: $0) }
            guard !key.contains(where: \.isNull) else { continue }
            keyByRow[entry.row.id] = key
            let bytes = entry.columns.reduce(0) { $0 + (entry.byteCounts[$1] ?? 0) }
            requests.append(UnloadedValueReader.Request(key: key, byteCount: bytes))
        }

        let fetched = try await reader.read(columns: wanted.map { tableColumns[$0] }, requests: requests)
        var read = UnloadedValueRead()
        for entry in pending {
            guard let key = keyByRow[entry.row.id], let values = fetched[key] else {
                read.isComplete = false
                continue
            }
            for column in entry.columns {
                guard let position = wanted.firstIndex(of: column), position < values.count else { continue }
                read.values[entry.row.id, default: [:]][column] = values[position]
            }
        }
        return read
    }

    func rowsWithUnloadedValues() -> Set<RowID> {
        guard let tabId = tabManager.selectedTab?.id else { return [] }
        return tabSessionRegistry.tableRows(for: tabId).rowIDsWithUnloadedValues
    }

    // The server holds the row under its key as last read, not as a pending edit has it.
    private func storedValue(of row: Row, column: Int) -> PluginCellValue {
        let pendingUpdate = changeManager.pendingUpdate(forRow: row.id)
        if let change = pendingUpdate?.cellChanges.first(where: { $0.columnIndex == column }) {
            return change.oldValue
        }
        return row[column]
    }
}

@MainActor
private final class UnloadedValueReadOutcome {
    var result: Result<UnloadedValueRead, Error>?
}
