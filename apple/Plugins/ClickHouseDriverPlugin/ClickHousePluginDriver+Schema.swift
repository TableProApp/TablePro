//
//  ClickHousePluginDriver+Schema.swift
//  ClickHouseDriverPlugin
//

import Foundation
import os
import TableProPluginKit

nonisolated extension ClickHousePluginDriver {
    // MARK: - Schema Operations

    // Names the database instead of using the session's: the export tree lists every database over one connection.
    // The name goes through the driver's escaper, since a ClickHouse literal reads backslash escapes as well as doubled
    // quotes (24.8.14.39 listed every table on the server for a database named `q\\' OR 1=1 -- `).
    static func tableListSQL(schema: String?, readsComments: Bool) -> String {
        """
        SELECT name, engine\(readsComments ? ", comment" : "") FROM system.tables
        WHERE database = \(databaseExpression(schema)) AND name NOT LIKE '.%'
        ORDER BY name
        """
    }

    /// Every metadata read names the database it was asked about, for the same reason as
    /// `tableListSQL`: the export tree reads tables of other databases over one session.
    static func databaseExpression(_ schema: String?) -> String {
        schema.flatMap { $0.isEmpty ? nil : stringLiteral($0) } ?? "currentDatabase()"
    }

    static func stringLiteral(_ value: String) -> String {
        "'\(escapeStringLiteral(value))'"
    }

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] {
        let sql = Self.tableListSQL(schema: schema, readsComments: serverProfile.hasTableComments)
        let result = try await execute(query: sql)
        return result.rows.compactMap { row -> PluginTableInfo? in
            guard let name = row[safe: 0]?.asText else { return nil }
            let engine = row[safe: 1]?.asText
            let tableType = clickHouseTableType(forEngine: engine)
            return PluginTableInfo(name: name, type: tableType, comment: row[safe: 2]?.asText?.nilIfEmpty)
        }
    }

    /// An expression read from the catalog can stand in for a secret it does not show. Written into another column, it
    /// would compute different values without an error.
    func schemaOperationRefusal(_ operation: PluginSchemaOperation) -> String? {
        let written: PluginColumnDefinition
        switch operation {
        case .addColumn(let column):
            // A copy of a computed column keeps its kind, and a default typed on it would be left out.
            if let kind = column.generationKind, column.defaultValue != nil {
                return Self.defaultRefusal(on: column.name, kind: ClickHouseColumnValue.keyword(for: kind))
            }
            written = column
        case .modifyColumn(let old, let new) where ClickHouseColumnValue(old) != ClickHouseColumnValue(new):
            written = new
        default:
            return nil
        }
        guard ClickHouseColumnValue(written)?.hidesASecret == true else { return nil }
        return String(
            format: String(localized: """
                ClickHouse hides a secret in the expression of %@, so the column cannot be written from it. Create the \
                column in SQL instead.
                """),
            written.name
        )
    }

    /// A MATERIALIZED, EPHEMERAL or ALIAS column has no default, so a statement that gives it one converts it, and its
    /// values stop being computed. A definition with no kind can be older than the column, so the server is asked.
    func reviewSchemaChange(
        table: String,
        schema: String?,
        operations: [PluginSchemaOperation]
    ) async throws -> PluginSchemaChangeReview {
        // A column that already refuses NULL would start to allow it again by its type alone.
        for case .modifyColumn(let old, let new) in operations
        where !old.isNullable && !new.isNullable && new.dataType.lowercased().hasPrefix("nullable(") {
            return PluginSchemaChangeReview(refusal: String(
                format: String(localized: "The type of %@ allows NULL, but the column does not. Change one of them."), new.name
            ))
        }
        var given: [String] = []
        for case .modifyColumn(let old, let new) in operations {
            guard let value = new.defaultValue, value != old.defaultValue else { continue }
            if let kind = new.generationKind {
                return PluginSchemaChangeReview(
                    refusal: Self.defaultRefusal(on: old.name, kind: ClickHouseColumnValue.keyword(for: kind))
                )
            }
            if old.generationKind == nil { given.append(old.name) }
        }
        guard !given.isEmpty else { return PluginSchemaChangeReview() }
        let result = try await execute(query: """
            SELECT name, default_kind
            FROM system.columns
            WHERE database = \(Self.databaseExpression(schema)) AND table = \(Self.stringLiteral(table))
            AND default_kind NOT IN ('', 'DEFAULT')
            """)
        let computed = result.rows.first { row in given.contains(row[safe: 0]?.asText ?? "") }
        guard let name = computed?[safe: 0]?.asText, let kind = computed?[safe: 1]?.asText else {
            return PluginSchemaChangeReview()
        }
        return PluginSchemaChangeReview(refusal: Self.defaultRefusal(on: name, kind: kind))
    }

    private static func defaultRefusal(on column: String, kind: String) -> String {
        String(
            format: String(localized: "%1$@ is a column of the kind %2$@, so it cannot also have a default."), column, kind
        )
    }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        let database = Self.databaseExpression(schema)
        let tableLiteral = Self.stringLiteral(table)

        let pkSql = """
            SELECT primary_key, sorting_key FROM system.tables
            WHERE database = \(database) AND name = \(tableLiteral)
            """
        let pkResult = try await execute(query: pkSql)
        let primaryKey = pkResult.rows.first.flatMap { $0[safe: 0]?.asText } ?? ""
        let sortingKey = pkResult.rows.first.flatMap { $0[safe: 1]?.asText } ?? ""
        let keyString = primaryKey.isEmpty ? sortingKey : primaryKey
        // By bytes: a table can hold two columns whose names differ only in Unicode form.
        let pkColumns = Set(keyString.split(separator: ",").map { Array($0.trimmingCharacters(in: .whitespaces).utf8) })

        let sql = """
            SELECT name, type, default_kind, default_expression, comment
            FROM system.columns
            WHERE database = \(database) AND table = \(tableLiteral)
            ORDER BY position
            """
        let result = try await execute(query: sql)
        return result.rows.compactMap { row -> PluginColumnInfo? in
            guard let name = row[safe: 0]?.asText else { return nil }
            let dataType = (row[safe: 1]?.asText) ?? "String"
            let defaultKind = row[safe: 2]?.asText
            let defaultExpr = row[safe: 3]?.asText
            let comment = row[safe: 4]?.asText

            return Self.columnInfo(
                name: name, dataType: dataType, defaultKind: defaultKind, defaultExpression: defaultExpr, comment: comment,
                isPrimaryKey: pkColumns.contains(Array(name.utf8))
            )
        }
    }

    // A mutation refuses any column of the sorting, primary or partition key, even set to the value it holds.
    func fetchImmutableColumns(table: String, schema: String?) async throws -> Set<String> {
        let result = try await execute(query: Self.immutableColumnsSQL(table: table, schema: schema))
        return Set(result.rows.compactMap { $0[safe: 0]?.asText })
    }

    static func immutableColumnsSQL(table: String, schema: String?) -> String {
        """
        SELECT name FROM system.columns
        WHERE database = \(databaseExpression(schema)) AND table = \(stringLiteral(table))
        AND (is_in_sorting_key OR is_in_primary_key OR is_in_partition_key)
        """
    }

    var fetchesAllColumnsInOneRequest: Bool { true }

    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        try await allColumns(schema: schema, keepsSpellingsApart: true)
    }

    func fetchAllColumnsForExport(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        try await allColumns(schema: schema, keepsSpellingsApart: true)
    }

    private func allColumns(schema: String?, keepsSpellingsApart: Bool) async throws -> [String: [PluginColumnInfo]] {
        // Pre-fetch PK columns for all tables. Falls back to sorting_key when
        // primary_key is empty (MergeTree without explicit PRIMARY KEY clause).
        // Note: expression-based keys like toDate(col) won't match bare column names.
        let database = Self.databaseExpression(schema)
        let pkSql = """
            SELECT name, primary_key, sorting_key FROM system.tables
            WHERE database = \(database)
            """
        let pkResult = try await execute(query: pkSql)
        var pkLookup: [String: Set<[UInt8]>] = [:]
        for row in pkResult.rows {
            guard let tableName = row[safe: 0]?.asText else { continue }
            let primaryKey = (row[safe: 1]?.asText) ?? ""
            let sortingKey = (row[safe: 2]?.asText) ?? ""
            let keyString = primaryKey.isEmpty ? sortingKey : primaryKey
            guard !keyString.isEmpty else { continue }
            let cols = Set(keyString.split(separator: ",").map { Array(String($0).trimmingCharacters(in: .whitespaces).utf8) })
            pkLookup[tableName] = cols
        }

        let sql = """
            SELECT table, name, type, default_kind, default_expression, comment
            FROM system.columns
            WHERE database = \(database)
            ORDER BY table, position
            """
        let result = try await execute(query: sql)
        if keepsSpellingsApart {
            try PluginNameSpellings.requireDistinctSpellings(in: pkResult.rows + result.rows, nameAt: 0)
        }
        var columnsByTable: [String: [PluginColumnInfo]] = [:]
        for row in result.rows {
            guard let tableName = row[safe: 0]?.asText,
                  let colName = row[safe: 1]?.asText else { continue }
            let dataType = (row[safe: 2]?.asText) ?? "String"
            let defaultKind = row[safe: 3]?.asText
            let defaultExpr = row[safe: 4]?.asText
            let comment = row[safe: 5]?.asText

            columnsByTable[tableName, default: []].append(Self.columnInfo(
                name: colName, dataType: dataType, defaultKind: defaultKind, defaultExpression: defaultExpr, comment: comment,
                isPrimaryKey: pkLookup[tableName]?.contains(Array(colName.utf8)) == true
            ))
        }
        return columnsByTable
    }

    /// `default_expression` holds the expression of every kind, and only a DEFAULT's is a default: a MATERIALIZED one
    /// reported as a default came back as `DEFAULT` on the next edit, and the column stopped being computed.
    private static func columnInfo(
        name: String,
        dataType: String,
        defaultKind: String?,
        defaultExpression: String?,
        comment: String?,
        isPrimaryKey: Bool
    ) -> PluginColumnInfo {
        let expression = defaultExpression?.nilIfEmpty
        let kind = ClickHouseColumnValue.kind(of: defaultKind)
        return PluginColumnInfo(
            name: name,
            dataType: dataType,
            isNullable: dataType.hasPrefix("Nullable("),
            isPrimaryKey: isPrimaryKey,
            defaultValue: defaultKind == "DEFAULT" ? expression : nil,
            extra: kind == nil ? nil : defaultKind,
            comment: comment?.nilIfEmpty,
            isGenerated: clickhouseColumnIsGenerated(defaultKind: defaultKind),
            allowedValues: EnumValueParser.parseClickHouseEnum(from: unwrapTypeWrappers(dataType)),
            generationExpression: kind == nil ? nil : expression,
            generationKind: kind
        )
    }

    static func unwrapTypeWrappers(_ value: String) -> String {
        for prefix in ["Nullable(", "LowCardinality("] {
            if value.hasPrefix(prefix), value.hasSuffix(")") {
                let start = value.index(value.startIndex, offsetBy: prefix.count)
                let end = value.index(before: value.endIndex)
                return unwrapTypeWrappers(String(value[start..<end]))
            }
        }
        return value
    }

    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] {
        let database = Self.databaseExpression(schema)
        let tableLiteral = Self.stringLiteral(table)
        var indexes: [PluginIndexInfo] = []

        let sortingKeySql = """
            SELECT sorting_key FROM system.tables
            WHERE database = \(database) AND name = \(tableLiteral)
            """
        let sortingResult = try await execute(query: sortingKeySql)
        if let row = sortingResult.rows.first,
           let sortingKey = row[safe: 0]?.asText, !sortingKey.isEmpty {
            let columns = sortingKey.components(separatedBy: ",").map {
                $0.trimmingCharacters(in: .whitespacesAndNewlines)
            }
            indexes.append(PluginIndexInfo(
                name: "PRIMARY (sorting key)",
                columns: columns,
                isUnique: false,
                isPrimary: true,
                type: "SORTING KEY"
            ))
        }

        guard serverProfile.hasDataSkippingIndices else { return indexes }
        let skippingSql = """
            SELECT name, expr FROM system.data_skipping_indices
            WHERE database = \(database) AND table = \(tableLiteral)
            """
        let skippingResult = try await execute(query: skippingSql)
        for row in skippingResult.rows {
            guard let idxName = row[safe: 0]?.asText else { continue }
            let expr = (row[safe: 1]?.asText) ?? ""
            let columns = expr.components(separatedBy: ",").map {
                $0.trimmingCharacters(in: .whitespacesAndNewlines)
            }
            indexes.append(PluginIndexInfo(
                name: idxName,
                columns: columns,
                isUnique: false,
                isPrimary: false,
                type: "DATA_SKIPPING"
            ))
        }

        return indexes
    }

    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] {
        []
    }

    func fetchApproximateRowCount(table: String, schema: String?) async throws -> Int? {
        let sql = """
            SELECT sum(rows) FROM system.parts
            WHERE database = \(Self.databaseExpression(schema)) AND table = \(Self.stringLiteral(table)) AND active = 1
            """
        let result = try await execute(query: sql)
        if let row = result.rows.first, let cell = row.first, let str = cell.asText {
            return Int(str)
        }
        return nil
    }

    func fetchTableDDL(table: String, schema: String?) async throws -> String {
        let sql = "SHOW CREATE TABLE \(qualified(database: schema, name: table))"
        let result = try await execute(query: sql)
        return result.rows.first?.first?.asText ?? ""
    }

    /// A materialized view is answered with `SHOW CREATE TABLE`, which carries its target table
    /// and engine clause. `as_select` is the `SELECT` alone and would describe it as an ordinary
    /// view, so the restore would build one and lose where the rows are actually kept.
    func fetchViewDefinition(view: String, schema: String?) async throws -> String {
        try await viewDefinition(view: view, schema: schema, header: quoteIdentifier(view))
    }

    func fetchViewDefinitionForExport(view: String, schema: String?) async throws -> String {
        try await viewDefinition(view: view, schema: schema, header: qualified(database: schema, name: view))
    }

    private func viewDefinition(view: String, schema: String?, header: String) async throws -> String {
        /// `system.tables` has no `as_select` on 21.8, and `SHOW CREATE TABLE` answers for a view
        /// with its whole `CREATE VIEW` statement.
        guard serverProfile.hasViewSelectText else {
            return try await fetchTableDDL(table: view, schema: schema)
        }
        let sql = """
            SELECT engine, as_select FROM system.tables
            WHERE database = \(Self.databaseExpression(schema)) AND name = \(Self.stringLiteral(view))
            """
        let result = try await execute(query: sql)
        guard let row = result.rows.first else {
            throw ClickHouseError(message: String(
                format: String(localized: "ClickHouse returned no definition for view “%@”."), view))
        }

        if row[safe: 0]?.asText == "MaterializedView" {
            return try await fetchTableDDL(table: view, schema: schema)
        }

        guard let body = row[safe: 1]?.asText,
              !body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw ClickHouseError(message: String(
                format: String(localized: "ClickHouse returned no definition for view “%@”."), view))
        }
        /// `as_select` is the view's `SELECT` alone, so it needs the header a dump replays. Written
        /// bare it made the restore run a query and create no view.
        return "CREATE VIEW \(header) AS\n\(body)"
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        let database = Self.databaseExpression(schema)
        let tableLiteral = Self.stringLiteral(table)

        let engineSql = """
            SELECT engine, \(serverProfile.hasTableComments ? "comment" : "''") FROM system.tables
            WHERE database = \(database) AND name = \(tableLiteral)
            """
        let engineResult = try await execute(query: engineSql)
        let engine = engineResult.rows.first.flatMap { $0[safe: 0]?.asText }
        let tableComment = engineResult.rows.first.flatMap { $0[safe: 1]?.asText }

        let partsSql = """
            SELECT sum(rows), sum(bytes_on_disk)
            FROM system.parts
            WHERE database = \(database) AND table = \(tableLiteral) AND active = 1
            """
        let partsResult = try await execute(query: partsSql)
        if let row = partsResult.rows.first {
            let rowCount = (row[safe: 0]?.asText).flatMap { Int64($0) }
            let sizeBytes = (row[safe: 1]?.asText).flatMap { Int64($0) } ?? 0
            return PluginTableMetadata(
                tableName: table,
                dataSize: sizeBytes,
                totalSize: sizeBytes,
                rowCount: rowCount,
                comment: (tableComment?.isEmpty == false) ? tableComment : nil,
                engine: engine
            )
        }

        return PluginTableMetadata(tableName: table, engine: engine)
    }

    func fetchDatabases() async throws -> [String] {
        let result = try await execute(query: "SHOW DATABASES")
        return result.rows.compactMap { $0.first?.asText }
    }

    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        let sql = """
            SELECT count() AS table_count, \(totalBytesExpression) AS size_bytes
            FROM system.tables WHERE database = \(Self.stringLiteral(database))
            """
        let result = try await execute(query: sql)
        if let row = result.rows.first {
            let tableCount = (row[safe: 0]?.asText).flatMap { Int($0) } ?? 0
            let sizeBytes = (row[safe: 1]?.asText).flatMap { Int64($0) }
            return PluginDatabaseMetadata(
                name: database,
                tableCount: tableCount,
                sizeBytes: sizeBytes
            )
        }
        return PluginDatabaseMetadata(name: database)
    }

    func fetchAllDatabaseMetadata() async throws -> [PluginDatabaseMetadata] {
        let aggregate = try await execute(query: databaseTableAggregateQuery)
        let names = try await fetchDatabases()
        return Self.databaseMetadata(names: names, aggregateRows: aggregate.rows)
    }

    var databaseTableAggregateQuery: String {
        """
        SELECT database, count() AS table_count, \(totalBytesExpression) AS size_bytes
        FROM system.tables
        GROUP BY database
        """
    }

    /// 19.16 and 20.3 have no `total_bytes`, and a size the server cannot give is unknown, not 0.
    private var totalBytesExpression: String {
        serverProfile.hasTableTotals ? "sum(total_bytes)" : "NULL"
    }

    /// `SHOW DATABASES` is the list and `system.tables` only supplies the numbers. The aggregate has no row for a
    /// database that holds no tables, so a list read from it dropped every empty database.
    static func databaseMetadata(names: [String], aggregateRows: [[PluginCellValue]]) -> [PluginDatabaseMetadata] {
        var aggregates: [String: (tableCount: Int, sizeBytes: Int64?)] = [:]
        for row in aggregateRows {
            guard let name = row[safe: 0]?.asText else { continue }
            aggregates[name] = (
                tableCount: (row[safe: 1]?.asText).flatMap { Int($0) } ?? 0,
                sizeBytes: (row[safe: 2]?.asText).flatMap { Int64($0) }
            )
        }
        return names.map { name in
            let aggregate = aggregates[name]
            return PluginDatabaseMetadata(
                name: name,
                tableCount: aggregate?.tableCount ?? 0,
                sizeBytes: aggregate?.sizeBytes
            )
        }
    }

    func createDatabaseFormSpec() async throws -> PluginCreateDatabaseFormSpec? {
        PluginCreateDatabaseFormSpec(fields: [], footnote: nil)
    }

    func createDatabase(_ request: PluginCreateDatabaseRequest) async throws {
        _ = try await execute(query: "CREATE DATABASE \(clickHouseQuotedIdentifier(request.name))")
    }

    func dropDatabase(name: String) async throws {
        _ = try await execute(query: "DROP DATABASE \(clickHouseQuotedIdentifier(name))")
    }

    /// Both sides are qualified with the same database, so this renames in place. Qualifying them
    /// differently is how ClickHouse moves a table, which is a different verb to the user.
    func renameTable(name: String, schema: String?, to newName: String, objectType: String) async throws {
        let database = schema ?? lock.withLock { _currentDatabase }
        let old = qualified(database: database, name: name)
        let new = qualified(database: database, name: newName)
        _ = try await execute(query: "RENAME TABLE \(old) TO \(new)")
    }

    /// Needs the Atomic database engine, the default since 20.10. An Ordinary database refuses,
    /// and the server's own message says so.
    func renameDatabase(name: String, to newName: String) async throws {
        _ = try await execute(
            query: "RENAME DATABASE \(quoteIdentifier(name)) TO \(quoteIdentifier(newName))"
        )
    }

    private func qualified(database: String?, name: String) -> String {
        guard let database, !database.isEmpty else { return quoteIdentifier(name) }
        return "\(quoteIdentifier(database)).\(quoteIdentifier(name))"
    }

    // MARK: - All Tables Metadata

    func allTablesMetadataSQL(schema: String?) -> String? {
        let profile = serverProfile
        return """
        SELECT
            database as `schema`,
            name,
            engine as kind,
            \(profile.hasTableTotals ? "total_rows" : "NULL") as estimated_rows,
            \(profile.hasTableTotals ? "formatReadableSize(total_bytes)" : "NULL") as total_size,
            \(profile.hasTableComments ? "comment" : "'' as comment")
        FROM system.tables
        WHERE database = \(Self.databaseExpression(schema))
        ORDER BY name
        """
    }
}
