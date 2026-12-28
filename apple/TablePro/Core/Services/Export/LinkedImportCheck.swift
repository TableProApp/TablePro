//
//  LinkedImportCheck.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// Why a run with nothing to roll back to stopped before it deleted anything.
internal enum ImportEmptyingRefusal: LocalizedError, Equatable {
    case unreadableFile(name: String, reason: String)
    case unreadableKeys(reason: String)
    case pointedAt(table: String, by: String)
    case circle(tables: [String])

    internal var errorDescription: String? {
        switch self {
        case .unreadableFile(let name, let reason):
            return String(
                format: String(localized: "Nothing was deleted, because %1$@ could not be read. %2$@"), name, reason
            ).trimmingCharacters(in: .whitespaces)
        case .unreadableKeys(let reason):
            return String(
                format: String(localized: "Nothing was deleted, because the foreign keys that point at these tables could not be checked. %@"),
                reason
            ).trimmingCharacters(in: .whitespaces)
        case .pointedAt(let table, let child):
            return String(
                format: String(localized: "Nothing was deleted, because rows in %1$@ point at %2$@, and this import does not empty %1$@."),
                child, table
            )
        case .circle(let tables):
            return String(
                format: String(localized: "Nothing was deleted, because rows in %@ point at each other, and that needs an import with a transaction."),
                ListFormatter.localizedString(byJoining: tables)
            )
        }
    }
}

// Reads a file through its own plugin. `check` takes a row as far as its INSERT would, and nothing is written.
internal final class DiscardingImportSink: PluginImportDataSink {
    internal let databaseTypeId: String
    internal let targetTable: String?
    private let check: @Sendable ([[String: PluginCellValue]]) async throws -> Void

    internal init(
        databaseTypeId: String,
        targetTable: String,
        check: @escaping @Sendable ([[String: PluginCellValue]]) async throws -> Void
    ) {
        self.databaseTypeId = databaseTypeId
        self.targetTable = targetTable
        self.check = check
    }

    internal func execute(statement: String) async throws {}
    internal func insertRow(_ values: [String: PluginCellValue]) async throws { try await check([values]) }
    internal func insertRows(_ rows: [[String: PluginCellValue]]) async throws { try await check(rows) }
    internal func deleteAllRowsFromTargetTable() async throws {}
    internal func beginTransaction() async throws {}
    internal func commitTransaction() async throws {}
    internal func rollbackTransaction() async throws {}
}

// Whether a row would go in ahead of the one it points at. Only tables in a circle or that point at themselves can do
// that, and with the checks on the server refuses the row once its table is already empty.
internal final class ImportFillCheck: @unchecked Sendable {
    private struct Watch {
        let link: ForeignKeyWriteOrder.Link
        // As the file spells them, and as another spelling of the same value.
        var parents: Set<[PluginCellValue]> = []
        var waiting: Set<[String]> = []
        var isBroken = false
    }

    private let lock = NSLock()
    private var watches: [Watch]

    internal init(order: RowImportFileOrder) {
        watches = order.order.links.filter { link in
            guard link.child != link.parent else { return true }
            guard let first = order.runs(of: link.child).min(), let last = order.runs(of: link.parent).max() else { return false }
            return first < last
        }.map { Watch(link: $0) }
    }

    // Tables with a row that comes too early, by their place in the order.
    internal var brokenTables: [Int] {
        lock.withLock { Set(watches.filter(\.isBroken).map(\.link.child)).sorted() }
    }

    internal func record(columns: [String], values: [PluginCellValue], into member: Int) {
        lock.withLock {
            for index in watches.indices where !watches[index].isBroken {
                let link = watches[index].link
                if link.parent == member, let key = Self.values(of: link.referencedColumns, columns: columns, values: values) {
                    watches[index].parents.insert(key)
                    if watches[index].waiting.contains(Self.folded(key)) { watches[index].isBroken = true }
                }
                guard link.child == member,
                      let key = Self.values(of: link.columns, columns: columns, values: values) else { continue }
                if link.referencedColumns.contains(where: \.isEmpty) {
                    watches[index].isBroken = true
                } else if !watches[index].parents.contains(key) {
                    watches[index].waiting.insert(Self.folded(key))
                }
            }
        }
    }

    // Nil where the row leaves one out or NULL, and then it points at nothing.
    private static func values(
        of names: [String], columns: [String], values: [PluginCellValue]
    ) -> [PluginCellValue]? {
        var found: [PluginCellValue] = []
        for name in names {
            guard let index = columns.firstIndex(where: { $0.caseInsensitiveCompare(name) == .orderedSame }),
                  !values[index].isNull else { return nil }
            found.append(values[index])
        }
        return found
    }

    private static func folded(_ key: [PluginCellValue]) -> [String] {
        key.map(ImportRowWriter.foldedKeyValue)
    }
}

// Whether the linked tables an import empties can go without a transaction. A delete the server refuses halfway would
// leave the ones before it empty for good, so everything that could refuse one is read first.
@MainActor
internal struct LinkedImportCheck {
    internal let order: RowImportFileOrder
    internal let schema: String?
    internal let fill: ImportFillCheck
    internal let driver: DatabaseDriver
    internal let owner: ImportDataSinkAdapter

    // The order to empty them in, once nothing stands against it.
    internal func emptyings() async throws -> [ForeignKeyWriteOrder.Emptying] {
        let early = fill.brokenTables
        guard early.isEmpty else {
            throw ImportEmptyingRefusal.circle(tables: early.map { order.order.tables[$0] })
        }
        try await refuseRowsOutside()
        var emptyings: [ForeignKeyWriteOrder.Emptying] = []
        for group in order.order.groups where !order.emptied.isDisjoint(with: group.members) {
            let step = try await emptying(group)
            // A table alone is emptied by its own file, but a delete refused there comes after the others are empty.
            if group.members.count > 1 { emptyings.append(step) }
        }
        return emptyings
    }

    private var databaseType: DatabaseType { driver.connection.type }
    private var emptiedTables: [String] { order.emptied.sorted().map { order.order.tables[$0] } }

    private func emptying(_ group: ForeignKeyWriteOrder.Group) async throws -> ForeignKeyWriteOrder.Emptying {
        let keys = order.order.restricting(try await linksThatCannotBeNull(in: group))
        var idle: Set<ForeignKeyWriteOrder.Link> = []
        for link in keys.standingLinks(in: group, emptying: order.emptied, databaseType: databaseType) {
            let isHeld = try await holdsRows(in: order.order.tables[link.child], schema: schema, columns: link.columns)
            if !isHeld { idle.insert(link) }
        }
        let standing = keys.standingLinks(in: group, emptying: order.emptied, idle: idle, databaseType: databaseType)
        guard standing.isEmpty else {
            throw ImportEmptyingRefusal.circle(tables: Set(standing.map(\.child)).sorted().map { order.order.tables[$0] })
        }
        return keys.emptying(group, only: order.emptied, idle: idle, databaseType: databaseType)
    }

    // SQLite and PostgreSQL take ON DELETE SET NULL on a column that is NOT NULL, and then refuse the delete.
    private func linksThatCannotBeNull(
        in group: ForeignKeyWriteOrder.Group
    ) async throws -> Set<ForeignKeyWriteOrder.Link> {
        var found: Set<ForeignKeyWriteOrder.Link> = []
        for link in order.order.links where link.onDelete == .setNull && group.members.contains(link.child) {
            let columns = try await read {
                try await driver.fetchColumns(table: order.order.tables[link.child], schema: schema)
            }
            let nullable = ForeignKeyCatalogNames.Lookup(columns.filter(\.isNullable).map(\.name))
            if link.columns.contains(where: { nullable.canonical($0) == nil }) { found.insert(link) }
        }
        return found
    }

    // Every table that is not emptied and points at one that is, whatever the key does on a delete: a CASCADE would
    // take rows the import was never asked to touch.
    private func refuseRowsOutside() async throws {
        let own = order.order.namespace
        let namespaces = try await read { try await ForeignKeyNamespaces.read(own: own, on: driver) }
        let parents = ForeignKeyCatalogNames.Lookup(emptiedTables)
        try await refuseRows(
            in: keys(of: schema), schema: schema, namespaces: namespaces, parents: parents, isOwnNamespace: true
        )
        for namespace in namespaces.others {
            try await refuseRows(
                in: keys(of: namespace), schema: namespace, namespaces: namespaces, parents: parents, isOwnNamespace: false
            )
        }
    }

    private func refuseRows(
        in keys: [CatalogName: [ForeignKeyInfo]],
        schema childSchema: String?,
        namespaces: ForeignKeyNamespaces,
        parents: ForeignKeyCatalogNames.Lookup,
        isOwnNamespace: Bool
    ) async throws {
        let emptied = Set(emptiedTables.map { CatalogName($0) })
        for (child, rows) in keys.sorted(by: { $0.key.text < $1.key.text }) {
            if isOwnNamespace, emptied.contains(child) { continue }
            let pointing = rows.filter { key in
                parents.canonical(key.referencedTable) != nil && namespaces.pointsHere(key, fromOwnNamespace: isOwnNamespace)
            }
            for key in EditableForeignKeyDefinition.grouping(pointing) {
                guard try await holdsRows(in: child.text, schema: childSchema, columns: key.columns) else { continue }
                // A partition holds the rows of its table, which is emptied with it.
                if try await isPartitionOfEmptiedTable(child, in: childSchema, own: namespaces.own) { break }
                throw ImportEmptyingRefusal.pointedAt(
                    table: parents.canonical(key.referencedTable) ?? key.referencedTable,
                    by: isOwnNamespace ? child.text : [childSchema, child.text].compactMap { $0 }.joined(separator: ".")
                )
            }
        }
    }

    private func keys(of namespace: String?) async throws -> [CatalogName: [ForeignKeyInfo]] {
        try await read { try await driver.fetchAllForeignKeys(schema: namespace) }
    }

    private func holdsRows(in table: String, schema: String?, columns: [String]) async throws -> Bool {
        let name = SchemaQualifiedName.render(
            name: table, schema: schema, databaseType: databaseType, quote: driver.quoteIdentifier
        )
        let present = columns.map { "\(driver.quoteIdentifier($0)) IS NOT NULL" }.joined(separator: " AND ")
        let count: Int? = try await read {
            try await BulkReadTimeout.lifted(on: [driver]) {
                try await driver.execute(query: "SELECT COUNT(*) FROM \(name) WHERE \(present)")
                    .rows.first?.first?.asText.flatMap { Int($0) }
            }
        }
        guard let count else { throw ImportEmptyingRefusal.unreadableKeys(reason: "") }
        return count > 0
    }

    private func isPartitionOfEmptiedTable(
        _ table: CatalogName, in tableSchema: String?, own: String?
    ) async throws -> Bool {
        guard let plugin = driver.plugin else { return false }
        var waiting: [(table: String, schema: String?)] = emptiedTables.map { ($0, schema) }
        var seen: Set<[String]> = []
        while let parent = waiting.popLast() {
            guard seen.insert([parent.schema ?? "", parent.table]).inserted else { continue }
            for partition in try await read({ try await plugin.fetchPartitions(table: parent.table, schema: parent.schema) }) {
                let partitionSchema = partition.schema ?? parent.schema
                if CatalogName.same(partition.name, table.text), CatalogName.same(partitionSchema ?? own, tableSchema ?? own) {
                    return true
                }
                waiting.append((partition.name, partitionSchema))
            }
        }
        return false
    }

    // Each its own admission, so a Stop asked during a long check pauses it between two reads.
    private func read<T>(_ operation: () async throws -> T) async throws -> T {
        do {
            return try await owner.withImportRead(operation)
        } catch {
            if error is PluginImportCancellationError || error is CancellationError { throw error }
            throw ImportEmptyingRefusal.unreadableKeys(reason: error.localizedDescription)
        }
    }
}
