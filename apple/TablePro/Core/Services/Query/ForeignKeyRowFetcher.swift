//
//  ForeignKeyRowFetcher.swift
//  TablePro
//
//  The single-row lookup behind Preview Referenced Row and the JSON inspector's
//  foreign key expansion.
//

import Foundation
import os
import TableProPluginKit

@MainActor
enum ForeignKeyRowFetcher {
    struct FetchedRow: Sendable {
        let columns: [String]
        let columnTypes: [ColumnType]
        let values: [PluginCellValue]
        let foreignKeys: [String: JSONForeignKeyRef]
    }

    struct KeyPart: Equatable, Sendable {
        let referencedColumn: String
        let columnTypeName: String?
        let value: String
    }

    enum FetchFailure: LocalizedError, Equatable {
        case noConnection
        // SQL Server text read with U+FFFD can name another row.
        case unreadableKey
        case missingKeyColumn(String)
        case binaryKeyColumn(String)
        case nullKeyColumn(String)
        case blankKeyColumn(String)

        // The row's own key stops the read, so another try can only answer the same.
        var isAboutKey: Bool { self != .noConnection }

        static var unreadableKeyMessage: String {
            String(localized: "This key holds text the server sent in a form that could not be read, so its row cannot be found.")
        }

        var errorDescription: String? {
            switch self {
            case .noConnection: return String(localized: "No database connection")
            case .unreadableKey: return Self.unreadableKeyMessage
            case .missingKeyColumn(let column):
                return String(
                    format: String(localized: "This key also uses “%@”, whose value is not in this result, so its row cannot be found."),
                    column
                )
            case .binaryKeyColumn(let column):
                return String(
                    format: String(localized: "This key also uses “%@”, which holds binary data, so its row cannot be found."),
                    column
                )
            case .nullKeyColumn(let column):
                return String(
                    format: String(localized: "This key also uses “%@”, which is NULL, so there is no referenced row."),
                    column
                )
            case .blankKeyColumn(let column):
                return String(
                    format: String(localized: "The referenced row has a blank “%@”, and a filter cannot look for a blank value."),
                    column
                )
            }
        }
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "ForeignKeyRowFetcher")

    // Every column of the constraint with the value the row holds in it. By some of them the read finds another row.
    static func keyParts(of reference: JSONForeignKeyRef, value: String, databaseType: DatabaseType) throws -> [KeyPart] {
        if let empty = reference.nullSibling { throw FetchFailure.nullKeyColumn(empty.column) }
        let own = KeyPart(
            referencedColumn: reference.referencedColumn, columnTypeName: reference.columnTypeName, value: value
        )
        let parts = try [own] + reference.siblings.map { sibling -> KeyPart in
            guard let cell = sibling.value else { throw FetchFailure.missingKeyColumn(sibling.column) }
            guard let text = cell.asText else { throw FetchFailure.binaryKeyColumn(sibling.column) }
            return KeyPart(
                referencedColumn: sibling.referencedColumn, columnTypeName: sibling.columnTypeName, value: text
            )
        }
        guard !parts.contains(where: { RowMatchPolicy.holdsUnreadableText(.text($0.value), databaseType: databaseType) }) else {
            throw FetchFailure.unreadableKey
        }
        return parts
    }

    /// The referenced row, or nil when the key matches nothing. Two callers share this so the
    /// popover and the inspector cannot end up reading a foreign key two different ways.
    ///
    /// `includeForeignKeys` costs a metadata read for the referenced table's own constraints, which
    /// only the inspector needs: it is what makes a nested key clickable in turn.
    ///
    /// The row and those constraints are read through one scope. A qualified name only reaches
    /// inside the database the connection is already on, so a row taken from the session driver
    /// while the keys came from the reference's own scope described two different tables wherever
    /// the tab and the sidebar had drifted apart.
    static func fetch(
        origin: DatabaseScope,
        databaseType: DatabaseType,
        reference: JSONForeignKeyRef,
        value: String,
        includeForeignKeys: Bool = false
    ) async throws -> FetchedRow? {
        let key = try keyParts(of: reference, value: value, databaseType: databaseType)
        guard DatabaseManager.shared.driver(for: origin.connectionId) != nil else {
            throw FetchFailure.noConnection
        }
        let target = ForeignKeyTargetScope.resolve(
            origin: origin,
            referencedDatabase: reference.referencedDatabase,
            referencedSchema: reference.referencedSchema,
            databaseType: databaseType
        )
        let dialect = PluginManager.shared.sqlDialect(for: databaseType)

        let result = try await DatabaseManager.shared.withMetadataDriver(scope: target) { driver in
            let quotedTable = SchemaQualifiedName.render(
                name: reference.referencedTable,
                schema: target.schema,
                databaseType: databaseType,
                quote: driver.quoteIdentifier
            )
            let names = try await StarSelectList.names(
                ofTable: reference.referencedTable, schema: target.schema, databaseType: databaseType, driver: driver
            )
            let query = ForeignKeyPreviewQuery.singleRow(
                quotedTable: quotedTable,
                key: key.map { part in
                    ForeignKeyPreviewQuery.KeyColumn(
                        quotedName: driver.quoteIdentifier(part.referencedColumn),
                        escapedValue: driver.escapeStringLiteral(part.value),
                        typedLiteral: part.columnTypeName.flatMap { driver.literal(for: .text(part.value), valueType: $0) }
                    )
                },
                stringLiteralPrefix: SQLStringLiteralPrefix.forDatabaseType(databaseType),
                dialect: dialect,
                driver: driver.plugin,
                columns: names?.map(driver.quoteIdentifier).joined(separator: ", ") ?? "*"
            )
            return try await driver.execute(query: query)
        }
        let policy = DatabaseManager.shared.session(for: origin.connectionId)?.connection.maskingPolicy ?? .none
        let masked = result.masked(by: policy, table: reference.referencedTable)
        guard let firstRow = masked.rows.first else { return nil }

        let nested = includeForeignKeys ? await referencedTableForeignKeys(target: target, reference: reference) : [:]
        var foreignKeys = JSONForeignKeyRef.references(
            nested,
            columnTypeNames: Dictionary(
                zip(result.columns, result.columnTypes).compactMap { column, type in
                    type.rawType.map { (column, $0) }
                },
                uniquingKeysWith: { first, _ in first }
            ),
            cell: { name in
                result.columns.firstIndex(of: name).flatMap { firstRow.indices.contains($0) ? firstRow[$0] : nil }
            }
        )

        // A key that names no database means its own table's, and the next read starts from the first row's scope.
        if let database = reference.referencedDatabase {
            for column in foreignKeys.keys where foreignKeys[column]?.referencedDatabase == nil {
                foreignKeys[column]?.referencedDatabase = database
            }
        }

        return FetchedRow(
            columns: result.columns,
            columnTypes: result.columnTypes,
            values: firstRow,
            foreignKeys: foreignKeys
        )
    }

    /// Answers from the schema prefetch when it covers the table, so following a chain of keys in
    /// the same schema costs no extra round trips.
    ///
    /// Resolved from the grid's own scope, never the sidebar's: the row above it is read from a
    /// name qualified by the reference itself, so taking the nested keys from the browse cursor
    /// instead put a chevron on a row of one database that navigated into another's. And the
    /// referenced value goes through `ForeignKeyTargetScope` rather than into `schema:` directly,
    /// because on an engine with no schema layer it names a database and the schema slot is inert.
    private static func referencedTableForeignKeys(
        target targetScope: DatabaseScope,
        reference: JSONForeignKeyRef
    ) async -> [String: ForeignKeyInfo] {
        if let cached = SchemaForeignKeyStore.shared.foreignKeysByColumn(
            for: targetScope,
            table: reference.referencedTable
        ) {
            return cached
        }

        do {
            let table = reference.referencedTable
            let schema = targetScope.schema
            let fetched = try await DatabaseManager.shared.withMetadataDriver(scope: targetScope) { driver in
                try await driver.fetchForeignKeys(table: table, schema: schema)
            }
            return ForeignKeyConstraintSpan.byColumn(fetched)
        } catch {
            logger.error("Nested foreign key metadata fetch failed: \(error.localizedDescription)")
            return [:]
        }
    }
}
