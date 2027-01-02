//
//  ForeignKeyLookupService.swift
//  TablePro
//
//  The two reads behind the foreign key value picker: the referenced table's columns, and the
//  rows matching what the user typed.
//

import Foundation
import os
import TableProPluginKit

@MainActor
enum ForeignKeyLookupService {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "ForeignKeyLookupService")

    struct Row: Identifiable, Hashable, Sendable {
        let id: Int
        let key: String
        let labels: [String?]
    }

    /// A search that could not be expressed is not a search that found nothing, and the picker
    /// says something different about each. Collapsing the two reported "No matching rows" for a
    /// term no column here can hold.
    enum Outcome: Sendable {
        // `keyWasChecked` is false when a row whose key is the term can be missing. One that is there comes first.
        case rows([Row], keyWasChecked: Bool)
        case termNotSearchable
    }

    enum LookupFailure: Error {
        case noDialect
    }

    /// The referenced table's columns, for the label picker and for typing the search predicate.
    ///
    /// A metadata read, so it goes through `withMetadataDriver` like every other one.
    static func referencedColumns(
        in origin: DatabaseScope,
        databaseType: DatabaseType,
        reference: ForeignKeyInfo
    ) async throws -> [ForeignKeyLookupColumn] {
        let scope = targetScope(from: origin, databaseType: databaseType, reference: reference)
        let table = reference.referencedTable
        let schema = scope.schema
        let columns = try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            try await driver.fetchColumns(table: table, schema: schema)
        }
        let classifier = ColumnTypeClassifier(family: SQLTypeFamily.of(databaseType))
        return columns.map {
            ForeignKeyLookupColumn(name: $0.name, type: classifier.classify(rawTypeName: $0.typeNameForClassification))
        }
    }

    // On the metadata driver, not the session one: a search runs on every keystroke and the session driver carries
    // the user's own query.
    static func search(
        in origin: DatabaseScope,
        databaseType: DatabaseType,
        reference: ForeignKeyInfo,
        key: ForeignKeyLookupColumn,
        labels: [ForeignKeyLookupColumn],
        term: String
    ) async throws -> Outcome {
        guard let dialect = PluginManager.shared.sqlDialect(for: databaseType) else {
            throw LookupFailure.noDialect
        }
        let scope = targetScope(from: origin, databaseType: databaseType, reference: reference)
        let table = reference.referencedTable
        /// Routed to the referenced table's own container and named in full as well. The qualifier
        /// costs nothing and a pooled session can still be moved out from under the read: startup
        /// commands run after the pool connects, so a connection carrying `USE other` answers from
        /// `other` however the scope was resolved.
        let schema = reference.referencedSchema

        return try await DatabaseManager.shared.withMetadataDriver(scope: scope) { driver in
            try await outcome(key: key, labels: labels, term: term, databaseType: databaseType) { match in
                ForeignKeyLookupQuery.rows(
                    quotedTable: quotedTable(table: table, schema: schema, driver: driver),
                    key: key,
                    labels: labels,
                    searchTerm: term,
                    matching: match,
                    dialect: dialect,
                    stringLiteralPrefix: SQLStringLiteralPrefix.forDatabaseType(databaseType),
                    databaseType: databaseType,
                    stringEscapes: SQLLexicalResolver.stringEscapes(
                        for: databaseType, session: driver.sessionLexicalState
                    ),
                    driver: driver.plugin,
                    quoteIdentifier: driver.quoteIdentifier
                )
            } read: { query in
                // The picked key is written into the cell, so a FLOAT one is read in full.
                try await MySQLServerValues.execute(
                    query: query, typeNames: ([key] + labels).compactMap(\.type.rawType), on: driver
                )
            }
        }
    }

    // The server says which key the term is: 0042 is 42, and a collation can take `vn` for VN.
    nonisolated static func outcome(
        key: ForeignKeyLookupColumn,
        labels: [ForeignKeyLookupColumn],
        term: String,
        databaseType: DatabaseType,
        query: (ForeignKeyLookupQuery.Match) -> String?,
        read: (String) async throws -> QueryResult
    ) async throws -> Outcome {
        guard let search = query(.term) else { return .termNotSearchable }
        let found = rows(from: try await read(search), key: key, labels: labels, databaseType: databaseType)
        let term = term.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !term.isEmpty, !found.isEmpty else { return .rows(found, keyWasChecked: false) }

        let shown = found.filter { $0.key == term }
        if !shown.isEmpty { return .rows(leading(with: shown, found), keyWasChecked: true) }

        guard let lookup = query(.exactKey) else { return .rows(found, keyWasChecked: false) }
        do {
            let result = try await read(lookup)
            let named = rows(from: result, key: key, labels: labels, databaseType: databaseType)
            // A key left out as unreadable is there, and is not listed.
            return .rows(leading(with: named, found), keyWasChecked: named.count == result.rows.count)
        } catch {
            guard !Task.isCancelled else { throw error }
            logger.warning("Typed key was not looked up: \(error.publicLogShape, privacy: .public)")
            return .rows(found, keyWasChecked: false)
        }
    }

    // A row is identified by its position, so the rows are numbered again.
    nonisolated private static func leading(with named: [Row], _ found: [Row]) -> [Row] {
        let keys = Set(named.map(\.key))
        return (named + found.filter { !keys.contains($0.key) })
            .prefix(ForeignKeyLookupQuery.rowLimit)
            .enumerated()
            .map { Row(id: $0.offset, key: $0.element.key, labels: $0.element.labels) }
    }

    // The labels sit at every select position after the key. A NULL label stays NULL: how it reads beside the others
    // is `ForeignKeyLabelText`'s question. A SQL Server key read with U+FFFD is left out: written into the cell, it
    // would name another row or none.
    nonisolated static func rows(
        from result: QueryResult,
        key: ForeignKeyLookupColumn,
        labels: [ForeignKeyLookupColumn],
        databaseType: DatabaseType
    ) -> [Row] {
        let labelIndices = ForeignKeyLookupQuery.selectedColumns(key: key, labels: labels).indices.dropFirst()
        return result.rows.enumerated().compactMap { index, values in
            guard let keyValue = values.first?.asText,
                  !RowMatchPolicy.holdsUnreadableText(.text(keyValue), databaseType: databaseType) else { return nil }
            let labelValues = labelIndices.map { values.indices.contains($0) ? values[$0].asText : nil }
            return Row(id: index, key: keyValue, labels: labelValues)
        }
    }

    /// The scope of the table being picked from, taken from the grid's own scope rather than from
    /// ambient browse state: a tab stays on the database it opened, while the sidebar and other
    /// windows move, and resolving the database from session state is how a tab's read lands on
    /// another database.
    ///
    /// The read is routed to the referenced table's own container rather than left to a qualifier
    /// alone, because `fetchColumns` reaches the catalog through helpers of its own that take no
    /// schema: MySQL's generated-column read names `activeDatabaseName` directly, so a qualified
    /// `SHOW FULL COLUMNS` would still collect generation expressions from the wrong database.
    static func targetScope(
        from origin: DatabaseScope,
        databaseType: DatabaseType,
        reference: ForeignKeyInfo
    ) -> DatabaseScope {
        ForeignKeyTargetScope.resolve(
            origin: origin,
            referencedDatabase: reference.referencedDatabase,
            referencedSchema: reference.referencedSchema,
            databaseType: databaseType
        )
    }

    static func tableScope(
        from origin: DatabaseScope,
        databaseType: DatabaseType,
        reference: ForeignKeyInfo
    ) -> TableScope {
        ForeignKeyTargetScope.tableScope(
            origin: origin,
            referencedDatabase: reference.referencedDatabase,
            referencedSchema: reference.referencedSchema,
            referencedTable: reference.referencedTable,
            databaseType: databaseType
        )
    }

    nonisolated private static func quotedTable(table: String, schema: String?, driver: DatabaseDriver) -> String {
        SchemaQualifiedName.render(
            name: table,
            schema: schema,
            databaseType: driver.connection.type,
            quote: driver.quoteIdentifier
        )
    }
}
