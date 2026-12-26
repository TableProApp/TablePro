//
//  ForeignKeyWriteOrder.swift
//  TablePro
//

import Foundation
import os
import TableProPluginKit

// The order rows go into tables that exist: a parent before the tables that point at it. Emptying them runs it backwards.
internal struct ForeignKeyWriteOrder: Sendable {
    // Tables joined by foreign keys, directly or through one another. A table with none is a group of its own.
    internal struct Group: Equatable, Sendable {
        // Positions in the list the order was made from, parents first.
        internal let members: [Int]
        // The members that point at each other in a circle, which no order can satisfy.
        internal let circular: Set<Int>
        internal let selfReferencing: Set<Int>
    }

    // Tables written as one: in one transaction where the caller opens any.
    internal struct Unit: Equatable, Sendable {
        internal let members: [Int]
        // No order fits its rows, so an engine that checks each row as it arrives needs its checks off.
        internal let needsRelaxedKeys: Bool
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "ForeignKeyWriteOrder")

    internal let groups: [Group]
    internal let foreignKeys: [CatalogName: [ForeignKeyInfo]]

    // `namespace` is what a key names its table's schema, or its database where the engine has no schemas. Nil when it
    // is not known, and then a key is matched by its table alone.
    internal init(tables: [String], foreignKeys: [CatalogName: [ForeignKeyInfo]], namespace: String?) {
        self.foreignKeys = foreignKeys
        groups = Self.groups(of: tables, foreignKeys: foreignKeys, namespace: namespace)
    }

    // The keys are the target's, since those are the ones that refuse a row. A read that fails keeps the given order,
    // and the server still checks every row.
    @MainActor
    internal static func read(
        tables: [String],
        schema: String?,
        database: String?,
        on driver: DatabaseDriver
    ) async -> ForeignKeyWriteOrder {
        let namespace: String? = switch EngineNamespaceSlot(databaseType: driver.connection.type) {
        case .schema: schema?.nilIfEmpty ?? (driver as? SchemaSwitchable)?.currentSchema?.nilIfEmpty
        case .database: database?.nilIfEmpty
        case .unqualified: nil
        }
        do {
            let keys = try await driver.fetchForeignKeys(forTables: tables, schema: schema)
            return ForeignKeyWriteOrder(tables: tables, foreignKeys: keys, namespace: namespace)
        } catch {
            logger.warning("Writing tables in the given order, their keys could not be read: \(error.publicLogShape, privacy: .public)")
            return ForeignKeyWriteOrder(tables: tables, foreignKeys: [:], namespace: namespace)
        }
    }

    // Emptying a table needs the ones that point at it emptied first, so linked tables that are cleared go together.
    // Otherwise only the tables of a circle do.
    internal func units(emptyingFirst: Bool) -> [Unit] {
        groups.flatMap { group -> [Unit] in
            guard !emptyingFirst else {
                return [Unit(
                    members: group.members,
                    needsRelaxedKeys: !group.circular.isEmpty || !group.selfReferencing.isEmpty
                )]
            }
            var units: [Unit] = []
            var circle: [Int] = []
            func closeCircle() {
                guard !circle.isEmpty else { return }
                units.append(Unit(members: circle, needsRelaxedKeys: true))
                circle = []
            }
            for member in group.members {
                if group.circular.contains(member) {
                    circle.append(member)
                } else {
                    closeCircle()
                    units.append(Unit(members: [member], needsRelaxedKeys: group.selfReferencing.contains(member)))
                }
            }
            closeCircle()
            return units
        }
    }

    private static func groups(
        of tables: [String],
        foreignKeys: [CatalogName: [ForeignKeyInfo]],
        namespace: String?
    ) -> [Group] {
        let lookup = ForeignKeyCatalogNames.Lookup(tables)
        let positions = Dictionary(
            tables.enumerated().map { (CatalogName($1), $0) }, uniquingKeysWith: { first, _ in first }
        )
        func parent(of key: ForeignKeyInfo) -> Int? {
            guard key.referencedDatabase == nil else { return nil }
            if let schema = key.referencedSchema?.nilIfEmpty, let namespace,
               !ObjectCopyNamespace.isSame(schema, namespace) { return nil }
            return lookup.canonical(key.referencedTable).flatMap { positions[CatalogName($0)] }
        }

        // Nodes are positions, not names, so tables no key orders keep the order they were given.
        let nodes = tables.indices.map { ForeignKeyTopologicalSort.Table(name: String(format: "%09d", $0)) }
        let positionOfNode = Dictionary(uniqueKeysWithValues: nodes.enumerated().map { ($1.identifier, $0) })
        var edges: [String: [PluginForeignKeyInfo]] = [:]
        var selfReferencing: Set<Int> = []
        var linked = Array(tables.indices)
        func root(of position: Int) -> Int {
            var position = position
            while linked[position] != position { position = linked[position] }
            return position
        }
        for (child, table) in tables.enumerated() {
            for key in foreignKeys[catalogName: table] ?? [] {
                guard let parent = parent(of: key) else { continue }
                guard parent != child else {
                    selfReferencing.insert(child)
                    continue
                }
                edges[nodes[child].identifier, default: []].append(PluginForeignKeyInfo(
                    name: key.name, column: key.column,
                    referencedTable: nodes[parent].identifier, referencedColumn: key.referencedColumn,
                    referencedDatabase: nil
                ))
                let roots = (root(of: child), root(of: parent))
                linked[max(roots.0, roots.1)] = min(roots.0, roots.1)
            }
        }

        let ordering = ForeignKeyTopologicalSort.order(nodes, foreignKeysByTable: edges)
        let circular = Set(ordering.unorderedByCycle.compactMap { positionOfNode[$0.identifier] })
        let members = Dictionary(grouping: ordering.tables.compactMap { positionOfNode[$0.identifier] }, by: root(of:))
        return members.sorted { $0.key < $1.key }.map { _, members in
            Group(
                members: members,
                circular: circular.intersection(members),
                selfReferencing: selfReferencing.intersection(members)
            )
        }
    }
}
