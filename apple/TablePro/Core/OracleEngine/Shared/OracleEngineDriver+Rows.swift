import Foundation
import TableProFFI
import TableProPluginKit

nonisolated extension OracleEngineDriver {
    func generateStatements(
        table: String,
        columns: [String],
        primaryKeyColumns: [String],
        changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>
    ) -> [(statement: String, parameters: [PluginCellValue])]? {
        generateStatements(
            table: table, schema: nil, columns: columns, primaryKeyColumns: primaryKeyColumns,
            changes: changes, insertedRowData: insertedRowData,
            deletedRowIndices: deletedRowIndices, insertedRowIndices: insertedRowIndices
        )
    }

    func generateStatements(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>
    ) -> [(statement: String, parameters: [PluginCellValue])]? {
        let writes = try? generateRowWrites(
            table: table, schema: schema, columns: columns, primaryKeyColumns: primaryKeyColumns,
            changes: changes, insertedRowData: insertedRowData,
            deletedRowIndices: deletedRowIndices, insertedRowIndices: insertedRowIndices
        )
        return writes?.map { (statement: $0.statement, parameters: $0.parameters) }
    }

    func generateRowWrites(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>
    ) throws -> [PluginRowWrite]? {
        try generateRowWrites(
            table: table, schema: schema, columns: columns, primaryKeyColumns: primaryKeyColumns,
            changes: changes, insertedRowData: insertedRowData,
            deletedRowIndices: deletedRowIndices, insertedRowIndices: insertedRowIndices,
            context: PluginRowWriteContext()
        )
    }

    // Nothing to write is nil, never an empty list: a non-nil answer to an empty update claims the restore of deleted
    // rows, and this driver has no identity-preserving insert to restore them with.
    func generateRowWrites(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>,
        context: PluginRowWriteContext
    ) throws -> [PluginRowWrite]? {
        guard let engine else { return nil }
        let rows = OracleEngineRows(columns: columns, primaryKeyColumns: primaryKeyColumns, context: context)
        let engineChanges = rows.changes(
            changes, insertedRowData: insertedRowData,
            deletedRowIndices: deletedRowIndices, insertedRowIndices: insertedRowIndices
        )
        guard !engineChanges.isEmpty else { return nil }
        do {
            let writes = try engine.rowWrites(
                table: TableName(schema: schema?.isEmpty == false ? schema : nil, name: table),
                columns: rows.engineColumns,
                key: primaryKeyColumns,
                changes: engineChanges
            )
            return writes.isEmpty ? nil : writes.map(OracleEngineRows.pluginWrite)
        } catch let refusal as EngineRowRefusal {
            throw rows.refusal(refusal)
        }
    }
}

nonisolated struct OracleEngineRows {
    let columns: [String]
    let primaryKeyColumns: [String]
    let context: PluginRowWriteContext

    var engineColumns: [EngineColumn] {
        columns.map { name in
            EngineColumn(
                name: name,
                typeName: context.columnTypeNames[name],
                serverOwned: context.serverOwnedColumns.contains(name),
                findsRow: !context.rowMatchExcludedColumns.contains(name) && !context.rowMatchTextColumns.contains(name)
            )
        }
    }

    func changes(
        _ changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>
    ) -> [EngineRowChange] {
        changes.compactMap { change in
            let row = Int64(change.rowIndex)
            switch change.type {
            case .insert:
                guard insertedRowIndices.contains(change.rowIndex), let values = insertedRowData[change.rowIndex] else {
                    return nil
                }
                return .insert(row: row, cells: values.enumerated().map { cell($1, at: $0, of: change) })
            case .update:
                guard !change.cellChanges.isEmpty else { return nil }
                let edits = change.cellChanges.map {
                    EngineCellEdit(column: $0.columnName, cell: cell($0.newValue, at: $0.columnIndex, of: change))
                }
                return .update(row: row, cells: edits, original: original(of: change))
            case .delete:
                guard deletedRowIndices.contains(change.rowIndex) else { return nil }
                return .delete(row: row, original: original(of: change))
            }
        }
    }

    private func cell(_ value: PluginCellValue, at index: Int, of change: PluginRowChange) -> EngineCell {
        if change.defaultColumns?.contains(index) == true { return .default }
        if change.expressionColumns?.contains(index) == true, case .text(let sql) = value { return .expression(sql: sql) }
        return .value(value: value.engineValue)
    }

    // A change with no whole row still finds it when the key itself was edited, by the value the key had.
    private func original(of change: PluginRowChange) -> [EngineValue]? {
        if let row = change.originalRow { return row.map(\.engineValue) }
        guard !primaryKeyColumns.isEmpty else { return nil }
        var values = [EngineValue](repeating: .null, count: columns.count)
        for cell in change.cellChanges {
            guard let index = columns.firstIndex(of: cell.columnName) else { continue }
            values[index] = cell.oldValue.engineValue
        }
        return values
    }

    static func pluginWrite(_ write: EngineRowWrite) -> PluginRowWrite {
        PluginRowWrite(
            statement: write.sql,
            parameters: write.parameters.map(\.pluginCell),
            rowIndices: write.rows.map { Int($0) },
            expectedRowCount: write.expectedRows.map { Int(clamping: $0) }
        )
    }

    func refusal(_ refusal: EngineRowRefusal) -> PluginRowWriteRefusal {
        switch refusal {
        case .ServerOwned(let row, let column):
            return Self.refusal(row, String(localized: "The server fills in %@, so it cannot be given a value."), column)
        case .KeyNotLoaded(let row):
            return PluginRowWriteRefusal(
                rowIndex: Int(row),
                reason: String(localized: "The row's primary key is not loaded, so the row cannot be found.")
            )
        case .NoIdentity(let row), .NoValues(let row):
            return PluginRowWriteRefusal(
                rowIndex: Int(row),
                reason: String(localized: "The table has no primary key, so this row cannot be identified.")
            )
        case .NotComparable(let row, let column):
            return Self.refusal(
                row, String(localized: "This table has no primary key, and %@ cannot be compared to find the row."), column
            )
        case .Unwritable(let row, let column):
            return Self.refusal(
                row, String(localized: "Values of type %@ can't be written."), context.columnTypeNames[column] ?? column
            )
        }
    }

    private static func refusal(_ row: Int64, _ format: String, _ name: String) -> PluginRowWriteRefusal {
        PluginRowWriteRefusal(rowIndex: Int(row), reason: String(format: format, name))
    }
}
