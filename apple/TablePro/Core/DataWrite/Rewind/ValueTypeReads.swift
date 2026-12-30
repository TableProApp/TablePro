import Foundation
import TableProPluginKit

// The types a save's old values hold, read by key inside the save before it replaces them. The text of a sql_variant
// alone goes back as nvarchar.
struct ValueTypeReads: Sendable {
    let queries: [String]
    private let keyCount: Int
    // The column each item after the key describes.
    private let columns: [Int]
    private let operations: [RowWriteOperation]
    private let positions: [RewindRowKey: Int]

    // Nil when nothing a rewind would write back needs one.
    init?(
        operations: [RowWriteOperation],
        columnTypeNames: [String: String],
        databaseType: DatabaseType,
        queryBuilder: TableQueryBuilder,
        expression: (_ column: String, _ typeName: String) -> String?
    ) {
        guard let first = operations.first, !first.primaryKeyColumns.isEmpty else { return nil }
        let typed = first.typedColumns(databaseType: databaseType, columnTypeNames: columnTypeNames)
        guard !typed.isEmpty else { return nil }
        var wanted: Set<Int> = []
        var keys: [[TableFilter]] = []
        var positions: [RewindRowKey: Int] = [:]
        for (position, operation) in operations.enumerated() where operation.refusal == nil {
            let columns = operation.valuesToRestore(in: typed)
            guard !columns.isEmpty, let preImage = operation.preImage else { continue }
            let key = operation.primaryKeyColumns.compactMap { column -> TableFilter? in
                guard let index = operation.columns.firstIndex(of: column), preImage.indices.contains(index),
                      let text = preImage[index].asText else { return nil }
                return TableFilter(columnName: column, filterOperator: .equal, value: text)
            }
            // The builder leaves out a condition with a blank value, and the read would take the whole table.
            guard key.count == operation.primaryKeyColumns.count, key.allSatisfy(\.isValid) else { continue }
            wanted.formUnion(columns)
            keys.append(key)
            positions[RewindRowKey(values: key.map { .text($0.value) })] = position
        }
        let items = wanted.sorted().compactMap { column in
            expression(first.columns[column], columnTypeNames[first.columns[column]] ?? "").map { (column, $0) }
        }
        guard !items.isEmpty else { return nil }
        let query = RewindKeyQuery(
            target: first.target, databaseType: databaseType, columnTypeNames: columnTypeNames, queryBuilder: queryBuilder
        )
        queries = query.queries(
            keys: keys, columns: first.primaryKeyColumns + items.map { first.columns[$0.0] }, addedItems: items.map(\.1), maxRows: Self.rowsPerQuery
        )
        keyCount = first.primaryKeyColumns.count
        columns = items.map(\.0)
        self.operations = operations
        self.positions = positions
    }

    // One condition per row in one statement, which the server has to plan.
    private static let rowsPerQuery = 200

    // By operation, then by column. The type of a value another session replaced since the row was loaded is left out,
    // and so is one that cannot hold the value: a restore refuses that row.
    func types(on driver: any DatabaseDriver) async throws -> [Int: [Int: String]] {
        var types: [Int: [Int: String]] = [:]
        for query in queries {
            for row in try await driver.execute(query: query).rows where row.count == keyCount + columns.count * 2 {
                guard let position = positions[RewindRowKey(values: Array(row.prefix(keyCount)))],
                      let preImage = operations[position].preImage else { continue }
                for (offset, column) in columns.enumerated() {
                    guard row[keyCount + offset] == preImage[column],
                          let type = row[keyCount + columns.count + offset].asText,
                          driver.literal(for: preImage[column], valueType: type) != nil else { continue }
                    types[position, default: [:]][column] = type
                }
            }
        }
        return types
    }
}

extension [RowWriteOperation] {
    func recording(valueTypes: [Int: [Int: String]]) -> [RowWriteOperation] {
        guard !valueTypes.isEmpty else { return self }
        return enumerated().map { position, operation in
            var operation = operation
            operation.valueTypes = valueTypes[position]
            return operation
        }
    }
}
