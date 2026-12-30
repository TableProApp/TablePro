import Foundation
import TableProPluginKit

// Reads rows of one table by key, typed by the record, so a text key that reads as a number is still written as text.
// SQLite needs no type: without one a key is matched by the text it reads as, whatever it is stored as.
struct RewindKeyQuery {
    let target: DataWriteTarget
    let databaseType: DatabaseType
    let columnTypeNames: [String: String]
    let queryBuilder: TableQueryBuilder

    // `keys` holds one filter per key column, in the same order for every row. A query per group of rows the engine
    // takes in one condition for a single-column key, one per row for a composite one.
    //
    // `OR` over equality conditions is the only shape every engine's filter builder can express, and a composite key
    // needs `AND` within a row, which the builder applies to the whole query.
    func queries(keys: [[TableFilter]], columns: [String], addedItems: [String] = [], maxRows: Int = .max) -> [String] {
        guard keys.first?.count == 1 else {
            return keys.compactMap { query($0, logicMode: .and, columns: columns, addedItems: addedItems, limit: 1) }
        }
        let filters = keys.flatMap { $0 }
        let size = min(maxRows, SQLImportStatements.maxChainedRowConditions(forDatabaseTypeId: databaseType.rawValue))
        return stride(from: 0, to: filters.count, by: size).compactMap { start in
            let group = Array(filters[start...].prefix(size))
            return query(group, logicMode: .or, columns: columns, addedItems: addedItems, limit: group.count)
        }
    }

    func query(
        _ filters: [TableFilter],
        logicMode: FilterLogicMode,
        columns: [String],
        addedItems: [String] = [],
        limit: Int
    ) -> String? {
        let family = SQLTypeFamily.of(databaseType)
        let typeNames = family == .sqlite ? [:] : columnTypeNames
        let classifier = ColumnTypeClassifier(family: family)
        let typed = Set(filters.map(\.columnName)).sorted().compactMap { column in
            typeNames[column].map { (name: column, type: classifier.classify(rawTypeName: $0)) }
        }
        return queryBuilder.buildFilteredQuery(
            tableName: target.table,
            schemaName: target.schema,
            filters: filters,
            logicMode: logicMode,
            columns: typed.map(\.name),
            columnTypes: typed.map(\.type),
            selectColumns: columns,
            addedSelectItems: addedItems,
            limit: limit,
            window: addedItems.isEmpty
        )
    }
}
