//
//  MySQLForeignKeyCatalog.swift
//  MySQLDriverPlugin
//
//  The merge that replaces the server-side join of KEY_COLUMN_USAGE and REFERENTIAL_CONSTRAINTS.
//

import Foundation
import TableProPluginKit

nonisolated internal enum MySQLForeignKeyCatalog {
    struct ColumnRow {
        let table: String
        let constraint: String
        let column: String
        let referencedSchema: String?
        let referencedTable: String
        let referencedColumn: String
    }

    struct ActionRow {
        let table: String
        let constraint: String
        let onDelete: String
        let onUpdate: String
    }

    struct UnreadRules: LocalizedError {
        let table: String
        let constraint: String
        var reason: String?

        var errorDescription: String? {
            let message = String(
                format: String(localized: "The ON DELETE and ON UPDATE rules of foreign key %1$@ on %2$@ could not be read."),
                constraint, table
            )
            return [message, reason].compactMap { $0 }.joined(separator: " ")
        }
    }

    // MariaDB lists a key to a login with only SELECT but keeps its REFERENTIAL_CONSTRAINTS row back (11.4).
    static func withoutActions(columnRows: [ColumnRow], actionRows: [ActionRow]) -> [ColumnRow] {
        let known = Set(actionRows.map { Identity(table: $0.table, constraint: $0.constraint) })
        var seen: Set<Identity> = []
        return columnRows.filter { row in
            let identity = Identity(table: row.table, constraint: row.constraint)
            return !known.contains(identity) && seen.insert(identity).inserted
        }
    }

    // Merged here and not by the server: ShardingSphere-Proxy 5.5.3 answers any join of two `information_schema`
    // tables with no columns. The rows keep their order, which is the key's own column order.
    static func group(
        columnRows: [ColumnRow],
        actionRows: [ActionRow]
    ) throws -> [String: [PluginForeignKeyInfo]] {
        var actions: [Identity: ActionRow] = [:]
        for row in actionRows {
            actions[Identity(table: row.table, constraint: row.constraint)] = row
        }

        var grouped: [String: [PluginForeignKeyInfo]] = [:]
        for row in columnRows {
            guard let action = actions[Identity(table: row.table, constraint: row.constraint)] else {
                throw UnreadRules(table: row.table, constraint: row.constraint)
            }
            grouped[row.table, default: []].append(
                PluginForeignKeyInfo(
                    name: row.constraint,
                    column: row.column,
                    referencedTable: row.referencedTable,
                    referencedColumn: row.referencedColumn,
                    referencedSchema: row.referencedSchema,
                    onDelete: action.onDelete,
                    onUpdate: action.onUpdate
                )
            )
        }
        return grouped
    }

    // Under `lower_case_table_names = 1` the rows name the table in the server's spelling, not the caller's. A read of
    // one table holds that table alone, so a single group is it.
    static func keys(for table: String, in grouped: [String: [PluginForeignKeyInfo]]) -> [PluginForeignKeyInfo] {
        if let exact = grouped[table] { return exact }
        guard grouped.count == 1 else { return [] }
        return grouped.values.first ?? []
    }

    private struct Identity: Hashable {
        let table: String
        let constraint: String
    }
}
