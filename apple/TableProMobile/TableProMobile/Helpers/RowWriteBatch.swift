import Foundation
import TableProDatabase
import TableProModels
import TableProPluginKit

nonisolated enum RowWriteBatch: Sendable {
    case sql([String], any DatabaseDriver)
    case driver([PluginRowWrite], any DriverRowWriting)

    var isEmpty: Bool {
        switch self {
        case .sql(let statements, _): statements.isEmpty
        case .driver(let writes, _): writes.isEmpty
        }
    }

    var statements: [String] {
        switch self {
        case .sql(let statements, _): statements
        case .driver(let writes, _): writes.map(\.statement)
        }
    }

    @discardableResult
    func run() async throws -> Int {
        switch self {
        case .sql(let statements, let driver): try await driver.executeWrite(statements)
        case .driver(let writes, let writer): try await writer.run(writes)
        }
    }

    static func columnTypes(from details: [ColumnInfo]) -> [String: String] {
        Dictionary(details.map { ($0.name, $0.typeName) }, uniquingKeysWith: { first, _ in first })
    }

    static func update(
        table: String,
        schema: String?,
        database: String? = nil,
        type: DatabaseType,
        driver: any DatabaseDriver,
        columns: [String],
        columnDetails: [ColumnInfo],
        locator: RowLocator,
        changes: [(column: String, value: String?)]
    ) throws -> RowWriteBatch? {
        guard !changes.isEmpty else { return nil }
        if let writer = driver as? any DriverRowWriting {
            let writes = try writer.updateWrites(
                table: table, schema: schema, columns: columns, columnTypes: columnTypes(from: columnDetails),
                originalRow: locator.row, documentLocator: locator.documentLocator, changes: changes
            )
            return .driver(writes, writer)
        }
        guard let keys = locator.keyValues else { return nil }
        let sql = SQLBuilder.buildUpdate(
            table: table, schema: schema, database: database, type: type, driver: driver, changes: changes,
            primaryKeys: keys, columns: columnDetails
        )
        return .sql([sql], driver)
    }

    static func delete(
        table: String,
        schema: String?,
        database: String? = nil,
        type: DatabaseType,
        driver: any DatabaseDriver,
        columns: [String],
        columnDetails: [ColumnInfo],
        locator: RowLocator
    ) throws -> RowWriteBatch? {
        if let writer = driver as? any DriverRowWriting {
            let writes = try writer.deleteWrites(
                table: table, schema: schema, columns: columns, columnTypes: columnTypes(from: columnDetails),
                originalRow: locator.row, documentLocator: locator.documentLocator
            )
            return .driver(writes, writer)
        }
        guard let keys = locator.keyValues, !keys.isEmpty else { return nil }
        let sql = SQLBuilder.buildDelete(
            table: table, schema: schema, database: database, type: type, driver: driver, primaryKeys: keys,
            columns: columnDetails
        )
        return .sql([sql], driver)
    }

    static func deleteGroup(
        table: String,
        schema: String?,
        columns: [String],
        columnDetails: [ColumnInfo],
        locators: [RowLocator],
        writer: any DriverRowWriting
    ) throws -> RowWriteBatch? {
        guard !locators.isEmpty else { return nil }
        let writes = try writer.deleteWrites(
            table: table,
            schema: schema,
            columns: columns,
            columnTypes: columnTypes(from: columnDetails),
            rows: locators.map { (originalRow: $0.row, documentLocator: $0.documentLocator) }
        )
        return .driver(writes, writer)
    }

    // Groups identical every-column locators (by exact UTF-8 bytes) so ClickHouse's row-count guard allows deleting
    // all copies selected together.
    static func groupedForDelete(
        _ locators: [RowLocator],
        columns: [ColumnInfo],
        usesDriverWrites: Bool
    ) -> [[RowLocator]] {
        guard locators.count > 1, usesDriverWrites else {
            return locators.map { [$0] }
        }
        var groups: [(key: DeleteGroupKey?, locators: [RowLocator])] = []
        for locator in locators {
            guard locator.keyValues == nil else {
                groups.append((nil, [locator]))
                continue
            }
            let key = DeleteGroupKey(locator, columns: locator.columnNames(of: columns))
            if let existing = groups.firstIndex(where: { $0.key == key }) {
                groups[existing].locators.append(locator)
            } else {
                groups.append((key, [locator]))
            }
        }
        return groups.map(\.locators)
    }

    private struct DeleteGroupKey: Equatable {
        let columns: [String]
        let documentLocator: String?
        let cells: [[UInt8]?]

        init(_ locator: RowLocator, columns: [String]) {
            self.columns = columns
            documentLocator = locator.documentLocator
            // Raw UTF-8 bytes keep canonically equivalent Unicode strings apart, matching ClickHouse's equality.
            cells = locator.row.map { $0.map { Array($0.utf8) } }
        }
    }
}

// Escaping is a session fact (MySQL's NO_BACKSLASH_ESCAPES), which a redial can reset, so a write keeps its inputs and
// is built on the driver that runs it: SQL text built for one session never runs on another.
nonisolated struct PlannedRowWrite: Sendable {
    private let build: @Sendable (any DatabaseDriver) throws -> RowWriteBatch?

    init(_ build: @escaping @Sendable (any DatabaseDriver) throws -> RowWriteBatch?) {
        self.build = build
    }

    func batch(on driver: any DatabaseDriver) throws -> RowWriteBatch? {
        try build(driver)
    }

    static func update(
        table: String,
        schema: String?,
        database: String? = nil,
        type: DatabaseType,
        columns: [String],
        columnDetails: [ColumnInfo],
        locator: RowLocator,
        changes: [(column: String, value: String?)]
    ) -> PlannedRowWrite {
        PlannedRowWrite { driver in
            try RowWriteBatch.update(
                table: table, schema: schema, database: database, type: type, driver: driver, columns: columns,
                columnDetails: columnDetails, locator: locator, changes: changes
            )
        }
    }

    static func insert(
        table: String,
        schema: String?,
        database: String? = nil,
        type: DatabaseType,
        columns: [ColumnInfo],
        values: [String: PayloadValue]
    ) -> PlannedRowWrite {
        PlannedRowWrite { driver in
            try RowInsertPlanner.batch(
                table: table, schema: schema, database: database, type: type, driver: driver, columns: columns,
                rows: [PayloadRow(values: values)], allowAllDefaults: true, dropsEmptyPrimaryKey: false
            )
        }
    }
}
