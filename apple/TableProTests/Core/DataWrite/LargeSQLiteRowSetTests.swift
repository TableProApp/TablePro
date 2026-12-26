//
//  LargeSQLiteRowSetTests.swift
//  TableProTests
//
//  Runs what a large delete and a large restore send on SQLite, which stops at 1,000 levels of nested ORs.
//

import Foundation
import SQLite3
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
        let database = try Database(key.definition, rows: (0..<count).map(key.row))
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
        let database = try Database(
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
        let database = try Database(key.definition, rows: (0..<count).map(key.row))
        for types in [nil, ["id": key == .integer ? "INTEGER" : "TEXT", "name": "TEXT"]] as [[String: String]?] {
            let planner = restorePlanner(key: key, count: count, types: types)

            let current = try planner.readQueries().flatMap { try database.run($0) }.map { RewindCurrentRow(values: $0) }

            #expect(current.count == count)
            #expect(try planner.plan(currentRows: current).restorableCount == count)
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

private struct SQLiteFailure: Error {
    let message: String
}

private final class Database {
    private var handle: OpaquePointer?

    init(_ definition: String, rows: [[PluginCellValue]]) throws {
        guard sqlite3_open(":memory:", &handle) == SQLITE_OK else { throw SQLiteFailure(message: "open") }
        try run("CREATE TABLE items (\(definition))")
        try run("BEGIN")
        for row in rows {
            try run("INSERT INTO items VALUES (?, ?, ?)", row.map(\.asAny))
        }
        try run("COMMIT")
    }

    deinit {
        sqlite3_close_v2(handle)
    }

    @discardableResult
    func run(_ sql: String, _ parameters: [Any?] = []) throws -> [[PluginCellValue]] {
        var statement: OpaquePointer?
        guard sqlite3_prepare_v2(handle, sql, -1, &statement, nil) == SQLITE_OK else { throw failure() }
        defer { sqlite3_finalize(statement) }
        let transient = unsafeBitCast(-1, to: sqlite3_destructor_type.self)
        for (offset, parameter) in parameters.enumerated() {
            guard let text = parameter as? String else {
                sqlite3_bind_null(statement, Int32(offset + 1))
                continue
            }
            sqlite3_bind_text(statement, Int32(offset + 1), text, -1, transient)
        }
        var rows: [[PluginCellValue]] = []
        while true {
            switch sqlite3_step(statement) {
            case SQLITE_ROW:
                rows.append((0..<sqlite3_column_count(statement)).map { column in
                    sqlite3_column_text(statement, column).map { PluginCellValue.text(String(cString: $0)) } ?? .null
                })
            case SQLITE_DONE:
                return rows
            default:
                throw failure()
            }
        }
    }

    private func failure() -> SQLiteFailure {
        SQLiteFailure(message: String(cString: sqlite3_errmsg(handle)))
    }
}
