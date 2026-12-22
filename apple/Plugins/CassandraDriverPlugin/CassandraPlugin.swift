//
//  CassandraPlugin.swift
//  TablePro
//
//  Cassandra/ScyllaDB database driver plugin using the DataStax C driver.
//  Provides CQL query execution and schema introspection via system_schema tables.
//

#if canImport(CCassandra)
import CCassandra
#endif
import Foundation
import os
import TableProCassandraCore
import TableProPluginKit
import TableProSQLQuoting

// MARK: - Plugin Entry Point

internal final class CassandraPlugin: NSObject, TableProPlugin, DriverPlugin, PluginDefaultSortProvider {
    static let pluginName = "Cassandra Driver"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Apache Cassandra and ScyllaDB support via DataStax C driver"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "Cassandra"
    static let databaseDisplayName = "Cassandra / ScyllaDB"
    static let iconName = "cassandra-icon"
    static let defaultPort = 9_042
    // The C driver checks the identity only against the address it dials, so Verify Identity cannot pass through
    // a forward.
    static let sslModesThroughTunnel: [SSLMode] = [.disabled, .preferred, .required, .verifyCa]
    static let additionalConnectionFields: [ConnectionField] =
        AWSAuthFields.standard() + CassandraConsistency.connectionFields
    static let additionalDatabaseTypeIds: [String] = ["ScyllaDB"]

    // MARK: - UI/Capability Metadata

    static let urlSchemes: [String] = ["cassandra", "cql", "scylladb", "scylla"]
    static let requiresAuthentication = false
    static let supportsForeignKeys = false
    static let supportsRoutines = true
    static let supportsDatabaseTriggerBrowse = true
    static let supportsUserDefinedTypeBrowse = true
    static let brandColorHex = "#26A0D8"
    static let queryLanguageName = "CQL"
    static let supportsDatabaseSwitching = true
    static let containerEntityName = "Keyspace"
    static let databaseGroupingStrategy: GroupingStrategy = .byDatabase
    static let defaultGroupName = "default"
    static let systemDatabaseNames: [String] = [
        "system", "system_schema", "system_auth",
        "system_distributed", "system_traces", "system_virtual_schema",
    ]
    static let supportsImport = false
    static let supportsExport = true
    static let supportsCascadeDrop = false
    static let supportsForeignKeyDisable = false
    static let supportsSSH = true
    static let supportsSSL = true
    /// A CQL column definition is `column_name cql_type [STATIC] [column_mask] [PRIMARY KEY]`: no DEFAULT, no
    /// auto-increment, no NOT NULL and no column comment, so a cell for any of them is one nothing can be written into.
    static let structureColumnFields: [StructureColumnField] = [.name, .type]
    static let supportsModifyColumn = false
    static let supportsAddIndex = false
    static let supportsDropIndex = false
    static let supportsModifyPrimaryKey = false
    static let columnTypesByCategory: [String: [String]] = [
        "Numeric": ["TINYINT", "SMALLINT", "INT", "BIGINT", "VARINT", "FLOAT", "DOUBLE", "DECIMAL", "COUNTER"],
        "String": ["TEXT", "VARCHAR", "ASCII"],
        "Date": ["TIMESTAMP", "DATE", "TIME"],
        "Binary": ["BLOB"],
        "Boolean": ["BOOLEAN"],
        "Other": ["UUID", "TIMEUUID", "INET", "LIST", "SET", "MAP", "TUPLE", "FROZEN"],
    ]

    static var sqlDialect: SQLDialectDescriptor? {
        SQLDialectDescriptor(
            identifierQuote: "\"",
            keywords: [
                "SELECT", "FROM", "WHERE", "AND", "OR", "NOT", "IN", "AS",
                "ORDER", "BY", "LIMIT",
                "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
                "CREATE", "ALTER", "DROP", "TABLE", "INDEX", "VIEW",
                "PRIMARY", "KEY", "ADD", "COLUMN", "RENAME",
                "NULL", "IS", "ASC", "DESC", "DISTINCT",
                "CASE", "WHEN", "THEN", "ELSE", "END",
                "KEYSPACE", "USE", "TRUNCATE", "BATCH", "GRANT", "REVOKE",
                "CLUSTERING", "PARTITION", "TTL", "WRITETIME",
                "ALLOW FILTERING", "IF NOT EXISTS", "IF EXISTS",
                "USING TIMESTAMP", "USING TTL",
                "MATERIALIZED VIEW", "CONTAINS", "FROZEN", "COUNTER", "TOKEN",
            ],
            functions: [
                "COUNT", "SUM", "AVG", "MAX", "MIN",
                "NOW", "UUID", "TOTIMESTAMP", "TOKEN", "TTL", "WRITETIME",
                "MINTIMEUUID", "MAXTIMEUUID", "TODATE", "TOUNIXTIMESTAMP",
                "CAST",
            ],
            dataTypes: [
                "TEXT", "VARCHAR", "ASCII",
                "INT", "BIGINT", "SMALLINT", "TINYINT", "VARINT",
                "FLOAT", "DOUBLE", "DECIMAL",
                "BOOLEAN", "UUID", "TIMEUUID",
                "TIMESTAMP", "DATE", "TIME",
                "BLOB", "INET", "COUNTER",
                "LIST", "SET", "MAP", "TUPLE", "FROZEN",
            ],
            regexSyntax: .unsupported,
            booleanLiteralStyle: .truefalse,
            likeEscapeStyle: .explicit,
            paginationStyle: .limit,
            autoLimitStyle: .limit,
            caseSensitivityStyle: .unsupported,
            textCastTypeName: nil,
            functionNamesAreCaseInsensitive: true,
            typeNamesAreCaseInsensitive: true
        )
    }

    static let supportsDropDatabase = true

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        CassandraPluginDriver(config: config)
    }

    func defaultSortHint(forTable table: String) -> DefaultSortHint {
        .suppress
    }
}

// MARK: - Plugin Driver

internal final class CassandraPluginDriver: PluginDatabaseDriver, @unchecked Sendable {
    private let config: DriverConnectionConfig
    let connectionActor = CassandraConnectionActor()
    let activeBrowse = CassandraActiveBrowse()
    let cellLifetimes = CassandraCellLifetimeStore()
    private let stateLock = NSLock()
    nonisolated(unsafe) private var _currentKeyspace: String?
    nonisolated(unsafe) private var _sessionConsistency: CassandraConsistency?

    private static let logger = Logger(subsystem: "com.TablePro.CassandraDriver", category: "Driver")

    var currentSchema: String? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _currentKeyspace
    }

    // One driver serves every tab on the connection, so a CONSISTENCY line holds for all of them until disconnect.
    var sessionConsistency: CassandraConsistency? {
        stateLock.withLock { _sessionConsistency }
    }

    var serverVersion: String? {
        stateLock.withLock { _cachedVersion }
    }

    nonisolated(unsafe) private var _cachedVersion: String?
    nonisolated(unsafe) private var _serverRelease: CassandraServerRelease?

    var serverIdentity: PluginServerIdentity? {
        stateLock.withLock {
            _serverRelease.map {
                PluginServerIdentity(product: $0.product, version: $0.version, report: $0.report)
            }
        }
    }

    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }

    var capabilities: PluginCapabilities {
        [
            .parameterizedQueries,
            .materializedViews,
            .alterTableDDL,
            .cellExpressions,
            .uuidCellText,
            .columnDefaultMarks,
        ]
    }

    init(config: DriverConnectionConfig) {
        self.config = config
    }

    // MARK: - Connection

    func connect() async throws {
        if config.ssl.verifiesHostname, let name = CassandraContactPoints.firstHostName(in: config.host) {
            throw CassandraPluginError.connectionFailed(String(
                format: String(localized: """
                    The Cassandra driver checks Verify Identity against the server's IP address, and %@ is a host \
                    name. Enter the server's IP address, or set SSL Mode to Verify CA.
                    """),
                name
            ))
        }
        let connectDeadline = CassandraConnectDeadline(
            timeout: CassandraConnectTimeout(additionalFields: config.additionalFields)
        )
        let consistency = try CassandraConsistency(additionalFields: config.additionalFields, host: config.host)
        let keyspace = config.database.isEmpty ? nil : config.database
        let legacyCaPath = config.additionalFields["sslCaCertPath"]
        let resolvedCaPath = config.ssl.caCertificatePath.isEmpty ? legacyCaPath : config.ssl.caCertificatePath
        let clientCertPath = config.ssl.clientCertificatePath.isEmpty ? nil : config.ssl.clientCertificatePath
        let clientKeyPath = config.ssl.clientKeyPath.isEmpty ? nil : config.ssl.clientKeyPath
        let clientKeyPassphrase = config.additionalFields["sslClientKeyPassphrase"]

        var awsCredentials: AWSCredentials?
        var awsRegion: String?
        let awsAuth = config.additionalFields["awsAuth"] ?? "off"
        if awsAuth != "off", !awsAuth.isEmpty {
            guard let region = config.additionalFields["awsRegion"].flatMap({ $0.isEmpty ? nil : $0 }) else {
                throw AWSAuthError.regionUnknown(host: config.host)
            }
            guard config.ssl.mode != .disabled else {
                throw AWSAuthError.missingConfiguration(
                    String(localized: "Amazon Keyspaces IAM authentication requires TLS. Enable SSL in the connection's SSL settings.")
                )
            }
            guard let awsBudget = connectDeadline.awsSessionBudget() else {
                throw CassandraPluginError.connectionFailed(String(localized: "Timed out while connecting to the server"))
            }
            let awsSession = awsBudget.makeSession()
            defer { awsSession.invalidateAndCancel() }
            awsRegion = region
            awsCredentials = try await AWSCredentialResolver.resolve(
                source: awsAuth,
                fields: config.additionalFields,
                session: awsSession
            )
        }

        guard let remainingConnectMilliseconds = connectDeadline.remainingMilliseconds() else {
            throw CassandraPluginError.connectionFailed(String(localized: "Timed out while connecting to the server"))
        }

        try await connectionActor.connect(
            host: config.host,
            port: Int(config.port) ?? 9_042,
            username: config.username.isEmpty ? nil : config.username,
            password: config.password.isEmpty ? nil : config.password,
            keyspace: keyspace,
            sslMode: config.ssl.mode,
            sslCaCertPath: resolvedCaPath,
            sslClientCertPath: clientCertPath,
            sslClientKeyPath: clientKeyPath,
            sslClientKeyPassphrase: clientKeyPassphrase,
            pinnedToContactPoint: config.tunneledServerName != nil,
            awsCredentials: awsCredentials,
            awsRegion: awsRegion,
            connectTimeout: CassandraConnectTimeout(milliseconds: Int(remainingConnectMilliseconds))
        )

        stateLock.withLock {
            _sessionConsistency = consistency
            if let keyspace {
                _currentKeyspace = keyspace
            }
        }

        guard let versionProbeMilliseconds = connectDeadline.remainingMilliseconds() else {
            await connectionActor.close()
            clearConnectedState()
            throw CassandraPluginError.connectionFailed(String(localized: "Timed out while connecting to the server"))
        }
        do {
            if let version = try await connectionActor.serverVersion(
                requestTimeoutMilliseconds: versionProbeMilliseconds
            ) {
                stateLock.withLock { _cachedVersion = version }
            }
        } catch {
            await connectionActor.close()
            clearConnectedState()
            throw CassandraPluginError.connectionFailed(error.localizedDescription)
        }

        let caps = CassandraCapabilities(
            releaseVersionMajor: CassandraCapabilities.parseMajorVersion(serverVersion)
        )
        guard caps.hasSystemSchemaKeyspace else {
            await connectionActor.close()
            clearConnectedState()
            throw CassandraPluginError.connectionFailed(String(
                format: String(localized: "Cassandra %@ is not supported. TablePro requires Cassandra 3.0 or later (the system_schema keyspace was introduced in 3.0)."),
                serverVersion ?? "<unknown>"
            ))
        }

        let scyllaVersion = await readScyllaVersion(within: connectDeadline)
        stateLock.withLock {
            _serverRelease = CassandraServerRelease(releaseVersion: _cachedVersion, scyllaVersion: scyllaVersion)
        }
    }

    // Only names the server, so a failed or timed-out read leaves the Cassandra release and the connect goes on.
    private func readScyllaVersion(within deadline: CassandraConnectDeadline) async -> String? {
        guard let milliseconds = deadline.remainingMilliseconds() else { return nil }
        return try? await connectionActor.scyllaVersion(requestTimeoutMilliseconds: milliseconds)
    }

    private func clearConnectedState() {
        stateLock.withLock {
            _currentKeyspace = nil
            _cachedVersion = nil
            _serverRelease = nil
            _sessionConsistency = nil
        }
    }

    func disconnect() {
        activeBrowse.cancel()
        cellLifetimes.removeAll()
        Task.detached(priority: .utility) { [connectionActor] in
            await connectionActor.close()
        }
        clearConnectedState()
    }

    func ping() async throws {
        _ = try await executeCatalogQuery("SELECT key FROM system.local WHERE key = 'local'")
    }

    func applyQueryTimeout(_ seconds: Int) async throws {
        // Cassandra doesn't support session-level query timeouts via CQL.
        // The request timeout is set at connection time via cass_cluster_set_request_timeout.
    }

    // MARK: - Query Execution

    func execute(query: String) async throws -> PluginQueryResult {
        if let command = try CassandraShellCommand.parse(query) {
            return try run(command)
        }
        return try await runStatement(query, consistency: sessionConsistency)
    }

    // At the driver default, as cqlsh runs DESCRIBE at LOCAL_ONE: ANY refuses reads, and the schema and ping must still work.
    func executeCatalogQuery(_ query: String) async throws -> PluginQueryResult {
        try await runStatement(query, consistency: nil)
    }

    private func runStatement(
        _ query: String,
        consistency: CassandraConsistency?,
        byteLimit: Int? = nil
    ) async throws -> PluginQueryResult {
        if let browse = CassandraBrowseStatement.parse(query) {
            return try await runBrowse(browse, consistency: consistency, byteLimit: byteLimit)
        }
        let cancellation = activeBrowse.begin()
        defer { activeBrowse.end(cancellation) }
        let rawResult = try await connectionActor.executeQuery(
            query, consistency: consistency, byteLimit: byteLimit, cancellation: cancellation
        )
        if let refusal = CassandraRowWriter.unappliedWriteRefusal(
            statement: query, columns: rawResult.columns, rows: rawResult.rows
        ) {
            throw CassandraPluginError.queryFailed(refusal)
        }
        return PluginQueryResult(
            columns: rawResult.columns,
            columnTypeNames: rawResult.columnTypeNames,
            rows: rawResult.rows,
            rowsAffected: rawResult.rowsAffected,
            executionTime: rawResult.executionTime,
            isTruncated: rawResult.isTruncated,
            statusMessage: consistency?.statusMessage(columns: rawResult.columns)
        )
    }

    private func run(_ command: CassandraShellCommand) throws -> PluginQueryResult {
        let message = stateLock.withLock { () -> String? in
            guard var consistency = _sessionConsistency else { return nil }
            let message = command.apply(to: &consistency)
            _sessionConsistency = consistency
            return message
        }
        guard let message else { throw CassandraPluginError.notConnected }
        return PluginQueryResult(
            columns: [],
            columnTypeNames: [],
            rows: [],
            rowsAffected: 0,
            executionTime: 0,
            statusMessage: message
        )
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue]
    ) async throws -> PluginQueryResult {
        if let command = try CassandraShellCommand.parse(query) {
            return try run(command)
        }
        let consistency = sessionConsistency
        if let browse = CassandraBrowseStatement.parse(query) {
            return try await runBrowse(browse, consistency: consistency)
        }
        return try await runPrepared(query, parameters: parameters, consistency: consistency)
    }

    private func runPrepared(
        _ query: String,
        parameters: [PluginCellValue],
        consistency: CassandraConsistency?,
        byteLimit: Int? = nil
    ) async throws -> PluginQueryResult {
        // Begun before the wait for the connection, so a Stop during that wait reaches the statement.
        let cancellation = activeBrowse.begin()
        defer { activeBrowse.end(cancellation) }
        let rawResult = try await connectionActor.executePrepared(
            query, parameters: parameters, consistency: consistency, byteLimit: byteLimit, cancellation: cancellation
        )
        if let refusal = CassandraRowWriter.unappliedWriteRefusal(
            statement: query, columns: rawResult.columns, rows: rawResult.rows
        ) {
            throw CassandraPluginError.queryFailed(refusal)
        }
        return PluginQueryResult(
            columns: rawResult.columns,
            columnTypeNames: rawResult.columnTypeNames,
            rows: rawResult.rows,
            rowsAffected: rawResult.rowsAffected,
            executionTime: rawResult.executionTime,
            isTruncated: rawResult.isTruncated,
            statusMessage: consistency?.statusMessage(columns: rawResult.columns)
        )
    }

    /// A capped read streams and stops at the cap, rather than reading every row the statement matches and
    /// trimming them afterwards, which is what the protocol's default does with a cap.
    func executeUserQuery(query: String, rowCap: Int?, parameters: [PluginCellValue]?) async throws -> PluginQueryResult {
        if let parameters {
            let whole = try await executeParameterized(query: query, parameters: parameters)
            guard let rowCap, rowCap > 0, whole.rows.count > rowCap else { return whole }
            return PluginQueryResult(
                columns: whole.columns,
                columnTypeNames: whole.columnTypeNames,
                rows: Array(whole.rows.prefix(rowCap)),
                rowsAffected: rowCap,
                executionTime: whole.executionTime,
                isTruncated: true,
                statusMessage: whole.statusMessage
            )
        }
        guard let rowCap, rowCap > 0, let bounded = try await executeBoundedQuery(query: query, rowCap: rowCap) else {
            return try await execute(query: query)
        }
        return bounded
    }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        if let byteLimit = context.resultByteLimit {
            let cap = rowCap.flatMap { $0 > 0 ? $0 : nil } ?? PluginRowLimits.emergencyMax
            return try await boundedRead(query, parameters: parameters, rowCap: cap, byteLimit: byteLimit)
        }
        return try await PluginParameterBinder.withHostContext(context) {
            try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
        }
    }

    // MARK: - Streaming

    func executeBoundedQuery(query: String, rowCap: Int) async throws -> PluginQueryResult? {
        try await boundedRead(query, rowCap: rowCap, byteLimit: nil)
    }

    private func boundedRead(
        _ query: String,
        parameters: [PluginCellValue]? = nil,
        rowCap: Int,
        byteLimit: Int?
    ) async throws -> PluginQueryResult {
        if let command = try CassandraShellCommand.parse(query) {
            return try run(command)
        }
        let consistency = sessionConsistency
        if let browse = CassandraBrowseStatement.parse(query) {
            return try await runBrowse(
                browse.cappedAt(rowCap: rowCap), consistency: consistency, rowCap: rowCap, byteLimit: byteLimit
            )
        }
        let values = parameters.flatMap { $0.isEmpty ? nil : $0 }
        let bounded: PluginQueryResult
        do {
            bounded = try await PluginBoundedStream.collect(
                streamRows(query: query, parameters: values, consistency: consistency),
                rowCap: max(rowCap, 1),
                byteLimit: byteLimit,
                startedAt: Date()
            )
        } catch let error as CassandraPluginError where error.refusesPaging {
            let whole: PluginQueryResult
            if let values {
                whole = try await runPrepared(query, parameters: values, consistency: consistency, byteLimit: byteLimit)
            } else {
                whole = try await runStatement(query, consistency: consistency, byteLimit: byteLimit)
            }
            let exceedsCap = whole.rows.count > rowCap
            return PluginQueryResult(
                columns: whole.columns,
                columnTypeNames: whole.columnTypeNames,
                rows: exceedsCap ? Array(whole.rows.prefix(rowCap)) : whole.rows,
                rowsAffected: min(whole.rows.count, rowCap),
                executionTime: whole.executionTime,
                isTruncated: exceedsCap || whole.isTruncated,
                statusMessage: whole.statusMessage
            )
        }
        /// The buffered path reports a read's row count here, so a bounded read reports the same
        /// rather than the collector's neutral zero.
        return PluginQueryResult(
            columns: bounded.columns,
            columnTypeNames: bounded.columnTypeNames,
            rows: bounded.rows,
            rowsAffected: bounded.rows.count,
            executionTime: bounded.executionTime,
            isTruncated: bounded.isTruncated,
            statusMessage: consistency?.statusMessage(columns: bounded.columns)
        )
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let command: CassandraShellCommand?
        do {
            command = try CassandraShellCommand.parse(query)
            if let command {
                _ = try run(command)
            }
        } catch {
            return PluginRowStream.make { continuation, _ in
                continuation.finish(throwing: error)
            }
        }
        guard command == nil else {
            return PluginRowStream.make { continuation, _ in
                continuation.yield(.header(PluginStreamHeader(columns: [], columnTypeNames: [], estimatedRowCount: nil)))
                continuation.finish()
            }
        }
        return streamRows(query: query, consistency: sessionConsistency)
    }

    private func streamRows(
        query: String,
        parameters: [PluginCellValue]? = nil,
        consistency: CassandraConsistency?
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        if let browse = CassandraBrowseStatement.parse(query) {
            return streamBrowse(browse, consistency: consistency)
        }
        let cql = stripTrailingSemicolon(query)
        return PluginRowStream.makeBounded { continuation, abort in
            // Begun before the wait for the connection, as `runPrepared` begins it, so a Stop during that wait reaches
            // the statement.
            let cancellation = parameters.map { _ in self.activeBrowse.begin(consumerLeft: { abort.isAborted }) }
            let streamTask = Task {
                defer { if let cancellation { self.activeBrowse.end(cancellation) } }
                do {
                    if let parameters, let cancellation {
                        try await self.connectionActor.streamPrepared(
                            cql, parameters: parameters, consistency: consistency, abort: abort,
                            cancellation: cancellation, continuation: continuation
                        )
                    } else {
                        try await self.connectionActor.streamQuery(
                            cql, consistency: consistency, abort: abort, continuation: continuation
                        )
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            abort.onAbort { streamTask.cancel() }
        }
    }

    // MARK: - Schema Operations

    func fetchTables(schema: String?) async throws -> [PluginTableInfo] {
        let ks = resolveKeyspace(schema)

        let tablesQuery = """
            SELECT table_name, comment FROM system_schema.tables WHERE keyspace_name = \(SQLQuoting.stringLiteral(ks))
        """
        let tablesResult = try await executeCatalogQuery(tablesQuery)

        let tables = tablesResult.rows.compactMap { row -> PluginTableInfo? in
            guard let name = row[safe: 0]?.asText else { return nil }
            return PluginTableInfo(name: name, type: "TABLE", comment: row[safe: 1]?.asText?.nilIfEmpty)
        }

        return tables.sorted { $0.name < $1.name }
    }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        let ks = resolveKeyspace(schema)
        let query = """
            SELECT column_name, type, kind, clustering_order, position
            FROM system_schema.columns
            WHERE keyspace_name = \(SQLQuoting.stringLiteral(ks))
              AND table_name = \(SQLQuoting.stringLiteral(table))
        """
        let result = try await executeCatalogQuery(query)

        struct RawColumn {
            let name: String
            let dataType: String
            let kind: String
            let position: Int
            let isPrimaryKey: Bool
        }

        let rawColumns = result.rows.compactMap { row -> RawColumn? in
            guard let name = row[safe: 0]?.asText,
                  let dataType = row[safe: 1]?.asText else {
                return nil
            }
            let kind = row[safe: 2]?.asText ?? "regular"
            let position = Int(row[safe: 4]?.asText ?? "0") ?? 0
            let isPrimaryKey = kind == "partition_key" || kind == "clustering"
            return RawColumn(name: name, dataType: dataType, kind: kind, position: position, isPrimaryKey: isPrimaryKey)
        }.sorted { lhs, rhs in
            let lhsOrder = columnKindOrder(lhs.kind)
            let rhsOrder = columnKindOrder(rhs.kind)
            if lhsOrder != rhsOrder { return lhsOrder < rhsOrder }
            return lhs.position < rhs.position
        }

        return rawColumns.map { col in
            PluginColumnInfo(
                name: col.name,
                dataType: col.dataType,
                isNullable: !col.isPrimaryKey,
                isPrimaryKey: col.isPrimaryKey,
                defaultValue: nil
            )
        }
    }

    var fetchesAllColumnsInOneRequest: Bool { true }

    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        let ks = resolveKeyspace(schema)
        let query = """
            SELECT table_name, column_name, type, kind, clustering_order, position
            FROM system_schema.columns
            WHERE keyspace_name = \(SQLQuoting.stringLiteral(ks))
        """
        let result = try await executeCatalogQuery(query)

        var allColumns: [String: [PluginColumnInfo]] = [:]

        for row in result.rows {
            guard let tableName = row[safe: 0]?.asText,
                  let columnName = row[safe: 1]?.asText,
                  let dataType = row[safe: 2]?.asText else {
                continue
            }
            let kind = row[safe: 3]?.asText
            let isPrimaryKey = kind == "partition_key" || kind == "clustering"

            let column = PluginColumnInfo(
                name: columnName,
                dataType: dataType,
                isNullable: !isPrimaryKey,
                isPrimaryKey: isPrimaryKey,
                defaultValue: nil
            )

            allColumns[tableName, default: []].append(column)
        }

        return allColumns
    }

    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] {
        let ks = resolveKeyspace(schema)
        let query = """
            SELECT index_name, kind, options
            FROM system_schema.indexes
            WHERE keyspace_name = \(SQLQuoting.stringLiteral(ks))
              AND table_name = \(SQLQuoting.stringLiteral(table))
        """

        do {
            let result = try await executeCatalogQuery(query)
            return result.rows.compactMap { row in
                guard let name = row[safe: 0]?.asText else { return nil }
                let kind = row[safe: 1]?.asText ?? "COMPOSITES"
                let options = row[safe: 2]?.asText ?? ""

                var targetColumns: [String] = []
                if let targetRange = options.range(of: "target: ") {
                    let target = String(options[targetRange.upperBound...])
                        .trimmingCharacters(in: CharacterSet(charactersIn: "{},' "))
                    targetColumns = [target]
                }

                return PluginIndexInfo(
                    name: name,
                    columns: targetColumns,
                    isUnique: false,
                    isPrimary: false,
                    type: kind
                )
            }
        } catch {
            return []
        }
    }

    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] {
        // Cassandra does not support foreign keys
        []
    }

    func fetchIndexDDL(table: String, schema: String?) async throws -> [String] {
        let ks = resolveKeyspace(schema)
        let result = try await executeCatalogQuery("""
            SELECT index_name, kind, options
            FROM system_schema.indexes
            WHERE keyspace_name = \(SQLQuoting.stringLiteral(ks))
              AND table_name = \(SQLQuoting.stringLiteral(table))
            """)
        return CassandraIndexStatements.render(
            rows: result.rows.map { row in row.map { $0.asText } },
            keyspace: ks,
            table: table,
            quote: { SQLQuoting.identifier($0) })
    }

    // system_schema.columns also lists a materialized view's columns, which would read back as a CREATE TABLE.
    func fetchTableDDL(table: String, schema: String?) async throws -> String {
        let ks = resolveKeyspace(schema)
        if await isMaterializedView(table, keyspace: ks) {
            return try await fetchViewDefinition(view: table, schema: ks)
        }

        let columns = try await fetchColumns(table: table, schema: ks)

        let partitionKeys = columns.filter(\.isPrimaryKey)
        let regularColumns = columns.filter { !$0.isPrimaryKey }

        var ddl = "CREATE TABLE \(SQLQuoting.identifier(ks)).\(SQLQuoting.identifier(table)) (\n"

        let allCols = partitionKeys + regularColumns
        let colDefs = try allCols.map { col in
            guard CassandraObjectQueries.isSingleType(col.dataType) else { throw Self.unwritableDefinition(col.name) }
            return "    \(SQLQuoting.identifier(col.name)) \(col.dataType)"
        }

        var allDefs = colDefs

        if !partitionKeys.isEmpty {
            let pkCols = partitionKeys.map { SQLQuoting.identifier($0.name) }
                .joined(separator: ", ")
            allDefs.append("    PRIMARY KEY (\(pkCols))")
        }

        ddl += allDefs.joined(separator: ",\n")
        ddl += "\n);"

        return ddl
    }

    /// A cluster without `system_schema.views` has no materialized views, so a failed read answers no.
    private func isMaterializedView(_ name: String, keyspace: String) async -> Bool {
        let query = """
            SELECT view_name FROM system_schema.views
            WHERE keyspace_name = \(SQLQuoting.stringLiteral(keyspace))
              AND view_name = \(SQLQuoting.stringLiteral(name))
            """
        guard let result = try? await executeCatalogQuery(query) else { return false }
        return !result.rows.isEmpty
    }

    func fetchViewDefinition(view: String, schema: String?) async throws -> String {
        let ks = resolveKeyspace(schema)
        let query = """
            SELECT base_table_name, where_clause, include_all_columns
            FROM system_schema.views
            WHERE keyspace_name = \(SQLQuoting.stringLiteral(ks))
              AND view_name = \(SQLQuoting.stringLiteral(view))
        """
        let result = try await executeCatalogQuery(query)

        guard let row = result.rows.first else {
            throw CassandraPluginError.queryFailed("View '\(view)' not found")
        }

        let baseTable = row[safe: 0]?.asText ?? "unknown"
        let whereClause = row[safe: 1]?.asText ?? ""

        let columns = try await fetchColumns(table: view, schema: ks)
        let colNames = columns.map { SQLQuoting.identifier($0.name) }.joined(separator: ", ")
        let pkColumns = columns.filter(\.isPrimaryKey)
        let pkStr = pkColumns.map { SQLQuoting.identifier($0.name) }.joined(separator: ", ")

        var ddl = "CREATE MATERIALIZED VIEW \(SQLQuoting.identifier(ks)).\(SQLQuoting.identifier(view)) AS\n"
        ddl += "    SELECT \(colNames)\n"
        ddl += "    FROM \(SQLQuoting.identifier(ks)).\(SQLQuoting.identifier(baseTable))\n"
        if !whereClause.isEmpty {
            guard CassandraObjectQueries.isSingleExpression(whereClause) else { throw Self.unwritableDefinition(view) }
            ddl += "    WHERE \(whereClause)\n"
        }
        ddl += "    PRIMARY KEY (\(pkStr));"

        return ddl
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        let query = CassandraObjectQueries.tableComment(keyspace: resolveKeyspace(schema), table: table)
        let result = try await executeCatalogQuery(query)
        let comment = result.rows.first?[safe: 0]?.asText
        return PluginTableMetadata(tableName: table, comment: comment?.isEmpty == false ? comment : nil)
    }

    func objectCommentStatement(name: String, objectType: String, schema: String?, comment: String?) -> String? {
        CassandraObjectQueries.tableCommentStatement(
            keyspace: resolveKeyspace(schema),
            table: name,
            objectType: objectType,
            comment: comment
        )
    }

    // MARK: - Database (Keyspace) Operations

    func fetchDatabases() async throws -> [String] {
        let query = "SELECT keyspace_name FROM system_schema.keyspaces"
        let result = try await executeCatalogQuery(query)
        let systemKeyspaces: Set<String> = [
            "system", "system_schema", "system_auth",
            "system_distributed", "system_traces", "system_virtual_schema",
        ]
        return result.rows.compactMap { $0[safe: 0]?.asText }
            .filter { !systemKeyspaces.contains($0) }
            .sorted()
    }

    func fetchDatabaseMetadata(_ database: String) async throws -> PluginDatabaseMetadata {
        PluginDatabaseMetadata(name: database)
    }

    func fetchAllDatabaseMetadata() async throws -> [PluginDatabaseMetadata] {
        let databases = try await fetchDatabases()
        return databases.map { PluginDatabaseMetadata(name: $0) }
    }

    func createDatabaseFormSpec() async throws -> PluginCreateDatabaseFormSpec? {
        PluginCreateDatabaseFormSpec(fields: [], footnote: nil)
    }

    func createDatabase(_ request: PluginCreateDatabaseRequest) async throws {
        let query = """
            CREATE KEYSPACE \(SQLQuoting.identifier(request.name))
            WITH replication = {'class': 'SimpleStrategy', 'replication_factor': 3}
        """
        _ = try await execute(query: query)
    }

    func dropDatabase(name: String) async throws {
        _ = try await execute(query: "DROP KEYSPACE \(SQLQuoting.identifier(name))")
    }

    func switchDatabase(to database: String) async throws {
        try await connectionActor.switchKeyspace(database)
        stateLock.withLock { _currentKeyspace = database }
    }

    // MARK: - Schemas (Cassandra uses keyspaces, not schemas)

    func fetchSchemas() async throws -> [String] {
        []
    }

    func switchSchema(to schema: String) async throws {
        // Cassandra uses keyspaces instead of schemas
        try await switchDatabase(to: schema)
    }

    // MARK: - ALTER TABLE DDL

    func generateAddColumnSQL(table: String, column: PluginColumnDefinition) -> String? {
        "ALTER TABLE \(qualifiedTableName(table)) ADD \(quoteIdentifier(column.name)) \(column.dataType)"
    }

    func schemaOperationRefusal(_ operation: PluginSchemaOperation) -> String? {
        switch operation {
        case .addColumn(let column):
            if column.isPrimaryKey {
                return String(localized: "A column added to a Cassandra table cannot join its primary key.")
            }
            if !column.isNullable {
                return String(localized: "Cassandra has no NOT NULL constraint.")
            }
            if let comment = column.comment, !comment.isEmpty {
                return String(localized: "Cassandra columns have no comment.")
            }
            return nil
        case .modifyColumn:
            return String(localized: "Change a Cassandra column's name or type in the CQL editor. CQL renames only primary key columns and changes no column's type.")
        case .addIndex, .modifyIndex, .dropIndex:
            return String(localized: "Create and drop Cassandra indexes in the CQL editor.")
        case .dropColumn, .renameCheckConstraint:
            return nil
        @unknown default:
            return nil
        }
    }

    func generateDropColumnSQL(table: String, columnName: String) -> String? {
        "ALTER TABLE \(qualifiedTableName(table)) DROP \(quoteIdentifier(columnName))"
    }

    private func qualifiedTableName(_ table: String) -> String {
        let ks = resolveKeyspace(nil)
        return "\(quoteIdentifier(ks)).\(quoteIdentifier(table))"
    }

    // MARK: - Private Helpers

    func resolveKeyspace(_ schema: String?) -> String {
        if let schema, !schema.isEmpty { return schema }
        stateLock.lock()
        defer { stateLock.unlock() }
        return _currentKeyspace ?? "system"
    }

    private static func unwritableDefinition(_ name: String) -> CassandraPluginError {
        .queryFailed(
            String(format: String(localized: "TablePro cannot rebuild the definition of %@ from what the server reported."), name)
        )
    }

    private func stripTrailingSemicolon(_ query: String) -> String {
        var result = query.trimmingCharacters(in: .whitespacesAndNewlines)
        while result.hasSuffix(";") {
            result = String(result.dropLast()).trimmingCharacters(in: .whitespaces)
        }
        return result
    }

    private func columnKindOrder(_ kind: String) -> Int {
        switch kind {
        case "partition_key": return 0
        case "clustering": return 1
        case "static": return 2
        default: return 3
        }
    }
}
