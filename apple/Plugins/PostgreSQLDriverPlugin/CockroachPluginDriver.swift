//
//  CockroachPluginDriver.swift
//  PostgreSQLDriverPlugin
//
//  CockroachDB PluginDatabaseDriver implementation.
//  CockroachDB speaks the PostgreSQL wire protocol, so it shares the libpq
//  connection core. Schema introspection uses information_schema and the
//  CockroachDB-native SHOW statements where pg_catalog does not fit.
//

import Foundation
import os
import TableProPluginKit
import TableProPostgreSQLCore

final class CockroachPluginDriver: LibPQBackedDriver, @unchecked Sendable {
    let core: LibPQDriverCore

    // Written by the connect's probe and read on the main thread.
    private let reportedVersion = OSAllocatedUnfairLock<String?>(initialState: nil)

    /// CockroachDB's `pg_catalog` is a compatibility shim and `aclexplode` only became a builtin in
    /// v22.2, so the schema ACL is not read here. The owner and the comment still are.
    var supportsSchemaACLIntrospection: Bool { false }

    var capabilities: PluginCapabilities {
        [
            .parameterizedQueries,
            .transactions,
            .multiSchema,
            .cancelQuery,
            .batchExecute,
            .materializedViews,
            .schemaCompare,
            .dataCompare,
            .readOnlyStatements,
            .enforcesReadOnlyMode,
            .copyFromStandardInput,
        ]
    }

    init(config: DriverConnectionConfig) {
        self.core = LibPQDriverCore(config: config, pinsCatalogSearchPath: false)
        core.onPostConnect = { [weak self] in
            await self?.probeServerVersion()
        }
    }

    // MARK: - Connection

    func connect() async throws {
        try await core.connect()
    }

    private func probeServerVersion() async {
        if let result = try? await core.executeCatalogRead("SELECT pg_catalog.version()"),
           let version = result.rows.first?.first?.asText {
            reportedVersion.withLock { $0 = version }
        }
    }

    var serverVersion: String? {
        reportedVersion.withLock { $0 } ?? core.serverVersion
    }

    var serverIdentity: PluginServerIdentity? {
        guard core.serverVersionNumber > 0 else { return nil }
        let reported = reportedVersion.withLock { $0 }
        return PluginServerIdentity(
            product: "CockroachDB",
            version: reported.flatMap(PostgreSQLServerRelease.cockroachVersion(fromVersionText:)),
            report: reported
        )
    }

    // MARK: - Schema

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] {
        let result = try await catalogRead(CockroachRelationSQL.tablesQuery(schema: schema ?? core.currentSchema))
        return result.rows.compactMap { CockroachRelationSQL.table(fromRow: $0.map(\.asText)) }
    }

    func fetchTables(inSchemas schemas: [String]) async throws -> [PluginTableInfo]? {
        guard !schemas.isEmpty else { return [] }
        let result = try await catalogRead(CockroachRelationSQL.tablesQuery(inSchemas: schemas))
        return result.rows.compactMap { CockroachRelationSQL.table(fromRow: $0.map(\.asText)) }
    }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        let resolvedSchema = schema ?? core.currentSchema
        let query = CockroachRelationSQL.columnsQuery(schema: resolvedSchema, table: table)
        let result = try await catalogRead(query)
        return result.rows.compactMap { Self.mapColumnRow($0, includesTableName: false) }
    }

    var fetchesAllColumnsInOneRequest: Bool { true }

    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        let resolvedSchema = schema ?? core.currentSchema
        let query = CockroachRelationSQL.columnsQuery(schema: resolvedSchema, table: nil)
        let result = try await catalogRead(query)
        try PluginNameSpellings.requireDistinctSpellings(in: result.rows, nameAt: 0)
        var allColumns: [String: [PluginColumnInfo]] = [:]
        for row in result.rows {
            guard let tableName = row.first?.asText,
                  let column = Self.mapColumnRow(row, includesTableName: true) else { continue }
            allColumns[tableName, default: []].append(column)
        }
        return allColumns
    }

    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] {
        let query = CockroachRelationSQL.showIndexes(table: table, schema: schema ?? core.currentSchema)
        let result = try await catalogRead(query)

        guard let columnIndex = result.columns.firstIndex(of: "column_name"),
              let nameIndex = result.columns.firstIndex(of: "index_name") else {
            return []
        }
        let nonUniqueIndex = result.columns.firstIndex(of: "non_unique")
        let implicitIndex = result.columns.firstIndex(of: "implicit")

        var columnsByIndex: [String: [String]] = [:]
        var uniqueByIndex: [String: Bool] = [:]
        var order: [String] = []

        for row in result.rows {
            guard nameIndex < row.count, columnIndex < row.count,
                  let indexName = row[nameIndex].asText,
                  let columnName = row[columnIndex].asText else { continue }

            if let implicitIndex, implicitIndex < row.count,
               PostgreSQLCatalogBoolean.isTrue(row[implicitIndex].asText) {
                continue
            }

            if columnsByIndex[indexName] == nil {
                order.append(indexName)
                if let nonUniqueIndex, nonUniqueIndex < row.count {
                    uniqueByIndex[indexName] = row[nonUniqueIndex].asText.map { !PostgreSQLCatalogBoolean.isTrue($0) } ?? false
                } else {
                    uniqueByIndex[indexName] = false
                }
            }
            columnsByIndex[indexName, default: []].append(columnName)
        }

        return order.map { name in
            PluginIndexInfo(
                name: name,
                columns: columnsByIndex[name] ?? [],
                isUnique: uniqueByIndex[name] ?? false,
                isPrimary: name.hasSuffix("_pkey") || name.lowercased() == "primary"
            )
        }
    }

    var tableDDLIncludesForeignKeys: Bool { true }

    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] {
        let query = PostgreSQLCatalogForeignKeys.query(
            schema: schema ?? core.currentSchema,
            table: table,
            excludesPartitionClones: PostgreSQLCatalogForeignKeys.excludesPartitionClones(
                serverVersionNumber: core.serverVersionNumber
            )
        )
        let result = try await catalogRead(query)
        return PostgreSQLCatalogForeignKeys.foreignKeys(from: result.rows.map { $0.map(\.asText) })
    }

    func fetchTableDDL(table: String, schema: String?) async throws -> String {
        let result = try await catalogRead(
            CockroachRelationSQL.showCreateTable(table: table, schema: schema ?? core.currentSchema)
        )
        guard let ddl = Self.createStatement(from: result) else {
            throw LibPQPluginError(message: "Failed to fetch DDL for table '\(table)'", sqlState: nil, detail: nil)
        }
        return ddl
    }

    func fetchViewDefinition(view: String, schema: String?) async throws -> String {
        let result = try await catalogRead(
            CockroachRelationSQL.showCreateView(view: view, schema: schema ?? core.currentSchema)
        )
        guard let ddl = Self.createStatement(from: result) else {
            throw LibPQPluginError(message: "Failed to fetch definition for view '\(view)'", sqlState: nil, detail: nil)
        }
        return ddl
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        let result = try await catalogRead(
            CockroachRelationSQL.relationCommentQuery(name: table, schema: schema ?? core.currentSchema)
        )
        return PluginTableMetadata(tableName: table, comment: result.rows.first?.first?.asText?.nilIfEmpty)
    }

    // COMMENT ON names no VIEW: https://docs.cockroachlabs.com/docs/stable/comment-on
    func objectCommentStatement(name: String, objectType: String, schema: String?, comment: String?) -> String? {
        PostgreSQLRelationSQL.commentStatement(
            name: name,
            schema: schema ?? core.currentSchema,
            objectType: objectType,
            comment: comment,
            supportedKeywords: ["TABLE"]
        )
    }

    func createViewTemplate() -> String? {
        "CREATE VIEW view_name AS\nSELECT column1, column2\nFROM table_name\nWHERE condition;"
    }

    func fetchDatabases() async throws -> [String] {
        let result = try await catalogRead(
            "SELECT datname FROM pg_catalog.pg_database WHERE datistemplate = false ORDER BY datname"
        )
        return result.rows.compactMap { $0.first?.asText }
    }

    func fetchSchemas() async throws -> [String] {
        let result = try await catalogRead(PostgreSQLSchemaQueries.listSchemas)
        return result.rows.compactMap { $0.first?.asText }
    }

    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        let databaseLiteral = PostgreSQLObjectQueries.quoteLiteral(database)
        let query = """
            SELECT pg_catalog.count(*)
            FROM information_schema.tables
            WHERE table_catalog = \(databaseLiteral)
              AND table_schema NOT IN ('pg_catalog', 'information_schema', 'crdb_internal', 'pg_extension')
            """
        let tableCount = (try? await catalogRead(query))
            .flatMap { $0.rows.first?.first?.asText }
            .flatMap { Int($0) }

        return PluginDatabaseMetadata(
            name: database,
            tableCount: tableCount,
            sizeBytes: nil,
            isSystemDatabase: PostgreSQLSystemDatabases.cockroachDB.contains(database)
        )
    }

    // MARK: - Database Management

    func createDatabaseFormSpec() async throws -> PluginCreateDatabaseFormSpec? {
        PluginCreateDatabaseFormSpec(fields: [])
    }

    func createDatabase(_ request: PluginCreateDatabaseRequest) async throws {
        _ = try await execute(query: "CREATE DATABASE \(quoteIdentifier(request.name))")
    }

    func dropDatabase(name: String) async throws {
        _ = try await execute(query: "DROP DATABASE \(quoteIdentifier(name))")
    }

    // MARK: - Query Helpers

    private static func mapColumnRow(_ row: [PluginCellValue], includesTableName: Bool) -> PluginColumnInfo? {
        let offset = includesTableName ? 1 : 0
        guard row.count >= offset + 8,
              let name = row[offset].asText,
              let rawDataType = row[offset + 1].asText
        else { return nil }

        let udtName = row[offset + 6].asText
        let dataType: String
        if rawDataType.uppercased() == "USER-DEFINED", let udt = udtName {
            dataType = "ENUM(\(udt))"
        } else {
            dataType = rawDataType.uppercased()
        }

        let isNullable = row[offset + 2].asText == "YES"
        let defaultValue = row[offset + 3].asText
        let collation = row[offset + 4].asText
        let comment = row[offset + 5].asText
        let isPk = row[offset + 7].asText == "YES"

        let charset: String? = collation.flatMap { coll in
            coll.contains(".") ? coll.components(separatedBy: ".").last : nil
        }

        return PluginColumnInfo(
            name: name,
            dataType: dataType,
            isNullable: isNullable,
            isPrimaryKey: isPk,
            defaultValue: defaultValue,
            charset: charset,
            collation: collation,
            comment: comment?.isEmpty == false ? comment : nil
        )
    }

    private static func createStatement(from result: PluginQueryResult) -> String? {
        guard let row = result.rows.first else { return nil }
        let createIndex = result.columns.firstIndex(of: "create_statement") ?? (row.count > 1 ? 1 : 0)
        guard createIndex < row.count, let ddl = row[createIndex].asText, !ddl.isEmpty else { return nil }
        return ddl
    }
}
