//
//  DataGridCommands+Copy.swift
//  TablePro
//

import AppKit
import TableProPluginKit
import TableProSQLQuoting

extension DataGridCommands {
    var rowCopyFormat: RowCopyFormat {
        configuration.appliesRowCopyFormat ? AppSettingsManager.shared.dataGrid.rowCopyFormat : .rows
    }

    func canCopy(_ scope: DataGridCommandScope) -> Bool {
        !scope.selection.isEmpty && !rowIDs(scope).isEmpty
    }

    // Copies the cursor's cell when a click selected one row, rows in the Row Copy Format when rows were picked or
    // several are selected, and a range as typed fields.
    func copy(_ scope: DataGridCommandScope) {
        let selection = scope.selection
        guard !selection.isEmpty else { return }
        if !scope.isRowHeader, selection.mode == .cursor, selection.affectedRows.count == 1,
           let focus = scope.focus ?? selection.activeCell, let cell = commandCell(at: focus) {
            copyCellValue(cell)
            return
        }
        if scope.isRowHeader || isWholeRows(selection) {
            copyRows(scope, as: rowCopyFormat)
            return
        }
        if selection.uniqueCellCount == 1, let cell = cells(scope).first {
            copyCellValue(cell)
            return
        }
        copyRange(selection)
    }

    private func ensureLoadedForCopy(_ ids: [RowID], columns: IndexSet?, retry: @escaping @MainActor () -> Void) -> Bool {
        // The scope names columns by position too, so the copy runs again only while the grid shows the same ones.
        let shownColumns = model.columns.columns.map(\.id)
        return loader.ensureLoaded(ids, columns: columns, in: model, whenLoading: {
            GridRowsCopy.whenLoaded {
                guard model.columns.columns.map(\.id) == shownColumns else {
                    NSSound.beep()
                    return
                }
                retry()
            }
        })
    }

    // MARK: - Rows

    var visibleProjection: VisibleColumnProjection {
        VisibleColumnProjection(indices: model.columns.columns.map(\.dataIndex))
    }

    func selectedProjection(_ scope: DataGridCommandScope) -> VisibleColumnProjection {
        VisibleColumnProjection(indices: selectedColumns(scope).map(\.dataIndex))
    }

    func copyRows(_ scope: DataGridCommandScope, as format: RowCopyFormat) {
        let ids = rowIDs(scope)
        guard !ids.isEmpty else { return }
        guard ensureLoadedForCopy(ids, columns: nil, retry: {
            // The scope names display positions, so it runs again only while they show the same records.
            guard rowIDs(scope) == ids else {
                NSSound.beep()
                return
            }
            copyRows(scope, as: format)
        }) else { return }
        switch format {
        case .rows:
            // An owner that writes its own pasteboard type (staged SQL, structure definitions) answers first.
            if model.actions?.gridCopyRows(ids) == true { return }
            writeTSV(ids, includeHeaders: false)
        case .rowsWithHeaders:
            writeTSV(ids, includeHeaders: true)
        case .json:
            writeJSON(ids, projection: selectedProjection(scope))
        case .csv:
            writeCSV(ids, projection: selectedProjection(scope), includeHeaders: false)
        case .csvWithHeaders:
            writeCSV(ids, projection: selectedProjection(scope), includeHeaders: true)
        case .markdown:
            writeMarkdown(ids, projection: selectedProjection(scope))
        }
    }

    private func snapshot(
        _ ids: [RowID],
        projection: VisibleColumnProjection,
        includeHeaders: Bool = false
    ) -> GridCopySnapshot {
        GridCopySnapshot(
            tableRows: model.rows,
            rowIDs: ids,
            projection: projection,
            includeHeaders: includeHeaders,
            expressionColumns: expressionColumnsSnapshot(),
            defaultedCells: model.changeState?.defaultedCells(in: model.rows) ?? [:]
        )
    }

    // Every format takes the whole selection. The rows ride along as the private payload, so a paste into a grid takes
    // the rows rather than parsing the text.
    private func writeTSV(_ ids: [RowID], includeHeaders: Bool) {
        GridRowsCopy.write(snapshot(ids, projection: visibleProjection, includeHeaders: includeHeaders))
    }

    // The staged-SQL columns per edited row, taken on the main actor so the off-main build never reads the change manager.
    private func expressionColumnsSnapshot() -> [RowID: Set<Int>] {
        guard let changeState = model.changeState else { return [:] }
        var map: [RowID: Set<Int>] = [:]
        for id in changeState.insertedRowIDs.union(changeState.modifiedCells.keys) {
            let columns = changeState.expressionColumns(forRow: id)
            if !columns.isEmpty { map[id] = columns }
        }
        return map
    }

    private func writeJSON(_ ids: [RowID], projection: VisibleColumnProjection) {
        let copied = snapshot(ids, projection: projection)
        GridRowsCopy.write(rowCount: ids.count, building: { copied.json() }, commit: { json in
            ClipboardService.shared.writeText(json, lazyGridRows: { copied.payload() })
        })
    }

    private func writeCSV(_ ids: [RowID], projection: VisibleColumnProjection, includeHeaders: Bool) {
        let copied = snapshot(ids, projection: projection, includeHeaders: includeHeaders)
        GridRowsCopy.write(rowCount: ids.count, building: { copied.csv() }, commit: { csv in
            ClipboardService.shared.writeCsv(csv, lazyGridRows: { copied.payload() })
        })
    }

    private func writeMarkdown(_ ids: [RowID], projection: VisibleColumnProjection) {
        let copied = snapshot(ids, projection: projection)
        GridRowsCopy.write(rowCount: ids.count, building: { copied.markdown() }, commit: { markdown in
            ClipboardService.shared.writeText(markdown, lazyGridRows: { copied.payload() })
        })
    }

    // MARK: - Statements

    // The one column a cell selection covers, else the focus cell's: the clicked one in a menu, the active one elsewhere.
    func inClauseColumn(_ scope: DataGridCommandScope) -> DataGridColumn? {
        guard !scope.isRowHeader else { return nil }
        if !isWholeRows(scope.selection) {
            let positions = scope.selection.affectedColumns
            if positions.count == 1, let only = positions.first {
                return model.columns.column(at: only)
            }
        }
        return scope.focus.flatMap { model.columns.column(at: $0.displayColumn) }
    }

    func copyRowsAsInClause(_ scope: DataGridCommandScope) {
        guard let column = inClauseColumn(scope) else { return }
        let ids = rowIDs(scope)
        guard !ids.isEmpty else { return }
        guard ensureLoadedForCopy(ids, columns: IndexSet(integer: column.dataIndex), retry: {
            guard rowIDs(scope) == ids else {
                NSSound.beep()
                return
            }
            copyRowsAsInClause(scope)
        }) else { return }
        let tableRows = model.rows
        let values = ids.compactMap { tableRows.row(withID: $0)?[column.dataIndex] }
        guard !values.isEmpty else { return }
        let builder = model.actions?.gridSQLExporter?.inClause(values: values, column: column)
            ?? inClause(values: values, column: column)
        GridRowsCopy.write(rowCount: values.count, building: builder, commit: { ClipboardService.shared.writeText($0) })
    }

    // Without an owner's driver the engine's grammar escapes: MySQL and ClickHouse read a backslash as one.
    private func inClause(values: [PluginCellValue], column: DataGridColumn) -> DataGridStatementBuilder {
        let traits = configuration.traits
        let driver = traits.connectionScope.flatMap { DatabaseManager.shared.sessionDriver(holding: $0) }
        let session = driver?.sessionLexicalState
        let columnType = column.type ?? .text(rawType: nil)
        let (prefix, databaseType) = (traits.stringLiteralPrefix, traits.databaseType)
        let escapes = databaseType.map { SQLLexicalResolver.keptTextStringEscapes(for: $0, session: session) } ?? .standard
        let booleans = databaseType.flatMap { try? resolveSQLDialect(for: $0) }?.booleanLiteralStyle ?? .truefalse
        return {
            InClauseConverter(
                columnIndex: 0,
                columnTypes: [columnType],
                escapeStringLiteral: nil,
                stringLiteralPrefix: prefix,
                stringEscapes: escapes,
                booleanLiteralStyle: booleans,
                databaseType: databaseType,
                typedLiteral: driver?.literal
            ).generateInClause(rows: values.map { [$0] })
        }
    }

    // The statements leave out the columns the server owns, which only the schema names.
    func canCopyAsInsert(_ scope: DataGridCommandScope) -> Bool {
        guard offers(.copyAsSQL), let exporter = model.actions?.gridSQLExporter else { return false }
        return exporter.canCopyAsInsert(model.rows) && !rowIDs(scope).isEmpty
    }

    func canCopyAsUpdate(_ scope: DataGridCommandScope) -> Bool {
        guard canCopyAsInsert(scope), let exporter = model.actions?.gridSQLExporter else { return false }
        return exporter.canCopyAsUpdate(model.rows, columns: selectedColumns(scope))
    }

    func copyRowsAsStatements(_ scope: DataGridCommandScope, update: Bool) {
        guard update ? canCopyAsUpdate(scope) : canCopyAsInsert(scope),
              let exporter = model.actions?.gridSQLExporter else { return }
        let ids = rowIDs(scope)
        guard ensureLoadedForCopy(ids, columns: nil, retry: {
            guard rowIDs(scope) == ids else {
                NSSound.beep()
                return
            }
            copyRowsAsStatements(scope, update: update)
        }) else { return }
        let columns = selectedColumns(scope)
        let builder = update
            ? exporter.updateStatements(for: ids, columns: columns, in: model.rows)
            : exporter.insertStatements(for: ids, columns: columns, in: model.rows)
        guard let builder else { return }
        GridRowsCopy.write(rowCount: ids.count, building: builder, commit: { ClipboardService.shared.writeText($0) })
    }

    // MARK: - Cells

    func copyCellValue(_ cell: DataGridCommandCell) {
        let dataIndex = cell.column.dataIndex
        guard ensureLoadedForCopy([cell.rowID], columns: IndexSet(integer: dataIndex), retry: {
            copyCellValue(cell)
        }) else { return }
        guard let row = storedRow(cell.rowID), dataIndex < row.values.count else { return }
        let value = row.values[dataIndex]
        if model.changeState?.isExpression(rowID: row.id, columnIndex: dataIndex) == true, let sql = value.asText {
            ClipboardService.shared.writeCells(GridCellsClipboardPayload(text: sql, fields: [[sql]], expressionFields: [0: [0]]))
            return
        }
        let text = cellCopyText(value, column: cell.column)
        ClipboardService.shared.writeCells(GridCellsClipboardPayload(text: text, fields: [[value.isNull ? nil : text]]))
    }

    // One cell copies as the cell reads, its display format applied; a format saved before the column changed type is skipped.
    func cellCopyText(_ value: PluginCellValue, column: DataGridColumn) -> String {
        let format = model.displayFormat(for: column)
        let databaseType = configuration.traits.databaseType
        if case .bytes(let data) = value {
            return format.flatMap { format in
                guard format.isApplicable(to: column.type, databaseType: databaseType) else { return nil }
                return ValueDisplayFormatter.apply(data, format: format, columnType: column.type)
            }
                ?? BlobFormattingService.shared.format(data, for: .copy)
                ?? ""
        }
        let text = value.asText ?? "NULL"
        if let format, format != .raw,
           format.isApplicable(to: column.type, databaseType: databaseType),
           let formatted = ValueDisplayFormatter.apply(text, format: format, columnType: column.type) {
            return formatted
        }
        return BlobFormattingService.shared.formatIfNeeded(text, columnType: column.type, for: .copy)
    }

    // The block in the order the reader sees it, each field typed, NULL kept and staged SQL marked.
    func copyRange(_ selection: GridSelection) {
        guard let rect = selection.boundingRectangle else { return }
        let rowCount = model.rowCount
        let lastRow = min(rect.rows.upperBound, rowCount - 1)
        let positions = Array(rect.columns).filter { $0 >= 0 && $0 < model.columns.count }
        guard rect.rows.lowerBound <= lastRow, !positions.isEmpty else { return }
        let rowRange = rect.rows.lowerBound...lastRow
        let ids = rowRange.map { model.rowID(at: $0) }
        let copiedColumns = IndexSet(positions.compactMap { model.columns.dataIndex(atDisplayPosition: $0) })
        guard ensureLoadedForCopy(ids.compactMap { $0 }, columns: copiedColumns, retry: {
            // The block names display positions, so it runs again only while they show the same records.
            guard rowRange.map({ model.rowID(at: $0) }) == ids else {
                NSSound.beep()
                return
            }
            copyRange(selection)
        }) else { return }

        let block = GridRangeCopySnapshot(
            tableRows: model.rows,
            order: model.order,
            selection: selection,
            rows: rowRange,
            columns: positions.compactMap { position in model.columns.column(at: position).map { (position, $0) } },
            expressionColumns: expressionColumnsSnapshot()
        )
        GridRowsCopy.write(rowCount: rowRange.count, building: { block.payload() }, commit: { ClipboardService.shared.writeCells($0) })
    }

    // MARK: - Columns

    func copyColumnValues(_ column: DataGridColumn) {
        let rowCount = model.rowCount
        guard rowCount > 0 else { return }
        let tableRows = model.rows
        let ids = (0..<rowCount).compactMap { model.order.rowID(at: $0, in: tableRows) }
        guard ensureLoadedForCopy(ids, columns: IndexSet(integer: column.dataIndex), retry: {
            // A filter changed meanwhile would copy rows the reader was not looking at.
            let shown = model.rows
            guard (0..<model.rowCount).compactMap({ model.order.rowID(at: $0, in: shown) }) == ids else {
                NSSound.beep()
                return
            }
            copyColumnValues(column)
        }) else { return }
        let current = model.rows
        GridRowsCopy.write(rowCount: ids.count, building: {
            var lines: [String] = []
            lines.reserveCapacity(ids.count)
            // Read the one column per row, not the whole row: a column copy of a large result would materialize every cell.
            for rowID in ids {
                guard let storageIndex = current.index(of: rowID) else { continue }
                let cell = current.value(at: storageIndex, column: column.dataIndex)
                lines.append(RowValueCopyFormatter.copyText(cell: cell, columnType: column.type) ?? "NULL")
            }
            return lines.isEmpty ? nil : lines.joined(separator: "\n")
        }, commit: { ClipboardService.shared.writeText($0) })
    }
}
