//
//  ForeignKeyConstraintSpan.swift
//  TablePro
//

import Foundation

enum ForeignKeyConstraintSpan {
    private struct Constraint: Hashable {
        let name: String
        let referencedTable: String
        let referencedSchema: String?
        let referencedDatabase: String?

        init(_ key: ForeignKeyInfo) {
            name = key.name
            referencedTable = key.referencedTable
            referencedSchema = key.referencedSchema
            referencedDatabase = key.referencedDatabase
        }
    }

    // One key per column, the last one listed. A column in two constraints drops one of them here, so each key carries
    // the rest of its own. A key with no name can't be told from its neighbours and reads as one column.
    static func byColumn(_ foreignKeys: [ForeignKeyInfo]) -> [String: ForeignKeyInfo] {
        let constraints = Dictionary(grouping: foreignKeys.filter { !$0.name.isEmpty }, by: Constraint.init)
        return foreignKeys.reduce(into: [:]) { byColumn, listed in
            var key = listed
            key.siblings = (constraints[Constraint(listed)] ?? [])
                .filter { $0.column != listed.column }
                .map { ForeignKeyColumnPair(column: $0.column, referencedColumn: $0.referencedColumn) }
            byColumn[key.column] = key
        }
    }
}
