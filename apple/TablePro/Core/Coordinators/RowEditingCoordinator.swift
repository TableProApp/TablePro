//
//  RowEditingCoordinator.swift
//  TablePro
//

import Combine
import Foundation
import TableProPluginKit

@MainActor
final class RowEditingCoordinator: ObservableObject {
    unowned let parent: MainContentCoordinator

    // Nothing clears the pending changes until the write returns, so a second Cmd+S in the round trip would commit twice.
    private(set) var isSaveInFlight = false
    // The landing save clears this tab's staged edits and reloads its rows, so nothing may stage there meanwhile.
    private(set) var savingTabId: UUID?

    init(parent: MainContentCoordinator) {
        self.parent = parent
    }

    func beginSaveInFlight(tabId: UUID?) -> Bool {
        guard !isSaveInFlight else { return false }
        parent.objectWillChange.send()
        isSaveInFlight = true
        savingTabId = tabId
        // The write would wait behind the read, whose rows are out of date once it lands.
        if let tabId, parent.tabExecution.isYielding(tabId) {
            parent.supersedeExecution(for: tabId)
        }
        return true
    }

    func endSaveInFlight() {
        parent.objectWillChange.send()
        isSaveInFlight = false
        savingTabId = nil
    }

    func isSaving(tabId: UUID?) -> Bool {
        tabId != nil && savingTabId == tabId
    }

    // A row command selects the row it made. The JSON view reads the selection as "show only these rows".
    private var selectionPointsTheGrid: Bool {
        parent.tabManager.selectedTab?.display.resultsViewMode == .data
    }

    // MARK: - Row Operations

    func addNewRow() {
        guard parent.canEditActiveResult(.insert),
              let (tab, tabIndex) = parent.tabManager.selectedTabAndIndex,
              tab.tableContext.tableName != nil else { return }

        let tabId = tab.id
        // Pre-filled from the schema's account of which columns the server owns; without it an identity gets NULL.
        let tableRows = parent.tabSessionRegistry.tableRows(for: tabId)
        guard tableRows.hasAuthoritativeSchema else { return }

        parent.commitActiveGridEdit()

        let uuidKeys = uuidKeyForms(in: tableRows, tab: tab)
        var addResult: RowOperationsManager.AddNewRowResult?
        parent.mutateActiveTableRows(for: tabId) { rows in
            let result = parent.rowOperations(forTab: tabId).addNewRow(tableRows: &rows, uuidKeyForms: uuidKeys)
            addResult = result
            return result?.delta ?? .none
        }

        guard let result = addResult else { return }

        parent.tabManager.mutate(at: tabIndex) { $0.hasUserInteraction = true }
        selectAndEditInsertedRow(result.rowID, tabId: tabId, skipping: result.prefilledColumns)
    }

    func deleteRows(_ rowIDs: [RowID]) {
        guard parent.canEditActiveResult(.delete),
              let (tab, tabIndex) = parent.tabManager.selectedTabAndIndex,
              !rowIDs.isEmpty else { return }

        let tabId = tab.id
        let model = parent.gridModel(forTab: tabId)
        let displayIndices = Set(rowIDs.compactMap { model.displayIndex(of: $0) })
        let displayCount = model.rowCount

        var deleteResult = RowOperationsManager.DeleteRowsResult(
            nextRowToSelect: -1,
            physicallyRemovedIndices: [],
            delta: .none
        )
        parent.mutateActiveTableRows(for: tabId) { rows in
            let result = parent.rowOperations(forTab: tabId).deleteRows(
                rowIDs,
                selectedDisplayIndices: displayIndices,
                displayCount: displayCount,
                tableRows: &rows
            )
            deleteResult = result
            return result.delta
        }

        guard deleteResult.stagedRowCount > 0 else { return }

        parent.tabManager.mutate(at: tabIndex) { $0.hasUserInteraction = true }
        model.repaintRows(rowIDs)

        guard selectionPointsTheGrid else { return }
        if let next = model.rowID(at: deleteResult.nextRowToSelect) {
            model.selectRows([next])
        } else {
            model.clearSelection()
        }
    }

    func undoRowDeletions(_ rowIDs: [RowID]) {
        guard parent.canEditActiveResult(.delete), let tabId = parent.tabManager.selectedTabId else { return }
        let changeManager = parent.changeManager(forTab: tabId)
        let deleted = rowIDs.filter { changeManager.isRowDeleted($0) }
        guard !deleted.isEmpty else { return }
        changeManager.restoreDeletedRows(deleted)
        parent.existingGridModel(forTab: tabId)?.repaintRows(deleted)
    }

    func duplicateRow(_ rowID: RowID) {
        duplicateRows([rowID])
    }

    func duplicateRows(_ rowIDs: [RowID]) {
        guard parent.canEditActiveResult(.insert),
              let (tab, tabIndex) = parent.tabManager.selectedTabAndIndex,
              tab.tableContext.tableName != nil else { return }

        let tabId = tab.id
        let tableRows = parent.tabSessionRegistry.tableRows(for: tabId)
        let storageIndices = rowIDs.compactMap { tableRows.index(of: $0) }
        guard tableRows.hasAuthoritativeSchema, !storageIndices.isEmpty else { return }
        guard parent.unloadedValuesAreLoaded(rowIDs: rowIDs, retry: { [weak self] in
            self?.duplicateRows(rowIDs)
        }) else { return }

        parent.commitActiveGridEdit()

        let uuidKeys = uuidKeyForms(in: tableRows, tab: tab)
        var duplicated: [RowOperationsManager.AddNewRowResult] = []
        parent.mutateActiveTableRows(for: tabId) { rows in
            let result = parent.rowOperations(forTab: tabId).duplicateRows(
                sourceRowIndices: storageIndices,
                tableRows: &rows,
                uuidKeyForms: uuidKeys
            )
            duplicated = result.rows
            return result.delta
        }

        guard let first = duplicated.first else { return }

        parent.tabManager.mutate(at: tabIndex) { $0.hasUserInteraction = true }
        guard duplicated.count > 1 else {
            selectAndEditInsertedRow(first.rowID, tabId: tabId, skipping: first.prefilledColumns)
            return
        }
        if selectionPointsTheGrid, let model = parent.existingGridModel(forTab: tabId) {
            model.selectRows(duplicated.map(\.rowID))
            model.reveal(rowID: first.rowID)
        }
    }

    // The caret skips a key the row was given a fresh UUID for, so the first keystroke does not replace it.
    private func selectAndEditInsertedRow(_ rowID: RowID, tabId: UUID, skipping prefilled: Set<Int>) {
        guard selectionPointsTheGrid,
              let model = parent.existingGridModel(forTab: tabId),
              let displayRow = model.displayIndex(of: rowID) else { return }
        let row = model.rows.row(withID: rowID)
        let typable = model.columns.columns.filter { model.isColumnWritable($0) && Self.takesTypedText($0, in: row) }
        // Column 0 is where the row starts, not always where it can be typed into: the server may own it.
        guard let column = typable.first(where: { !prefilled.contains($0.dataIndex) }) ?? typable.first ?? model.columns.columns.first,
              let displayColumn = model.columns.displayPosition(of: column.id) else {
            model.selectRows([rowID])
            model.reveal(rowID: rowID)
            return
        }
        model.selectCell(GridCoord(row: displayRow, displayColumn: displayColumn))
        model.reveal(rowID: rowID, columnID: column.id)
        if typable.contains(where: { $0.id == column.id }) {
            model.beginEditing(rowID: rowID, columnID: column.id)
        }
    }

    // The grid's text editor refuses bytes, so a BLOB column would take the caret and open nothing.
    private static func takesTypedText(_ column: DataGridColumn, in row: Row?) -> Bool {
        column.type?.isBlobType != true && row?[column.dataIndex].asBytes == nil
    }

    private func uuidKeyForms(in tableRows: TableRows, tab: QueryTab) -> [Int: UUIDCellForm] {
        let changeManager = parent.changeManager(forTab: tab.id)
        return Self.uuidKeyForms(
            in: tableRows,
            primaryKeyColumns: changeManager.primaryKeyColumns,
            displayFormats: parent.displayFormats(for: tab),
            databaseType: parent.connection.type,
            writer: changeManager.cellWriterSupport,
            isColumnWritable: { changeManager.isColumnWritable($0) }
        )
    }

    // A UUID key the server does not fill; asked of SetValueOptions, so it is skipped wherever Generate UUID is hidden.
    static func uuidKeyForms(
        in tableRows: TableRows,
        primaryKeyColumns: [String],
        displayFormats: [ValueDisplayFormat?],
        databaseType: DatabaseType,
        writer: CellWriterSupport,
        isColumnWritable: (String) -> Bool
    ) -> [Int: UUIDCellForm] {
        let keys = Set(primaryKeyColumns)
        guard writer.acceptsUUIDText, !keys.isEmpty else { return [:] }
        var forms: [Int: UUIDCellForm] = [:]
        for (index, column) in tableRows.columns.enumerated() where keys.contains(column) {
            guard !tableRows.serverAssignsValue(forColumn: column),
                  !tableRows.generatedColumns.contains(column) else { continue }
            let context = SetValueContext(
                columnType: tableRows.editingColumnType(at: index),
                isNullable: tableRows.columnNullable[column] ?? true,
                serverAssignsValue: false,
                isForeignKey: tableRows.columnForeignKeys[column] != nil,
                isWritable: isColumnWritable(column),
                displayFormat: displayFormats[safe: index] ?? nil,
                sampleText: sampleText(atColumn: index, in: tableRows),
                declaredType: tableRows.declaredType(at: index),
                databaseType: databaseType,
                rowIsInserted: true,
                writer: writer
            )
            if let form = SetValueOptions.uuidForm(for: context) {
                forms[index] = form
            }
        }
        return forms
    }

    private static func sampleText(atColumn index: Int, in tableRows: TableRows) -> String? {
        guard index >= 0, index < tableRows.columns.count else { return nil }
        for position in 0..<tableRows.count {
            let value = tableRows.value(at: position, column: index)
            if case .text(let text) = value, value != .columnDefault { return text }
        }
        return nil
    }

    // The next undo step then lands after the typed run, not inside it.
    func endInspectorEditRun() {
        parent.changeManager.endCoalescedUndoRun()
    }

    // By RowID, each row with its own oldValue: a shared one is wrong when a multi-row selection disagrees on the field.
    func stageInspectorFieldEdit(
        columnIndex: Int,
        value: PluginCellValue,
        rowIDs: [RowID],
        continuity: FieldEditContinuity,
        isExpression: Bool = false
    ) {
        stageInspectorEdits(
            valuesByRow: Dictionary(rowIDs.map { ($0, value) }, uniquingKeysWith: { first, _ in first }),
            columnIndex: columnIndex,
            continuity: continuity,
            expressionRowIDs: isExpression ? Set(rowIDs) : []
        )
    }

    // One undo step for all rows.
    func stageInspectorFieldValues(columnIndex: Int, valuesByRow: [RowID: PluginCellValue]) {
        stageInspectorEdits(valuesByRow: valuesByRow, columnIndex: columnIndex, continuity: .discrete)
    }

    // Disagreeing rows get their own values back; absentRowIDs go back to missing, expressionRowIDs back to SQL.
    func revertInspectorFieldEdit(
        columnIndex: Int,
        valuesByRow: [RowID: PluginCellValue],
        absentRowIDs: Set<RowID> = [],
        expressionRowIDs: Set<RowID> = []
    ) {
        stageInspectorEdits(
            valuesByRow: valuesByRow,
            columnIndex: columnIndex,
            continuity: .typing,
            removingFieldFrom: absentRowIDs,
            expressionRowIDs: expressionRowIDs
        )
    }

    // For an engine that tells a missing field from NULL.
    func stageInspectorFieldRemoval(columnIndex: Int, rowIDs: [RowID]) {
        guard parent.changeManager.supportsFieldRemoval else { return }
        stageInspectorEdits(
            valuesByRow: Dictionary(rowIDs.map { ($0, PluginCellValue.null) }, uniquingKeysWith: { first, _ in first }),
            columnIndex: columnIndex,
            continuity: .discrete,
            removingFieldFrom: Set(rowIDs)
        )
    }

    // A load or a landing save replaces the rows, which clears anything staged on them meanwhile.
    func holdInspectorRows(tabId: UUID, columnIndex: Int, rowIDs: [RowID]) -> InspectorDetachedTarget? {
        guard !rowIDs.isEmpty, let tab = parent.tabManager.tabs.first(where: { $0.id == tabId }),
              !isSaving(tabId: tabId), !parent.tabExecution.isLocked(tabId) else { return nil }
        let tableRows = parent.tabSessionRegistry.tableRows(for: tabId)
        guard tableRows.columns.indices.contains(columnIndex) else { return nil }
        let changeManager = parent.changeManager(forTab: tabId)
        var rowsAsRead: [[PluginCellValue]] = []
        rowsAsRead.reserveCapacity(rowIDs.count)
        for rowID in rowIDs {
            guard let storageRow = tableRows.index(of: rowID), !changeManager.isRowDeleted(rowID),
                  let materialized = tableRows.materializedRow(at: storageRow) else { return nil }
            // As read, so staged edits keep the hold; an inserted row's id names it alone.
            let current = Array(materialized.values)
            rowsAsRead.append(
                rowID.isInserted ? [] : changeManager.pending.imageAsRead(ofRow: rowID, current: current, absentColumns: []).row
            )
        }
        return InspectorDetachedTarget(
            tabId: tabId,
            columnIndex: columnIndex,
            columnName: tableRows.columns[columnIndex],
            rowIDs: rowIDs,
            rowsAsRead: rowsAsRead,
            origin: ValueEditOrigin(table: tab.valueEditTable, columns: tableRows.columns)
        )
    }

    // A reload hands row ids out by position, so each record is found again by its key, or on a table without one by
    // every value it was read with.
    func relocateInspectorRows(_ target: InspectorDetachedTarget) -> InspectorDetachedTarget? {
        guard let tab = parent.tabManager.tabs.first(where: { $0.id == target.tabId }) else { return nil }
        let tableRows = parent.tabSessionRegistry.tableRows(for: target.tabId)
        guard ValueEditOrigin(table: tab.valueEditTable, columns: tableRows.columns) == target.origin,
              let columnIndex = tableRows.columns.firstIndex(of: target.columnName) else { return nil }
        let keyColumns = parent.changeManager(forTab: target.tabId).primaryKeyColumns.compactMap {
            tableRows.columns.firstIndex(of: $0)
        }
        var rowIDs: [RowID] = []
        for (rowID, asRead) in zip(target.rowIDs, target.rowsAsRead) {
            switch ValueEditRowLocator.locate(
                rowID: rowID,
                values: ContiguousArray(asRead),
                in: tableRows,
                keyColumns: keyColumns
            ) {
            case .unchanged:
                rowIDs.append(rowID)
            case .moved(let row):
                rowIDs.append(row.id)
            case .gone:
                return nil
            }
        }
        return holdInspectorRows(tabId: target.tabId, columnIndex: columnIndex, rowIDs: rowIDs)
    }

    func inspectorStagingAvailability(tabId: UUID) -> InspectorStagingAvailability {
        guard parent.tabManager.tabs.contains(where: { $0.id == tabId }) else { return .gone }
        return isSaving(tabId: tabId) || parent.tabExecution.isLocked(tabId) ? .busy : .open
    }

    // Read from the target's own tab: the selected one may be another table with other column types.
    func stageDetachedInspectorEdit(_ text: String, to target: InspectorDetachedTarget) {
        let tableRows = parent.tabSessionRegistry.tableRows(for: target.tabId)
        let columnIndex = target.columnIndex
        let value: PluginCellValue
        let isExpression: Bool
        if let typed = CellEntry.typed(
            text,
            columnType: tableRows.editingColumnType(at: columnIndex),
            databaseType: parent.connection.type,
            writer: parent.changeManager(forTab: target.tabId).cellWriterSupport
        ) {
            value = typed.value
            isExpression = typed.isExpression
        } else if let entered = tableRows.enteredValue(text, forColumn: columnIndex) {
            value = entered
            isExpression = false
        } else {
            return
        }
        // A value window stages once per close or Command-S, so each is its own undo step.
        stageInspectorEdits(
            valuesByRow: Dictionary(target.rowIDs.map { ($0, value) }, uniquingKeysWith: { first, _ in first }),
            columnIndex: columnIndex,
            continuity: .discrete,
            expressionRowIDs: isExpression ? Set(target.rowIDs) : [],
            inTab: target.tabId
        )
    }

    private func stageInspectorEdits(
        valuesByRow: [RowID: PluginCellValue],
        columnIndex: Int,
        continuity: FieldEditContinuity,
        removingFieldFrom removedRowIDs: Set<RowID> = [],
        expressionRowIDs: Set<RowID> = [],
        inTab targetTabId: UUID? = nil
    ) {
        if continuity == .discrete {
            endInspectorEditRun()
        }
        let located: (tab: QueryTab, index: Int)?
        if let targetTabId {
            located = parent.tabManager.tabs.firstIndex { $0.id == targetTabId }.map { (parent.tabManager.tabs[$0], $0) }
        } else {
            located = parent.tabManager.selectedTabAndIndex
        }
        guard let (tab, tabIndex) = located, !isSaving(tabId: tab.id), !valuesByRow.isEmpty else { return }
        let tabId = tab.id
        let changeManager = parent.changeManager(forTab: tabId)
        let tableRows = parent.tabSessionRegistry.tableRows(for: tabId)
        guard tableRows.columns.indices.contains(columnIndex) else { return }
        let columnName = tableRows.columns[columnIndex]
        // Checked before touching rows: a server-owned column is refused later, so the grid would show a value nothing writes.
        guard changeManager.isColumnWritable(columnName) else { return }

        var edits: [(row: Int, column: Int, value: PluginCellValue)] = []
        var removedCells: Set<CellPosition> = []
        changeManager.recordAsOneAction {
            for (rowID, value) in valuesByRow {
                guard let storageRow = tableRows.index(of: rowID),
                      let row = tableRows.materializedRow(at: storageRow) else { continue }
                guard tableRows.unloadedByteCount(rowID, column: columnIndex) == nil else { continue }
                let values = Array(row.values)
                let removesField = removedRowIDs.contains(rowID) && changeManager.supportsFieldRemoval
                let absence = FieldAbsence(
                    wasAbsent: tableRows.isAbsent(rowID, column: columnIndex), isAbsent: removesField,
                    originalRow: tableRows.absentColumns(of: rowID)
                )
                let isExpression = expressionRowIDs.contains(rowID) && !removesField
                let wasExpression = changeManager.isExpression(rowID: rowID, columnIndex: columnIndex)
                guard values.indices.contains(columnIndex),
                      values[columnIndex] != value || absence.wasAbsent != absence.isAbsent
                        || wasExpression != isExpression else { continue }
                if continuity == .typing {
                    changeManager.recordTypedCellChange(
                        rowID: rowID,
                        columnIndex: columnIndex,
                        columnName: columnName,
                        oldValue: values[columnIndex],
                        newValue: value,
                        originalRow: values,
                        absence: absence,
                        isExpression: isExpression
                    )
                } else {
                    changeManager.recordCellChange(
                        rowID: rowID,
                        columnIndex: columnIndex,
                        columnName: columnName,
                        oldValue: values[columnIndex],
                        newValue: value,
                        originalRow: values,
                        absence: absence,
                        isExpression: isExpression
                    )
                }
                edits.append((row: storageRow, column: columnIndex, value: value))
                if removesField {
                    removedCells.insert(CellPosition(row: storageRow, column: columnIndex))
                }
            }
        }
        guard !edits.isEmpty else { return }

        parent.mutateActiveTableRows(for: tabId) { rows in rows.editMany(edits, absentCells: removedCells) }
        parent.tabManager.mutate(at: tabIndex) { $0.hasUserInteraction = true }
        parent.inspectorRowContentChanged.send()
    }

    // One user command, one undo step named for it; the buffer write reaches the grid as one delta.
    func commitGridEdits(_ resolved: [DataGridResolvedEdit], actionName: String, tabId: UUID) -> Bool {
        let changeManager = parent.changeManager(forTab: tabId)
        let tableRows = parent.tabSessionRegistry.tableRows(for: tabId)
        var edits: [(row: Int, column: Int, value: PluginCellValue)] = []
        var removedCells: Set<CellPosition> = []
        changeManager.recordAsOneAction {
            for edit in resolved {
                guard let storageRow = tableRows.index(of: edit.rowID) else { continue }
                changeManager.recordCellChange(
                    rowID: edit.rowID,
                    columnIndex: edit.dataIndex,
                    columnName: edit.columnName,
                    oldValue: edit.oldValue,
                    newValue: edit.newValue,
                    originalRow: edit.originalRow,
                    absence: edit.absence,
                    isExpression: edit.isExpression
                )
                edits.append((row: storageRow, column: edit.dataIndex, value: edit.newValue))
                if edit.absence.isAbsent {
                    removedCells.insert(CellPosition(row: storageRow, column: edit.dataIndex))
                }
            }
        }
        guard !edits.isEmpty else { return false }
        changeManager.undoManagerProvider?()?.setActionName(actionName)
        parent.mutateActiveTableRows(for: tabId) { rows in rows.editMany(edits, absentCells: removedCells) }
        parent.tabManager.mutate(tabId: tabId) { $0.hasUserInteraction = true }
        return true
    }

    func handleUndoResult(_ result: UndoResult, tabId: UUID) {
        guard let tabIndex = parent.tabManager.tabs.firstIndex(where: { $0.id == tabId }) else { return }

        var application = RowOperationsManager.UndoApplicationResult(clearsSelection: false, delta: .none)
        parent.mutateActiveTableRows(for: tabId) { rows in
            let applied = parent.rowOperations(forTab: tabId).applyUndoResult(result, tableRows: &rows)
            application = applied
            return applied.delta
        }

        let model = parent.existingGridModel(forTab: tabId)
        if application.clearsSelection {
            model?.clearSelection()
        }

        parent.tabManager.mutate(at: tabIndex) { $0.hasUserInteraction = true }
        // Undoing a command over many cells runs one step per cell, so a step repaints only its own rows.
        model?.repaintRows(Self.rowIDs(touchedBy: result.action))
        // The inspector reads its fields from the rows this rewrote, and nothing else it watches moves on an undo.
        parent.gridDisplayRevision &+= 1
    }

    // A step moves the pending marks of the rows it names and of no other row.
    static func rowIDs(touchedBy action: UndoAction) -> [RowID] {
        switch action {
        case .cellEdit(let rowID, _, _, _, _, _, _, _), .rowInsertion(let rowID, _), .rowDeletion(let rowID, _, _):
            return [rowID]
        case .batchRowDeletion(let rows, _):
            return rows.map { $0.rowID }
        case .batchRowInsertion(let rows, _, _, _, _):
            return rows.map { $0.rowID }
        }
    }

    func copyRowsToClipboard(_ rowIDs: [RowID], includeHeaders: Bool = false) {
        guard let (tab, _) = parent.tabManager.selectedTabAndIndex, !rowIDs.isEmpty else { return }
        guard parent.unloadedValuesAreLoaded(rowIDs: rowIDs, whenLoading: {
            GridRowsCopy.whenLoaded { [weak self] in
                self?.copyRowsToClipboard(rowIDs, includeHeaders: includeHeaders)
            }
        }) else { return }
        parent.rowOperations(forTab: tab.id).copyRowsToClipboard(
            rowIDs,
            tableRows: parent.tabSessionRegistry.tableRows(for: tab.id),
            includeHeaders: includeHeaders,
            visibleColumnIndices: presentedColumnIndices(tabId: tab.id)
        )
    }

    func copyRowsAsJson(_ rowIDs: [RowID]) {
        guard let (tab, _) = parent.tabManager.selectedTabAndIndex, !rowIDs.isEmpty else { return }
        guard parent.unloadedValuesAreLoaded(rowIDs: rowIDs, whenLoading: {
            GridRowsCopy.whenLoaded { [weak self] in self?.copyRowsAsJson(rowIDs) }
        }) else { return }
        let model = parent.gridModel(forTab: tab.id)
        let tableRows = parent.tabSessionRegistry.tableRows(for: tab.id)
        let copied = GridCopySnapshot(
            tableRows: tableRows,
            rowIDs: rowIDs.compactMap { id in model.displayIndex(of: id).map { (id, $0) } }.sorted { $0.1 < $1.1 }.map(\.0),
            projection: VisibleColumnProjection(indices: presentedColumnIndices(tabId: tab.id)),
            includeHeaders: false,
            expressionColumns: [:],
            defaultedCells: parent.changeManager(forTab: tab.id).defaultedCells(in: tableRows)
        )
        GridRowsCopy.write(rowCount: copied.rowIDs.count, building: { copied.json() }, commit: {
            ClipboardService.shared.writeText($0)
        })
    }

    // The columns the grid presents, in its order: hidden ones go, moved ones follow.
    private func presentedColumnIndices(tabId: UUID) -> [Int] {
        parent.gridModel(forTab: tabId).columns.columns.map(\.dataIndex)
    }

    func pasteRows() {
        guard parent.canEditActiveResult(.insert),
              let (tab, tabIndex) = parent.tabManager.selectedTabAndIndex,
              tab.tabType == .table else { return }

        let tabId = tab.id
        // Pasted rows hand the server-owned columns back to it, which only the schema names, so this waits for it.
        let tableRows = parent.tabSessionRegistry.tableRows(for: tabId)
        guard tableRows.hasAuthoritativeSchema else { return }
        let columns = tableRows.columns
        let uuidKeys = uuidKeyForms(in: tableRows, tab: tab)

        var pasteResult = RowOperationsManager.PasteRowsResult(pastedRows: [], delta: .none)
        parent.mutateActiveTableRows(for: tabId) { rows in
            let result = parent.rowOperations(forTab: tabId).pasteRowsFromClipboard(
                columns: columns,
                primaryKeyColumns: parent.changeManager(forTab: tabId).primaryKeyColumns,
                tableRows: &rows,
                uuidKeyForms: uuidKeys
            )
            pasteResult = result
            return result.delta
        }

        guard !pasteResult.pastedRows.isEmpty else { return }

        parent.tabManager.mutate(at: tabIndex) { $0.hasUserInteraction = true }
        if selectionPointsTheGrid {
            parent.existingGridModel(forTab: tabId)?.selectRows(pasteResult.pastedRows.map(\.rowID))
        }
    }
}

extension RowEditingCoordinator: InspectorDetachedStaging {}
