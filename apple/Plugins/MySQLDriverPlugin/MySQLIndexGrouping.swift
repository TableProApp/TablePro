//
//  MySQLIndexGrouping.swift
//  MySQLDriverPlugin
//

import Foundation
import TableProMySQLCore
import TableProPluginKit

/// One row of `SHOW INDEX` or `INFORMATION_SCHEMA.STATISTICS`, in the fields both spell the same.
struct MySQLIndexRow {
    let table: String
    let index: String
    let key: MySQLIndexKey
    let isNonUnique: Bool
    let type: String
    // What no field holds, as `ADD INDEX` writes it after the keys.
    var options: [String] = []

    init(table: String, index: String, key: MySQLIndexKey, isNonUnique: Bool, type: String) {
        self.table = table
        self.index = index
        self.key = key
        self.isNonUnique = isNonUnique
        self.type = type
    }

    init?(
        table: String,
        index: String,
        column: String?,
        catalogExpression: String?,
        prefixLength: Int?,
        collation: String?,
        isNonUnique: Bool,
        type: String
    ) {
        let part: MySQLIndexKeyPart
        if let column {
            part = .column(column, prefixLength: prefixLength)
        } else if let catalogExpression {
            part = .expression(MySQLFunctionalKeyParts.unescaped(catalogExpression))
        } else {
            return nil
        }
        self.init(
            table: table,
            index: index,
            key: MySQLIndexKey(part: part, isDescending: collation == "D"),
            isNonUnique: isNonUnique,
            type: type
        )
    }

    // `hidden` is MySQL's INVISIBLE or MariaDB's IGNORED. A backslash is doubled: the text is respelled for the session.
    static func options(comment: String?, hidden: String?) -> [String] {
        let quoted = comment?.nilIfEmpty.map { text in
            let escaped = text
                .replacingOccurrences(of: "\\", with: "\\\\", options: .literal)
                .replacingOccurrences(of: "'", with: "''", options: .literal)
            return "COMMENT '\(escaped)'"
        }
        return [quoted, hidden].compactMap { $0 }
    }
}

// `INFORMATION_SCHEMA.STATISTICS` with the columns the server's release has.
struct MySQLIndexCatalog {
    private let expression: String
    private let comment: String
    private let hidden: (word: String, catalogColumn: String, hiddenValue: String)?

    init(banner: String?, flavor: MySQLServerFlavor) {
        expression = MySQLFunctionalKeyParts.catalogReportsExpressions(banner: banner, flavor: flavor) ? "EXPRESSION" : "NULL"
        comment = MySQLServerVersion.hasIndexComments(banner: banner, flavor: flavor) ? "INDEX_COMMENT" : "NULL"
        hidden = MySQLServerVersion.hiddenIndex(banner: banner, flavor: flavor)
    }

    func query(database: String) -> String {
        """
        SELECT
            TABLE_NAME, INDEX_NAME, COLUMN_NAME,
            CAST(NON_UNIQUE AS CHAR), INDEX_TYPE, CAST(SUB_PART AS CHAR),
            COLLATION, \(expression), \(comment), \(hidden?.catalogColumn ?? "NULL")
        FROM INFORMATION_SCHEMA.STATISTICS
        WHERE TABLE_SCHEMA = '\(mysqlEscapeStringLiteral(database))'
        ORDER BY TABLE_NAME, INDEX_NAME, SEQ_IN_INDEX
        """
    }

    func row(_ cells: [PluginCellValue]) -> MySQLIndexRow? {
        guard let table = cells[safe: 0]?.asText, let index = cells[safe: 1]?.asText else { return nil }
        var row = MySQLIndexRow(
            table: table,
            index: index,
            column: cells[safe: 2]?.asText,
            catalogExpression: cells[safe: 7]?.asText,
            prefixLength: cells[safe: 5]?.asText.flatMap { Int($0) },
            collation: cells[safe: 6]?.asText,
            isNonUnique: cells[safe: 3]?.asText == "1",
            type: cells[safe: 4]?.asText ?? "BTREE"
        )
        row?.options = MySQLIndexRow.options(
            comment: cells[safe: 8]?.asText,
            hidden: hidden.flatMap { cells[safe: 9]?.asText == $0.hiddenValue ? $0.word : nil }
        )
        return row
    }
}

enum MySQLIndexGrouping {
    private struct Entry {
        let isUnique: Bool
        let type: String
        let options: [String]
        var keys: [MySQLIndexKey]
    }

    /// Rows must arrive in index-position order: a composite index takes its column order from the
    /// order they are appended, which is what the caller's `ORDER BY … SEQ_IN_INDEX` provides.
    ///
    /// Indexes are listed in the order their first row arrived. The dictionary that groups them
    /// iterates in a different order for every instance, so listing from it made two reads of one
    /// unchanged table disagree.
    static func group(_ rows: [MySQLIndexRow]) -> [String: [PluginIndexInfo]] {
        var order: [String: [String]] = [:]
        var byTable: [String: [String: Entry]] = [:]

        for row in rows {
            var indexes = byTable[row.table] ?? [:]
            if indexes[row.index] == nil {
                indexes[row.index] = Entry(isUnique: !row.isNonUnique, type: row.type, options: row.options, keys: [])
                order[row.table, default: []].append(row.index)
            }
            indexes[row.index]?.keys.append(row.key)
            byTable[row.table] = indexes
        }

        var grouped: [String: [PluginIndexInfo]] = [:]
        for (table, names) in order {
            let indexes = byTable[table] ?? [:]
            grouped[table] = names
                .compactMap { name -> PluginIndexInfo? in
                    guard let entry = indexes[name] else { return nil }
                    return info(name: name, entry: entry)
                }
                .sorted { $0.isPrimary && !$1.isPrimary }
        }
        return grouped
    }

    private static func info(name: String, entry: Entry) -> PluginIndexInfo {
        var prefixes: [String: Int] = [:]
        var expressions: [String] = []
        for key in entry.keys {
            switch key.part {
            case .column(let column, let prefixLength?):
                prefixes[column] = prefixLength
            case .expression(let expression):
                expressions.append(expression)
            case .column:
                break
            }
        }
        let descending = entry.keys.filter(\.isDescending).map(\.part.text)
        let spelling = ([mysqlIndexKeyClause(entry.keys, type: entry.type)] + entry.options).joined(separator: " ")
        return PluginIndexInfo(
            name: name,
            columns: entry.keys.map(\.part.text),
            isUnique: entry.isUnique,
            isPrimary: name == "PRIMARY",
            type: entry.type,
            columnPrefixes: prefixes.isEmpty ? nil : prefixes,
            expressions: expressions.isEmpty ? nil : expressions,
            includedColumns: nil,
            ddlMethodAndKeys: descending.isEmpty && entry.options.isEmpty ? nil : spelling,
            ddlWhereClause: nil,
            isValid: nil,
            descendingColumns: descending.isEmpty ? nil : descending,
            isConstraint: nil
        )
    }
}
