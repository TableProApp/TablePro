//
//  StoredRowRead.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// Each written row's values as the server returned them, by operation and then by column.
typealias StoredRowValues = [Int: [Int: PluginCellValue]]

// Reads back the rows a save wrote. The server may spell a value another way, `12.5` as `12.50`, and a restore compares
// text, so the record has to hold the server's spelling.
struct StoredRowRead: Sendable {
    struct Query: Sendable {
        let statement: ParameterizedStatement
        // The operation each key position names.
        let operations: [Int]
        // The columns that follow the key position in a row.
        let columns: [Int]
    }

    static let maxKeysPerQuery = 100

    // SQL Server and Oracle can mask what a SELECT returns, and a restore would write the mask over the real value.
    private static let families: Set<TransactionEngineFamily> = [.sqlite, .postgres, .cockroach, .mysql]

    let queries: [Query]
    // Asked of SQLite when a row took a new key, since a table can declare that it replaces the row that held it.
    private let tableDefinition: ParameterizedStatement?
    private let keyColumns: [Int]
    let tableName: String
    let databaseType: DatabaseType

    // Nil when there is nothing a read could improve.
    init?(
        operations: [RowWriteOperation],
        databaseType: DatabaseType,
        columnTypeNames: [String: String],
        statements: SQLStatementGenerator
    ) {
        // Where a count tells an update that reached its row from one that did not.
        let family = TransactionEngineFamily.of(databaseType)
        guard let first = operations.first, !first.primaryKeyColumns.isEmpty,
              DataWriteRowCounts.countsMatchedRows(for: databaseType), Self.families.contains(family),
              // The table's metadata can load between the plan and the save, and a reordered key would name another row.
              statements.columns == first.columns, statements.primaryKeyColumns == first.primaryKeyColumns
        else { return nil }
        // MySQL cuts a FLOAT it sends for a statement with parameters, and a restore compares the whole value.
        let cutFloats = family == .mysql
            ? Set(first.columns.filter { MySQLServerValues.isFloatWithoutDecimals(columnTypeNames[$0] ?? "") }) : []
        guard cutFloats.isDisjoint(with: first.primaryKeyColumns) else { return nil }

        let keys = operations.map { $0.kind == .delete ? nil : $0.key(in: $0.postImage) }
        let uses = keys.compactMap { $0 }.reduce(into: [[PluginCellValue]: Int]()) { $0[$1, default: 0] += 1 }
        let readable = operations.indices.filter { index in
            let operation = operations[index]
            guard let key = keys[index], uses[key] == 1, operation.isReversible, operation.rowLocator == nil
            else { return false }
            return !(family == .mysql && operation.kind == .insert && key.contains(where: \.isZero))
        }
        guard !Self.mayReuseKeys(operations, reading: Set(readable)) else { return nil }
        tableDefinition = family == .sqlite && operations.contains(where: \.takesNewKey)
            ? statements.sqliteTableDefinitionStatement() : nil

        // Each key value is bound to name the row and again to find it, and a SQLite number twice each time.
        let batchSize = max(1, min(
            Self.maxKeysPerQuery,
            SQLImportStatements.maxChainedRowConditions(forDatabaseTypeId: databaseType.rawValue),
            statements.maxBindParameters / (first.primaryKeyColumns.count * 4)
        ))
        func batches(of indices: [Int], reading columns: [Int]) -> [Query] {
            stride(from: 0, to: indices.count, by: batchSize).compactMap { start in
                let batch = Array(indices[start...].prefix(batchSize))
                return statements.keyedRowsStatement(
                    keys: batch.compactMap { keys[$0] },
                    selectColumns: columns.map { first.columns[$0] }
                ).map { Query(statement: $0, operations: batch, columns: columns) }
            }
        }

        // Grouped by the columns read, so a large value a row did not write stays on the server.
        let groups = Dictionary(grouping: readable) { operations[$0].columnsToReadBack(except: cutFloats) }
        self.queries = groups.sorted { $0.value[0] < $1.value[0] }.flatMap { batches(of: $0.value, reading: $0.key) }
        keyColumns = first.primaryKeyColumns.compactMap { first.columns.firstIndex(of: $0) }
        tableName = first.target.table
        self.databaseType = databaseType
        guard !self.queries.isEmpty else { return nil }
    }

    // Empty unless each operation found one row of its own: two keys the server holds equal can name the same one.
    func run(on driver: DatabaseDriver) async throws -> StoredRowValues {
        if let tableDefinition {
            let found = try await driver.executeParameterized(
                query: tableDefinition.sql, parameters: tableDefinition.parameters
            )
            guard found.rows.count == 1, let definition = found.rows[0].first?.asText,
                  definition.range(of: "REPLACE", options: .caseInsensitive) == nil
            else { return [:] }
        }
        var stored: StoredRowValues = [:]
        for query in queries {
            let rows = try await Self.rows(of: query, on: driver)
            guard rows.count == query.operations.count else { return [:] }
            for row in rows { stored[row.operation] = row.values }
        }
        let keys = Set(stored.values.map { row in keyColumns.map { row[$0] } })
        return keys.count == queries.reduce(0) { $0 + $1.operations.count } ? stored : [:]
    }

    // A delete can cascade to an edited row, so a row that took a new key and is not read back may sit where the edited
    // one was.
    private static func mayReuseKeys(_ operations: [RowWriteOperation], reading readable: Set<Int>) -> Bool {
        operations.contains { $0.kind == .delete }
            && operations.enumerated().contains { !readable.contains($0.offset) && $0.element.takesNewKey }
    }

    private static func rows(
        of query: Query,
        on driver: DatabaseDriver
    ) async throws -> [(operation: Int, values: [Int: PluginCellValue])] {
        let result = try await driver.executeParameterized(
            query: query.statement.sql, parameters: query.statement.parameters, context: query.statement.context
        )
        return result.rows.compactMap { row in
            guard row.count == query.columns.count + 1,
                  let position = row[0].asText.flatMap({ Int($0) }), query.operations.indices.contains(position)
            else { return nil }
            return (query.operations[position], Dictionary(uniqueKeysWithValues: zip(query.columns, row.dropFirst())))
        }
    }

    static func recording(_ stored: StoredRowValues, in operations: [RowWriteOperation]) -> [RowWriteOperation] {
        operations.enumerated().map { index, operation in
            stored[index].map(operation.holding) ?? operation
        }
    }
}

private extension RowWriteOperation {
    var takesNewKey: Bool {
        kind == .insert || (kind == .update && !Set(writtenColumns).isDisjoint(with: primaryKeyColumns))
    }

    // Nil unless every key column has a text form, which a restore needs to find the row again.
    func key(in image: [PluginCellValue]?) -> [PluginCellValue]? {
        guard let image else { return nil }
        var key: [PluginCellValue] = []
        for column in primaryKeyColumns {
            guard let index = columns.firstIndex(of: column), index < image.count, image[index].asText != nil
            else { return nil }
            key.append(image[index])
        }
        return key
    }

    func columnsToReadBack(except skipped: Set<String>) -> [Int] {
        let read = Set(primaryKeyColumns + writtenColumns).subtracting(skipped)
        return columns.indices.filter { read.contains(columns[$0]) }
    }

    func holding(_ stored: [Int: PluginCellValue]) -> RowWriteOperation {
        guard var image = postImage, stored.keys.allSatisfy({ image.indices.contains($0) }) else { return self }
        // An engine that applies a write late still shows the row as it was.
        if let preImage, stored.allSatisfy({ preImage.indices.contains($0.key) && preImage[$0.key] == $0.value }) {
            return self
        }
        var operation = self
        guard !stored.values.contains(where: RowWriteOperationBuilder.exceedsCapture) else {
            operation.refusal = .valueTooLarge
            return operation
        }
        for (column, value) in stored { image[column] = value }
        operation.postImage = image
        operation.steps = steps.map { $0.endingWith(stored) }
        return operation
    }
}

private extension PluginCellValue {
    // MySQL numbers a new row itself when its AUTO_INCREMENT column is given one of these.
    var isZero: Bool {
        guard let text = asText?.trimmingCharacters(in: .whitespaces) else { return false }
        return text.isEmpty || Double(text) == 0
    }
}

private extension [RowWriteStep] {
    // Only the last step to write a column left the value the server holds.
    func endingWith(_ stored: [Int: PluginCellValue]) -> [RowWriteStep] {
        var steps = self
        for (column, value) in stored {
            guard let index = steps.lastIndex(where: { $0.columns.contains(column) }) else { continue }
            steps[index] = steps[index].leaving(value, in: column)
        }
        return steps
    }
}

private extension RowWriteStep {
    func leaving(_ value: PluginCellValue, in column: Int) -> RowWriteStep {
        RowWriteStep(
            order: order, columns: columns, before: before,
            after: zip(columns, after).map { $0 == column ? value : $1 },
            beforeAbsent: beforeAbsent, afterAbsent: afterAbsent
        )
    }
}
