//
//  LargeSQLiteRowSetTests.swift
//  TableProTests
//
//  Runs what a large delete and a large restore send on SQLite, which stops at 1,000 levels of nested ORs.
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct LargeSQLiteRowSetTests {
    enum Key: CaseIterable {
        case text
        case integer
        case twoColumns

        var definition: String {
            switch self {
            case .text: "id TEXT PRIMARY KEY, part TEXT, name TEXT"
            case .integer: "id INTEGER PRIMARY KEY, part TEXT, name TEXT"
            case .twoColumns: "id TEXT, part TEXT, name TEXT, PRIMARY KEY (id, part)"
            }
        }

        var columns: [String] { self == .twoColumns ? ["id", "part"] : ["id"] }

        func row(_ index: Int) -> [PluginCellValue] {
            [.text(self == .integer ? "\(index)" : "k\(index)"), .text("p\(index)"), .text("new")]
        }
    }

    private let columns = ["id", "part", "name"]
    nonisolated static let rowCounts = [999, 1_000, 3_000]

    @Test("Every selected row is deleted, however many there are", arguments: LargeSQLiteRowSetTests.Key.allCases, LargeSQLiteRowSetTests.rowCounts)
    func deletesEveryRow(key: Key, count: Int) throws {
        let database = try SQLiteItemsTable(key.definition, rows: (0..<count).map(key.row))
        let generator = try SQLStatementGenerator(
            tableName: "items", columns: columns, primaryKeyColumns: key.columns, databaseType: .sqlite
        )
        let statements = generator.generateAttributedStatements(
            from: (0..<count).map {
                RowChange(rowID: .existing($0), type: .delete, cellChanges: [], originalRow: key.row($0))
            },
            insertedRowData: [:],
            deletedRowIDs: Set((0..<count).map(RowID.existing)),
            insertedRowIDs: []
        )

        for attributed in statements {
            try database.run(attributed.statement.sql, attributed.statement.parameters)
        }

        #expect(statements.flatMap(\.rowIDs) == (0..<count).map(RowID.existing))
        #expect(try database.run("SELECT id FROM items").isEmpty)
    }

    @Test("Rows that reference each other are deleted together, which SQLite checks after each statement")
    func deletesRowsThatReferenceEachOther() throws {
        let count = 1_000
        // Every row's parent is the next one, so no statement can take only some of them.
        let database = try SQLiteItemsTable(
            "id TEXT PRIMARY KEY, part TEXT REFERENCES items(id), name TEXT",
            rows: (0..<count).reversed().map { index -> [PluginCellValue] in
                [.text("k\(index)"), index == count - 1 ? .null : .text("k\(index + 1)"), "new"]
            }
        )
        try database.run("PRAGMA foreign_keys = ON")
        let generator = try SQLStatementGenerator(
            tableName: "items", columns: columns, primaryKeyColumns: ["id"], databaseType: .sqlite
        )
        let rowIDs = (0..<count).map(RowID.existing)
        let statements = generator.generateStatements(
            from: rowIDs.enumerated().map { index, rowID in
                RowChange(rowID: rowID, type: .delete, cellChanges: [], originalRow: [.text("k\(count - 1 - index)"), .null, "new"])
            },
            insertedRowData: [:], deletedRowIDs: Set(rowIDs), insertedRowIDs: []
        )

        for statement in statements {
            try database.run(statement.sql, statement.parameters)
        }

        #expect(try database.run("SELECT id FROM items").isEmpty)
    }

    @Test(
        "A restore reads back every row of the save, typed or from a record that kept no types",
        arguments: [LargeSQLiteRowSetTests.Key.text, .integer], LargeSQLiteRowSetTests.rowCounts
    )
    func readsEveryRowBack(key: Key, count: Int) throws {
        let database = try SQLiteItemsTable(key.definition, rows: (0..<count).map(key.row))
        for types in [nil, ["id": key == .integer ? "INTEGER" : "TEXT", "name": "TEXT"]] as [[String: String]?] {
            let planner = restorePlanner(key: key, count: count, types: types)

            let current = try planner.readQueries().flatMap { try database.run($0) }.map { RewindCurrentRow(values: $0) }

            #expect(current.count == count)
            #expect(try planner.plan(currentRows: current).restorableCount == count)
        }
    }

    @Test("A delete counts what goes with it, however many two-column keys it holds", arguments: LargeSQLiteRowSetTests.rowCounts)
    func countsRowsReferencingTwoColumnKeys(count: Int) throws {
        let key = Key.twoColumns
        let database = try SQLiteItemsTable(key.definition, rows: (0..<count).map(key.row))
        try database.run("CREATE TABLE lines (item_id TEXT, item_part TEXT)")
        try database.run("INSERT INTO lines SELECT id, part FROM items")
        try database.run("CREATE TABLE notes (item_id TEXT, item_part TEXT)")
        try database.run("INSERT INTO notes SELECT id, part FROM items")
        let dialect = CascadeSQLDialect(
            quote: { "\"\($0)\"" }, qualifiedTable: { "\"\($0)\"" }, keyLiteral: { value, _ in "'\(value)'" }, nestsChainedConditions: true
        )
        let items = CascadeRowSet.keyed(
            table: "items", columns: key.columns, values: (0..<count).map { ["k\($0)", "p\($0)"] }
        )
        let lines = CascadeRowSet.referencing(
            table: "lines", columns: ["item_id", "item_part"], parentColumns: key.columns, parent: items
        )
        let notes = CascadeRowSet.referencing(
            table: "notes", columns: ["item_id", "item_part"], parentColumns: ["item_id", "item_part"], parent: lines
        )

        for (table, rows) in [("lines", lines), ("notes", notes)] {
            let effect = CascadeEffect(
                table: table, kind: .delete, constraints: [], paths: [rows], hasUnexpressiblePath: false
            )
            let condition = try #require(CascadeDeleteSQL.condition(for: effect, dialect: dialect))
            let counted = try database.run(CascadeDeleteSQL.countQuery(table: table, condition: condition, dialect: dialect))
            #expect(counted == [[.text("\(count)")]])
        }
    }

    private func restorePlanner(key: Key, count: Int, types: [String: String]?) -> RewindPlanner {
        let target = DataWriteTarget(database: "main", schema: nil, table: "items")
        let operations = (0..<count).map { index -> RowWriteOperation in
            let row = key.row(index)
            return RowWriteOperation(
                kind: .update, target: target, columns: columns, primaryKeyColumns: key.columns,
                preImage: Array(row.dropLast()) + ["old"], postImage: row, writtenColumns: ["name"], refusal: nil
            )
        }
        return RewindPlanner(
            record: RewindRecord(
                id: UUID(), historyId: nil, connectionId: UUID(), databaseType: .sqlite, target: target,
                capturedAt: Date(timeIntervalSince1970: 0), generatedColumns: [], identityColumns: [],
                columnTypeNames: types, operations: operations
            ),
            factory: RowChangeStatementFactory(
                tableName: "items", schemaName: nil, columns: columns, primaryKeyColumns: key.columns,
                databaseType: .sqlite, pluginDriver: nil
            ),
            queryBuilder: TableQueryBuilder(
                databaseType: .sqlite,
                dialect: PluginManager.shared.sqlDialect(for: .sqlite),
                pagination: .offset,
                dialectQuote: SQLEscaping.quoteIdentifier
            )
        )
    }
}
