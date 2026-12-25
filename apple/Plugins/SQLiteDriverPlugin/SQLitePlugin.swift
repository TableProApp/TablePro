//
//  SQLitePlugin.swift
//  TablePro
//

#if os(iOS)
import SQLite3
#else
import CSQLite
#endif
import Foundation
import os
import TableProPluginKit
import TableProSQLGrammar
import TableProSQLiteCore
import TableProSQLVocabulary

nonisolated final class SQLitePlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "SQLite Driver"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "SQLite file-based database support"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let explainVariants: [ExplainVariant] = [
        ExplainVariant(
            id: "explain", label: "Explain", sqlPrefix: "EXPLAIN QUERY PLAN", format: .sqliteQueryPlan
        )
    ]

    static let databaseTypeId = "SQLite"
    static let databaseDisplayName = "SQLite"
    static let iconName = "sqlite-icon"
    static let defaultPort = 0

    // MARK: - UI/Capability Metadata

    static let requiresAuthentication = false
    static let supportsSSH = false
    static let supportsSSL = false
    static let isDownloadable = false
    static let pathFieldRole: PathFieldRole = .filePath
    static let connectionMode: ConnectionMode = .fileBased
    static let supportsHealthMonitor = false
    static let urlSchemes: [String] = ["sqlite"]
    static let fileExtensions: [String] = ["db", "db3", "s3db", "sl3", "sqlite", "sqlite3", "sqlitedb"]
    static let brandColorHex = "#003B57"
    static let supportsDatabaseSwitching = false
    static let supportsRenameTable = true
    static let supportsRenameView = false
    static let supportsTriggers = true
    static let supportsDatabaseTriggerBrowse = true
    static let supportsTriggerEditing = true
    static let structureColumnFields: [StructureColumnField] =
        [.name, .type, .nullable, .defaultValue, .generated, .generationExpression, .autoIncrement]

    static let supportsCheckConstraints = true

    static let additionalConnectionFields: [ConnectionField] = [.attachedDatabases(), .loadableExtensions()]

    /// ALTER TABLE ... ADD/DROP CONSTRAINT arrived in SQLite 3.53.0 (2026-04-09). The plugin links
    /// its own SQLite (scripts/build-sqlite.sh), so this follows the version pinned there rather
    /// than the user's macOS.
    static let supportsCheckConstraintEditing = sqlite3_libversion_number() >= 3_053_000

    static let supportsGeneratedColumns = true
    static let databaseGroupingStrategy: GroupingStrategy = .flat
    static let columnTypesByCategory: [String: [String]] = [
        "Integer": ["INTEGER", "INT", "TINYINT", "SMALLINT", "MEDIUMINT", "BIGINT"],
        "Float": ["REAL", "DOUBLE", "FLOAT", "NUMERIC", "DECIMAL"],
        "String": ["TEXT", "VARCHAR", "CHARACTER", "CHAR", "CLOB", "NVARCHAR", "NCHAR"],
        "Date": ["DATE", "TIME", "DATETIME", "TIMESTAMP"],
        "Binary": ["BLOB"],
        "Boolean": ["BOOLEAN"]
    ]

    static let sqlDialect: SQLDialectDescriptor? = SQLDialectDescriptor(
        identifierQuote: "`",
        keywords: [
            "SELECT", "FROM", "WHERE", "JOIN", "INNER", "LEFT", "RIGHT", "OUTER", "CROSS",
            "ON", "AND", "OR", "NOT", "IN", "LIKE", "GLOB", "BETWEEN", "AS",
            "ORDER", "BY", "GROUP", "HAVING", "LIMIT", "OFFSET",
            "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
            "CREATE", "ALTER", "DROP", "TABLE", "INDEX", "VIEW", "TRIGGER",
            "PRIMARY", "KEY", "FOREIGN", "REFERENCES", "UNIQUE", "CONSTRAINT",
            "ADD", "COLUMN", "RENAME",
            "NULL", "IS", "ASC", "DESC", "DISTINCT", "ALL",
            "CASE", "WHEN", "THEN", "ELSE", "END", "COALESCE", "IFNULL", "NULLIF",
            "UNION", "INTERSECT", "EXCEPT",
            "AUTOINCREMENT", "WITHOUT", "ROWID", "PRAGMA",
            "REPLACE", "ABORT", "FAIL", "IGNORE", "ROLLBACK",
            "TEMP", "TEMPORARY", "VACUUM", "EXPLAIN", "QUERY", "PLAN"
        ],
        functions: SQLEngineVocabulary.sqlite.functions,
        dataTypes: SQLEngineVocabulary.sqlite.dataTypes,
        tableOptions: SQLEngineVocabulary.sqlite.tableOptions,
        regexSyntax: .unsupported,
        booleanLiteralStyle: .numeric,
        likeEscapeStyle: .explicit,
        paginationStyle: .limit,
        caseSensitivityStyle: .collationDefined,
        operators: SQLEngineVocabulary.sqlite.operators.compactMap(SQLOperatorDescriptor.init(vocabulary:)),
        textCastTypeName: nil,
        functionNamesAreCaseInsensitive: SQLEngineVocabulary.sqlite.functionNamesAreCaseInsensitive,
        typeNamesAreCaseInsensitive: true
    )

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        SQLitePluginDriver(config: config)
    }
}

nonisolated private extension SQLOperatorDescriptor {
    init?(vocabulary entry: SQLEngineVocabulary.Operator) {
        guard let category = Category(rawValue: entry.category),
              let placement = Placement(rawValue: entry.placement) else { return nil }
        self.init(
            symbol: entry.symbol,
            summary: entry.summary,
            category: category,
            placement: placement,
            appliesToTypes: entry.appliesToTypes
        )
    }
}

// MARK: - SQLite Plugin Driver

nonisolated final class SQLitePluginDriver: PluginDatabaseDriver, @unchecked Sendable {
    private let config: DriverConnectionConfig
    private let backend: any SQLiteExecutionBackend
    private let openingWarning = OSAllocatedUnfairLock<String?>(initialState: nil)

    private static let logger = Logger(subsystem: "com.TablePro", category: "SQLitePluginDriver")

    var connectionWarning: String? { openingWarning.withLock { $0 } }

    var currentSchema: String? { nil }
    // The file it opened, as the connection names it, so the host can tell a caller naming it from one naming another.
    var currentDatabase: String? { config.database }
    var serverVersion: String? { backend.resolvedServerVersion }

    // A local file runs on the SQLite inside TablePro; the agent's runs on the server.
    var serverIdentity: PluginServerIdentity? {
        guard let version = backend.resolvedServerVersion else { return nil }
        return PluginServerIdentity(
            product: "SQLite",
            version: version,
            kind: backend is SQLiteLocalBackend ? .library : .server
        )
    }

    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { true }

    func sessionTransactionState() async -> PluginSessionTransactionState {
        await backend.sessionTransactionState()
    }

    var capabilities: PluginCapabilities {
        [
            .parameterizedQueries,
            .transactions,
            .alterTableDDL,
            .foreignKeyToggle,
            .truncateTable,
            .cancelQuery,
            .batchExecute,
            .schemaCompare,
            .dataCompare,
            .temporaryTables,
            .readOnlyStatements,
            .enforcesReadOnlyMode,
        ]
    }

    func quoteIdentifier(_ name: String) -> String {
        sqliteQuoteIdentifier(name)
    }

    func escapeStringLiteral(_ value: String) -> String {
        sqliteStringLiteralBody(value)
    }

    convenience init(config: DriverConnectionConfig) {
        self.init(config: config, backend: Self.makeBackend(config: config))
    }

    init(config: DriverConnectionConfig, backend: any SQLiteExecutionBackend) {
        self.config = config
        self.backend = backend
    }

    // A file-backed connection runs on the app's own SQLite; one whose transport marks it a remote session runs on the
    // server's SQLite through the agent. The mark and the token are set by the Mac's transport when it rewrites the
    // effective connection, never by the user. iOS has no SSH transport for SQLite, so it builds no agent.
    private static func makeBackend(config: DriverConnectionConfig) -> any SQLiteExecutionBackend {
        #if os(iOS)
        return SQLiteLocalBackend(path: config.database)
        #else
        guard let helloBudget = SQLiteAgentHelloBudget.forAgent(
            additionalFields: config.additionalFields
        ) else {
            return SQLiteLocalBackend(path: config.database, encryptionKey: config.password)
        }
        return SQLiteAgentBackend(
            host: config.host.isEmpty ? "127.0.0.1" : config.host,
            port: config.port,
            path: config.database,
            token: config.additionalFields[SQLiteAgentProtocol.tokenFieldKey] ?? "",
            helloBudget: helloBudget
        )
        #endif
    }

    // MARK: - Connection

    func connect() async throws {
        let extensions = try LoadableExtensionList.decode(config.additionalFields[LoadableExtensionList.fieldId])
        let attachments = try AttachedDatabaseList.decode(config.additionalFields[AttachedDatabaseList.fieldId])
        // The paths name files on this Mac; the agent would open whatever sits at them on the server.
        if !attachments.isEmpty, !(backend is SQLiteLocalBackend) {
            throw AttachedDatabaseError.remoteSession
        }
        try await withTaskCancellationHandler {
            try await backend.open(loading: extensions)
        } onCancel: {
            backend.abortConnect()
        }
        let backend = self.backend
        // Only the app's own SQLite decrypts, so a key never reaches the agent.
        let local = backend as? SQLiteLocalBackend
        let ignoresKey = await local?.ignoresEncryptionKey ?? !config.password.isEmpty
        let encrypted = ignoresKey || config.password.isEmpty ? nil : local
        let failures = await AttachedDatabaseAttacher.attach(attachments) { database in
            if let encrypted {
                try await encrypted.attachEncrypted(database.expandedPath, as: database.name)
                return
            }
            _ = try await backend.executeParameterizedQuery(
                "ATTACH DATABASE ? AS ?", parameters: [.text(database.expandedPath), .text(database.name)]
            )
        }
        let warnings = [ignoresKey ? unusedKeyWarning : nil, AttachedDatabaseAttacher.warning(for: failures)]
            .compactMap { $0 }
        openingWarning.withLock { $0 = warnings.isEmpty ? nil : warnings.joined(separator: "\n") }
    }

    private var unusedKeyWarning: String {
        backend is SQLiteLocalBackend
            ? String(localized: "This file is not encrypted, so its encryption key was not used.")
            : String(localized: "The encryption key was not used. An encrypted file opens only on this Mac, or as a read-only copy.")
    }

    func disconnect() {
        let backend = self.backend
        Task { await backend.close() }
    }

    // Returns once SQLite has closed the file, for a host that ends its access to the file after.
    func close() async {
        await backend.close()
    }

    func ping() async throws {
        _ = try await execute(query: "SELECT 1")
    }

    func applyQueryTimeout(_ seconds: Int) async throws {
        await backend.applyBusyTimeout(SQLiteQueryTimeout.milliseconds(seconds: seconds))
    }

    // MARK: - Query Execution

    func execute(query: String) async throws -> PluginQueryResult {
        Self.queryResult(try await backend.executeQuery(query))
    }

    var catalogRun: SQLiteCatalogReads.Run {
        { [self] query in try await self.execute(query: query) }
    }

    // Host cleanup after a Stop comes here too, so only a statement the host marks as the user's checks for one.
    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        let rules = SQLiteStatementRules(context)
        let bound = rules == .unrestricted ? nil : Self.bound(rowCap: nil, context: context, rules: rules)
        return Self.queryResult(try await backend.executeQuery(
            query, parameters: nil, rules: rules, bound: bound, isUserStatement: context.isUserStatement
        ))
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        Self.queryResult(try await backend.executeParameterizedQuery(query, parameters: parameters))
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        let rules = SQLiteStatementRules(context)
        let bound = rules == .unrestricted ? nil : Self.bound(rowCap: nil, context: context, rules: rules)
        return Self.queryResult(try await backend.executeQuery(
            query, parameters: parameters, rules: rules, bound: bound, isUserStatement: true
        ))
    }

    // Only a read-only run stops at the byte limit: stopping a write would cancel what the caller approved.
    private static func bound(
        rowCap: Int?,
        context: PluginStatementContext,
        rules: SQLiteStatementRules
    ) -> SQLiteReadBound? {
        SQLiteReadBound.ifSet(rowCap: rowCap, byteLimit: rules.readsOnly ? context.resultByteLimit : nil)
    }

    private static func queryResult(_ rawResult: SQLiteRawResult) -> PluginQueryResult {
        var result = PluginQueryResult(
            columns: rawResult.columns,
            columnTypeNames: rawResult.columnTypeNames,
            rows: rawResult.rows,
            rowsAffected: rawResult.rowsAffected,
            executionTime: rawResult.executionTime,
            isTruncated: rawResult.isTruncated
        )
        result.columnOrigins = rawResult.columnOrigins
        return result
    }

    /// `sqlite3_interrupt` ends a statement that is running. A connection waiting for a lock is
    /// not running one, and measurably ignores it, so the busy handler is what ends that wait. The
    /// remote backend forwards the same intent to the agent as a cancel frame.
    func cancelQuery() throws {
        backend.canceller.cancel()
    }

    // Stop for a connection that runs one transfer, so a pulled read's step is the thing to end.
    func cancelEverything() {
        (backend as? SQLiteLocalBackend)?.localCanceller.cancelEverything()
    }

    // MARK: - EXPLAIN

    func buildExplainQuery(_ sql: String) -> String? {
        "EXPLAIN QUERY PLAN \(sql)"
    }

    // MARK: - Maintenance

    func supportedMaintenanceOperations() -> [String]? {
        SQLiteMaintenance.operations.map(\.name)
    }

    func maintenanceOperations() -> [PluginMaintenanceOperation]? {
        SQLiteMaintenance.operations
    }

    func maintenanceStatements(operation: String, table: String?, schema: String?, options: [String: String]) -> [String]? {
        SQLiteMaintenance.statements(operation: operation, table: table, schema: schema)
    }

    // MARK: - View Templates

    func createViewTemplate() -> String? {
        "CREATE VIEW IF NOT EXISTS view_name AS\nSELECT column1, column2\nFROM table_name\nWHERE condition;"
    }

    func editViewFallbackTemplate(viewName: String) -> String? {
        let quoted = quoteIdentifier(viewName)
        return "DROP VIEW IF EXISTS \(quoted);\nCREATE VIEW \(quoted) AS\nSELECT * FROM table_name;"
    }

    // MARK: - Foreign Key Checks

    func foreignKeyDisableStatements() -> [String]? {
        SQLiteCatalogReads.foreignKeyDisableStatements
    }

    func foreignKeyEnableStatements() -> [String]? {
        SQLiteCatalogReads.foreignKeyEnableStatements
    }

    // MARK: - Session Scope

    func openSessionScope(for purpose: PluginSessionPurpose) async throws -> PluginSessionScope? {
        try await SQLiteSessionScope.open(for: purpose) { try await self.execute(query: $0) }
    }

    func closeSessionScope(_ scope: PluginSessionScope) async throws {
        try await SQLiteSessionScope.close(scope) { try await self.execute(query: $0) }
    }

    // MARK: - User Query

    func executeBoundedQuery(query: String, rowCap: Int) async throws -> PluginQueryResult? {
        guard Self.returnsRows(query) else { return nil }
        return try await boundedQueryFromStream(query: query, rowCap: rowCap)
    }

    // An uncapped statement never streams: a stepped one carries its `sqlite3_changes` nowhere, so a write would report
    // no row count. A capped read with parameters stops in the step loop instead; SQLite makes every change of a
    // RETURNING statement on its first step, so stopping there loses no write.
    func executeUserQuery(query: String, rowCap: Int?, parameters: [PluginCellValue]?) async throws -> PluginQueryResult {
        guard let parameters else {
            if let cap = rowCap, cap > 0, let bounded = try await executeBoundedQuery(query: query, rowCap: cap) {
                return bounded
            }
            let raw = try await backend.executeQuery(
                query, parameters: nil, rules: .unrestricted, bound: nil, isUserStatement: true
            )
            return Self.capped(Self.queryResult(raw), to: rowCap)
        }
        let bound = SQLiteReadBound.ifSet(rowCap: Self.returnsRows(query) ? rowCap : nil, byteLimit: nil)
        let raw = try await backend.executeQuery(
            query, parameters: parameters, rules: .unrestricted, bound: bound, isUserStatement: true
        )
        return Self.capped(Self.queryResult(raw), to: rowCap)
    }

    // A capped statement that returns rows stops in the step loop one row past the cap, a read-only one also at the byte
    // limit. Any other runs to its end.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        let rules = SQLiteStatementRules(context)
        guard rules != .unrestricted else {
            return try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
        }
        let bound = Self.bound(rowCap: Self.returnsRows(query) ? rowCap : nil, context: context, rules: rules)
        let raw = try await backend.executeQuery(
            query, parameters: parameters, rules: rules, bound: bound, isUserStatement: true
        )
        return Self.capped(Self.queryResult(raw), to: rowCap)
    }

    var providesColumnBatchSink: Bool { true }

    // The column-batch sink read (#4523): each cell goes straight from SQLite's buffer into the store, with no
    // `[[PluginCellValue]]`. It steps the statement with the same cap, byte bound and Stop the row path uses, so the
    // rows, their order and the truncation flag are identical; the store, not a plugin spill, holds large results.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext,
        into sink: PluginColumnBatchSink
    ) async throws -> PluginSinkedResult {
        let rules = SQLiteStatementRules(context)
        let cappedRows = Self.returnsRows(query) ? rowCap : nil
        let bound = SQLiteReadBound.ifSet(rowCap: cappedRows, byteLimit: rules.readsOnly ? context.resultByteLimit : nil)
        let sinked = try await backend.executeQuery(
            query, parameters: parameters, rules: rules, bound: bound, isUserStatement: true, into: sink
        )
        return Self.sinkedResult(sinked)
    }

    private static func sinkedResult(_ raw: SQLiteSinkedResult) -> PluginSinkedResult {
        PluginSinkedResult(
            columns: raw.columns,
            columnTypeNames: raw.columnTypeNames,
            rowsAffected: raw.rowsAffected,
            timing: PluginQueryTiming(total: raw.executionTime),
            isTruncated: raw.isTruncated,
            columnOrigins: raw.columnOrigins
        )
    }

    // A context the read-only mode does not cover goes back to the host as PluginKit's default sends it.
    func executeBoundedQuery(
        query: String,
        rowCap: Int,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult? {
        let rules = SQLiteStatementRules(context)
        guard rules.readsOnly else {
            guard !context.enforcesReadOnly, !context.readOnly, !context.readsCatalog,
                  context.allowsDestructive, context.allowsServerCode
            else { return nil }
            return try await executeBoundedQuery(query: query, rowCap: rowCap)
        }
        guard Self.returnsRows(query) else { return nil }
        let bound = SQLiteReadBound(rowCap: rowCap, byteLimit: context.resultByteLimit)
        return Self.queryResult(try await backend.executeQuery(
            query, parameters: nil, rules: rules, bound: bound, isUserStatement: true
        ))
    }

    private static func capped(_ raw: PluginQueryResult, to rowCap: Int?) -> PluginQueryResult {
        guard let cap = rowCap, cap > 0, raw.rows.count > cap else { return raw }
        var kept = PluginQueryResult(
            columns: raw.columns,
            columnTypeNames: raw.columnTypeNames,
            rows: Array(raw.rows.prefix(cap)),
            rowsAffected: raw.rowsAffected,
            executionTime: raw.executionTime,
            isTruncated: true,
            statusMessage: raw.statusMessage
        )
        kept.columnOrigins = raw.columnOrigins
        return kept
    }

    private static let rowReturningKeywords: Set<String> = ["SELECT", "WITH", "VALUES", "TABLE", "PRAGMA", "EXPLAIN"]

    private static func returnsRows(_ query: String) -> Bool {
        var remaining = Substring(query).drop { $0.isWhitespace }
        while remaining.first == "(" {
            remaining = remaining.dropFirst().drop { $0.isWhitespace }
        }
        let keyword = remaining.prefix { $0.isLetter }.uppercased()
        return rowReturningKeywords.contains(keyword)
    }

    // MARK: - Schema Operations

    /// The databases attached beside the opened file. The app lists each as a schema, the word SQLite's
    /// own grammar uses for the `auth` in `auth.users`.
    func fetchSchemas() async throws -> [String] {
        let result = try await execute(query: SQLiteMasterQueries.attachedDatabasesQuery)
        return result.rows.compactMap { $0[safe: 0]?.asText }
    }

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] {
        let query = """
            SELECT name, type FROM \(SQLiteMasterQueries.catalogTable(schema: schema))
            WHERE type IN ('table', 'view')
            AND name NOT GLOB 'sqlite_*'
            ORDER BY name
        """
        let result = try await execute(query: query)
        let attached = SQLiteMasterQueries.attachedSchema(schema)
        return result.rows.compactMap { row in
            guard let name = row[safe: 0]?.asText else { return nil }
            let typeString = row[safe: 1]?.asText ?? "table"
            let tableType = typeString.lowercased() == "view" ? "VIEW" : "TABLE"
            return PluginTableInfo(name: name, type: tableType, schema: attached)
        }
    }

    func fetchTemporaryTables() async throws -> [PluginTableInfo] {
        let result = try await execute(query: SQLiteTemporarySchema.tablesQuery)
        return result.rows.compactMap { row in
            guard let name = row[safe: 0]?.asText else { return nil }
            let tableType = row[safe: 1]?.asText?.lowercased() == "view" ? "VIEW" : "TABLE"
            return PluginTableInfo(name: name, type: tableType)
        }
    }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        try await SQLiteCatalogReads.columns(table: table, schema: schema, run: catalogRun)
    }

    func fetchCheckConstraints(table: String, schema: String?) async throws -> [PluginCheckConstraintInfo] {
        try await SQLiteCatalogReads.checkConstraints(table: table, schema: schema, run: catalogRun)
    }

    func primaryKeyNamesOneRow(table: String, schema: String?) async throws -> Bool {
        try await SQLiteCatalogReads.primaryKeyNamesOneRow(table: table, schema: schema, run: catalogRun)
    }

    var providesBulkColumnFetch: Bool { true }

    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        try await SQLiteCatalogReads.allColumns(schema: schema, keepsSpellingsApart: true, run: catalogRun)
    }

    func fetchAllColumnsForExport(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        try await SQLiteCatalogReads.allColumns(schema: schema, keepsSpellingsApart: true, run: catalogRun)
    }

    var providesBulkForeignKeyFetch: Bool { true }

    var tableDDLIncludesForeignKeys: Bool { SQLiteCatalogReads.tableDDLIncludesForeignKeys }

    func fetchAllForeignKeys(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        try await SQLiteCatalogReads.allForeignKeys(schema: schema, keepsSpellingsApart: true, run: catalogRun)
    }

    func fetchAllForeignKeysForExport(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        try await SQLiteCatalogReads.allForeignKeys(schema: schema, keepsSpellingsApart: true, run: catalogRun)
    }

    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] {
        let result = try await execute(query: SQLiteTemporarySchema.indexesQuery(table: table, schema: schema))
        return SQLiteIndexCatalog.indexes(fromRows: result.rows)
    }

    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] {
        let result = try await execute(query: SQLiteForeignKeyGrouping.foreignKeysQuery(table: table, schema: schema))
        return SQLiteForeignKeyGrouping.foreignKeys(table: table, schema: schema, fromRows: result.rows)
    }

    func fetchTriggers(table: String, schema: String?) async throws -> [PluginTriggerInfo] {
        try await SQLiteCatalogReads.triggers(table: table, schema: schema, run: catalogRun)
    }

    var supportsTransactionalDDL: Bool { true }

    /// The trigger's name carries the schema, because an unqualified `CREATE TRIGGER` lands in the
    /// main database and fails there for a table that lives in an attached one.
    func createTriggerTemplate(table: String, schema: String?) -> String? {
        """
        CREATE TRIGGER \(SQLiteMasterQueries.qualifiedTable("trigger_name", schema: schema, quote: quoteIdentifier))
        AFTER INSERT ON \(quoteIdentifier(table))
        BEGIN
            -- INSERT INTO audit ...;
        END;
        """
    }

    func generateDropTriggerSQL(name: String, table: String, schema: String?) -> String? {
        SQLiteCatalogReads.dropTriggerStatement(name: name, schema: schema)
    }

    func fetchTableDDL(table: String, schema: String?) async throws -> String {
        try await SQLiteCatalogReads.tableDDL(table: table, schema: schema, run: catalogRun)
    }

    func fetchIndexDDL(table: String, schema: String?) async throws -> [String] {
        try await SQLiteCatalogReads.indexDDL(table: table, schema: schema, run: catalogRun)
    }

    func fetchViewDefinition(view: String, schema: String?) async throws -> String {
        try await SQLiteCatalogReads.viewDefinition(view: view, schema: schema, run: catalogRun)
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        let qualified = SQLiteMasterQueries.qualifiedTable(table, schema: schema, quote: SQLiteMasterQueries.quoteIdentifier)
        let countQuery = "SELECT COUNT(*) FROM (SELECT 1 FROM \(qualified) LIMIT 100001)"
        let countResult = try await execute(query: countQuery)
        let rowCount: Int64? = {
            guard let row = countResult.rows.first, let firstCell = row.first else { return nil }
            return Int64(firstCell.asText ?? "0")
        }()

        return PluginTableMetadata(tableName: table, rowCount: rowCount)
    }

    func fetchDatabases() async throws -> [String] {
        []
    }

    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        PluginDatabaseMetadata(name: database)
    }

    // MARK: - All Tables Metadata

    func allTablesMetadataSQL(schema: String?) -> String? {
        """
        SELECT
            '\(escapeStringLiteral(SQLiteMasterQueries.attachedSchema(schema) ?? ""))' as schema,
            name,
            type as kind,
            '' as charset,
            '' as collation,
            '' as estimated_rows,
            '' as total_size,
            '' as data_size,
            '' as index_size,
            '' as comment
        FROM \(SQLiteMasterQueries.catalogTable(schema: schema))
        WHERE type IN ('table', 'view')
        AND name NOT GLOB 'sqlite_*'
        ORDER BY name
        """
    }

    // MARK: - Streaming

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        stream(query, rules: .unrestricted)
    }

    func streamRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error> {
        stream(query, rules: SQLiteStatementRules(context))
    }

    private func stream(_ query: String, rules: SQLiteStatementRules) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let queryToRun = String(query)
        return AsyncThrowingStream(bufferingPolicy: .bufferingOldest(PluginRowStream.boundedBufferBatches)) { continuation in
            let spill = PluginRowSpill(continuation: continuation)
            let streamTask = Task {
                do {
                    try await self.backend.streamQuery(queryToRun, rules: rules, into: spill)
                } catch {
                    spill.finish(throwing: error)
                }
            }
            continuation.onTermination = { @Sendable _ in
                spill.abandon()
                streamTask.cancel()
            }
        }
    }

    // MARK: - Reads that cut values

    // Each value made by `read` from SQLite's own buffer while the row is read, for a host that keeps only a preview of
    // a long value, a batch at a time to `deliver` until `rowLimit` rows or `deliver` declines. One request holds the
    // statement, so nothing stays open on the connection after it. Returns the rows a statement with no columns changed;
    // a caller cancelled before the connection takes it runs nothing.
    @discardableResult
    func readValues<Value: Sendable>(
        query: String,
        context: PluginStatementContext,
        rowLimit: Int,
        reading read: @escaping SQLiteValueReader<Value>,
        header: @escaping @Sendable (PluginStreamHeader) -> Void,
        deliver: @escaping @Sendable ([[Value]]) -> Bool
    ) async throws -> Int {
        guard let local = backend as? SQLiteLocalBackend else { throw SQLitePluginError.unsupportedOperation }
        return try await local.readValues(
            query, rules: SQLiteStatementRules(context), rowLimit: rowLimit, reading: read, header: header, deliver: deliver
        )
    }

    // A batch per pull, the statement held between pulls, so the session runs other statements in between. A Stop
    // interrupts only while this read steps, and a reader that lets go early finalizes the statement.
    func pulledRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error> {
        guard let local = backend as? SQLiteLocalBackend else {
            return AsyncThrowingStream { $0.finish(throwing: SQLitePluginError.unsupportedOperation) }
        }
        let cursor = SQLitePulledRows(backend: local, query: query, rules: SQLiteStatementRules(context))
        return AsyncThrowingStream(unfolding: { try await cursor.next() })
    }

    // MARK: - Create Table DDL

    func generateCreateTableSQL(definition: PluginCreateTableDefinition) -> String? {
        sqliteCreateTableSQL(definition: definition)
    }

    /// Kept as a method because the table-rebuild path renders its columns through it. The body is
    /// the extracted free function, so the create path and the rebuild path cannot spell a column
    /// two different ways.
    func sqliteColumnDefinition(_ column: PluginColumnDefinition, inlinePK: Bool) -> String {
        sqliteColumnDefinitionSQL(column, isInlinePrimaryKey: inlinePK && column.isPrimaryKey)
    }

    // MARK: - ALTER TABLE DDL

    /// `ALTER TABLE` is the only rename SQLite has and it refuses a view, so a view is turned
    /// away here rather than by a message from the engine. From 3.25 the statement rewrites the
    /// references to the table in every trigger and view, and from 3.26 in every foreign key,
    /// unless `PRAGMA legacy_alter_table` is on.
    func renameTable(name: String, schema: String?, to newName: String, objectType: String) async throws {
        guard objectType.uppercased() == "TABLE" else {
            throw PluginDriverUnsupportedOperation.renameTable
        }
        let table = SQLiteMasterQueries.qualifiedTable(name, schema: schema, quote: quoteIdentifier)
        _ = try await execute(query: "ALTER TABLE \(table) RENAME TO \(quoteIdentifier(newName))")
    }

    func generateAddColumnSQL(table: String, column: PluginColumnDefinition) -> String? {
        guard sqliteColumnRefusal(column) == nil else { return nil }
        let colDef = sqliteColumnDefinitionSQL(addableColumn(column), isInlinePrimaryKey: false)
        return "ALTER TABLE \(quoteIdentifier(table)) ADD COLUMN \(colDef)"
    }

    func schemaOperationRefusal(_ operation: PluginSchemaOperation) -> String? {
        switch operation {
        case .addColumn(let column):
            return sqliteColumnRefusal(column)
        case .modifyColumn(let old, let new) where SQLiteTableDDL.needsRebuild(oldColumn: old, newColumn: new):
            return String(
                format: String(localized: "Only the name of %@ can be changed here. The rest needs the table to be created again."),
                old.name
            )
        case .addIndex(let index):
            return sqliteIndexRefusal(index)
        default:
            return nil
        }
    }

    /// ALTER TABLE ADD COLUMN refuses a STORED generated column outright once the table holds rows
    /// ("cannot add a STORED column"), so the ALTER path downgrades to VIRTUAL. CREATE TABLE has no
    /// such limit and keeps whichever kind was chosen.
    private func addableColumn(_ column: PluginColumnDefinition) -> PluginColumnDefinition {
        guard column.generationKind == .stored else { return column }
        return PluginColumnDefinition(
            name: column.name,
            dataType: column.dataType,
            isNullable: column.isNullable,
            defaultValue: column.defaultValue,
            isPrimaryKey: column.isPrimaryKey,
            autoIncrement: column.autoIncrement,
            comment: column.comment,
            unsigned: column.unsigned,
            onUpdate: column.onUpdate,
            charset: column.charset,
            collation: column.collation,
            generationExpression: column.generationExpression,
            generationKind: .virtual
        )
    }

    func generateModifyColumnSQL(
        table: String,
        oldColumn: PluginColumnDefinition,
        newColumn: PluginColumnDefinition
    ) -> String? {
        SQLiteTableDDL.modifyColumnStatement(table: table, oldColumn: oldColumn, newColumn: newColumn)
    }

    func generateDropColumnSQL(table: String, columnName: String) -> String? {
        "ALTER TABLE \(quoteIdentifier(table)) DROP COLUMN \(quoteIdentifier(columnName))"
    }

    /// SQLite has no positional `ALTER`, so the order changes by rebuilding the table.
    ///
    /// The new table is written by moving the original column definitions as text inside the
    /// statement SQLite stored, so a `CHECK`, a `COLLATE`, a `GENERATED ALWAYS AS` and a `DEFAULT`
    /// with a comma in it all come through untouched. Re-rendering them from `PRAGMA table_info`
    /// would lose every one, because the pragma does not report them.
    func generateColumnReorderPlan(
        table: String,
        schema: String?,
        columns: [PluginColumnDefinition],
        desiredOrder: [String]
    ) async throws -> PluginColumnReorderPlan? {
        try Self.requireMainDatabase(schema)
        return try await SQLiteColumnReorderPlanner.plan(
            tableName: table,
            desiredOrder: desiredOrder,
            isRunnable: true,
            execute: { try await self.execute(query: $0) }
        )
    }

    // The schema cookie in the main database header, which SQLite bumps on every schema change.
    func schemaChangeToken() async throws -> String? {
        try await execute(query: "PRAGMA main.schema_version").rows.first?.first?.asText
    }

    func columnReorderSchemaFingerprint(table: String, schema: String?) async throws -> String? {
        try Self.requireMainDatabase(schema)
        return try await SQLiteColumnReorderPlanner.schemaFingerprint(
            tableName: table,
            execute: { try await self.execute(query: $0) }
        )
    }

    // ADD CONSTRAINT arrived in 3.53.0; nil makes the app refuse the change instead of sending what the library cannot parse.
    func generateAddCheckConstraintSQL(table: String, constraint: PluginCheckConstraintDefinition) -> String? {
        guard SQLitePlugin.supportsCheckConstraintEditing else { return nil }
        let expression = constraint.expression.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !expression.isEmpty, !constraint.name.isEmpty,
              SQLExpressionFragment.isSingleExpression(expression, databaseTypeId: SQLitePlugin.databaseTypeId) else { return nil }
        return "ALTER TABLE \(quoteIdentifier(table)) ADD CONSTRAINT "
            + "\(quoteIdentifier(constraint.name)) CHECK (\(expression))"
    }

    func generateDropCheckConstraintSQL(table: String, constraintName: String) -> String? {
        guard SQLitePlugin.supportsCheckConstraintEditing, !constraintName.isEmpty else { return nil }
        return "ALTER TABLE \(quoteIdentifier(table)) DROP CONSTRAINT \(quoteIdentifier(constraintName))"
    }

    func generateAddIndexSQL(table: String, index: PluginIndexDefinition) -> String? {
        guard sqliteIndexRefusal(index) == nil else { return nil }
        return SQLiteIndexCatalog.createStatement(for: index, table: table, quote: sqliteQuoteIdentifier)
    }

    func generateDropIndexSQL(table: String, indexName: String) -> String? {
        "DROP INDEX \(quoteIdentifier(indexName))"
    }

    /// The rebuild and reorder planners read the main database's catalog and write unqualified
    /// statements, so a table in an attached database is refused rather than rebuilt in the wrong file.
    static func requireMainDatabase(_ schema: String?) throws {
        guard SQLiteMasterQueries.attachedSchema(schema) == nil else {
            throw SQLitePluginError.attachedDatabaseStructure
        }
    }
}

// MARK: - Errors

nonisolated enum SQLitePluginError: Error {
    case connectionFailed(String)
    case notConnected
    case queryFailed(String)
    case unsupportedOperation
    case attachedDatabaseStructure
    case readOnlyStatement
    case safeModeReadOnlyStatement
    case encryptedOrNotADatabase
    case wrongEncryptionKey
}

nonisolated extension SQLitePluginError: PluginDriverError {
    // The SQLSTATE below tells the app what kind of failure this is, and means nothing to the person reading it.
    var errorDescription: String? { pluginErrorMessage }

    // Invalid authorization, so the app asks for the key.
    var pluginSqlState: String? {
        switch self {
        case .encryptedOrNotADatabase, .wrongEncryptionKey: return "28000"
        default: return nil
        }
    }

    var pluginErrorMessage: String {
        switch self {
        case .connectionFailed(let msg): return msg
        case .notConnected: return String(localized: "Not connected to database")
        case .queryFailed(let msg): return msg
        case .unsupportedOperation: return String(localized: "Operation not supported")
        case .attachedDatabaseStructure:
            return String(localized: "The structure of a table in an attached database cannot be changed here.")
        case .readOnlyStatement:
            return String(localized: "This request is read only, and the statement is not a read.")
        case .safeModeReadOnlyStatement:
            return String(localized: "Safe Mode is set to Read-Only for this connection, and the database refused the statement.")
        case .encryptedOrNotADatabase:
            #if os(iOS)
            // The system's SQLite cannot decrypt, so there is no key to ask for.
            return String(localized: "This file is encrypted, or it is not a SQLite database.")
            #else
            return String(localized: "This file is encrypted, or it is not a SQLite database. If it is encrypted with SQLCipher, enter its encryption key.")
            #endif
        case .wrongEncryptionKey:
            return String(localized: "The encryption key does not open this file. Check the key, and that the file uses SQLCipher’s default settings.")
        }
    }
}
