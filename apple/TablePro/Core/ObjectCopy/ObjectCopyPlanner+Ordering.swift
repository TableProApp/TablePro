//
//  ObjectCopyPlanner+Ordering.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// The order tables and definitions run in, and whether the copy's keys stay inside it.
extension ObjectCopyPlanner {
    // Parents first across every scope, since a key may point into another scope; a cycle fails at the server.
    // Nodes use each scope's `namespace`: `fetchTables` leaves schema nil on MySQL and PostgreSQL while keys carry one.
    nonisolated internal static func orderedByDependency(
        _ scopes: [(namespace: String?, tables: [ObjectCopySelection])],
        reads: [ObjectCopySelection: TableStructureRead]
    ) -> [ObjectCopySelection] {
        let selections = scopes.flatMap { $0.tables }
        guard selections.count > 1 else { return selections }
        var foreignKeysByTable: [String: [PluginForeignKeyInfo]] = [:]
        var nodes: [ForeignKeyTopologicalSort.Table] = []
        var bySortKey: [String: ObjectCopySelection] = [:]
        for scope in scopes {
            for selection in scope.tables {
                guard let read = reads[selection] else { continue }
                let node = sortNode(selection, read: read, namespace: scope.namespace)
                nodes.append(node)
                foreignKeysByTable[node.identifier] = read.foreignKeys.map(exactReference)
                bySortKey[node.identifier] = selection
            }
        }

        var emitted: Set<String> = []
        var result: [ObjectCopySelection] = []
        var placed: Set<ObjectCopySelection> = []
        for node in ForeignKeyTopologicalSort.ordered(
            nodes, foreignKeysByTable: foreignKeysByTable, childrenFirst: false
        ) where emitted.insert(node.identifier).inserted {
            guard let selection = bySortKey[node.identifier] else { continue }
            result.append(selection)
            placed.insert(selection)
        }
        // Membership against a set rather than the array being built. A database-wide copy of 500
        // tables ran 125,000 equality checks here for a tail that is usually empty.
        for selection in selections where !placed.contains(selection) {
            result.append(selection)
        }
        return result
    }

    // `created` holds each table whose structure the copy writes, and `rows` each table that gets
    // rows, true when it gets every one. Keys are read from the source, which is what the target
    // holds only for a table the copy creates: one it keeps may carry keys of its own.
    nonisolated internal static func keysInside(
        _ scopes: [(namespace: String?, tables: [ObjectCopySelection])],
        reads: [ObjectCopySelection: TableStructureRead],
        created: Set<ObjectCopySelection>,
        rows: [ObjectCopySelection: Bool]
    ) -> ObjectCopyKeysInside {
        var nodes: [(selection: ObjectCopySelection, keys: [PluginForeignKeyInfo], node: ForeignKeyTopologicalSort.Table)] = []
        for scope in scopes {
            for selection in scope.tables {
                guard let read = reads[selection] else { return ObjectCopyKeysInside() }
                nodes.append((selection, read.foreignKeys, sortNode(selection, read: read, namespace: scope.namespace)))
            }
        }
        func pointsWithin(
            _ keys: [PluginForeignKeyInfo], from node: ForeignKeyTopologicalSort.Table, _ tables: Set<String>
        ) -> Bool {
            keys.allSatisfy { key in
                let reference = exactReference(key)
                return tables.contains(ForeignKeyTopologicalSort.Table(
                    name: reference.referencedTable, schema: reference.referencedSchema ?? node.schema
                ).identifier)
            }
        }
        let present = Set(nodes.map(\.node.identifier))
        let filled = Set(nodes.filter { rows[$0.selection] == true }.map(\.node.identifier))
        return ObjectCopyKeysInside(
            created: nodes.filter { created.contains($0.selection) }.allSatisfy {
                pointsWithin($0.keys, from: $0.node, present)
            },
            rows: nodes.filter { rows[$0.selection] != nil }.allSatisfy {
                created.contains($0.selection) && pointsWithin($0.keys, from: $0.node, filled)
            }
        )
    }

    // A view selects from a table, a routine calls a view, and a trigger hangs off a table, so the
    // kinds run in that order. Within a kind the user's own order is kept.
    nonisolated internal static func orderedByKind(_ selections: [ObjectCopySelection]) -> [ObjectCopySelection] {
        let rank: [CompareObjectKind: Int] = [
            .view: 0, .materializedView: 1, .function: 2, .procedure: 3, .trigger: 4
        ]
        return selections.enumerated()
            .sorted { lhs, rhs in
                let left = rank[lhs.element.kind] ?? 9
                let right = rank[rhs.element.kind] ?? 9
                guard left == right else { return left < right }
                return lhs.offset < rhs.offset
            }
            .map(\.element)
    }
}

// The dependency graph's nodes and the keys between them.
extension ObjectCopyPlanner {
    nonisolated private static func sortNode(
        _ selection: ObjectCopySelection,
        read: TableStructureRead,
        namespace: String?
    ) -> ForeignKeyTopologicalSort.Table {
        let schema = read.table.schema ?? selection.schema ?? namespace
        return ForeignKeyTopologicalSort.Table(
            name: CatalogName(read.table.name).exactKey, schema: schema.map { CatalogName($0).exactKey }
        )
    }

    // The graph keys nodes by a String identifier, which equates two spellings of é the server keeps apart as two
    // tables, so nodes and the keys pointing at them name tables by `exactKey`. An ASCII name stays as it is.
    nonisolated private static func exactReference(_ key: PluginForeignKeyInfo) -> PluginForeignKeyInfo {
        PluginForeignKeyInfo(
            name: key.name,
            column: key.column,
            referencedTable: CatalogName(key.referencedTable).exactKey,
            referencedColumn: key.referencedColumn,
            referencedDatabase: key.referencedDatabase,
            referencedSchema: key.referencedSchema.map { CatalogName($0).exactKey },
            onDelete: key.onDelete,
            onUpdate: key.onUpdate
        )
    }
}
