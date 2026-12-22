//
//  DataSyncScriptBuilder.swift
//  TablePro
//
//  Turns one table's row differences into DML for the target. Inserts run
//  before updates before deletes, and parent tables before the tables that
//  reference them.
//

import Foundation
import TableProPluginKit

internal struct DataSyncStatements {
    internal var inserts: [SyncStatement] = []
    internal var updates: [SyncStatement] = []
    internal var deletes: [SyncStatement] = []

    internal var isEmpty: Bool {
        inserts.isEmpty && updates.isEmpty && deletes.isEmpty
    }

    internal var flattened: [SyncStatement] {
        inserts + updates + deletes
    }
}

internal struct DataSyncScriptBuilder {
    private let targetDriver: any PluginDatabaseDriver
    private let targetDatabaseType: DatabaseType
    private let sourceDatabaseType: DatabaseType?
    private let options: DataCompareOptions
    private let plan: DataComparePlan
    private let targetTypes: [String: ColumnType]
    // Values the two engines spell differently, reshaped before a source value is written: booleans,
    // MySQL zero-dates, zoned timestamps, PostgreSQL arrays and bit strings. The same coercion Object
    // Copy and Table Transfer apply.
    private let crossEngineCoercions: [String: (pair: CrossEngineValueCoercer.ColumnPair, from: SQLTypeFamily, to: SQLTypeFamily)]
    private let immutableColumns: Set<String>

    internal init(
        targetDriver: any PluginDatabaseDriver,
        targetDatabaseType: DatabaseType,
        sourceDatabaseType: DatabaseType? = nil,
        options: DataCompareOptions,
        plan: DataComparePlan,
        immutableColumns: Set<String> = []
    ) {
        self.targetDriver = targetDriver
        self.targetDatabaseType = targetDatabaseType
        self.sourceDatabaseType = sourceDatabaseType
        self.options = options
        self.plan = plan
        self.immutableColumns = Set(immutableColumns.map { $0.lowercased() })
        var types: [String: ColumnType] = [:]
        var coercions: [String: (pair: CrossEngineValueCoercer.ColumnPair, from: SQLTypeFamily, to: SQLTypeFamily)] = [:]
        for column in plan.columns {
            if let coercion = Self.crossEngineCoercion(of: column, targetDatabaseType: targetDatabaseType) {
                coercions[column.name.lowercased()] = coercion
            }
            guard let type = column.targetColumnType else { continue }
            types[column.name.lowercased()] = type
        }
        self.targetTypes = types
        self.crossEngineCoercions = coercions
    }

    private static func crossEngineCoercion(
        of column: CompareColumn,
        targetDatabaseType: DatabaseType
    ) -> (pair: CrossEngineValueCoercer.ColumnPair, from: SQLTypeFamily, to: SQLTypeFamily)? {
        guard let sourceFamily = column.sourceFamily, let sourceType = column.sourceType else { return nil }
        let targetFamily = column.targetFamily ?? SQLTypeFamily.of(targetDatabaseType)
        // Only a cross-family sync reshapes a value; within one engine a boolean, a zero-date or an
        // array is already in the spelling the target reads.
        guard sourceFamily != targetFamily else { return nil }
        let pair = CrossEngineValueCoercer.ColumnPair(
            source: SQLTypeParser.parse(sourceType, family: sourceFamily).kind,
            target: SQLTypeParser.parse(column.targetType ?? sourceType, family: targetFamily).kind
        )
        guard CrossEngineValueCoercer.needsCoercion(pair, from: sourceFamily, to: targetFamily) else { return nil }
        return (pair, sourceFamily, targetFamily)
    }

    // A value read from the source, which the target may spell differently.
    private func sourceLiteral(_ value: PluginCellValue, column: String) -> String {
        guard let coercion = crossEngineCoercions[column.lowercased()] else { return literal(value, column: column) }
        let coerced = CrossEngineValueCoercer.coerce(value, pair: coercion.pair, from: coercion.from, to: coercion.to)
        return literal(coerced, column: column)
    }

    internal func build(entries: [RowDiffEntry]) -> [SyncStatement] {
        var statements = DataSyncStatements()
        for entry in entries {
            append(entry, into: &statements)
        }
        finish(&statements)
        return statements.flattened
    }

    internal func append(_ entry: RowDiffEntry, into statements: inout DataSyncStatements) {
        guard options.writesRows(of: entry.kind) else { return }
        /// A row whose only difference sits in a column the target computes has nothing to write:
        /// the statement would set every other column to the value it already holds.
        if entry.kind == .update, !entry.cellDifferences.isEmpty,
           !entry.cellDifferences.contains(where: { plan.updatableColumns.contains($0.column) }) {
            return
        }
        switch entry.kind {
        case .insert:
            guard let row = entry.sourceRow else { return }
            statements.inserts.append(insertStatement(row: row, entry: entry))
        case .update:
            guard let source = entry.sourceRow, let target = entry.targetRow,
                  let statement = updateStatement(source: source, target: target, entry: entry) else { return }
            statements.updates.append(statement)
        case .delete:
            guard let row = entry.targetRow, let statement = deleteStatement(row: row, entry: entry) else { return }
            statements.deletes.append(statement)
        case .identical, .conflict:
            return
        }
    }

    internal func finish(_ statements: inout DataSyncStatements) {
        guard !statements.inserts.isEmpty, identityInsertStyle == .identityInsertSession else { return }
        let table = qualifiedTable
        let scope = "identity-insert|\(plan.targetSchema ?? "")|\(plan.table)"
        let session = ExplicitIdentityInsert.sessionStatements(for: table)
        let closingSQL = session.close
        let open = SyncStatement(
            sql: session.open,
            objectName: plan.id,
            summary: String(format: String(localized: "Allow explicit identity values in %@"), plan.table),
            sessionEffect: .opens(scope: scope, closingSQL: closingSQL)
        )
        let close = SyncStatement(
            sql: closingSQL,
            objectName: plan.id,
            summary: String(format: String(localized: "Stop allowing explicit identity values in %@"), plan.table),
            sessionEffect: .closes(scope: scope)
        )
        statements.inserts = [open] + statements.inserts + [close]
    }

    private var identityInsertStyle: ExplicitIdentityInsert? {
        guard plan.insertsIntoIdentityColumn else { return nil }
        return ExplicitIdentityInsert.style(for: targetDatabaseType)
    }

    private var qualifiedTable: String {
        SchemaQualifiedName.render(
            name: plan.table,
            schema: plan.targetSchema,
            databaseType: targetDatabaseType,
            quote: targetDriver.quoteIdentifier
        )
    }

    private func literal(_ value: PluginCellValue, column: String) -> String {
        CompareSQLLiteral.literal(
            for: value,
            columnType: targetTypes[column.lowercased()],
            databaseType: targetDatabaseType,
            driver: targetDriver
        )
    }

    private func insertStatement(row: DataRow, entry: RowDiffEntry) -> SyncStatement {
        let columns = plan.writeColumns
        let columnList = columns.map { targetDriver.quoteIdentifier($0) }.joined(separator: ", ")
        let valueList = columns.map { sourceLiteral(row.value(for: $0), column: $0) }.joined(separator: ", ")
        let override = identityInsertStyle == .overridingSystemValue ? " OVERRIDING SYSTEM VALUE" : ""
        return SyncStatement(
            sql: "INSERT INTO \(qualifiedTable) (\(columnList))\(override) VALUES (\(valueList))",
            objectName: plan.id,
            summary: String(format: String(localized: "Insert row %@ into %@"), entry.keyDescription, plan.table),
            hazards: unreadableValueHazards(row, columns: columns, entry: entry),
            expectedRowCount: 1
        )
    }

    private func updateStatement(source: DataRow, target: DataRow, entry: RowDiffEntry) -> SyncStatement? {
        let updatable = plan.updatableColumns
        let changedKeys = updatable.filter { plan.isKeyColumn($0) && entry.differs(in: $0) }
        // The target refuses any assignment of an immutable column, so only a differing one is sent, to be refused.
        let assignable = updatable.filter {
            !plan.isKeyColumn($0) && (!immutableColumns.contains($0.lowercased()) || entry.differs(in: $0))
        } + changedKeys
        guard !assignable.isEmpty, let predicate = keyPredicate(row: target) else { return nil }
        let assignments = assignable
            .map { "\(targetDriver.quoteIdentifier($0)) = \(sourceLiteral(source.value(for: $0), column: $0))" }
            .joined(separator: ", ")
        let table = qualifiedTable
        return SyncStatement(
            sql: targetDriver.rowUpdateStatement(table: table, assignments: assignments, predicate: predicate)
                ?? "UPDATE \(table) SET \(assignments) WHERE \(predicate)",
            objectName: plan.id,
            summary: String(format: String(localized: "Update row %@ in %@"), entry.keyDescription, plan.table),
            hazards: unreadableKeyHazards(entry) + unreadableValueHazards(source, columns: assignable, entry: entry)
                + unreadableTargetHazards(target, columns: assignable, entry: entry),
            expectedRowCount: 1
        )
    }

    private func deleteStatement(row: DataRow, entry: RowDiffEntry) -> SyncStatement? {
        guard let predicate = keyPredicate(row: row) else { return nil }
        let table = qualifiedTable
        return SyncStatement(
            sql: targetDriver.rowDeleteStatement(table: table, predicate: predicate)
                ?? "DELETE FROM \(table) WHERE \(predicate)",
            objectName: plan.id,
            summary: String(format: String(localized: "Delete row %@ from %@"), entry.keyDescription, plan.table),
            hazards: [SyncHazard(
                kind: .dataLoss,
                severity: .refusedByDefault,
                explanation: String(
                    format: String(localized: "Deleting row %@ from %@ permanently removes it."),
                    entry.keyDescription, plan.table
                )
            )] + unreadableKeyHazards(entry),
            expectedRowCount: 1
        )
    }

    // A key either side read with U+FFFD can pair the row with another, or name another on the target.
    private func unreadableKeyHazards(_ entry: RowDiffEntry) -> [SyncHazard] {
        let sides: [(row: DataRow?, type: DatabaseType?)] = [
            (entry.targetRow, targetDatabaseType), (entry.sourceRow, sourceDatabaseType)
        ]
        let readable = sides.allSatisfy { side in
            guard let row = side.row, let type = side.type else { return true }
            return !plan.keyColumns.contains { RowMatchPolicy.holdsUnreadableText(row.value(for: $0), databaseType: type) }
        }
        guard !readable else { return [] }
        return [SyncHazard(
            kind: .notSupportedByTarget,
            severity: .refusedByDefault,
            explanation: String(
                format: String(localized: "The key of row %@ in %@ holds text the server sent in a form that could not be read, so the statement could change another row."),
                entry.keyDescription, plan.table
            )
        )]
    }

    // Written to the target, a value a SQL Server source read with U+FFFD replaces the byte it could not read.
    private func unreadableValueHazards(_ row: DataRow, columns: [String], entry: RowDiffEntry) -> [SyncHazard] {
        guard let sourceDatabaseType, columns.contains(where: {
            RowMatchPolicy.holdsUnreadableText(row.value(for: $0), databaseType: sourceDatabaseType)
        }) else { return [] }
        return [SyncHazard(
            kind: .dataLoss,
            severity: .refusedByDefault,
            explanation: String(
                format: String(localized: "Row %@ in %@ holds text the server sent in a form that could not be read, so the target would get other text."),
                entry.keyDescription, plan.table
            )
        )]
    }

    // The compare cannot tell such target text from the source's, so the update may write what the target holds.
    private func unreadableTargetHazards(_ row: DataRow, columns: [String], entry: RowDiffEntry) -> [SyncHazard] {
        guard columns.contains(where: {
            RowMatchPolicy.holdsUnreadableText(row.value(for: $0), databaseType: targetDatabaseType)
        }) else { return [] }
        return [SyncHazard(
            kind: .dataLoss,
            severity: .warning,
            explanation: String(
                format: String(localized: "Row %@ in %@ holds text the target server sent in a form that could not be read, so the update replaces it with the source's text."),
                entry.keyDescription, plan.table
            )
        )]
    }

    private func keyPredicate(row: DataRow) -> String? {
        guard !plan.keyColumns.isEmpty else { return nil }
        return plan.keyColumns
            .map { column -> String in
                let quoted = targetDriver.quoteIdentifier(column)
                let value = row.value(for: column)
                if case .null = value { return "\(quoted) IS NULL" }
                return "\(quoted) = \(literal(value, column: column))"
            }
            .joined(separator: " AND ")
    }
}
