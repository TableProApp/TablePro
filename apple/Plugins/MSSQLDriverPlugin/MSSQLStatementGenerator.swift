//
//  MSSQLStatementGenerator.swift
//  MSSQLDriverPlugin
//

import Foundation
import TableProMSSQLCore
import TableProPluginKit
import TableProSQLQuoting

// The INSERT, UPDATE and DELETE statements a grid save sends to SQL Server, with `?` placeholders.
//
// A table with no primary key is matched on every column, and the write itself counts the rows its match finds and
// writes only when it finds one (MSSQLSingleRowWrite). Two rows can match the same text and still differ, as code page
// 932's 0xEEEF and 0xFA40 both read as U+2170, so the host also counts them first, to refuse the change before anything
// is written. A match with a column left out can pick a different row, so such a change is refused too.
struct MSSQLStatementGenerator {
    let qualifiedTable: String
    let columns: [String]
    let primaryKeyColumns: [String]
    var context = PluginRowWriteContext()

    func rowWrites(
        for changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>
    ) throws -> [PluginRowWrite] {
        // In the order received, which is edit order: a row deleted to free a unique value goes before the row taking it.
        var writes: [PluginRowWrite] = []
        for change in changes {
            switch change.type {
            case .insert:
                guard insertedRowIndices.contains(change.rowIndex),
                      let values = insertedRowData[change.rowIndex] else { continue }
                let statement = try insertStatement(
                    values: values,
                    rowIndex: change.rowIndex,
                    expressionColumns: change.expressionColumns ?? [],
                    defaultColumns: change.defaultColumns ?? [],
                    valueTypes: change.valueTypes ?? [:]
                )
                writes.append(PluginRowWrite(statement: statement.statement, parameters: statement.parameters, rowIndices: [change.rowIndex]))
            case .update:
                guard let statement = try updateStatement(for: change) else { continue }
                writes.append(PluginRowWrite(
                    statement: statement.statement,
                    parameters: statement.parameters,
                    rowIndices: [change.rowIndex],
                    lookup: try keylessLookup(for: change),
                    expectedRowCount: 1
                ))
            case .delete:
                guard deletedRowIndices.contains(change.rowIndex),
                      let statement = try deleteStatement(for: change) else { continue }
                writes.append(PluginRowWrite(
                    statement: statement.statement,
                    parameters: statement.parameters,
                    rowIndices: [change.rowIndex],
                    lookup: try keylessLookup(for: change),
                    expectedRowCount: 1
                ))
            }
        }
        return writes
    }

    // The statements alone, for a host that asks without a context. With no context there is nothing to refuse.
    func statements(
        for changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>
    ) -> [(statement: String, parameters: [PluginCellValue])] {
        let writes = (try? rowWrites(
            for: changes,
            insertedRowData: insertedRowData,
            deletedRowIndices: deletedRowIndices,
            insertedRowIndices: insertedRowIndices
        )) ?? []
        return writes.map { (statement: $0.statement, parameters: $0.parameters) }
    }

    func insertStatement(
        values: [PluginCellValue],
        rowIndex: Int = 0,
        expressionColumns: Set<Int> = [],
        defaultColumns: Set<Int> = [],
        valueTypes: [Int: String] = [:]
    ) throws -> (statement: String, parameters: [PluginCellValue]) {
        let written = zip(columns, values).enumerated()
            .filter { !defaultColumns.contains($0.offset) }
            .map { (index: $0.offset, column: $0.element.0, value: $0.element.1) }
        if let owned = written.first(where: { context.serverOwnedColumns.contains($0.column) }) {
            throw PluginRowWriteRefusal(rowIndex: rowIndex, reason: Self.serverOwnedReason(owned.column))
        }
        guard !written.isEmpty else {
            return (statement: "INSERT INTO \(qualifiedTable) DEFAULT VALUES", parameters: [])
        }
        var parameters: [PluginCellValue] = []
        let valueList = try written.map { cell -> String in
            if let sql = Self.expression(cell.value, isMarked: expressionColumns.contains(cell.index)) { return sql }
            if let sql = typedVariant(cell.value, type: valueTypes[cell.index], column: cell.column) { return sql }
            parameters.append(cell.value)
            return try placeholder(for: cell.column, value: cell.value, rowIndex: rowIndex)
        }
        let columnList = written.map { Self.quote($0.column) }.joined(separator: ", ")
        return (
            statement: "INSERT INTO \(qualifiedTable) (\(columnList)) VALUES (\(valueList.joined(separator: ", ")))",
            parameters: parameters
        )
    }

    func updateStatement(for change: PluginRowChange) throws -> (statement: String, parameters: [PluginCellValue])? {
        guard !change.cellChanges.isEmpty, let originalRow = change.originalRow else { return nil }
        if let owned = change.cellChanges.first(where: { context.serverOwnedColumns.contains($0.columnName) }) {
            throw PluginRowWriteRefusal(rowIndex: change.rowIndex, reason: Self.serverOwnedReason(owned.columnName))
        }

        guard let match = try rowMatch(originalRow: originalRow, rowIndex: change.rowIndex) else { return nil }
        let expressionColumns = change.expressionColumns ?? []
        var variantEdits: [MSSQLVariantEdit] = []
        var variantParameters: [PluginCellValue] = []
        var parameters: [PluginCellValue] = []
        let assignments = try change.cellChanges.map { cellChange -> String in
            let column = Self.quote(cellChange.columnName)
            guard !change.isColumnDefault(cellChange.columnIndex) else { return "\(column) = DEFAULT" }
            if let sql = Self.expression(
                cellChange.newValue,
                isMarked: expressionColumns.contains(cellChange.columnIndex)
            ) {
                return "\(column) = \(sql)"
            }
            if let sql = typedVariant(
                cellChange.newValue, type: change.valueTypes?[cellChange.columnIndex], column: cellChange.columnName
            ) {
                return "\(column) = \(sql)"
            }
            let value = try placeholder(for: cellChange.columnName, value: cellChange.newValue, rowIndex: change.rowIndex)
            if let edit = variantEdit(of: cellChange.columnName, to: cellChange.newValue, match: match.sql, position: variantEdits.count + 1) {
                variantEdits.append(edit)
                variantParameters += [cellChange.newValue] + match.parameters
                return "\(column) = \(edit.variable)"
            }
            parameters.append(cellChange.newValue)
            return "\(column) = \(value)"
        }

        parameters = variantParameters + parameters + match.parameters
        let setList = assignments.joined(separator: ", ")
        let sql = primaryKeyColumns.isEmpty
            ? MSSQLSingleRowWrite.update(table: qualifiedTable, assignments: setList, match: match.sql, columns: columns)
            : MSSQLVariantEdit.batch(variantEdits, update: "UPDATE \(qualifiedTable) SET \(setList) WHERE \(match.sql)")
        return (statement: countReported(sql, parameters: parameters), parameters: parameters)
    }

    func deleteStatement(for change: PluginRowChange) throws -> (statement: String, parameters: [PluginCellValue])? {
        guard let originalRow = change.originalRow,
              let match = try rowMatch(originalRow: originalRow, rowIndex: change.rowIndex) else { return nil }
        let sql = primaryKeyColumns.isEmpty
            ? MSSQLSingleRowWrite.delete(table: qualifiedTable, match: match.sql, columns: columns)
            : "DELETE FROM \(qualifiedTable) WHERE \(match.sql)"
        return (statement: countReported(sql, parameters: match.parameters), parameters: match.parameters)
    }

    // A session left at `SET ROWCOUNT 1` returns one of two matching rows, and one at `SET IMPLICIT_TRANSACTIONS ON`
    // opens a transaction on the read, before the save decides who owns it. Inside `sp_executesql` both resets revert
    // when the call returns, measured on SQL Server 2022.
    private func keylessLookup(for change: PluginRowChange) throws -> PluginRowLookup? {
        guard primaryKeyColumns.isEmpty, let originalRow = change.originalRow,
              let match = try rowMatch(originalRow: originalRow, rowIndex: change.rowIndex) else { return nil }
        let query = "SET ROWCOUNT 0; SET IMPLICIT_TRANSACTIONS OFF; SELECT TOP (2) 1 FROM \(qualifiedTable) WHERE \(match.sql)"
        let bound = MSSQLParameterBatch.spExecuteSql(query: query, parameters: match.parameters.map(Self.parameter))
        return PluginRowLookup(
            query: bound.isEmpty ? "EXEC sp_executesql \(MSSQLStringLiteral.quoted(query))" : bound.executeSqlText,
            parameters: [],
            rowCount: 1,
            pinsRows: false
        )
    }

    private static func parameter(_ value: PluginCellValue) -> MSSQLParameter {
        switch value {
        case .null: return .null
        case .text(let text): return .text(text)
        case .bytes(let data): return .bytes(data)
        }
    }

    private func placeholder(for column: String, value: PluginCellValue, rowIndex: Int) throws -> String {
        guard let typeName = typeName(of: column), MSSQLVariantValue.isVariant(typeName: typeName) else { return "?" }
        guard let placeholder = MSSQLVariantValue.placeholder(for: Self.parameter(value)) else {
            throw PluginRowWriteRefusal(rowIndex: rowIndex, reason: Self.variantTooLongReason(column))
        }
        return placeholder
    }

    // A bound value is text or bytes, so one copied from another row, or put back, is written as the type it had.
    private func typedVariant(_ value: PluginCellValue, type: String?, column: String) -> String? {
        guard let type, let typeName = typeName(of: column),
              MSSQLVariantValue.isVariant(typeName: typeName) else { return nil }
        return Self.literal(for: value, valueType: type)
    }

    static func literal(for value: PluginCellValue, valueType: String) -> String? {
        switch value {
        case .null: return nil
        case .text(let text): return MSSQLVariantType.storing(text, properties: valueType)
        case .bytes(let data): return MSSQLVariantType.storing(data, properties: valueType)
        }
    }

    // Nil for a value the row's own type has no say in: a NULL, another column type, or a table with no key, where a row
    // holding a sql_variant is refused.
    private func variantEdit(of column: String, to value: PluginCellValue, match: String, position: Int) -> MSSQLVariantEdit? {
        guard !primaryKeyColumns.isEmpty, let typeName = typeName(of: column),
              MSSQLVariantValue.isVariant(typeName: typeName) else { return nil }
        let quoted = Self.quote(column)
        switch value {
        case .null:
            return nil
        case .text(let text):
            return MSSQLVariantEdit(
                text: text, value: "?", column: quoted, table: qualifiedTable, match: match, position: position
            )
        case .bytes(let data):
            return MSSQLVariantEdit(
                byteCount: data.count, value: "?", column: quoted, table: qualifiedTable, match: match, position: position
            )
        }
    }

    // The app holds every update and delete to the row it matched, and under `SET NOCOUNT ON` the server reports no
    // count. A SET inside `sp_executesql` reverts when the call returns. A bound statement already runs in one, so
    // only an unbound one, such as a keyless row whose every column is NULL, is given its own. Measured on SQL Server
    // 2022: the count is the rows matched, a row already holding the value included, and leaves out rows a trigger
    // writes (`scripts/probes/check-mssql-keyed-row-counts.sh`).
    private func countReported(_ sql: String, parameters: [PluginCellValue]) -> String {
        let counted = "SET NOCOUNT OFF; \(sql)"
        guard parameters.isEmpty else { return counted }
        return "EXEC sp_executesql \(MSSQLStringLiteral.quoted(counted))"
    }

    private func rowMatch(
        originalRow: [PluginCellValue],
        rowIndex: Int
    ) throws -> (sql: String, parameters: [PluginCellValue])? {
        let isKeyless = primaryKeyColumns.isEmpty
        let matchColumns = isKeyless ? columns : primaryKeyColumns
        var conditions: [String] = []
        var parameters: [PluginCellValue] = []
        for column in matchColumns {
            guard let index = columns.firstIndex(of: column), index < originalRow.count else {
                throw PluginRowWriteRefusal(
                    rowIndex: rowIndex,
                    reason: isKeyless ? Self.rowNotLoadedReason : Self.keyNotLoadedReason
                )
            }
            if isKeyless, context.rowMatchExcludedColumns.contains(column) {
                throw PluginRowWriteRefusal(rowIndex: rowIndex, reason: Self.unmatchableReason(column))
            }
            // The integer 1 and the string N'1' are two keys that read as the same text.
            if !isKeyless, let typeName = typeName(of: column), MSSQLVariantValue.isVariant(typeName: typeName) {
                throw PluginRowWriteRefusal(rowIndex: rowIndex, reason: Self.variantKeyReason(column))
            }
            let value = originalRow[index]
            if let text = value.asText, !MSSQLRowMatch.identifiesRow(text) {
                throw PluginRowWriteRefusal(rowIndex: rowIndex, reason: Self.unreadableTextReason(column))
            }
            let compared = isKeyless ? keylessExpression(for: column, value: value) : Self.quote(column)
            if value.isNull {
                conditions.append("\(compared) IS NULL")
            } else {
                parameters.append(value)
                conditions.append("\(compared) = ?")
                if value.asBytes == nil, MSSQLRowMatch.comparesText(typeName: typeName(of: column)) {
                    parameters.append(value)
                    conditions.append(MSSQLRowMatch.exactText(Self.quote(column), equals: "?"))
                }
            }
        }
        guard !conditions.isEmpty else { return nil }
        return (sql: conditions.joined(separator: " AND "), parameters: parameters)
    }

    private func typeName(of column: String) -> String? {
        context.columnTypeNames[column]
            ?? context.columnTypeNames.first { $0.key.caseInsensitiveCompare(column) == .orderedSame }?.value
    }

    // SQL Server refuses `=` on `ntext`, `text`, `image` and `xml` (Msg 402), `sql_variant` (206) and the spatial
    // types (403). Cast to the type the value is bound as, each compares exactly (measured on SQL Server 2022).
    private func keylessExpression(for column: String, value: PluginCellValue) -> String {
        guard context.rowMatchTextColumns.contains(column) else { return Self.quote(column) }
        let target = value.asBytes == nil ? "NVARCHAR(MAX)" : "VARBINARY(MAX)"
        return "CAST(\(Self.quote(column)) AS \(target))"
    }

    private static func serverOwnedReason(_ column: String) -> String {
        String(format: String(localized: "The server fills in %@, so it cannot be given a value."), column)
    }

    private static let keyNotLoadedReason = String(
        localized: "The row's primary key is not loaded, so the row cannot be found."
    )

    private static let rowNotLoadedReason = String(
        localized: "The table has no primary key, so this row cannot be identified."
    )

    private static func unreadableTextReason(_ column: String) -> String {
        String(
            format: String(localized: "%@ holds text the server sent in a form that could not be read, so the row cannot be found."),
            column
        )
    }

    private static func variantTooLongReason(_ column: String) -> String {
        String(
            format: String(localized: "%@ is a sql_variant, which holds at most 4,000 characters or 8,000 bytes."),
            column
        )
    }

    private static func variantKeyReason(_ column: String) -> String {
        String(
            format: String(localized: "The key %@ is a sql_variant, whose text does not say which value it holds, so the row cannot be found."),
            column
        )
    }

    private static func unmatchableReason(_ column: String) -> String {
        String(
            format: String(localized: "This table has no primary key, and %@ cannot be compared to find the row."),
            column
        )
    }

    // The host checked a marked cell's text against the engine's vocabulary before handing it over.
    private static func expression(_ value: PluginCellValue, isMarked: Bool) -> String? {
        guard isMarked, case .text(let sql) = value else { return nil }
        return sql
    }

    static func quote(_ name: String) -> String {
        SQLQuoting.identifier(name, quote: .bracket)
    }
}
