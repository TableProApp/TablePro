//
//  DataTabSQLExporter.swift
//  TablePro
//

import Foundation
import os
import TableProAutocomplete
import TableProPluginKit

@MainActor
final class DataTabSQLExporter: DataGridSQLExporting {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "DataTabSQLExporter")

    private let tabId: UUID
    private weak var coordinator: MainContentCoordinator?

    init(tabId: UUID, coordinator: MainContentCoordinator?) {
        self.tabId = tabId
        self.coordinator = coordinator
    }

    private struct Target {
        let tableName: String
        let schemaName: String?
        let primaryKeyColumns: [String]
        let databaseType: DatabaseType
        let connectionId: UUID
        let changeManager: DataChangeManager
        let driver: (any DatabaseDriver)?
    }

    private var target: Target? {
        guard let coordinator,
              let tab = coordinator.tabManager.tabs.first(where: { $0.id == tabId }),
              let tableName = tab.tableContext.tableName else { return nil }
        return Target(
            tableName: tableName,
            // A query tab's schema is the picker's; the rows name the schema they were read in.
            schemaName: tab.tabType == .query
                ? tab.display.activeResultSet?.origin?.schemaName ?? tab.tableContext.schemaName
                : tab.tableContext.schemaName,
            primaryKeyColumns: tab.tableContext.primaryKeyColumns,
            databaseType: coordinator.connection.type,
            connectionId: coordinator.connectionId,
            changeManager: coordinator.changeManager(forTab: tabId),
            driver: coordinator.services.databaseManager.driver(for: coordinator.connectionId)
        )
    }

    // The statements leave out the columns the server owns, which only the schema names.
    func canCopyAsInsert(_ rows: TableRows) -> Bool {
        guard let target, target.databaseType != .mongodb, target.databaseType != .redis else { return false }
        return rows.hasAuthoritativeSchema
    }

    // A row is found by its key, or by every column without one that names a single row, so a column no match can
    // name among them leaves nothing to find the row by.
    func canCopyAsUpdate(_ rows: TableRows, columns: [DataGridColumn]) -> Bool {
        guard canCopyAsInsert(rows), let target else { return false }
        let unassignable = unassignableColumns(in: rows, target: target)
        let edited = target.changeManager.modifiedCells.values.reduce(into: Set<Int>()) { $0.formUnion($1) }
        guard columns.contains(where: { column in
            // A key is assigned only where an edit changed it.
            !unassignable.contains(column.name)
                && (!target.primaryKeyColumns.contains(column.name) || edited.contains(column.dataIndex))
        }) else { return false }
        let excluded = rowMatchPolicy(for: rows).excludedColumns
        guard target.primaryKeyColumns.isEmpty || target.driver?.primaryKeyNamesOneRow == false else {
            return !target.primaryKeyColumns.contains(where: excluded.contains)
        }
        return excluded.isEmpty && readsEveryStoredColumn(rows)
    }

    // A page leaves a hidden column unread and a query can select only some, yet rows can differ in just those. A
    // computed column follows from the others, and ClickHouse leaves one out of `SELECT *`.
    private func readsEveryStoredColumn(_ rows: TableRows) -> Bool {
        let read = Set(rows.columns)
        return rows.columnDeclaredTypes.keys.allSatisfy { name in
            read.contains(name) || (rows.generatedColumns.contains(name) && rows.columnIdentity[name] != .always)
        }
    }

    // The rows hold a mask in place of a masked value, which finds no row, and an unsaved edit still holds the value
    // itself, which must not leave the app.
    private func rowMatchPolicy(for rows: TableRows) -> RowMatchPolicy {
        RowMatchPolicy(
            excludedColumns: rows.rowMatchPolicy.excludedColumns.union(rows.maskedColumnNames),
            textColumns: rows.rowMatchPolicy.textColumns,
            floatColumns: rows.rowMatchPolicy.floatColumns
        )
    }

    func insertStatements(for rowIDs: [RowID], columns: [DataGridColumn], in rows: TableRows) -> DataGridStatementBuilder? {
        guard let target else { return nil }
        let projection = VisibleColumnProjection(indices: columns.map(\.dataIndex))
        let unwritable = unwritableColumns(in: rows, target: target)
        let spelling = identifierSpelling(for: target)
        let edits = StagedEdits(target.changeManager)
        let (tableName, schemaName, keys) = (target.tableName, target.schemaName, target.primaryKeyColumns)
        let (databaseType, driver) = (target.databaseType, target.driver)
        return {
            Self.statements(logging: "Copy as INSERT") {
                let converter = try SQLRowToStatementConverter(
                    tableName: tableName,
                    schemaName: schemaName,
                    columns: projection.columns(rows.columns),
                    columnTypeNames: projection.columnTypes(rows.columnTypes).map(\.rawType),
                    primaryKeyColumns: keys,
                    databaseType: databaseType,
                    unwritableColumns: unwritable,
                    identityColumns: Set(rows.columnIdentity.keys),
                    quoteIdentifier: driver?.quoteIdentifier,
                    escapeStringLiteral: driver?.escapeStringLiteral,
                    typedLiteral: driver?.literal,
                    identifierSpelling: spelling
                )
                return converter.generateInserts(rows: rowIDs.lazy.compactMap { rows.row(withID: $0) }.map { row in
                    SQLRowToStatementConverter.SourceRow(
                        values: projection.values(Array(row.values)),
                        defaultedColumns: projection.positions(of: edits.defaults(of: row)),
                        expressionColumns: projection.positions(of: edits.expressionColumns[row.id] ?? []),
                        valueTypes: projection.values(byColumn: rows.valueTypes(of: row.id))
                    )
                })
            }
        }
    }

    // SET covers the columns asked for; the row is found by all of its key, or every stored column, hidden ones included.
    func updateStatements(for rowIDs: [RowID], columns: [DataGridColumn], in rows: TableRows) -> DataGridStatementBuilder? {
        guard let target else { return nil }
        let unassignable = unassignableColumns(in: rows, target: target)
        let matchPolicy = rowMatchPolicy(for: rows)
        let spelling = identifierSpelling(for: target)
        let edits = StagedEdits(target.changeManager)
        let (tableName, schemaName, keys) = (target.tableName, target.schemaName, target.primaryKeyColumns)
        let (databaseType, driver) = (target.databaseType, target.driver)
        return {
            Self.statements(logging: "Copy as UPDATE") {
                let converter = try SQLRowToStatementConverter(
                    tableName: tableName,
                    schemaName: schemaName,
                    columns: rows.columns,
                    columnTypeNames: rows.columnTypes.map(\.rawType),
                    primaryKeyColumns: keys,
                    databaseType: databaseType,
                    unwritableColumns: unassignable,
                    rowMatchPolicy: matchPolicy,
                    settableColumns: columns.map(\.name),
                    quoteIdentifier: driver?.quoteIdentifier,
                    escapeStringLiteral: driver?.escapeStringLiteral,
                    typedLiteral: driver?.literal,
                    identifierSpelling: spelling,
                    rowUpdateStatement: driver?.rowUpdateStatement,
                    matchesEveryColumn: driver?.primaryKeyNamesOneRow == false
                )
                return converter.generateUpdates(rows: rowIDs.lazy.compactMap { rows.row(withID: $0) }.map { row in
                    edits.sourceRow(row, valueTypes: rows.valueTypes(of: row.id))
                })
            }
        }
    }

    nonisolated private static func statements(logging command: String, _ write: () throws -> String) -> String? {
        do {
            let statements = try write()
            return statements.isEmpty ? nil : statements
        } catch {
            logger.error("\(command, privacy: .public) failed: \(error.publicLogShape, privacy: .public)")
            return nil
        }
    }

    // Any result, a join included, needs its engine's escaping: MySQL reads a backslash as one.
    func inClause(values: [PluginCellValue], column: DataGridColumn) -> DataGridStatementBuilder? {
        guard !values.isEmpty, let coordinator else { return nil }
        let databaseType = coordinator.connection.type
        let driver = coordinator.services.databaseManager.driver(for: coordinator.connectionId)
        let columnType = column.type ?? .text(rawType: nil)
        let escapes = SQLLexicalResolver.stringEscapes(for: databaseType, session: driver?.sessionLexicalState)
        let booleans = (try? resolveSQLDialect(for: databaseType))?.booleanLiteralStyle ?? .truefalse
        return {
            InClauseConverter(
                columnIndex: 0,
                columnTypes: [columnType],
                escapeStringLiteral: driver?.escapeStringLiteral,
                stringLiteralPrefix: SQLStringLiteralPrefix.forDatabaseType(databaseType),
                stringEscapes: escapes,
                booleanLiteralStyle: booleans,
                databaseType: databaseType,
                typedLiteral: driver?.literal
            ).generateInClause(rows: values.map { [$0] })
        }
    }

    private func identifierSpelling(for target: Target) -> SQLIdentifierSpelling? {
        guard let rules = target.databaseType.identifierRules else { return nil }
        return SQLIdentifierSpelling(rules: rules, policy: SQLIdentifierCase.stored(for: target.connectionId))
    }

    // A mask written back would replace the stored value.
    private func unassignableColumns(in rows: TableRows, target: Target) -> Set<String> {
        unwritableColumns(in: rows, target: target).union(rows.maskedColumnNames)
    }

    private func unwritableColumns(in rows: TableRows, target: Target) -> Set<String> {
        let immutable = Set(PluginManager.shared.immutableColumns(for: target.databaseType))
        return Set(rows.columns.filter { name in
            rows.generatedColumns.contains(name) || immutable.contains(name) || !target.changeManager.isColumnWritable(name)
        })
    }
}

// What the grid holds unsaved, taken on the main actor so the statements can be written off it. Bounded by the edited rows.
private struct StagedEdits: Sendable {
    private(set) var expressionColumns: [RowID: Set<Int>] = [:]
    private var storedValues: [RowID: [Int: PluginCellValue]] = [:]
    private let insertedRowIDs: Set<RowID>

    @MainActor
    init(_ changeManager: DataChangeManager) {
        insertedRowIDs = changeManager.insertedRowIDs
        for id in changeManager.insertedRowIDs.union(changeManager.modifiedCells.keys) {
            let columns = changeManager.expressionColumns(forRow: id)
            if !columns.isEmpty { expressionColumns[id] = columns }
            for change in changeManager.pendingUpdate(forRow: id)?.cellChanges ?? [] {
                storedValues[id, default: [:]][change.columnIndex] = change.oldValue
            }
        }
    }

    // The cells a pending insert or edit marked as the default.
    func defaults(of row: Row) -> Set<Int> {
        (expressionColumns[row.id] ?? []).filter { row.values.indices.contains($0) && row.values[$0] == .columnDefault }
    }

    func sourceRow(_ row: Row, valueTypes: [Int: String]) -> SQLRowToStatementConverter.SourceRow {
        var stored = Array(row.values)
        for (index, value) in storedValues[row.id] ?? [:] where stored.indices.contains(index) {
            stored[index] = value
        }
        return SQLRowToStatementConverter.SourceRow(
            values: Array(row.values),
            storedValues: stored,
            isPendingInsert: insertedRowIDs.contains(row.id),
            defaultedColumns: defaults(of: row),
            expressionColumns: expressionColumns[row.id] ?? [],
            valueTypes: valueTypes
        )
    }
}
