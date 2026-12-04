import AppKit
import Foundation
import os
import TableProPluginKit

@MainActor
final class RowOperationsManager {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "RowOperationsManager")

    static let maxClipboardRows = 50_000

    struct AddNewRowResult {
        let rowID: RowID
        let values: [PluginCellValue]
        let delta: Delta
        // Key columns given a fresh UUID, which the caret skips.
        var prefilledColumns: Set<Int> = []
    }

    struct DeleteRowsResult {
        let nextRowToSelect: Int
        let physicallyRemovedIndices: [Int]
        let delta: Delta
        var stagedRowCount: Int = 0
    }

    struct PastedRowInfo {
        let rowID: RowID
        let values: [PluginCellValue]
    }

    struct PasteRowsResult {
        let pastedRows: [PastedRowInfo]
        let delta: Delta
    }

    struct UndoApplicationResult {
        let clearsSelection: Bool
        let delta: Delta
    }

    private let changeManager: DataChangeManager

    init(changeManager: DataChangeManager) {
        self.changeManager = changeManager
    }

    // On engines that tell missing from NULL, non-default fields start missing; unfilled UUID keys get a fresh UUID, not NULL.
    func addNewRow(tableRows: inout TableRows, uuidKeyForms: [Int: UUIDCellForm] = [:]) -> AddNewRowResult? {
        var newRowValues: [PluginCellValue] = []
        var absentColumns: Set<Int> = []
        var defaultColumns: Set<Int> = []
        var prefilled: Set<Int> = []
        for (index, column) in tableRows.columns.enumerated() {
            if tableRows.generatedColumns.contains(column) || tableRows.serverAssignsValue(forColumn: column) {
                newRowValues.append(.columnDefault)
                defaultColumns.insert(index)
            } else if let form = uuidKeyForms[index] {
                newRowValues.append(Self.freshUUID(form))
                prefilled.insert(index)
            } else {
                newRowValues.append(.null)
                if changeManager.supportsFieldRemoval { absentColumns.insert(index) }
            }
        }
        return appendInsertedRow(
            values: newRowValues,
            absentColumns: absentColumns,
            expressionColumns: defaultColumns,
            prefilledColumns: prefilled,
            to: &tableRows
        )
    }

    func duplicateRow(
        sourceRowIndex: Int,
        tableRows: inout TableRows,
        uuidKeyForms: [Int: UUIDCellForm] = [:]
    ) -> AddNewRowResult? {
        duplicateRows(sourceRowIndices: [sourceRowIndex], tableRows: &tableRows, uuidKeyForms: uuidKeyForms).rows.first
    }

    struct DuplicateRowsResult {
        let rows: [AddNewRowResult]
        let delta: Delta
    }

    // Every copy is one undo step, as a paste of many rows is.
    func duplicateRows(
        sourceRowIndices: [Int],
        tableRows: inout TableRows,
        uuidKeyForms: [Int: UUIDCellForm] = [:]
    ) -> DuplicateRowsResult {
        let firstIndex = tableRows.count
        var results: [AddNewRowResult] = []
        var recorded: [DataChangeManager.InsertedRow] = []
        for sourceRowIndex in sourceRowIndices where sourceRowIndex >= 0 && sourceRowIndex < firstIndex {
            guard let sourceRow = tableRows.materializedRow(at: sourceRowIndex) else { continue }
            let copy = duplicatedRow(of: sourceRow, in: tableRows, uuidKeyForms: uuidKeyForms)
            let rowID = RowID.inserted(UUID())
            let storageIndex = tableRows.count
            let delta = tableRows.appendInsertedRow(id: rowID, values: copy.values, absentColumns: copy.absentColumns)
            recorded.append(DataChangeManager.InsertedRow(
                location: InsertedRowLocation(rowID: rowID, storageIndex: storageIndex),
                values: copy.values, absentColumns: copy.absentColumns, expressionColumns: copy.expressionColumns
            ))
            results.append(AddNewRowResult(
                rowID: rowID, values: copy.values, delta: delta, prefilledColumns: copy.prefilledColumns
            ))
        }
        changeManager.recordBatchRowInsertion(rows: recorded)
        let delta: Delta = results.isEmpty ? .none : .rowsInserted(IndexSet(integersIn: firstIndex..<tableRows.count))
        return DuplicateRowsResult(rows: results, delta: delta)
    }

    // A pending source row keeps its staged SQL, so a copy of now() is now() again, not the text.
    private func duplicatedRow(
        of source: Row,
        in tableRows: TableRows,
        uuidKeyForms: [Int: UUIDCellForm]
    ) -> RowCopy {
        var newValues = Array(source.values)
        var absentColumns = tableRows.absentColumns(of: source.id)
        var expressionColumns = changeManager.expressionColumns(forRow: source.id).filter { $0 < newValues.count }
        var prefilled: Set<Int> = []

        // An identity column isn't always the primary key, and the server rejects a copied identity value.
        let resetColumns = changeManager.primaryKeyColumns
            + Array(tableRows.generatedColumns)
            + Array(tableRows.columnIdentity.keys)
        for resetColumn in resetColumns {
            if let index = tableRows.columns.firstIndex(of: resetColumn), index < newValues.count {
                absentColumns.remove(index)
                if let form = uuidKeyForms[index] {
                    newValues[index] = Self.freshUUID(form)
                    prefilled.insert(index)
                    expressionColumns.remove(index)
                } else {
                    newValues[index] = .columnDefault
                    expressionColumns.insert(index)
                }
            }
        }
        return RowCopy(
            values: newValues, absentColumns: absentColumns, expressionColumns: expressionColumns, prefilledColumns: prefilled
        )
    }

    private struct RowCopy {
        let values: [PluginCellValue]
        let absentColumns: Set<Int>
        let expressionColumns: Set<Int>
        let prefilledColumns: Set<Int>
    }

    private static func freshUUID(_ form: UUIDCellForm) -> PluginCellValue {
        form.value(for: UUIDValueGenerator.shared.make(.v4))
    }

    private func appendInsertedRow(
        values: [PluginCellValue],
        absentColumns: Set<Int>,
        expressionColumns: Set<Int> = [],
        prefilledColumns: Set<Int> = [],
        to tableRows: inout TableRows
    ) -> AddNewRowResult {
        let rowID = RowID.inserted(UUID())
        let delta = tableRows.appendInsertedRow(id: rowID, values: values, absentColumns: absentColumns)
        changeManager.recordRowInsertion(
            rowID: rowID, values: values, absentColumns: absentColumns, expressionColumns: expressionColumns
        )
        return AddNewRowResult(rowID: rowID, values: values, delta: delta, prefilledColumns: prefilledColumns)
    }

    // `selectedDisplayIndices` and `displayCount` only place the row selected afterwards.
    func deleteRows(
        _ rowIDs: [RowID],
        selectedDisplayIndices: Set<Int>,
        displayCount displayCountBefore: Int,
        tableRows: inout TableRows
    ) -> DeleteRowsResult {
        guard !rowIDs.isEmpty else {
            return DeleteRowsResult(nextRowToSelect: -1, physicallyRemovedIndices: [], delta: .none)
        }

        var insertedRowsToRemove: [InsertedRowLocation] = []
        var existingRowsToDelete: [(rowID: RowID, originalRow: [PluginCellValue])] = []
        var deletedAbsentColumns: [RowID: Set<Int>] = [:]

        let storageIndices = Set(rowIDs.compactMap { tableRows.index(of: $0) })
        for storageIndex in storageIndices.sorted(by: >) {
            guard let row = tableRows.materializedRow(at: storageIndex) else { continue }
            if row.id.isInserted {
                insertedRowsToRemove.append(InsertedRowLocation(rowID: row.id, storageIndex: storageIndex))
            } else if !changeManager.isRowDeleted(row.id) {
                existingRowsToDelete.append((rowID: row.id, originalRow: Array(row.values)))
                let absent = tableRows.absentColumns(of: row.id)
                if !absent.isEmpty {
                    deletedAbsentColumns[row.id] = absent
                }
            }
        }

        var delta: Delta = .none
        if !insertedRowsToRemove.isEmpty {
            delta = tableRows.remove(at: IndexSet(insertedRowsToRemove.map(\.storageIndex)))
            changeManager.undoBatchRowInsertion(rows: insertedRowsToRemove)
        }

        if !existingRowsToDelete.isEmpty {
            changeManager.recordBatchRowDeletion(rows: existingRowsToDelete, absentColumns: deletedAbsentColumns)
        }

        return DeleteRowsResult(
            nextRowToSelect: Self.nextRowToSelect(
                afterDeleting: selectedDisplayIndices,
                removedCount: insertedRowsToRemove.count,
                displayCountAfter: displayCountBefore - insertedRowsToRemove.count
            ),
            physicallyRemovedIndices: insertedRowsToRemove.map(\.storageIndex),
            delta: delta,
            stagedRowCount: insertedRowsToRemove.count + existingRowsToDelete.count
        )
    }

    private static func nextRowToSelect(
        afterDeleting selectedIndices: Set<Int>,
        removedCount: Int,
        displayCountAfter: Int
    ) -> Int {
        let minSelectedRow = selectedIndices.min() ?? 0
        let adjustedMaxRow = (selectedIndices.max() ?? 0) - removedCount
        if adjustedMaxRow + 1 < displayCountAfter {
            return adjustedMaxRow + 1
        }
        if minSelectedRow > 0 {
            return minSelectedRow - 1
        }
        return displayCountAfter > 0 ? 0 : -1
    }

    func applyUndoResult(_ result: UndoResult, tableRows: inout TableRows) -> UndoApplicationResult {
        switch result.action {
        case .cellEdit(let rowID, let columnIndex, _, let previousValue, _, _, let absence, _):
            guard let storageRow = tableRows.index(of: rowID) else {
                return UndoApplicationResult(clearsSelection: false, delta: .none)
            }
            let delta = tableRows.edit(
                row: storageRow, column: columnIndex, value: previousValue, isAbsent: absence.wasAbsent
            )
            return UndoApplicationResult(clearsSelection: false, delta: delta)

        case .rowInsertion(let rowID, _):
            if result.needsRowRemoval {
                let delta = tableRows.remove(rowIDs: [rowID])
                guard delta != .none else {
                    return UndoApplicationResult(clearsSelection: false, delta: .none)
                }
                return UndoApplicationResult(clearsSelection: true, delta: delta)
            }
            if result.needsRowRestore {
                let values = result.restoreRow
                    ?? [PluginCellValue](repeating: .null, count: tableRows.columns.count)
                let delta = tableRows.appendInsertedRow(
                    id: rowID, values: values, absentColumns: result.restoreAbsentColumns
                )
                return UndoApplicationResult(clearsSelection: false, delta: delta)
            }
            return UndoApplicationResult(clearsSelection: false, delta: .none)

        case .rowDeletion, .batchRowDeletion:
            return UndoApplicationResult(clearsSelection: false, delta: result.delta)

        case .batchRowInsertion(let rows, let rowValues, let rowAbsentColumns, _):
            if result.needsRowRemoval {
                let delta = tableRows.remove(rowIDs: Set(rows.map(\.rowID)))
                return UndoApplicationResult(clearsSelection: false, delta: delta)
            }
            if result.needsRowRestore {
                return UndoApplicationResult(
                    clearsSelection: false,
                    delta: restoreInsertedRows(
                        rows, values: rowValues, absentColumns: rowAbsentColumns, into: &tableRows
                    )
                )
            }
            return UndoApplicationResult(clearsSelection: false, delta: .none)
        }
    }

    private func restoreInsertedRows(
        _ rows: [InsertedRowLocation],
        values rowValues: [[PluginCellValue]],
        absentColumns rowAbsentColumns: [Set<Int>],
        into tableRows: inout TableRows
    ) -> Delta {
        var insertedIndices = IndexSet()
        let ascending = zip(rows, rowValues).enumerated()
            .map { (location: $0.element.0, values: $0.element.1, absent: rowAbsentColumns[safe: $0.offset] ?? []) }
            .sorted { $0.location.storageIndex < $1.location.storageIndex }
        for restored in ascending {
            let index = min(restored.location.storageIndex, tableRows.count)
            guard tableRows.insertInsertedRow(
                at: index, id: restored.location.rowID, values: restored.values, absentColumns: restored.absent
            ) != .none else {
                continue
            }
            insertedIndices.insert(index)
        }
        return insertedIndices.isEmpty ? .none : .rowsInserted(insertedIndices)
    }

    // `rowIDs` come in the order the grid shows them.
    func copyRowsToClipboard(
        _ rowIDs: [RowID],
        tableRows: TableRows,
        includeHeaders: Bool = false,
        visibleColumnIndices: [Int]? = nil
    ) {
        guard !rowIDs.isEmpty else { return }

        let totalSelected = rowIDs.count
        let isTruncated = totalSelected > Self.maxClipboardRows

        if isTruncated {
            Self.logger.warning(
                "Clipboard copy truncated: \(totalSelected) rows selected, capping at \(Self.maxClipboardRows)"
            )
        }

        let idsToCopy = isTruncated ? Array(rowIDs.prefix(Self.maxClipboardRows)) : rowIDs

        let projection = VisibleColumnProjection(indices: visibleColumnIndices)
        let columns = projection.columns(tableRows.columns)
        let estimatedRowLength = max(columns.count, 1) * 12
        var result = ""
        result.reserveCapacity(idsToCopy.count * estimatedRowLength)
        var copiedRows: [Row] = []
        copiedRows.reserveCapacity(idsToCopy.count)

        if includeHeaders, !columns.isEmpty {
            for (colIdx, col) in columns.enumerated() {
                if colIdx > 0 { result.append("\t") }
                result.append(col)
            }
        }

        for rowID in idsToCopy {
            guard let row = tableRows.row(withID: rowID) else { continue }
            if !result.isEmpty { result.append("\n") }
            copiedRows.append(row)
            for (colIdx, cell) in projection.values(Array(row.values)).enumerated() {
                if colIdx > 0 { result.append("\t") }
                switch cell {
                case .null:
                    result.append("NULL")
                case .text(let s):
                    result.append(s)
                case .bytes(let data):
                    result.append(BlobFormattingService.shared.format(data, for: .copy) ?? "")
                }
            }
        }

        if isTruncated {
            result.append("\n(truncated, showing first \(Self.maxClipboardRows) of \(totalSelected) rows)")
        }

        let payload = GridRowsClipboardPayload(
            columns: columns,
            copying: copiedRows,
            absentColumns: copiedRows.map { tableRows.absentColumns(of: $0.id) },
            expressionColumns: copiedRows.map { changeManager.expressionColumns(forRow: $0.id) },
            projection: projection
        )
        ClipboardService.shared.writeRows(tsv: result, html: nil, gridRows: payload)
    }

    func pasteRowsFromClipboard(
        columns: [String],
        primaryKeyColumns: [String],
        tableRows: inout TableRows,
        uuidKeyForms: [Int: UUIDCellForm] = [:],
        clipboard: ClipboardProvider? = nil,
        parser: RowDataParser? = nil
    ) -> PasteRowsResult {
        let clipboardProvider = clipboard ?? ClipboardService.shared
        let schema = TableSchema(
            columns: columns,
            primaryKeyColumns: primaryKeyColumns
        )

        let keepsMissingFields = changeManager.supportsFieldRemoval
        if parser == nil, let payload = clipboardProvider.readGridRows() {
            let parsedRows = Self.reconcileStructuredRows(
                payload, schema: schema, keepsMissingFields: keepsMissingFields
            )
            return insertParsedRows(
                parsedRows, primaryKeyColumns: primaryKeyColumns, uuidKeyForms: uuidKeyForms, into: &tableRows
            )
        }

        guard let clipboardText = clipboardProvider.readText() else {
            return PasteRowsResult(pastedRows: [], delta: .none)
        }

        if parser == nil, let cells = clipboardProvider.readGridCells(), cells.text == clipboardText {
            guard let parsedRows = Self.readingCopiedHex(
                Self.rows(fromCopiedCells: cells, schema: schema, tableRows: tableRows), tableRows: tableRows
            ) else {
                return PasteRowsResult(pastedRows: [], delta: .none)
            }
            return insertParsedRows(
                keepsMissingFields ? parsedRows.map(Self.nullsAsMissingFields) : parsedRows,
                primaryKeyColumns: primaryKeyColumns,
                uuidKeyForms: uuidKeyForms,
                into: &tableRows
            )
        }

        let rowParser = parser ?? Self.detectParser(for: clipboardText)
        let parseResult = rowParser.parse(clipboardText, schema: schema)

        switch parseResult {
        case .success(let parsedRows):
            let unfilled = Self.unfilledCellValues(columns: columns, primaryKeyColumns: primaryKeyColumns, tableRows: tableRows)
            let filled = parsedRows.map { Self.fillingBlankCells($0, with: unfilled) }
            guard let filled = Self.readingCopiedHex(filled, tableRows: tableRows) else {
                return PasteRowsResult(pastedRows: [], delta: .none)
            }
            return insertParsedRows(
                keepsMissingFields ? filled.map(Self.nullsAsMissingFields) : filled,
                primaryKeyColumns: primaryKeyColumns,
                uuidKeyForms: uuidKeyForms,
                into: &tableRows
            )

        case .failure(let error):
            Self.logger.warning("Paste failed: \(error.localizedDescription)")
            return PasteRowsResult(pastedRows: [], delta: .none)
        }
    }

    // On engines that tell missing from NULL, a column the copy didn't carry is a field the pasted row lacks too.
    private static func reconcileStructuredRows(
        _ payload: GridRowsClipboardPayload,
        schema: TableSchema,
        keepsMissingFields: Bool
    ) -> [ParsedRow] {
        let sourceForDestination = sourceColumnIndices(from: payload.columns, to: schema.columns)

        return payload.rows.enumerated().map { index, row in
            let sourceAbsent = payload.absentCells?[index] ?? []
            let sourceExpressions = payload.expressionCells?[index] ?? []
            var absentColumns: Set<Int> = []
            var expressionColumns: Set<Int> = []
            let values: [PluginCellValue] = sourceForDestination.enumerated().map { destination, sourceIndex in
                guard let sourceIndex, sourceIndex < row.count else {
                    if keepsMissingFields { absentColumns.insert(destination) }
                    return .null
                }
                if keepsMissingFields, sourceAbsent.contains(sourceIndex) { absentColumns.insert(destination) }
                if sourceExpressions.contains(sourceIndex), case .text = row[sourceIndex] {
                    expressionColumns.insert(destination)
                }
                return row[sourceIndex]
            }

            return ParsedRow(
                values: values,
                sourceLineNumber: index + 1,
                absentColumns: absentColumns,
                expressionColumns: expressionColumns.subtracting(absentColumns)
            )
        }
    }

    // Field by field, so a value holding a tab or line break stays one value, NULL stays NULL and SQL stays SQL.
    private static func rows(
        fromCopiedCells cells: GridCellsClipboardPayload,
        schema: TableSchema,
        tableRows: TableRows
    ) -> [ParsedRow] {
        cells.fields.enumerated().map { index, fields in
            let marked = cells.expressionFields?[index] ?? []
            var expressionColumns: Set<Int> = []
            let values: [PluginCellValue] = (0..<schema.columnCount).map { column in
                guard column < fields.count, let text = fields[column] else { return .null }
                if marked.contains(column) {
                    expressionColumns.insert(column)
                    return .text(text)
                }
                return .entered(text, columnType: tableRows.editingColumnType(at: column))
            }
            return ParsedRow(values: values, sourceLineNumber: index + 1, expressionColumns: expressionColumns)
        }
    }

    // A copy writes bytes as `0x` hex, so a binary column takes back the bytes it spells. A `0x` field that is not hex,
    // such as a copy cut short with `…`, refuses the paste, as it refuses a cell paste.
    private static func readingCopiedHex(_ rows: [ParsedRow], tableRows: TableRows) -> [ParsedRow]? {
        var read: [ParsedRow] = []
        read.reserveCapacity(rows.count)
        for row in rows {
            var values = row.values
            for index in values.indices where !row.expressionColumns.contains(index) {
                guard case .text(let text) = values[index], BlobFormattingService.hasHexPrefix(text),
                      tableRows.editingColumnType(at: index)?.isBlobType == true else { continue }
                guard let bytes = BlobFormattingService.shared.bytes(fromPrefixedHex: text) else {
                    logger.warning("Paste refused: a binary column's field is not hex after 0x")
                    return nil
                }
                values[index] = .bytes(bytes)
            }
            read.append(ParsedRow(
                values: values,
                sourceLineNumber: row.sourceLineNumber,
                absentColumns: row.absentColumns,
                expressionColumns: row.expressionColumns,
                blankColumns: row.blankColumns
            ))
        }
        return read
    }

    // A blank cell of pasted text was left unfilled, so it takes what a new row's cell does: the server's value where
    // the column has a default, else NULL. A NOT NULL text column with no default takes the empty string it can hold,
    // except a key, which an empty string would not name.
    private static func unfilledCellValues(
        columns: [String],
        primaryKeyColumns: [String],
        tableRows: TableRows
    ) -> (values: [PluginCellValue], defaults: Set<Int>) {
        var defaults: Set<Int> = []
        let values = columns.enumerated().map { position, name -> PluginCellValue in
            guard let index = tableRows.columns.firstIndex(of: name) else { return .null }
            if tableRows.generatedColumns.contains(name) || tableRows.serverAssignsValue(forColumn: name) {
                defaults.insert(position)
                return .columnDefault
            }
            if tableRows.refusesNull(columnAt: index), tableRows.editingColumnType(at: index)?.hasEmptyValue == true,
               !primaryKeyColumns.contains(name) {
                return .text("")
            }
            return .null
        }
        return (values, defaults)
    }

    private static func fillingBlankCells(
        _ row: ParsedRow,
        with unfilled: (values: [PluginCellValue], defaults: Set<Int>)
    ) -> ParsedRow {
        guard !row.blankColumns.isEmpty else { return row }
        var values = row.values
        var expressionColumns = row.expressionColumns
        for index in row.blankColumns where index < values.count && index < unfilled.values.count {
            values[index] = unfilled.values[index]
            if unfilled.defaults.contains(index) { expressionColumns.insert(index) }
        }
        var filled = ParsedRow(values: values, sourceLineNumber: row.sourceLineNumber)
        filled.absentColumns = row.absentColumns
        filled.expressionColumns = expressionColumns
        return filled
    }

    // Text can't say which fields a row lacks, so a pasted NULL leaves the field out, as a new row does.
    private static func nullsAsMissingFields(_ row: ParsedRow) -> ParsedRow {
        var missing = row
        missing.absentColumns = Set(row.values.indices.filter { row.values[$0].isNull })
        return missing
    }

    private static func sourceColumnIndices(from source: [String], to destination: [String]) -> [Int?] {
        var sourceIndexByName: [String: Int] = [:]
        for (index, name) in source.enumerated() where sourceIndexByName[name] == nil {
            sourceIndexByName[name] = index
        }

        let byName = destination.map { sourceIndexByName[$0] }
        guard byName.allSatisfy({ $0 == nil }) else { return byName }

        return destination.indices.map { $0 < source.count ? $0 : nil }
    }

    // Left out of the INSERT, the server gives the key a value of its own: an identity, a default that calls a function
    // such as nextval(), SQLite's rowid, or a key the driver takes no value for, as MongoDB's _id. A constant default
    // would put every pasted row under the same key.
    private func serverFillsKey(_ column: String, primaryKeyColumns: [String], in tableRows: TableRows) -> Bool {
        guard primaryKeyColumns.contains(column) else { return false }
        if tableRows.columnIdentity[column] != nil || !changeManager.isColumnWritable(column) { return true }
        if let defaultValue = tableRows.columnDefaults[column] ?? nil, Self.givesEachRowItsOwnValue(defaultValue) {
            return true
        }
        guard let databaseType = changeManager.databaseType else { return false }
        return SQLiteRowidAlias.isAlias(
            column: column,
            declaredType: tableRows.columnDeclaredTypes[column],
            primaryKey: primaryKeyColumns,
            family: SQLTypeFamily.of(databaseType)
        )
    }

    // A sequence, or a function other than the clock. SQL Server wraps a default in parentheses, `((1))` or `(newid())`,
    // and PostgreSQL casts it, `'a'::text`.
    private static func givesEachRowItsOwnValue(_ defaultValue: String) -> Bool {
        var text = defaultValue.trimmingCharacters(in: .whitespaces)
        while text.hasPrefix("("), text.hasSuffix(")") {
            text = String(text.dropFirst().dropLast()).trimmingCharacters(in: .whitespaces)
        }
        let upper = text.uppercased()
        if upper.contains("NEXTVAL") || upper.contains("NEXT VALUE FOR") { return true }
        return CrossEngineDefaultValue.strippingCast(text).contains("(") && !CrossEngineDefaultValue.readsTheClock(text)
    }

    static func detectParser(for text: String) -> RowDataParser {
        var containsTab = false
        var containsComma = false

        for char in text {
            if char == "\t" {
                containsTab = true
                break
            }
            if char == "," { containsComma = true }
        }

        if containsTab {
            return TSVRowParser()
        }
        return containsComma ? CSVRowParser() : TSVRowParser()
    }

    // A key the server fills goes back to its default, a UUID key it does not fill takes a fresh UUID per row, and any
    // other key keeps the pasted value.
    private func insertParsedRows(
        _ parsedRows: [ParsedRow],
        primaryKeyColumns: [String],
        uuidKeyForms: [Int: UUIDCellForm],
        into tableRows: inout TableRows
    ) -> PasteRowsResult {
        var pastedRowInfo: [PastedRowInfo] = []
        var recorded: [DataChangeManager.InsertedRow] = []
        pastedRowInfo.reserveCapacity(parsedRows.count)
        recorded.reserveCapacity(parsedRows.count)
        let firstIndex = tableRows.count

        // Pasted server-owned values skip the cell-edit check and the generator drops them, so the grid showed unsaved values.
        let serverOwned = tableRows.columns.enumerated().filter { _, name in
            tableRows.generatedColumns.contains(name) || tableRows.columnIdentity[name] != nil
                || serverFillsKey(name, primaryKeyColumns: primaryKeyColumns, in: tableRows)
        }.map(\.offset)

        for parsedRow in parsedRows {
            var rowValues = parsedRow.values
            var absentColumns = parsedRow.absentColumns
            var expressionColumns = parsedRow.expressionColumns.filter { $0 < rowValues.count }
            for index in serverOwned where index < rowValues.count {
                rowValues[index] = .columnDefault
                absentColumns.remove(index)
                expressionColumns.insert(index)
            }
            for (index, form) in uuidKeyForms where index < rowValues.count {
                rowValues[index] = Self.freshUUID(form)
                absentColumns.remove(index)
                expressionColumns.remove(index)
            }
            let rowID = RowID.inserted(UUID())
            let storageIndex = tableRows.count
            tableRows.appendInsertedRow(id: rowID, values: rowValues, absentColumns: absentColumns)
            recorded.append(DataChangeManager.InsertedRow(
                location: InsertedRowLocation(rowID: rowID, storageIndex: storageIndex),
                values: rowValues, absentColumns: absentColumns, expressionColumns: expressionColumns
            ))
            pastedRowInfo.append(PastedRowInfo(rowID: rowID, values: rowValues))
        }
        changeManager.recordBatchRowInsertion(rows: recorded)

        let delta: Delta = recorded.isEmpty ? .none : .rowsInserted(IndexSet(integersIn: firstIndex..<tableRows.count))
        return PasteRowsResult(pastedRows: pastedRowInfo, delta: delta)
    }
}
