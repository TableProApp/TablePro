import Foundation
import TableProDamengCore
import TableProPluginKit

extension DamengPluginDriver {
    // A catalog read stopped at the emergency row limit would pass for the whole catalog.
    // The driver's own catalog reads change nothing, so they replay after a lost connection and leave later reads
    // free to: the statement classifier does not know DM's catalog functions, such as IDENT_SEED.
    func catalogRows(_ query: DamengCatalogQuery) async throws -> [[String?]] {
        let result = try await executeWithReconnect(
            query: query.sql, parameters: query.parameters.map { .text($0) }, rowCap: nil, replay: .replayable
        )
        guard !result.isTruncated else {
            throw DamengError(message: String(localized: "The Dameng catalog has more rows than can be read at once."))
        }
        return result.rows.map { row in row.map(\.asText) }
    }

    func qualifiedName(_ schema: String, _ name: String) -> String {
        DamengCatalogQueries.qualified(schema, name, quote: quoteIdentifier)
    }

    func catalogLiteral(_ value: String) -> String {
        "'\(escapeStringLiteral(value))'"
    }

    // MARK: - Tables

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] {
        try await tables(owners: [effectiveSchema(schema)]).map { table in
            PluginTableInfo(
                name: table.name,
                type: table.type,
                comment: table.comment,
                partitionCount: table.partitionCount
            )
        }
    }

    // DM8 follows Oracle here, so each statement stays under Oracle's 1,000-expression IN limit.
    func fetchTables(inSchemas schemas: [String]) async throws -> [PluginTableInfo]? {
        let chunkSize = 1_000
        var tables: [PluginTableInfo] = []
        for start in stride(from: 0, to: schemas.count, by: chunkSize) {
            let owners = Array(schemas[start..<min(start + chunkSize, schemas.count)])
            tables += try await self.tables(owners: owners).compactMap { table in
                guard let owner = table.schema else { return nil }
                return PluginTableInfo(
                    name: table.name,
                    type: table.type,
                    schema: owner,
                    comment: table.comment,
                    partitionCount: table.partitionCount
                )
            }
        }
        return tables
    }

    private func tables(owners: [String]) async throws -> [DamengTableRow] {
        guard !owners.isEmpty else { return [] }
        return try await catalogRows(DamengCatalogQueries.tables(owners: owners))
            .compactMap(DamengCatalogQueries.tableRow)
    }

    // MARK: - Columns

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        try await columnsByTable(schema: effectiveSchema(schema), table: table).only(table) ?? []
    }

    var providesBulkColumnFetch: Bool { true }

    var fetchesAllColumnsInOneRequest: Bool { true }

    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        try await columnsByTable(schema: effectiveSchema(schema), table: nil)
    }

    func fetchAllColumnsForExport(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        try await columnsByTable(schema: effectiveSchema(schema), table: nil)
    }

    // The per-table and the schema-wide read are one query and one reader, so both report the same columns.
    private func columnsByTable(schema: String, table: String?) async throws -> [String: [PluginColumnInfo]] {
        let rows = try await catalogRows(DamengCatalogQueries.columns(schema: schema, table: table))
            .compactMap(DamengCatalogQueries.columnRow)
        if table == nil {
            try PluginNameSpellings.requireDistinctSpellings(rows.map(\.table))
        }
        let identities = try await identityColumns(schema: schema, table: table)
        var columns: [String: [PluginColumnInfo]] = [:]
        for row in rows {
            let identity = identities[row.table]?[row.name]
            columns[row.table, default: []].append(PluginColumnInfo(
                name: row.name,
                dataType: row.dataType,
                isNullable: row.isNullable,
                isPrimaryKey: row.isPrimaryKey,
                defaultValue: row.defaultValue,
                extra: identity == nil ? nil : "IDENTITY",
                comment: row.comment,
                identityKind: identity == nil ? nil : .always,
                generationExpression: nil,
                generationKind: nil,
                ddlSpelling: nil,
                ddlDefault: nil,
                ddlGenerationExpression: nil,
                ddlCollation: nil,
                classificationTypeName: nil,
                columnCheck: nil,
                // Empty text for one that did not read as a number: the writer refuses it, and nil would write (1,1).
                identity: identity.map { PluginIdentityOptions(seed: $0?.seed ?? "", increment: $0?.increment ?? "") }
            ))
        }
        return columns
    }

    // A failed read throws rather than reading as no identity: a dump would restore the column as a plain one. A column
    // maps to nil when its seed or increment did not read as a number.
    func identityColumns(schema: String, table: String?) async throws -> [String: [String: DamengIdentity?]] {
        let rows = try await catalogRows(DamengCatalogQueries.identityColumns(schema: schema, table: table))
        var identities: [String: [String: DamengIdentity?]] = [:]
        for row in rows.compactMap(DamengCatalogQueries.identityRow) {
            identities[row.table, default: [:]][row.column] = .some(row.identity)
        }
        return identities
    }

    // MARK: - Indexes

    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] {
        let rows = try await catalogRows(DamengCatalogQueries.indexes(schema: effectiveSchema(schema), table: table))
        return DamengCatalogQueries.indexRows(rows).map { index in
            PluginIndexInfo(name: index.name, columns: index.columns, isUnique: index.isUnique, isPrimary: index.isPrimary)
        }
    }

    func fetchIndexDDL(table: String, schema: String?) async throws -> [String] {
        let owner = effectiveSchema(schema)
        let rows = try await catalogRows(DamengCatalogQueries.indexDefinitions(schema: owner, table: table))
        do {
            return try DamengDDLIndexes.createStatements(
                rows: rows.compactMap(DamengCatalogQueries.indexDefinitionRow).map(\.index),
                schema: owner,
                table: table,
                quote: quoteIdentifier
            )
        } catch let error as DamengTableDDLError {
            throw DamengError(message: Self.message(for: error))
        }
    }

    // MARK: - Foreign keys

    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] {
        try await foreignKeysByTable(schema: effectiveSchema(schema), table: table).only(table) ?? []
    }

    var providesBulkForeignKeyFetch: Bool { true }

    func fetchAllForeignKeys(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        try await foreignKeysByTable(schema: effectiveSchema(schema), table: nil)
    }

    func fetchAllForeignKeysForExport(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        try await foreignKeysByTable(schema: effectiveSchema(schema), table: nil)
    }

    private func foreignKeysByTable(schema: String, table: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        let rows = try await catalogRows(DamengCatalogQueries.foreignKeys(schema: schema, table: table))
            .compactMap(DamengCatalogQueries.foreignKeyRow)
        if table == nil {
            try PluginNameSpellings.requireDistinctSpellings(rows.map(\.table))
        }
        var keys: [String: [PluginForeignKeyInfo]] = [:]
        for row in rows {
            keys[row.table, default: []].append(PluginForeignKeyInfo(
                name: row.name,
                column: row.column,
                referencedTable: row.referencedTable,
                referencedColumn: row.referencedColumn,
                referencedSchema: row.referencedSchema,
                onDelete: row.onDelete
            ))
        }
        return keys
    }

    // MARK: - Constraints and comments

    func fetchCheckConstraints(table: String, schema: String?) async throws -> [PluginCheckConstraintInfo] {
        try await tableConstraints(schema: effectiveSchema(schema), table: table)
            .filter { $0.kind == .check }
            .map { constraint in
                PluginCheckConstraintInfo(
                    name: constraint.name,
                    expression: constraint.trimmedCondition,
                    columns: constraint.columns,
                    isValidated: constraint.isEnabled && constraint.isValidated
                )
            }
    }

    private func tableConstraints(schema: String, table: String) async throws -> [DamengTableConstraint] {
        DamengTableDDL.constraints(
            from: try await catalogRows(DamengCatalogQueries.tableConstraints(schema: schema, table: table))
        )
    }

    func fetchCommentDDL(table: String, schema: String?) async throws -> [String] {
        let owner = effectiveSchema(schema)
        let rows = try await catalogRows(DamengCatalogQueries.comments(schema: owner, table: table))
        return DamengCatalogQueries.commentStatements(
            rows,
            qualifiedTable: qualifiedName(owner, table),
            quote: quoteIdentifier,
            literal: catalogLiteral
        )
    }

    // MARK: - Schemas

    func fetchSchemas() async throws -> [String] {
        let result = try await execute(query: """
            SELECT OBJECT_NAME
            FROM SYS.ALL_OBJECTS
            WHERE OBJECT_TYPE = 'SCH'
            ORDER BY OBJECT_NAME
            """)
        return result.rows.compactMap { $0.first?.asText }
    }

    func fetchDatabases() async throws -> [String] {
        try await fetchSchemas()
    }

    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        let result = try await executeParameterized(
            query: "SELECT COUNT(*) FROM SYS.ALL_TABLES WHERE OWNER = ?",
            parameters: [.text(database)]
        )
        return PluginDatabaseMetadata(
            name: database,
            tableCount: result.rows.first?.first?.asText.flatMap(Int.init),
            isSystemDatabase: DamengSystemSchemas.listed.contains(database)
        )
    }

    // MARK: - Table metadata

    // TABLE_ROWCOUNT is exact and reads no rows; NUM_ROWS, the last statistics gather, answers where it fails.
    func fetchApproximateRowCount(table: String, schema: String?) async throws -> Int? {
        let owner = effectiveSchema(schema)
        if let rows = try? await catalogRows(DamengCatalogQueries.exactRowCount(schema: owner, table: table)),
           let count = (rows.first?[safe: 0] ?? nil).flatMap({ Int($0) }) {
            return count
        }
        let result = try await executeParameterized(
            query: "SELECT NUM_ROWS FROM SYS.ALL_TABLES WHERE OWNER = ? AND TABLE_NAME = ?",
            parameters: [.text(owner), .text(table)]
        )
        return result.rows.first?[safe: 0]?.asText.flatMap(Int.init)
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        try await tableMetadata(schema: effectiveSchema(schema), table: table).only(table)
            ?? PluginTableMetadata(tableName: table)
    }

    var providesBulkTableMetadataFetch: Bool { true }

    func fetchAllTableMetadata(schema: String?) async throws -> [String: PluginTableMetadata] {
        try await tableMetadata(schema: effectiveSchema(schema), table: nil)
    }

    // Sizes and exact counts are a second, best-effort read: a table one of those functions refuses must not cost the
    // comment and statistics of every other.
    private func tableMetadata(schema: String, table: String?) async throws -> [String: PluginTableMetadata] {
        let rows = try await catalogRows(DamengCatalogQueries.tableMetadata(schema: schema, table: table))
        if table == nil {
            try PluginNameSpellings.requireDistinctSpellings(rows.compactMap { $0[safe: 0] ?? nil })
        }
        var sizes: [String: DamengTableSizeRow] = [:]
        if let sizeRows = try? await catalogRows(DamengCatalogQueries.tableSizes(schema: schema, table: table)) {
            for size in sizeRows.compactMap(DamengCatalogQueries.tableSizeRow) {
                sizes[size.table] = size
            }
        }
        var metadata: [String: PluginTableMetadata] = [:]
        for row in rows {
            guard let name = row[safe: 0] ?? nil else { continue }
            let size = sizes[name]
            let indexBytes = size?.indexBytes
            metadata[name] = PluginTableMetadata(
                tableName: name,
                dataSize: size?.totalBytes.map { max(0, $0 - (indexBytes ?? 0)) },
                indexSize: indexBytes,
                totalSize: size?.totalBytes,
                avgRowLength: (row[safe: 2] ?? nil).flatMap { Int64($0) },
                rowCount: size?.rowCount ?? (row[safe: 1] ?? nil).flatMap { Int64($0) },
                comment: DamengCatalogQueries.nonEmpty(row[safe: 3] ?? nil)
            )
        }
        return metadata
    }

    // `schema` arrives escaped for a string literal.
    func allTablesMetadataSQL(schema: String?) -> String? {
        DamengCatalogQueries.allTablesListing(escapedSchema: schema ?? escapeStringLiteral(effectiveSchema(nil)))
    }

    // MARK: - DDL

    func fetchViewDefinition(view: String, schema: String?) async throws -> String {
        try await viewStatement(effectiveSchema(schema), view)
    }

    // Without DBMS_METADATA the view is written from ALL_VIEWS.TEXT, the query alone with the names it resolved, and
    // its columns from ALL_TAB_COLUMNS. On a server that has the package, its failure is the answer.
    private func viewStatement(_ schema: String, _ view: String) async throws -> String {
        do {
            let rows = try await catalogRows(DamengCatalogQueries.viewDDL(schema: schema, view: view))
            if let ddl = DamengCatalogQueries.nonEmpty(rows.first?[safe: 0] ?? nil) {
                return DamengCatalogQueries.replacingCreate(ddl)
            }
        } catch let error as DamengError where !error.closedConnection {
            guard try await !hasMetadataPackage() else { throw error }
        }
        let rows = try await catalogRows(DamengCatalogQueries.viewText(schema: schema, view: view))
        guard let query = DamengCatalogQueries.nonEmpty(rows.first?[safe: 0] ?? nil) else {
            throw DamengError(message: String(localized: "Dameng did not return the view definition."))
        }
        let columns = try await catalogRows(DamengCatalogQueries.columns(schema: schema, table: view))
            .compactMap(DamengCatalogQueries.columnRow)
            .map(\.name)
        return DamengTableDDL.createView(
            qualifiedView: qualifiedName(schema, view), columns: columns, query: query, quote: quoteIdentifier
        )
    }

    private func hasMetadataPackage() async throws -> Bool {
        let rows = try await catalogRows(DamengCatalogQuery(DamengCatalogQueries.metadataPackageCheck))
        return (rows.first?[safe: 0] ?? nil)?.trimmingCharacters(in: .whitespaces) == "1"
    }

    // `ALL_TAB_COLUMNS` lists a view's columns as a table's, so a view is looked up first. Foreign keys, indexes and
    // comments come as their own statements.
    func fetchTableDDL(table: String, schema: String?) async throws -> String {
        let owner = effectiveSchema(schema)
        let viewCount = try await catalogRows(DamengCatalogQueries.isView(schema: owner, name: table))
        if let count = viewCount.first?[safe: 0] ?? nil, let views = Int(count), views > 0 {
            return try await viewStatement(owner, table)
        }
        let rows = try await catalogRows(DamengCatalogQueries.columns(schema: owner, table: table))
            .compactMap(DamengCatalogQueries.columnRow)
        let identities = try await identityColumns(schema: owner, table: table).only(table) ?? [:]
        let columns = try rows.map { row in
            var identity: DamengIdentity?
            if let entry = identities[row.name] {
                guard let entry else {
                    throw DamengError(message: String(
                        format: String(localized: "The identity seed and increment of column %@ could not be read."),
                        row.name
                    ))
                }
                identity = entry
            }
            return DamengTableColumn(
                name: row.name,
                type: row.dataType,
                defaultValue: row.defaultValue,
                isNullable: row.isNullable,
                identity: identity
            )
        }
        do {
            return try DamengTableDDL.createTable(
                qualifiedTable: qualifiedName(owner, table),
                columns: columns,
                constraints: try await tableConstraints(schema: owner, table: table),
                quote: quoteIdentifier
            )
        } catch let error as DamengTableDDLError {
            throw DamengError(message: Self.message(for: error))
        }
    }

    static func message(for error: DamengTableDDLError) -> String {
        switch error {
        case .noColumns:
            return String(localized: "Dameng did not return the table definition.")
        case .unwritableType(let column):
            return String(format: String(localized: "The type of column %@ cannot be written as SQL."), column)
        case .unwritableDefault(let column):
            return String(format: String(localized: "The default of column %@ cannot be written as SQL."), column)
        case .unwritableCheck(let constraint):
            return String(format: String(localized: "The check constraint %@ cannot be written as SQL."), constraint)
        case .unwritableIndex(let name):
            return String(format: String(localized: "The definition of function-based index %@ could not be read."), name)
        }
    }

    func effectiveSchema(_ schema: String?) -> String {
        if let schema, !schema.isEmpty {
            return schema
        }
        if let currentSchema, !currentSchema.isEmpty {
            return currentSchema
        }
        if !config.database.isEmpty {
            return config.database
        }
        return config.username.uppercased()
    }
}

private extension Dictionary where Key == String {
    // A read filtered to one table is keyed by the catalog's spelling, which a case-insensitive instance lets differ
    // from the name asked for.
    func only(_ table: String) -> Value? {
        self[table] ?? (count == 1 ? values.first : nil)
    }
}
