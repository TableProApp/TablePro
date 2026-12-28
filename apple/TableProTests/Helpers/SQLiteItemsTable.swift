//
//  SQLiteItemsTable.swift
//  TableProTests
//

import Foundation
import SQLite3
@testable import TablePro
import TableProPluginKit

struct SQLiteFailure: Error {
    let message: String
}

// One table named `items`, with the three columns the definition gives it.
final class SQLiteItemsTable {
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

    // The rows the last INSERT, UPDATE or DELETE changed.
    var changes: Int { Int(sqlite3_changes(handle)) }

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
