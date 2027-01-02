//
//  D1TablePage.swift
//  TablePro
//

import Foundation
import os
import TableProPluginKit

/// A page of a table as the app writes one, sent with the digits of each integer D1 would round next to the row's own
/// values. The table's columns are known by then, so the page costs one read.
nonisolated struct D1TablePage {
    let table: String
    let sql: String
    private let digitColumns: [String]

    // D1 refuses a result with more columns.
    private static let maxResultColumns = 100
    private static let range = "BETWEEN -\(D1RoundedIntegers.largestExact) AND \(D1RoundedIntegers.largestExact)"

    init?(_ statement: String, columnsOfTable: (String) -> [PluginColumnInfo]?) {
        guard let head = Head(statement), let columns = columnsOfTable(head.table) else { return nil }
        let table = Self.quoted(head.table)
        let names = columns.filter { Self.mayHoldIntegers($0.dataType) }.map(\.name)
            .filter { head.columns?.contains($0) ?? true }
        guard !names.isEmpty, (head.columns?.count ?? columns.count) + names.count <= Self.maxResultColumns else {
            return nil
        }
        // Named through the table: SQLite reads a lone "name" that is no column as the text 'name'.
        let digits = names.enumerated().map { index, name in
            let column = "\(table).\(Self.quoted(name))"
            return "CASE WHEN typeof(\(column)) = 'integer' AND \(column) NOT \(Self.range) "
                + "THEN CAST(\(column) AS TEXT) END AS tablepro_digits_\(index)"
        }
        self.table = head.table
        digitColumns = names
        sql = "\(head.selectList), \(digits.joined(separator: ", "))\(head.remainder)"
    }

    /// The rows as the table has them, each large integer with its digits.
    func rows(from answer: D1RawResults) -> D1RawResults {
        let names = answer.columns ?? []
        let count = names.count - digitColumns.count
        guard count > 0 else { return answer }
        let columns = Array(names.prefix(count))
        let targets = digitColumns.map { columns.firstIndex(of: $0) }
        let rows = (answer.rows ?? []).map { row in
            var values = Array(row.prefix(count))
            for (digits, target) in zip(row.dropFirst(count), targets) {
                if let target, values.indices.contains(target), case .string = digits { values[target] = digits }
            }
            return values
        }
        return D1RawResults(columns: columns, rows: rows, exactColumns: Set(targets.compactMap { $0 }))
    }

    // SQLite turns a number into text in a text column. In any other column a large number is asked about, since a
    // whole real looks the same as a rounded integer.
    private static func mayHoldIntegers(_ declaredType: String) -> Bool {
        let type = declaredType.uppercased()
        return type.contains("INT") || !["CHAR", "CLOB", "TEXT"].contains { type.contains($0) }
    }

    private static func quoted(_ name: String) -> String {
        "\"\(name.replacingOccurrences(of: "\"", with: "\"\"", options: .literal))\""
    }

    /// `SELECT * FROM "t"` or `SELECT "a", "b" FROM "t"`, and what follows it. Anything else is not read as a page.
    private struct Head {
        let selectList: String
        let columns: [String]?
        let table: String
        /// From ` FROM` on, as written.
        let remainder: String

        init?(_ statement: String) {
            guard statement.hasPrefix("SELECT ") else { return nil }
            var rest = statement.dropFirst("SELECT ".count)
            if rest.hasPrefix("* FROM ") {
                columns = nil
                rest = rest.dropFirst()
            } else {
                var names: [String] = []
                while true {
                    guard let name = Self.takeName(&rest) else { return nil }
                    names.append(name)
                    guard rest.hasPrefix(", ") else { break }
                    rest = rest.dropFirst(2)
                }
                guard rest.hasPrefix(" FROM ") else { return nil }
                columns = names
            }
            selectList = String(statement[..<rest.startIndex])
            remainder = String(rest)
            rest = rest.dropFirst(" FROM ".count)
            guard let table = Self.takeName(&rest),
                  rest.isEmpty || [" WHERE ", " ORDER BY ", " LIMIT ", "\nLIMIT "].contains(where: { rest.hasPrefix($0) })
            else { return nil }
            self.table = table
        }

        private static func takeName(_ text: inout Substring) -> String? {
            guard text.first == "\"" else { return nil }
            text = text.dropFirst()
            var name = ""
            while let character = text.first {
                text = text.dropFirst()
                guard character == "\"" else {
                    name.append(character)
                    continue
                }
                guard text.first == "\"" else { return name }
                name.append("\"")
                text = text.dropFirst()
            }
            return nil
        }
    }
}

/// Each table's columns as last read, and no view's: a page names a column several times, and SQLite would compute a
/// view's expression each time. The app reads the columns on one connection and the rows on another, so they are kept
/// per database and not per driver. A stale entry costs one refused read.
nonisolated enum D1KnownColumns {
    private struct Table: Hashable {
        let database: String
        let name: String
    }

    private static let known = OSAllocatedUnfairLock<[Table: [PluginColumnInfo]]>(initialState: [:])

    static func columns(of table: String, in database: String) -> [PluginColumnInfo]? {
        known.withLock { $0[Table(database: database, name: table)] }
    }

    static func set(_ columns: [PluginColumnInfo]?, for table: String, in database: String) {
        known.withLock { $0[Table(database: database, name: table)] = columns }
    }
}
