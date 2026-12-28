//
//  ForeignKeyLookupService.swift
//  TablePro
//
//  The two reads behind the foreign key value picker: the referenced table's columns, and the
//  rows matching what the user typed.
//

import Foundation
import TableProPluginKit

@MainActor
enum ForeignKeyLookupService {
    struct Row: Identifiable, Hashable, Sendable {
        let id: Int
        let key: String
        let labels: [String?]
    }

    /// A search that could not be expressed is not a search that found nothing, and the picker
    /// says something different about each. Collapsing the two reported "No matching rows" for a
    /// term no column here can hold.
    enum Outcome: Sendable {
        case rows([Row])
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
            guard let query = ForeignKeyLookupQuery.rows(
                quotedTable: quotedTable(table: table, schema: schema, driver: driver),
                key: key,
                labels: labels,
                searchTerm: term,
                dialect: dialect,
                stringLiteralPrefix: SQLStringLiteralPrefix.forDatabaseType(databaseType),
                databaseType: databaseType,
                stringEscapes: SQLLexicalResolver.stringEscapes(for: databaseType, session: driver.sessionLexicalState),
                driver: driver.plugin,
                quoteIdentifier: driver.quoteIdentifier
            ) else {
                return .termNotSearchable
            }
            // The picked key is written into the cell, so a FLOAT one is read in full.
            let result = try await MySQLServerValues.execute(
                query: query, typeNames: ([key] + labels).compactMap(\.type.rawType), on: driver
            )
            return .rows(rows(from: result, key: key, labels: labels, databaseType: databaseType))
        }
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
