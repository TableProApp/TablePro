import Foundation
import TableProDatabase
import TableProModels
import TableProPluginKit

nonisolated enum RowIdentity: Sendable, Equatable {
    case keyColumns
    // ClickHouse's primary key is its sorting key, which is not unique, so a row is matched on every value it holds.
    case everyColumn
}

nonisolated enum RowChangeRefusal: Error, Equatable {
    case rowNotFound
    case identicalRows
    // The write found its row and left it as it was.
    case notApplied
}

// ClickHouse writes rows as mutations and MongoDB as document commands, neither of which SQLBuilder can express.
nonisolated protocol DriverRowWriting: DatabaseDriver {
    var rowIdentity: RowIdentity { get }

    func updateWrites(
        table: String,
        schema: String?,
        columns: [String],
        columnTypes: [String: String],
        originalRow: [String?],
        documentLocator: String?,
        changes: [(column: String, value: String?)]
    ) throws -> [PluginRowWrite]

    func deleteWrites(
        table: String,
        schema: String?,
        columns: [String],
        columnTypes: [String: String],
        rows: [(originalRow: [String?], documentLocator: String?)]
    ) throws -> [PluginRowWrite]

    // A column missing from `values` takes the server's default.
    func insertWrites(
        table: String,
        schema: String?,
        columns: [String],
        values: [(column: String, value: String?)]
    ) throws -> [PluginRowWrite]

    // Throws RowChangeRefusal when a write's lookup does not find exactly its rows, or its check finds it unapplied.
    func run(_ writes: [PluginRowWrite]) async throws -> Int

    // How many rows hold exactly these values, up to `limit`, which every-column identity compares against expected count.
    func matchingRowCount(
        table: String,
        schema: String?,
        columns: [String],
        columnTypes: [String: String],
        row: [String?],
        limit: Int
    ) async throws -> Int
}

nonisolated extension DriverRowWriting {
    func updateWrites(
        table: String,
        schema: String?,
        columns: [String],
        originalRow: [String?],
        documentLocator: String?,
        changes: [(column: String, value: String?)]
    ) throws -> [PluginRowWrite] {
        try updateWrites(
            table: table, schema: schema, columns: columns, columnTypes: [:],
            originalRow: originalRow, documentLocator: documentLocator, changes: changes
        )
    }

    func deleteWrites(
        table: String,
        schema: String?,
        columns: [String],
        columnTypes: [String: String] = [:],
        originalRow: [String?],
        documentLocator: String?
    ) throws -> [PluginRowWrite] {
        try deleteWrites(
            table: table, schema: schema, columns: columns, columnTypes: columnTypes,
            rows: [(originalRow: originalRow, documentLocator: documentLocator)]
        )
    }

    func matchingRowCount(
        table: String,
        schema: String?,
        columns: [String],
        columnTypes: [String: String] = [:],
        row: [String?]
    ) async throws -> Int {
        try await matchingRowCount(
            table: table, schema: schema, columns: columns, columnTypes: columnTypes, row: row, limit: 2
        )
    }
}
