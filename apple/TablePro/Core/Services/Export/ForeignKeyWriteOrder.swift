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

    // One key between two of the tables, by their positions. The parent is the child for a self reference.
    internal struct Link: Hashable, Sendable {
        internal let child: Int
        internal let parent: Int
        internal let columns: [String]
        // Empty names where the engine did not say which columns it points at.
        internal let referencedColumns: [String]
        internal let onDelete: EditableForeignKeyDefinition.ReferentialAction
    }

    // How the emptied tables of one group go: the keys cleared first, then the deletes in their order.
    internal struct Emptying: Equatable, Sendable {
        internal struct Unlink: Equatable, Sendable {
            internal let member: Int
            internal let columns: [String]
        }

        internal let unlinks: [Unlink]
        internal let deletes: [Int]
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "ForeignKeyWriteOrder")

    internal let tables: [String]
    internal let groups: [Group]
    internal let links: [Link]
    internal let foreignKeys: [CatalogName: [ForeignKeyInfo]]
    internal let namespace: String?

    // `namespace` is what a key names its table's schema, or its database where the engine has no schemas. Nil when it
    // is not known, and then a key is matched by its table alone.
    internal init(tables: [String], foreignKeys: [CatalogName: [ForeignKeyInfo]], namespace: String?) {
        self.tables = tables
        self.foreignKeys = foreignKeys
        self.namespace = namespace
        links = Self.links(between: tables, foreignKeys: foreignKeys, namespace: namespace)
        groups = Self.groups(of: tables, links: links)
    }

    private init(_ order: ForeignKeyWriteOrder, links: [Link]) {
        tables = order.tables
        groups = order.groups
        foreignKeys = order.foreignKeys
        namespace = order.namespace
        self.links = links
    }

    // SQLite and PostgreSQL take ON DELETE SET NULL on a column that is NOT NULL, and then refuse the delete. So does
    // SQLite for a rowid, which it reports as nullable. Such a key
    // in the group is read as RESTRICT.
    @MainActor
    internal func restrictingRequiredColumns(
        in group: Group, schema: String?, on driver: DatabaseDriver
    ) async throws -> ForeignKeyWriteOrder {
        var restricted: Set<Link> = []
        for link in links where link.onDelete == .setNull && group.members.contains(link.child) {
            let columns = try await driver.fetchColumns(table: tables[link.child], schema: schema)
            if link.columns.contains(where: { !Self.takesNull($0, in: columns) }) { restricted.insert(link) }
        }
        guard !restricted.isEmpty else { return self }
        return ForeignKeyWriteOrder(self, links: links.map { link in
            guard restricted.contains(link) else { return link }
            return Link(
                child: link.child, parent: link.parent, columns: link.columns,
                referencedColumns: link.referencedColumns, onDelete: .restrict
            )
        })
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
        let namespace = namespace(schema: schema, database: database, on: driver)
        do {
            let keys = try await driver.fetchForeignKeys(forTables: tables, schema: schema)
            return ForeignKeyWriteOrder(tables: tables, foreignKeys: keys, namespace: namespace)
        } catch {
            logger.warning("Writing tables in the given order, their keys could not be read: \(error.publicLogShape, privacy: .public)")
            return ForeignKeyWriteOrder(tables: tables, foreignKeys: [:], namespace: namespace)
        }
    }

    // For a run that cannot take a delete back, where a table read as unlinked by mistake would be emptied alone.
    @MainActor
    internal static func readEveryKey(
        tables: [String],
        schema: String?,
        database: String?,
        on driver: DatabaseDriver
    ) async throws -> ForeignKeyWriteOrder {
        var keys: [CatalogName: [ForeignKeyInfo]] = [:]
        for table in tables {
            keys[CatalogName(table)] = try await driver.fetchForeignKeys(table: table, schema: schema)
        }
        return ForeignKeyWriteOrder(
            tables: tables, foreignKeys: keys, namespace: namespace(schema: schema, database: database, on: driver)
        )
    }

    @MainActor
    internal static func namespace(schema: String?, database: String?, on driver: DatabaseDriver) -> String? {
        switch EngineNamespaceSlot(databaseType: driver.connection.type) {
        case .schema: schema?.nilIfEmpty ?? (driver as? SchemaSwitchable)?.currentSchema?.nilIfEmpty
        case .database: database?.nilIfEmpty
        case .unqualified: nil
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

    // The keys the server still holds against emptying the group in any order: a circle's, and a self reference's on an
    // engine that checks each deleted row. SET NULL does not refuse a column that takes one. A CASCADE can, for the rows it reaches in turn.
    // `idle` are keys no row uses.
    internal func standingLinks(
        in group: Group, emptying emptied: Set<Int>, idle: Set<Link> = [], databaseType: DatabaseType
    ) -> [Link] {
        let inside = links(in: group, emptying: emptied).filter { !idle.contains($0) }
        let holding = inside.filter { $0.child != $0.parent && $0.onDelete != .setNull }
        let circular = Self.order(group.members, by: holding).circular
        return holding.filter { circular.contains($0.child) && circular.contains($0.parent) }
            + inside.filter { $0.child == $0.parent && Self.refusesOwnRows($0, databaseType: databaseType) }
    }

    // `clearable` names each table's columns that take a NULL. A circle no NULL can open keeps the plain order, and the
    // server refuses its delete and says why.
    internal func emptying(
        _ group: Group,
        only emptied: Set<Int>,
        clearable: [Int: Set<CatalogName>] = [:],
        idle: Set<Link> = [],
        databaseType: DatabaseType
    ) -> Emptying {
        let members = group.members.filter(emptied.contains)
        let plain = Emptying(unlinks: [], deletes: members.reversed())
        let inside = links(in: group, emptying: emptied).filter { !idle.contains($0) }
        func columns(clearing link: Link) -> [String] {
            link.columns.filter { clearable[link.child]?.contains(CatalogName($0)) == true }
        }

        var cleared: [Link] = []
        var deletes = plain.deletes
        if !group.circular.isEmpty {
            var holding = inside.filter { $0.child != $0.parent && $0.onDelete != .setNull }
            var order = Self.order(members, by: holding)
            while !order.circular.isEmpty {
                let circle = holding.indices.filter {
                    order.circular.contains(holding[$0].child) && order.circular.contains(holding[$0].parent)
                }
                if let index = circle.first(where: { !columns(clearing: holding[$0]).isEmpty }) {
                    cleared.append(holding.remove(at: index))
                } else if let index = circle.first(where: { holding[$0].onDelete == .cascade }) {
                    holding.remove(at: index)
                } else {
                    return plain
                }
                order = Self.order(members, by: holding)
            }
            deletes = order.members.reversed()
        }
        cleared += inside.filter {
            $0.child == $0.parent && Self.refusesOwnRows($0, databaseType: databaseType) && !columns(clearing: $0).isEmpty
        }

        let byTable = Dictionary(grouping: cleared, by: \.child)
        return Emptying(
            unlinks: byTable.keys.sorted().map { member in
                var seen: Set<CatalogName> = []
                let names = (byTable[member] ?? []).flatMap(columns(clearing:))
                return .init(member: member, columns: names.filter { seen.insert(CatalogName($0)).inserted })
            },
            deletes: deletes
        )
    }

    // The same, with the columns read where a key has to be cleared.
    @MainActor
    internal func emptying(
        _ group: Group, only emptied: Set<Int>, schema: String?, on driver: DatabaseDriver
    ) async -> Emptying {
        let databaseType = driver.connection.type
        guard !group.circular.isEmpty || !group.selfReferencing.isEmpty, await ForeignKeyEnforcement.isOn(driver) else {
            return emptying(group, only: emptied, databaseType: databaseType)
        }
        do {
            let order = try await restrictingRequiredColumns(in: group, schema: schema, on: driver)
            let standing = order.standingLinks(in: group, emptying: emptied, databaseType: databaseType)
            let clearable = standing.isEmpty ? [:] : try await order.clearableColumns(of: standing, schema: schema, on: driver)
            return order.emptying(group, only: emptied, clearable: clearable, databaseType: databaseType)
        } catch {
            Self.logger.warning("Emptying linked tables without clearing their keys: \(error.publicLogShape, privacy: .public)")
            return emptying(group, only: emptied, databaseType: databaseType)
        }
    }

    // The key's column is found among all of them first, since another can have its name in another case.
    private static func takesNull(_ name: String, in columns: [ColumnInfo]) -> Bool {
        let found = ForeignKeyCatalogNames.Lookup(columns.map(\.name)).canonical(name)
        guard let column = columns.first(where: { CatalogName.same($0.name, found) }) else { return false }
        return column.isNullable && !column.isPrimaryKey && !column.isGenerated
    }

    @MainActor
    private func clearableColumns(
        of standing: [Link], schema: String?, on driver: DatabaseDriver
    ) async throws -> [Int: Set<CatalogName>] {
        let pointedAt = try await columnsPointedAt(schema: schema, on: driver)
        var clearable: [Int: Set<CatalogName>] = [:]
        for member in Set(standing.map(\.child)).sorted() {
            let columns = try await driver.fetchColumns(table: tables[member], schema: schema)
            // By the key's own spelling, which SQLite reports as it was written.
            clearable[member] = Set(
                standing.filter { $0.child == member }.flatMap(\.columns)
                    .filter { Self.takesNull($0, in: columns) && pointedAt[member]?.contains($0.lowercased()) != true }
                    .map { CatalogName($0) }
            )
        }
        return clearable
    }

    // By table, folded. Clearing one of these would run the ON UPDATE of a key that points at it, and change rows the
    // run was never asked to touch.
    @MainActor
    private func columnsPointedAt(schema: String?, on driver: DatabaseDriver) async throws -> [Int: Set<String>] {
        let namespaces = try await ForeignKeyNamespaces.read(own: namespace, on: driver)
        let lookup = ForeignKeyCatalogNames.Lookup(tables)
        var found: [Int: Set<String>] = [:]
        for namespace in [schema] + namespaces.others.map(Optional.some) {
            let isOwn = namespace == schema
            for key in try await driver.fetchAllForeignKeys(schema: namespace).values.joined()
            where namespaces.pointsHere(key, fromOwnNamespace: isOwn) {
                guard let table = lookup.canonical(key.referencedTable),
                      let member = tables.firstIndex(where: { CatalogName.same($0, table) }) else { continue }
                found[member, default: []].insert(key.referencedColumn.lowercased())
            }
        }
        return found
    }

    // Empty when a key cannot be read or counted, and then the server's own checks stay on. Each table is read again,
    // since the read that made the order leaves out a table it failed on.
    @MainActor
    internal func keyChecks(for members: [Int], schema: String?, on driver: DatabaseDriver) async -> [ForeignKeyCheck] {
        guard let plugin = driver.plugin else { return [] }
        var checks: [ForeignKeyCheck] = []
        for table in members.map({ tables[$0] }) {
            let keys: [ForeignKeyInfo]
            do {
                keys = try await driver.fetchForeignKeys(table: table, schema: schema)
            } catch {
                Self.logger.warning("Writing with foreign key checks on: \(error.publicLogShape, privacy: .public)")
                return []
            }
            guard let found = ObjectCopyPlanner.keyChecks(
                on: table, foreignKeys: EditableForeignKeyDefinition.grouping(keys),
                schema: schema, driver: plugin, databaseType: driver.connection.type
            ) else { return [] }
            checks += found.map { ForeignKeyCheck(table: table, check: $0) }
        }
        return checks
    }

    // MySQL checks a DELETE row by row, and stops a cascade into the table itself after 15 rows. SQLite waits for the
    // end of the statement, except for RESTRICT, and SET DEFAULT can write a value the column refuses. The others wait.
    private static func refusesOwnRows(_ link: Link, databaseType: DatabaseType) -> Bool {
        if TransactionEngineFamily.of(databaseType) == .mysql { return link.onDelete != .setNull }
        return SQLTypeFamily.of(databaseType) == .sqlite && [.restrict, .setDefault].contains(link.onDelete)
    }

    private func links(in group: Group, emptying emptied: Set<Int>) -> [Link] {
        let members = emptied.intersection(group.members)
        return links.filter { members.contains($0.child) && members.contains($0.parent) }
    }

    private static func links(
        between tables: [String],
        foreignKeys: [CatalogName: [ForeignKeyInfo]],
        namespace: String?
    ) -> [Link] {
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

        struct Constraint: Hashable {
            let name: String
            let parent: Int
        }
        return tables.enumerated().flatMap { child, table -> [Link] in
            var constraints: [Constraint] = []
            var rows: [Constraint: [ForeignKeyInfo]] = [:]
            for key in foreignKeys[catalogName: table] ?? [] {
                guard let parent = parent(of: key) else { continue }
                let constraint = Constraint(name: key.name, parent: parent)
                if rows[constraint] == nil { constraints.append(constraint) }
                rows[constraint, default: []].append(key)
            }
            return constraints.compactMap { constraint in
                guard let columns = rows[constraint], let first = columns.first else { return nil }
                return Link(
                    child: child, parent: constraint.parent, columns: columns.map(\.column),
                    referencedColumns: columns.map(\.referencedColumn),
                    onDelete: EditableForeignKeyDefinition.from(first).onDelete
                )
            }
        }
    }

    private static func groups(of tables: [String], links: [Link]) -> [Group] {
        var linked = Array(tables.indices)
        func root(of position: Int) -> Int {
            var position = position
            while linked[position] != position { position = linked[position] }
            return position
        }
        for link in links where link.child != link.parent {
            let roots = (root(of: link.child), root(of: link.parent))
            linked[max(roots.0, roots.1)] = min(roots.0, roots.1)
        }

        let ordering = order(Array(tables.indices), by: links)
        let selfReferencing = Set(links.filter { $0.child == $0.parent }.map(\.child))
        let members = Dictionary(grouping: ordering.members, by: root(of:))
        return members.sorted { $0.key < $1.key }.map { _, members in
            Group(
                members: members,
                circular: ordering.circular.intersection(members),
                selfReferencing: selfReferencing.intersection(members)
            )
        }
    }

    // Parents first. Nodes are positions, not names, so tables no key orders keep the order they were given.
    private static func order(_ positions: [Int], by links: [Link]) -> (members: [Int], circular: Set<Int>) {
        let nodes = positions.map { ForeignKeyTopologicalSort.Table(name: String(format: "%09d", $0)) }
        let positionOfNode = Dictionary(uniqueKeysWithValues: zip(nodes.map(\.identifier), positions))
        let nodeOfPosition = Dictionary(uniqueKeysWithValues: zip(positions, nodes.map(\.identifier)))
        var edges: [String: [PluginForeignKeyInfo]] = [:]
        for link in links where link.child != link.parent {
            guard let child = nodeOfPosition[link.child], let parent = nodeOfPosition[link.parent] else { continue }
            edges[child, default: []].append(PluginForeignKeyInfo(
                name: "", column: link.columns.first ?? "", referencedTable: parent, referencedColumn: "",
                referencedDatabase: nil
            ))
        }
        let ordering = ForeignKeyTopologicalSort.order(nodes, foreignKeysByTable: edges)
        return (
            ordering.tables.compactMap { positionOfNode[$0.identifier] },
            Set(ordering.unorderedByCycle.compactMap { positionOfNode[$0.identifier] })
        )
    }
}

// A key to count: the rows of `table` that point at nothing.
internal struct ForeignKeyCheck: Equatable, Sendable {
    internal let table: String
    internal let check: ObjectCopyKeyCheck
}

internal enum ForeignKeyEnforcement {
    // Redshift and Snowflake keep a key as a note for their planners. SQLite and MySQL hold theirs while the session
    // says so, and a setting that cannot be read counts as on.
    @MainActor
    internal static func isOn(_ driver: DatabaseDriver) async -> Bool {
        let type = driver.connection.type
        guard type.supportsForeignKeys, type != .redshift, type != .snowflake else { return false }
        guard let query = CascadeDeletePreviewer.foreignKeyEnforcementQuery(for: type) else { return true }
        let answer = try? await driver.execute(query: query).rows.first?.first?.asText
        return answer != "0"
    }
}
