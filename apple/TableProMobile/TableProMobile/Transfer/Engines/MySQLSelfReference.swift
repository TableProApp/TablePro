import Foundation
import TableProMySQLCore
import TableProPluginKit

nonisolated extension MySQLDriver: SelfReferenceReplacing {
    func selfReference(of table: String, database: String?) async throws -> SelfReferencingTable? {
        let active: String?
        if let database, !database.isEmpty {
            active = database
        } else {
            active = try await sessionDatabase()
        }
        guard let active, !active.isEmpty else { return nil }
        return try await exportCatalogReader(activeDatabase: active).selfReference(of: table, database: active)
    }

    func relaxForeignKeys() async throws -> PluginSessionScope? {
        try await sessionScopes.openSessionScope(for: .relaxedForeignKeys)
    }

    func restoreForeignKeys(_ scope: PluginSessionScope) async throws {
        try await sessionScopes.closeSessionScope(scope)
    }

    private var sessionScopes: MySQLTransferCatalog {
        MySQLTransferCatalog(driver: self, reader: exportCatalogReader(activeDatabase: ""), openedDatabase: "")
    }
}

nonisolated extension MySQLExportCatalog {
    func selfReference(of table: String, database: String) async throws -> SelfReferencingTable? {
        guard flavor.hasMySQLObjectCatalogs, hasForeignKeyCatalog else { return nil }
        let keys = MySQLForeignKeyCatalog.keys(
            for: table, in: try await catalogForeignKeys(database: database, table: table)
        )
        let own = keys.filter { key in
            Self.isSame(key.referencedTable, table) && Self.isSame(key.referencedSchema ?? database, database)
        }
        guard !own.isEmpty, try await checksForeignKeys() else { return nil }
        // SET NULL opens the key itself, row by row.
        let holding = own.filter { !Self.isSame($0.onDelete, "SET NULL") }
        return SelfReferencingTable(
            clearableColumns: try await clearable(holding.map(\.column), of: table, database: database),
            keyChecks: keyChecks(keys, of: table, database: database)
        )
    }

    private func checksForeignKeys() async throws -> Bool {
        try await run("SELECT @@foreign_key_checks").rows.first?[safe: 0]?.asText != "0"
    }

    // Clearing a column another key points at would run that key's ON UPDATE, and change rows the import was never
    // asked to touch.
    private func clearable(_ names: [String], of table: String, database: String) async throws -> [String] {
        guard !names.isEmpty else { return [] }
        let byTable = try await informationSchemaColumns(schema: database, table: table)
        let columns = byTable[table] ?? (byTable.count == 1 ? byTable.values.first ?? [] : [])
        let pointedAt = try await run(MySQLObjectQueries.columnsPointedAt(schema: database, table: table))
            .rows.compactMap { $0[safe: 0]?.asText }
        var found: [String] = []
        for name in names where !found.contains(where: { Self.isSame($0, name) }) {
            guard let column = columns.first(where: { Self.isSame($0.name, name) }),
                  column.isNullable, !column.isPrimaryKey, !column.isGenerated,
                  !pointedAt.contains(where: { Self.isSame($0, name) }) else { continue }
            found.append(name)
        }
        return found
    }

    private func keyChecks(
        _ keys: [PluginForeignKeyInfo], of table: String, database: String
    ) -> [SelfReferencingTable.KeyCheck] {
        var names: [String] = []
        for key in keys where !names.contains(key.name) { names.append(key.name) }
        return names.compactMap { name in
            let columns = keys.filter { $0.name == name }
            guard let first = columns.first else { return nil }
            return SelfReferencingTable.KeyCheck(
                constraint: name,
                sql: BrokenForeignKeyRows.countStatement(
                    child: qualified(table, in: database),
                    parent: qualified(first.referencedTable, in: first.referencedSchema ?? database),
                    columns: columns.map { (column: $0.column, referenced: $0.referencedColumn) },
                    quote: quote
                )
            )
        }
    }

    private func qualified(_ table: String, in database: String) -> String {
        "\(quote(database)).\(quote(table))"
    }

    private static func isSame(_ one: String, _ other: String) -> Bool {
        one.lowercased() == other.lowercased()
    }
}
