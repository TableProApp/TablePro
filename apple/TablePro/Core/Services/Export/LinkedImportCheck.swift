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

// What tells that a file is still the one that was checked.
internal struct ImportFileStamp: Equatable {
    private let size: Int?
    private let modified: Date?
    private let fileNumber: Int?

    internal init(of url: URL) {
        let attributes = try? FileManager.default.attributesOfItem(atPath: url.resolvingSymlinksInPath().path)
        size = attributes?[.size] as? Int
        modified = attributes?[.modificationDate] as? Date
        fileNumber = attributes?[.systemFileNumber] as? Int
    }
}

// Whether a row would go in ahead of the one it points at. Only tables in a circle or that point at themselves can do
// that, and with the checks on the server refuses the row once its table is already empty.
internal final class ImportFillCheck: @unchecked Sendable {
    private struct Watch {
        let link: ForeignKeyWriteOrder.Link
        // As the file spells them, byte by byte, and as another spelling of the same value.
        var parents: Set<[Data]> = []
        var waiting: Set<[String]> = []
        var isBroken = false

        mutating func record(_ rows: [Row], into member: Int) {
            if link.parent == member {
                for key in rows.compactMap({ ImportFillCheck.values(of: link.referencedColumns, in: $0) }) {
                    parents.insert(ImportFillCheck.exact(key))
                    if waiting.contains(ImportFillCheck.folded(key)) { isBroken = true }
                }
            }
            guard link.child == member else { return }
            for key in rows.compactMap({ ImportFillCheck.values(of: link.columns, in: $0) }) {
                if link.referencedColumns.contains(where: \.isEmpty) {
                    isBroken = true
                } else if !parents.contains(ImportFillCheck.exact(key)) {
                    waiting.insert(ImportFillCheck.folded(key))
                }
            }
        }
    }

    private let lock = NSLock()
    private var watches: [Watch]
    private let checksEachRow: Bool

    // MySQL checks a row as it goes in, the others once the INSERT it came in is done.
    internal init(order: RowImportFileOrder, databaseType: DatabaseType) {
        checksEachRow = TransactionEngineFamily.of(databaseType) == .mysql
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

    internal typealias Row = (columns: [String], values: [PluginCellValue])

    // The rows of one INSERT.
    internal func record(_ statement: [Row], into member: Int) {
        lock.withLock {
            for rows in checksEachRow ? statement.map({ [$0] }) : [statement] {
                for index in watches.indices where !watches[index].isBroken { watches[index].record(rows, into: member) }
            }
        }
    }

    // Nil where the row leaves one out or NULL, and then it points at nothing.
    fileprivate static func values(of names: [String], in row: Row) -> [PluginCellValue]? {
        var found: [PluginCellValue] = []
        for name in names {
            guard let index = row.columns.firstIndex(where: { CatalogName.same($0, name) })
                    ?? row.columns.firstIndex(where: { $0.caseInsensitiveCompare(name) == .orderedSame }),
                  !row.values[index].isNull else { return nil }
            found.append(row.values[index])
        }
        return found
    }

    // A String equates two Unicode spellings of one text, which a database can keep as two values.
    fileprivate static func exact(_ key: [PluginCellValue]) -> [Data] {
        key.map { value in
            switch value {
            case .null: Data()
            case .text(let text): Data([0]) + Data(text.utf8)
            case .bytes(let bytes): Data([1]) + bytes
            @unknown default: Data()
            }
        }
    }

    fileprivate static func folded(_ key: [PluginCellValue]) -> [String] {
        key.map { value in
            let folded = ImportRowWriter.foldedKeyValue(value)
            // PostgreSQL reads a UUID with hyphens, without them and in braces as one value.
            return folded.hasPrefix("text:") ? folded.filter { !"-{}".contains($0) } : folded
        }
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
        let keys = try await read {
            try await order.order.restrictingRequiredColumns(in: group, schema: schema, on: driver)
        }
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
                let parent = parents.canonical(key.referencedTable) ?? key.referencedTable
                // A partition is emptied with its table, which goes before the parent only if it has the key too.
                if let root = try await emptiedTable(withPartition: child, in: childSchema, own: namespaces.own),
                   order.order.links.contains(where: {
                       CatalogName.same(order.order.tables[$0.child], root)
                           && CatalogName.same(order.order.tables[$0.parent], parent)
                   }) { continue }
                throw ImportEmptyingRefusal.pointedAt(
                    table: parent,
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

    private func emptiedTable(
        withPartition table: CatalogName, in tableSchema: String?, own: String?
    ) async throws -> String? {
        guard let plugin = driver.plugin else { return nil }
        var waiting: [(table: String, schema: String?, root: String)] = emptiedTables.map { ($0, schema, $0) }
        var seen: Set<[String]> = []
        while let parent = waiting.popLast() {
            guard seen.insert([parent.schema ?? "", parent.table]).inserted else { continue }
            for partition in try await read({ try await plugin.fetchPartitions(table: parent.table, schema: parent.schema) }) {
                let partitionSchema = partition.schema ?? parent.schema
                if CatalogName.same(partition.name, table.text), CatalogName.same(partitionSchema ?? own, tableSchema ?? own) {
                    return parent.root
                }
                waiting.append((partition.name, partitionSchema, parent.root))
            }
        }
        return nil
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
