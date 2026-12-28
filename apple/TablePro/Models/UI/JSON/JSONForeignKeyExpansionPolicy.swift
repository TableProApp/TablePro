//
//  JSONForeignKeyExpansionPolicy.swift
//  TablePro
//
//  How far the JSON inspector follows a chain of foreign keys.
//

import Foundation
import TableProPluginKit

struct JSONForeignKeyVisit: Hashable, Sendable {
    let table: String
    let database: String?
    let schema: String?
    // By referenced column, so a row reached through either column of its key is the same visit.
    let key: [String: PluginCellValue]

    init(table: String, schema: String?, column: String, value: String?) {
        self.table = table
        database = nil
        self.schema = schema
        key = [column: value.map(PluginCellValue.text) ?? .null]
    }

    init(ref: JSONForeignKeyRef, value: String?) {
        table = ref.referencedTable
        database = ref.referencedDatabase
        schema = ref.referencedSchema
        var key = [ref.referencedColumn: value.map(PluginCellValue.text) ?? .null]
        for sibling in ref.siblings { key[sibling.referencedColumn] = sibling.value ?? .null }
        self.key = key
    }
}

enum JSONForeignKeyExpansionDecision: Equatable, Sendable {
    case allowed
    case cycle
    case depthLimit
}

/// A row that references itself, directly or through another table, is ordinary schema design, so
/// the chain has to be checked rather than trusted: `employee.manager_id → employee` expands
/// forever otherwise. The depth cap covers the chains that do terminate but only after more
/// round trips than a reader wants.
enum JSONForeignKeyExpansionPolicy {
    static let maxChainDepth = 5

    /// How many levels "Always Expand Foreign Keys" fetches without being asked. One: the setting
    /// exists to save the first click, not to walk the schema on every selection change.
    static let autoExpandDepth = 1

    static func decide(
        chain: [JSONForeignKeyVisit],
        next: JSONForeignKeyVisit
    ) -> JSONForeignKeyExpansionDecision {
        if chain.contains(next) { return .cycle }
        guard chain.count < maxChainDepth else { return .depthLimit }
        return .allowed
    }
}
