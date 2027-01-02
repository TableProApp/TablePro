//
//  ClickHousePlugin.swift
//  TablePro
//

import Foundation
import os
import TableProHTTP
import TableProNumberFormatting
import TableProPluginKit
import TableProSQLQuoting
import TableProTLSClientIdentity

nonisolated final class ClickHousePlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "ClickHouse Driver"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "ClickHouse database support via HTTP interface"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "ClickHouse"
    static let databaseDisplayName = "ClickHouse"
    static let iconName = "clickhouse-icon"
    static let defaultPort = 8123
    // Each HTTP request names its own database and keeps no session, so no statement moves it. The connect names one.
    static let statementsCanSwitchDatabase = false
    // The trust delegate evaluates the pre-tunnel host through a forward.
    static let sslModesThroughTunnel: [SSLMode] = SSLMode.allCases

    // MARK: - UI/Capability Metadata

    static let isDownloadable = true
    static let urlSchemes: [String] = ["clickhouse", "ch"]
    static let explainVariants: [ExplainVariant] = [
        ExplainVariant(id: "plan", label: "Plan", sqlPrefix: "EXPLAIN", format: .indentedText),
        ExplainVariant(id: "pipeline", label: "Pipeline", sqlPrefix: "EXPLAIN PIPELINE", format: .indentedText),
        ExplainVariant(id: "ast", label: "AST", sqlPrefix: "EXPLAIN AST", format: .indentedText),
        ExplainVariant(id: "syntax", label: "Syntax", sqlPrefix: "EXPLAIN SYNTAX", format: .indentedText),
        ExplainVariant(id: "estimate", label: "Estimate", sqlPrefix: "EXPLAIN ESTIMATE", format: .indentedText),
    ]
    static let brandColorHex = "#FFD100"
    static let postConnectActions: [PostConnectAction] = [.selectDatabaseFromLastSession]
    static let supportsForeignKeys = false
    static let supportsForeignKeyDisable = false
    static let supportsRoutines = true
    static let systemDatabaseNames: [String] = ["information_schema", "INFORMATION_SCHEMA", "system"]
    static let columnTypesByCategory: [String: [String]] = [
        "Integer": [
            "UInt8", "UInt16", "UInt32", "UInt64", "UInt128", "UInt256",
            "Int8", "Int16", "Int32", "Int64", "Int128", "Int256"
        ],
        "Float": ["Float32", "Float64", "Decimal", "Decimal32", "Decimal64", "Decimal128", "Decimal256"],
        "String": ["String", "FixedString", "Enum8", "Enum16"],
        "Date": ["Date", "Date32", "DateTime", "DateTime64"],
        "Binary": [],
        "Boolean": ["Bool"],
        "JSON": ["JSON"],
        "UUID": ["UUID"],
        "Array": ["Array"],
        "Map": ["Map"],
        "Tuple": ["Tuple"],
        "IP": ["IPv4", "IPv6"],
        "Geo": ["Point", "Ring", "Polygon", "MultiPolygon"]
    ]

    static let structureColumnFields: [StructureColumnField] = [.name, .type, .nullable, .defaultValue, .comment]
    static let supportsQueryProgress = true
    static let supportsDropDatabase = true
    static let supportsRenameTable = true
    static let supportsRenameDatabase = true

    static let sqlDialect: SQLDialectDescriptor? = SQLDialectDescriptor(
        identifierQuote: "`",
        keywords: [
            "SELECT", "FROM", "WHERE", "JOIN", "INNER", "LEFT", "RIGHT", "OUTER", "CROSS", "FULL",
            "ON", "USING", "AND", "OR", "NOT", "IN", "LIKE", "BETWEEN", "AS",
            "ORDER", "BY", "GROUP", "HAVING", "LIMIT", "OFFSET",
            "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
            "CREATE", "ALTER", "DROP", "TABLE", "INDEX", "VIEW", "DATABASE", "SCHEMA",
            "PRIMARY", "KEY", "FOREIGN", "REFERENCES", "UNIQUE", "CONSTRAINT",
            "ADD", "MODIFY", "COLUMN", "RENAME",
            "NULL", "IS", "ASC", "DESC", "DISTINCT", "ALL", "ANY", "SOME",
            "CASE", "WHEN", "THEN", "ELSE", "END", "COALESCE",
            "UNION", "INTERSECT", "EXCEPT",
            "FINAL", "SAMPLE", "PREWHERE", "GLOBAL", "FORMAT", "SETTINGS",
            "OPTIMIZE", "SYSTEM", "PARTITION", "TTL", "ENGINE", "CODEC",
            "MATERIALIZED", "WITH"
        ],
        functions: [
            "count", "sum", "avg", "max", "min",
            "concat", "substring", "left", "right", "length", "lower", "upper",
            "trim", "ltrim", "rtrim", "replace",
            "now", "today", "yesterday",
            "CAST",
            "uniq", "uniqExact", "argMin", "argMax", "groupArray",
            "toString", "toInt32", "formatDateTime",
            "if", "multiIf",
            "arrayMap", "arrayJoin",
            "match", "currentDatabase", "version",
            "quantile", "topK"
        ],
        dataTypes: [
            "INT8", "INT16", "INT32", "INT64", "INT128", "INT256",
            "UINT8", "UINT16", "UINT32", "UINT64", "UINT128", "UINT256",
            "FLOAT32", "FLOAT64",
            "DECIMAL", "DECIMAL32", "DECIMAL64", "DECIMAL128", "DECIMAL256",
            "STRING", "FIXEDSTRING", "UUID",
            "DATE", "DATE32", "DATETIME", "DATETIME64",
            "ARRAY", "TUPLE", "MAP",
            "NULLABLE", "LOWCARDINALITY",
            "ENUM8", "ENUM16",
            "IPV4", "IPV6",
            "JSON", "BOOL"
        ],
        tableOptions: [
            "ENGINE=MergeTree()", "ORDER BY", "PARTITION BY", "SETTINGS"
        ],
        regexSyntax: .match,
        booleanLiteralStyle: .numeric,
        likeEscapeStyle: .implicit,
        paginationStyle: .limit,
        requiresBackslashEscaping: true,
        caseSensitivityStyle: .caseFoldFunction,
        caseFoldFunction: "lowerUTF8",
        textCastTypeName: "Nullable(String)",
        functionNamesAreCaseInsensitive: false
    )

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        ClickHousePluginDriver(config: config)
    }
}

// MARK: - Error Types

nonisolated struct ClickHouseError: Error, PluginDriverError {
    let message: String
    // The server's `X-ClickHouse-Exception-Code`, when it sent one.
    var exceptionCode: Int?
    var detail: String?

    var pluginErrorMessage: String { message }
    var pluginErrorDetail: String? { detail }

    static let notConnected = ClickHouseError(message: String(localized: "Not connected to database"))
    static let verifyCaNeedsCertificate = ClickHouseError(message: String(localized: """
        Verify CA needs a CA certificate. In the connection's SSL/TLS settings, choose the CA certificate that signed \
        the server's certificate, or set SSL Mode to Verify Identity.
        """))
    static let clientCertificateNeedsKey = ClickHouseError(message: String(localized: """
        A client certificate needs its client key. In the connection's SSL/TLS settings, choose the client key, or \
        clear the client certificate.
        """))

    static func unreadableCACertificate(at path: String) -> ClickHouseError {
        ClickHouseError(message: String(
            format: String(localized: "The CA certificate at %@ could not be read as a PEM or DER certificate."),
            path
        ))
    }

    static func httpFailure(statusCode: Int, body: String, exceptionCode: String? = nil) -> ClickHouseError {
        let code = exceptionCode.flatMap { Int($0.trimmingCharacters(in: .whitespaces)) }
        let serverText = ClickHouseServerException.message(inFailureBody: body)
        guard serverText.isEmpty else { return ClickHouseError(message: serverText, exceptionCode: code) }
        return ClickHouseError(
            message: String(format: String(localized: "ClickHouse returned HTTP %lld."), Int64(statusCode)),
            exceptionCode: code
        )
    }
}

// MARK: - Internal Query Result

// Where a streamed read's elements go: a capped read's own stream, which never holds more than its cap, or an
// export's spill, which `deliverSuspending` makes wait without blocking a thread of the cooperative pool.
nonisolated private enum ClickHouseRowSink {
    case stream(AsyncThrowingStream<PluginStreamElement, Error>.Continuation)
    case spill(PluginRowSpill)

    func yield(_ header: PluginStreamHeader) {
        switch self {
        case .stream(let continuation): continuation.yield(.header(header))
        case .spill(let spill): spill.yield(header)
        }
    }

    // False once the reader has gone.
    func deliver(_ rows: [PluginRow]) async -> Bool {
        switch self {
        case .stream(let continuation):
            if case .terminated = continuation.yield(.rows(rows)) { return false }
            return true
        case .spill(let spill):
            return await spill.deliverSuspending(rows)
        }
    }

    func finish() {
        switch self {
        case .stream(let continuation): continuation.finish()
        case .spill(let spill): spill.finish()
        }
    }
}

nonisolated struct CHQueryResult {
    let columns: [String]
    let columnTypeNames: [String]
    let rows: [[PluginCellValue]]
    let affectedRows: Int
    let isTruncated: Bool

    /// Execution time as the server reported it in `X-ClickHouse-Summary`, so the figure carries no
    /// network round trip. Nil on a server too old to send it.
    var serverElapsed: TimeInterval?
}

// MARK: - Plugin Driver

nonisolated final class ClickHousePluginDriver: PluginDatabaseDriver, @unchecked Sendable {
    let config: DriverConnectionConfig
    private let sessionConfiguration: URLSessionConfiguration
    private var _serverVersion: String?
    private var _serverProfile = ClickHouseServerProfile.bootstrap

    let lock = NSLock()
    var session: URLSession?
    var currentTask: URLSessionDataTask?
    // Each runs on a session of its own, which `disconnect` does not reach through `session`.
    private let exports = PluginURLSessionTaskRegistry()
    var _currentDatabase: String
    var _lastQueryId: String?
    let _queryTimeout = HttpQueryTimeoutBox()
    private(set) var acceptedExecutionTimeLimit: Int?

    static let logger = Logger(subsystem: "com.TablePro", category: "ClickHousePluginDriver")

    var serverVersion: String? { lock.withLock { _serverVersion } }

    var serverIdentity: PluginServerIdentity? {
        serverVersion.map(Self.identity(versionText:))
    }

    // `version()` is four numbers, which a vendor build can follow with its own name: "23.8.11.29.altinitystable".
    static func identity(versionText: String) -> PluginServerIdentity {
        let version = ClickHouseServerVersion(versionText).map { $0.components.map(String.init).joined(separator: ".") }
        let reported = versionText.trimmingCharacters(in: .whitespacesAndNewlines)
        return PluginServerIdentity(product: "ClickHouse", version: version, report: reported == version ? nil : reported)
    }

    var serverProfile: ClickHouseServerProfile {
        get { lock.withLock { _serverProfile } }
        set { lock.withLock { _serverProfile = newValue } }
    }
    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }

    var capabilities: PluginCapabilities {
        [
            .parameterizedQueries,
            .alterTableDDL,
            .cancelQuery,
            .materializedViews,
            .dataCompare,
            .rowWrites,
            .cellExpressions,
            .uuidCellText,
            .repeatingPrimaryKey,
            .readOnlyStatements,
            .enforcesReadOnlyMode,
            .columnDefaultMarks,
        ]
    }

    func quoteIdentifier(_ name: String) -> String {
        clickHouseQuotedIdentifier(name)
    }

    func escapeStringLiteral(_ value: String) -> String {
        Self.escapeStringLiteral(value)
    }

    // `.backslash`, not `.mysql`: ClickHouse reads an unknown escape such as MySQL's `\Z` as a backslash and the letter.
    static func escapeStringLiteral(_ value: String) -> String {
        SQLQuoting.stringLiteralBody(value, escapes: .backslash)
    }
    func beginTransaction() async throws {}
    func commitTransaction() async throws {}
    func rollbackTransaction() async throws {}
    var currentSchema: String? { nil }

    init(config: DriverConnectionConfig, sessionConfiguration: URLSessionConfiguration = .default) {
        self.config = config
        self.sessionConfiguration = sessionConfiguration
        self._currentDatabase = config.database
    }

    // MARK: - Connection

    func connect() async throws {
        try await connect(reportingStage: { _ in })
    }

    func connect(reportingStage report: @escaping ConnectionStageReporter) async throws {
        let tlsDelegate = try ClickHouseTLSDelegate.make(for: config.ssl, serverName: config.tunneledServerName)
        let connectTimeout = PluginConnectTimeout.milliseconds(
            in: config.additionalFields,
            default: Int(HttpQueryTimeout().requestTimeoutInterval * 1_000)
        )
        let deadline = PluginConnectDeadline(milliseconds: connectTimeout)

        let urlConfig = sessionConfiguration
        urlConfig.timeoutIntervalForRequest = max(
            HttpQueryTimeout.sessionBootstrapRequestTimeout,
            deadline.remainingSeconds()
        )
        urlConfig.timeoutIntervalForResource = HttpQueryTimeout.sessionResourceTimeout

        let delegate = tlsDelegate ?? PluginRedirectRefusingDelegate()
        lock.withLock {
            session = URLSession(configuration: urlConfig, delegate: delegate, delegateQueue: nil)
        }

        // The first request opens the connection and reads where a request naming no database lands, so the start
        // costs one request fewer. Parallel requests would not save it: each opens its own HTTP/1.1 connection.
        let versionText: String?
        let reportedDatabase: String?
        do {
            let result = try await executeRaw(
                ClickHouseServerProfile.openingQuery, requestTimeout: deadline.remainingSeconds()
            )
            versionText = result.rows.first?.first?.asText
            reportedDatabase = result.rows.first?[safe: 1]?.asText
        } catch {
            lock.withLock {
                session?.invalidateAndCancel()
                session = nil
            }
            Self.logger.error("Connection test failed: \(error.localizedDescription)")
            throw ClickHouseConnectFailure.error(for: error, tlsRefusal: tlsDelegate?.recordedRefusal)
        }

        report(.preparingSession)
        let profile: ClickHouseServerProfile
        do {
            let settings = try await probe(ClickHouseServerProfile.settingsProbeQuery, deadline: deadline)
            let catalog = try await probe(ClickHouseServerProfile.catalogProbeQuery, deadline: deadline)
            profile = ClickHouseServerProfile(
                versionText: versionText,
                settings: settings.map { (columns: $0.columns, rows: $0.rows) },
                catalogRow: catalog?.rows.first
            )
        } catch {
            disconnect()
            throw error
        }
        // A request naming no database runs in the user's default, which `ALTER USER ... DEFAULT DATABASE` moves,
        // so the connect names the one it starts in on every request after it. Unread, nothing is reported.
        lock.withLock {
            _serverVersion = versionText
            _serverProfile = profile
            if let reportedDatabase, !reportedDatabase.isEmpty, _currentDatabase.isEmpty {
                _currentDatabase = reportedDatabase
            }
        }

        Self.logger.debug("Connected to ClickHouse at \(self.config.host):\(self.config.port)")
    }

    /// A probe that fails leaves its half of the profile at a safe default, so the session still
    /// opens. A cancelled connect stops here rather than sending the next probe.
    private func probe(_ query: String, deadline: PluginConnectDeadline) async throws -> CHQueryResult? {
        try Task.checkCancellation()
        do {
            return try await executeRaw(query, requestTimeout: deadline.remainingSeconds())
        } catch {
            try Task.checkCancellation()
            Self.logger.error("ClickHouse capability probe failed, using defaults: \(error.localizedDescription, privacy: .private)")
            return nil
        }
    }

    func disconnect() {
        lock.lock()
        currentTask?.cancel()
        currentTask = nil
        session?.invalidateAndCancel()
        session = nil
        lock.unlock()
        exports.cancelAll()
    }

    func ping() async throws {
        _ = try await execute(query: "SELECT 1")
    }

    // MARK: - Query Execution

    func execute(query: String) async throws -> PluginQueryResult {
        try await runStatement(query, parameters: [], readOnly: nil)
    }

    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        try await runStatement(query, parameters: [], readOnly: ClickHouseReadOnlyReason(context))
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        try await runStatement(query, parameters: parameters, readOnly: nil)
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        let values = try context.parameterTypeNames.map {
            try ClickHouseTypedValue.values(parameters, typeNames: $0, server: parsedServerVersion)
        }
        return try await runStatement(
            query, parameters: values?.map(\.parameter) ?? parameters, forms: values?.map(\.sql),
            readOnly: ClickHouseReadOnlyReason(context)
        )
    }

    // A capped read-only read with no parameters is the bounded stream, which ends on the server one row past the cap.
    // Parameters ride only on the buffered request, so a read that has them is read whole and cut here.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        guard let reason = ClickHouseReadOnlyReason(context) else {
            return try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
        }
        if let cap = rowCap, cap > 0, parameters?.isEmpty ?? true {
            return try await boundedRead(query: query, rowCap: cap, readOnly: reason, byteLimit: context.resultByteLimit)
        }
        let raw = try await runStatement(query, parameters: parameters ?? [], readOnly: reason)
        guard let cap = rowCap, cap > 0, raw.rows.count > cap else { return raw }
        return PluginQueryResult(
            columns: raw.columns,
            columnTypeNames: raw.columnTypeNames,
            rows: Array(raw.rows.prefix(cap)),
            rowsAffected: raw.rowsAffected,
            timing: raw.timing,
            isTruncated: true
        )
    }

    private func runStatement(
        _ query: String,
        parameters: [PluginCellValue],
        forms: [String]? = nil,
        readOnly: ClickHouseReadOnlyReason?
    ) async throws -> PluginQueryResult {
        let startTime = Date()
        let queryId = UUID().uuidString
        let result: CHQueryResult
        if parameters.isEmpty {
            result = try await executeRaw(query, queryId: queryId, readOnly: readOnly)
        } else {
            let bound = ClickHouseParameterBinding.bind(query: query, parameters: parameters, forms: forms)
            result = try await executeRawWithParams(bound.query, params: bound.params, queryId: queryId, readOnly: readOnly)
        }
        let executionTime = Date().timeIntervalSince(startTime)

        return PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rows: result.rows,
            rowsAffected: result.affectedRows,
            timing: PluginQueryTiming(total: executionTime, server: result.serverElapsed),
            isTruncated: result.isTruncated
        )
    }

    // MARK: - DML Statement Generation

    func generateRowWrites(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>
    ) throws -> [PluginRowWrite]? {
        try generateRowWrites(
            table: table, schema: schema, columns: columns, primaryKeyColumns: primaryKeyColumns, changes: changes,
            insertedRowData: insertedRowData, deletedRowIndices: deletedRowIndices,
            insertedRowIndices: insertedRowIndices, context: PluginRowWriteContext()
        )
    }

    // The sorting key repeats, so it never names a row: every write matches the whole row (ClickHouseRowWrites).
    func generateRowWrites(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>,
        context: PluginRowWriteContext
    ) throws -> [PluginRowWrite]? {
        try ClickHouseRowWrites.writes(
            table: table,
            schema: schema,
            columns: columns,
            changes: changes,
            insertedRowData: insertedRowData,
            deletedRowIndices: deletedRowIndices,
            insertedRowIndices: insertedRowIndices,
            context: context,
            server: parsedServerVersion,
            forms: rowWriteForms
        )
    }

    private var parsedServerVersion: ClickHouseServerVersion? { serverVersion.flatMap(ClickHouseServerVersion.init) }

    // A lightweight UPDATE or DELETE when the user may not wait for a mutation: each finishes before it returns.
    private var rowWriteForms: ClickHouseRowWrites.Forms {
        ClickHouseRowWrites.Forms(
            update: { [self] table, assignments, predicate in
                rowUpdateStatement(table: table, assignments: assignments, predicate: predicate)
                    ?? "UPDATE \(table) SET \(assignments) WHERE \(predicate)"
            },
            delete: { [self] table, predicate in
                rowDeleteStatement(table: table, predicate: predicate) ?? "DELETE FROM \(table) WHERE \(predicate)"
            }
        )
    }

    // No column is filled by the server unasked, so the row goes back with every value it had.
    func generateIdentityPreservingInsert(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        rows: [[PluginCellValue]]
    ) -> [(statement: String, parameters: [PluginCellValue])]? {
        generateIdentityPreservingInsert(
            table: table, schema: schema, columns: columns, primaryKeyColumns: primaryKeyColumns, rows: rows,
            absentCells: [:], context: PluginRowWriteContext()
        )
    }

    func generateIdentityPreservingInsert(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        rows: [[PluginCellValue]],
        absentCells: [Int: Set<Int>],
        context: PluginRowWriteContext
    ) -> [(statement: String, parameters: [PluginCellValue])]? {
        let target = ClickHouseRowWrites.qualified(table: table, schema: schema)
        let matcher = ClickHouseRowWrites.RowMatcher(columns: columns, context: context, server: parsedServerVersion)
        return rows.enumerated().map { index, row in
            // The server held each of these values, so one that seems not to fit goes back as it was read.
            let write = ClickHouseRowWrites.insert(
                into: target, columns: columns, values: row, expressions: [], rowIndex: index,
                bind: { (try? matcher.typed($0, for: $1, rowIndex: index)) ?? ClickHouseTypedValue($0) }
            )
            return (write.statement, write.parameters)
        }
    }

    // A plain UPDATE needs lightweight updates enabled on the table. A mutation returns before it applies unless
    // asked to wait, and only a waited one reports a failure instead of staying queued. A user who may not wait
    // gets the plain form, which finishes before it returns or is refused.
    func rowUpdateStatement(table: String, assignments: String, predicate: String) -> String? {
        guard let wait = mutationWait else { return nil }
        return "ALTER TABLE \(table) UPDATE \(assignments) WHERE \(predicate)\(wait)"
    }

    // DELETE needs a WHERE, and a lightweight DELETE is refused on a table with projections and on Memory, where the
    // mutation works.
    func rowDeleteStatement(table: String, predicate: String?) -> String? {
        guard let predicate else { return "TRUNCATE TABLE \(table)" }
        guard let wait = mutationWait else { return nil }
        return "ALTER TABLE \(table) DELETE WHERE \(predicate)\(wait)"
    }

    private var mutationWait: String? {
        serverProfile.allows(.mutationsSync, "1") ? " SETTINGS mutations_sync = 1" : nil
    }

    func cancelQuery() throws {
        let queryId: String?
        lock.lock()
        queryId = _lastQueryId
        currentTask?.cancel()
        currentTask = nil
        lock.unlock()

        if let queryId, !queryId.isEmpty {
            killQuery(queryId: queryId)
        }
    }

    func applyQueryTimeout(_ seconds: Int) async throws {
        _queryTimeout.set(serverTimeoutSeconds: seconds)
        lock.withLock { acceptedExecutionTimeLimit = nil }
        guard seconds > 0 else { return }
        _ = try await sendStatement("SELECT 1", queryId: nil, params: nil, executionTimeLimit: seconds)
        lock.withLock { acceptedExecutionTimeLimit = seconds }
    }

    // MARK: - Database Switching

    var currentDatabase: String? {
        let database = lock.withLock { _currentDatabase }
        return database.isEmpty ? nil : database
    }

    func switchDatabase(to database: String) async throws {
        lock.withLock { _currentDatabase = database }
    }

    // MARK: - EXPLAIN

    func buildExplainQuery(_ sql: String) -> String? {
        "EXPLAIN \(sql)"
    }

    // MARK: - View Templates

    func createViewTemplate() -> String? {
        "CREATE VIEW view_name AS\nSELECT column1, column2\nFROM table_name\nWHERE condition;"
    }

    func editViewFallbackTemplate(viewName: String) -> String? {
        let quoted = quoteIdentifier(viewName)
        return "CREATE OR REPLACE VIEW \(quoted) AS\nSELECT * FROM table_name;"
    }

    // MARK: - Kill Query

    func killQuery(queryId: String) {
        lock.lock()
        let connectedSession = session
        lock.unlock()
        guard let connectedSession else { return }

        let killConfig = connectedSession.configuration
        killConfig.timeoutIntervalForRequest = 5
        let killSession = URLSession(
            configuration: killConfig,
            delegate: connectedSession.delegate,
            delegateQueue: nil
        )

        do {
            let request = try buildRequest(
                query: "KILL QUERY WHERE query_id = \(SQLQuoting.stringLiteral(queryId, escapes: .backslash))",
                database: "",
                queryId: nil,
                executionTimeLimit: nil,
                shape: .buffered(parameters: nil)
            )
            let task = killSession.dataTask(with: request) { _, _, _ in
                killSession.invalidateAndCancel()
            }
            task.resume()
        } catch {
            killSession.invalidateAndCancel()
        }
    }

    // MARK: - Streaming

    /// A bounded read is one HTTP request, and so is the unbounded `streamRows` path: the format
    /// both ask for names its columns, so neither pays a `LIMIT 0` probe to learn them. That probe
    /// appended to the statement, which a query already carrying a `LIMIT` rejects outright.
    func executeBoundedQuery(query: String, rowCap: Int) async throws -> PluginQueryResult? {
        try await boundedRead(query: query, rowCap: rowCap, readOnly: nil, byteLimit: nil)
    }

    // A context `readonly` does not cover goes back to the host as PluginKit's default sends it.
    func executeBoundedQuery(
        query: String,
        rowCap: Int,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult? {
        guard let reason = ClickHouseReadOnlyReason(context) else {
            guard !context.enforcesReadOnly, !context.readOnly, !context.readsCatalog,
                  context.allowsDestructive, context.allowsServerCode
            else { return nil }
            return try await executeBoundedQuery(query: query, rowCap: rowCap)
        }
        return try await boundedRead(query: query, rowCap: rowCap, readOnly: reason, byteLimit: context.resultByteLimit)
    }

    private func boundedRead(
        query: String,
        rowCap: Int,
        readOnly: ClickHouseReadOnlyReason?,
        byteLimit: Int?
    ) async throws -> PluginQueryResult {
        // The read runs in a task of its own, which this one's cancellation reaches only once the stream is abandoned,
        // so a Stop reaches its request through the box instead, whether or not the request exists yet.
        try Task.checkCancellation()
        let started = Date()
        let isOutputCut = OSAllocatedUnfairLock(initialState: false)
        let requestBox = PluginURLSessionTaskBox()
        let result = try await withTaskCancellationHandler {
            let stream = PluginRowStream.make { continuation, abort in
                let streamTask = Task {
                    do {
                        try await self.performBoundedStreamRows(
                            query: query,
                            rowCap: rowCap,
                            readOnly: readOnly,
                            byteLimit: byteLimit,
                            isOutputCut: isOutputCut,
                            requestBox: requestBox,
                            continuation: continuation
                        )
                    } catch {
                        continuation.finish(throwing: error)
                    }
                }
                abort.onAbort { streamTask.cancel() }
            }
            return try await PluginBoundedStream.collect(stream, rowCap: rowCap, startedAt: started)
        } onCancel: {
            requestBox.cancel()
        }
        guard isOutputCut.withLock({ $0 }) else { return result }
        return PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rows: result.rows,
            rowsAffected: result.rowsAffected,
            timing: result.timing,
            isTruncated: true
        )
    }

    private func performBoundedStreamRows(
        query: String,
        rowCap: Int,
        readOnly: ClickHouseReadOnlyReason?,
        byteLimit: Int?,
        isOutputCut: OSAllocatedUnfairLock<Bool>,
        requestBox: PluginURLSessionTaskBox,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation
    ) async throws {
        let queryId = UUID().uuidString
        let (session, database, executionTimeLimit) = try streamingContext(queryId: queryId)
        var request = try buildRequest(
            query: query,
            database: database,
            queryId: queryId,
            executionTimeLimit: executionTimeLimit,
            shape: .streamed(rowCap: rowCap),
            readOnly: readOnly != nil
        )
        request.timeoutInterval = _queryTimeout.requestTimeoutInterval
        try await killingOnCancel(queryId: queryId) {
            do {
                try await streamTabSeparatedRows(
                    request: request,
                    session: session,
                    rowLimit: min(PluginRowBatcher.defaultRowLimit, rowCap + 1),
                    boundedOutputCut: isOutputCut,
                    byteLimit: byteLimit,
                    requestBox: requestBox,
                    sink: .stream(continuation)
                )
            } catch {
                throw Self.readOnlyRefusal(error, reason: readOnly)
            }
        }
    }

    /// `TabSeparatedWithNamesAndTypes` carries the names on line one and the types on line two, so
    /// the columns arrive with the rows and survive a result holding none. It is the format the
    /// non-streaming read asks for too, which is what keeps an exported value and the same value in
    /// the grid the same text, and unlike a JSON string it can carry a byte no encoding covers.
    ///
    /// A `FORMAT` clause in the query wins over `default_format`. A bounded read shows that body as
    /// one value, as the buffered path does, and sets `boundedOutputCut` before the stream finishes
    /// so the collector reads it after the last element. An unbounded read is an export or a copy,
    /// which needs rows, so it refuses the body rather than cut it or decode it as rows.
    private func streamTabSeparatedRows(
        request: URLRequest,
        session: URLSession,
        held: HeldBackSession? = nil,
        rowLimit: Int,
        boundedOutputCut: OSAllocatedUnfairLock<Bool>? = nil,
        byteLimit: Int? = nil,
        requestBox: PluginURLSessionTaskBox? = nil,
        sink: ClickHouseRowSink
    ) async throws {
        var decoder = ClickHouseTabSeparatedRowDecoder()
        var tail = ClickHouseStreamTail()
        var otherFormatBody: Data?
        var headerSent = false
        var batch = PluginRowBatcher(rowLimit: rowLimit)
        var bytes = 0

        func sendHeader(_ header: ClickHouseTabSeparatedRowDecoder.Header) {
            guard !headerSent else { return }
            headerSent = true
            sink.yield(PluginStreamHeader(
                columns: header.columns,
                columnTypeNames: header.columnTypeNames,
                estimatedRowCount: nil
            ))
        }

        // The transfer waits on this, so a reader that falls behind holds the download instead of memory.
        func send() async throws {
            guard await sink.deliver(batch.rows) else { throw CancellationError() }
            batch.removeAll()
        }

        // Sends each batch as it fills, since one chunk can hold many batches of rows. Keeps the row that takes the
        // decoded rows past `byteLimit`, and says it came; the rest is never read.
        func take(_ rows: [PluginRow]) async throws -> Bool {
            for row in rows {
                let isFull = batch.append(row)
                if let byteLimit {
                    bytes += Self.decodedByteCount(of: row)
                    if bytes > byteLimit { return true }
                }
                if isFull { try await send() }
            }
            return false
        }

        let chunks = ClickHouseHTTPChunks(session: session, request: request, held: held, requestBox: requestBox)
        do {
            try await chunks.forEachChunk { chunk in
                try Task.checkCancellation()
                if otherFormatBody == nil,
                   let format = chunks.headerValue("X-ClickHouse-Format"),
                   format != ClickHouseResponseClassifier.requestedFormat {
                    guard boundedOutputCut != nil else {
                        throw ClickHouseError(message: String(
                            format: String(localized: "The query names its own output format, %@. Remove its FORMAT clause to read it as rows."),
                            format
                        ))
                    }
                    otherFormatBody = Data()
                }
                if otherFormatBody != nil {
                    otherFormatBody?.append(chunk)
                    if let body = otherFormatBody, body.count > Self.otherFormatByteCap {
                        throw OtherFormatBodyFull()
                    }
                    return
                }
                let rows = decoder.consume(tail.release(chunk))
                if let header = decoder.header {
                    sendHeader(header)
                }
                if try await take(rows) { throw ByteLimitReached() }
            }
        } catch is ByteLimitReached {
            if !batch.isEmpty {
                try await send()
            }
            boundedOutputCut?.withLock { $0 = true }
            sink.finish()
            return
        } catch is OtherFormatBodyFull {}

        if let otherFormatBody {
            try ClickHouseServerException.throwIfTagged(
                Array(otherFormatBody.suffix(ClickHouseStreamTail.heldByteCount)),
                tag: chunks.headerValue("X-ClickHouse-Exception-Tag")
            )
            let outcome = ClickHouseResponseClassifier.classify(headers: chunks.headers, body: otherFormatBody)
            sendHeader(ClickHouseTabSeparatedRowDecoder.Header(
                columns: outcome.columns,
                columnTypeNames: outcome.columnTypeNames
            ))
            if !outcome.rows.isEmpty {
                guard await sink.deliver(outcome.rows) else { throw CancellationError() }
            }
            boundedOutputCut?.withLock { $0 = outcome.isTruncated }
            sink.finish()
            return
        }

        let rest = try tail.finish(
            exceptionTag: chunks.headerValue("X-ClickHouse-Exception-Tag"),
            header: decoder.header
        )
        // The header goes ahead of any batch `take` sends.
        let restRows = decoder.consume(rest)
        if let header = decoder.header { sendHeader(header) }
        var stoppedAtByteLimit = try await take(restRows)
        if !stoppedAtByteLimit {
            let lastRows = decoder.finish()
            if let header = decoder.header { sendHeader(header) }
            stoppedAtByteLimit = try await take(lastRows)
        }
        sendHeader(decoder.header ?? ClickHouseTabSeparatedRowDecoder.Header(columns: [], columnTypeNames: []))
        if !batch.isEmpty {
            try await send()
        }
        if stoppedAtByteLimit {
            boundedOutputCut?.withLock { $0 = true }
        }
        sink.finish()
    }

    /// The buffered path's cap for a body in another format. Past it the classifier marks the
    /// value cut, so reading stops at the first chunk over it.
    private static let otherFormatByteCap = 1_048_576

    private struct OtherFormatBodyFull: Error {}

    private struct ByteLimitReached: Error {}

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        stream(query, readOnly: nil)
    }

    func streamRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error> {
        stream(query, readOnly: ClickHouseReadOnlyReason(context))
    }

    // An export or a copy reads every row, so the stream is bounded and what its buffer refuses goes to a spool file:
    // the download keeps the server's pace, and a reader slower than the server costs disk instead of memory. Once
    // the spool's budget is spent the download waits for the reader.
    private func stream(_ query: String, readOnly: ClickHouseReadOnlyReason?) -> AsyncThrowingStream<PluginStreamElement, Error> {
        AsyncThrowingStream(bufferingPolicy: .bufferingOldest(PluginRowStream.boundedBufferBatches)) { continuation in
            let spill = PluginRowSpill(continuation: continuation)
            let streamTask = Task {
                do {
                    try await self.performStreamRows(query: query, readOnly: readOnly, spill: spill)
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

    private func performStreamRows(
        query: String,
        readOnly: ClickHouseReadOnlyReason?,
        spill: PluginRowSpill
    ) async throws {
        let queryId = UUID().uuidString
        let (_, database, executionTimeLimit) = try streamingContext(queryId: queryId)
        var request = try buildRequest(
            query: query,
            database: database,
            queryId: queryId,
            executionTimeLimit: executionTimeLimit,
            shape: .streamed(rowCap: nil),
            readOnly: readOnly != nil
        )
        request.timeoutInterval = _queryTimeout.requestTimeoutInterval
        let requestBox = PluginURLSessionTaskBox()
        exports.add(requestBox)
        defer { exports.remove(requestBox) }
        // Made under the lock `disconnect` invalidates with: an invalidated session has no delegate left to lend.
        let held = try lock.withLock { () throws -> HeldBackSession in
            guard let session = self.session else { throw ClickHouseError.notConnected }
            return HeldBackSession(like: session)
        }
        try await killingOnCancel(queryId: queryId) {
            do {
                try await streamTabSeparatedRows(
                    request: request,
                    session: held.urlSession,
                    held: held,
                    rowLimit: PluginRowBatcher.defaultRowLimit,
                    requestBox: requestBox,
                    sink: .spill(spill)
                )
            } catch {
                throw Self.readOnlyRefusal(error, reason: readOnly)
            }
        }
    }

    private func streamingContext(
        queryId: String
    ) throws -> (session: URLSession, database: String, executionTimeLimit: Int?) {
        try lock.withLock {
            guard let session = self.session else { throw ClickHouseError.notConnected }
            _lastQueryId = queryId
            return (session, _currentDatabase, acceptedExecutionTimeLimit)
        }
    }

    // MARK: - Create Table DDL

    func generateCreateTableSQL(definition: PluginCreateTableDefinition) -> String? {
        guard !definition.columns.isEmpty else { return nil }

        let tableName = quoteIdentifier(definition.tableName)
        let parts: [String] = definition.columns.map { clickhouseColumnDefinition($0) }

        var sql = "CREATE TABLE \(tableName) (\n  " +
            parts.joined(separator: ",\n  ") +
            "\n)"

        let engine = definition.engine ?? "MergeTree()"
        sql += "\nENGINE = \(engine)"

        let pkColumns = definition.columns.filter { $0.isPrimaryKey }
        if !pkColumns.isEmpty {
            let orderCols = pkColumns.map { quoteIdentifier($0.name) }.joined(separator: ", ")
            sql += "\nORDER BY (\(orderCols))"
        } else {
            sql += "\nORDER BY tuple()"
        }

        return sql + ";"
    }

    private func clickhouseColumnDefinition(_ col: PluginColumnDefinition) -> String {
        clickhouseColumnDefinition(col, dataType: clickhouseDataType(col), value: ClickHouseColumnValue(col)?.clause)
    }

    private func clickhouseColumnDefinition(_ col: PluginColumnDefinition, dataType: String, value: String?) -> String {
        var def = "\(quoteIdentifier(col.name)) \(dataType)"
        if let value {
            def += " \(value)"
        }
        if let comment = col.comment, !comment.isEmpty {
            def += " COMMENT '\(escapeStringLiteral(comment))'"
        }
        return def
    }

    // `system.columns` spells a nullable column's type `Nullable(…)`, so a column that stops allowing NULL still carries
    // the wrapper in its type: `unwrapsNullable` takes it off.
    private func clickhouseDataType(_ col: PluginColumnDefinition, unwrapsNullable: Bool = false) -> String {
        let dataType = col.dataType
        let wrapper = "Nullable("
        let isWrapped = dataType.uppercased().hasPrefix(wrapper.uppercased()) && dataType.hasSuffix(")")
        if col.isNullable, !isWrapped {
            return "\(wrapper)\(dataType))"
        }
        if !col.isNullable, unwrapsNullable, isWrapped {
            return String(dataType.dropFirst(wrapper.count).dropLast())
        }
        return dataType
    }

    // MARK: - ALTER TABLE DDL

    func generateAddColumnSQL(table: String, column: PluginColumnDefinition) -> String? {
        "ALTER TABLE \(quoteIdentifier(table)) ADD COLUMN \(clickhouseColumnDefinition(column))"
    }

    /// The HTTP interface refuses a request that holds two statements, so each one is sent on its own.
    func generateModifyColumnStatements(
        table: String,
        schema: String?,
        oldColumn: PluginColumnDefinition,
        newColumn: PluginColumnDefinition
    ) -> [String]? {
        let tableName = quoteIdentifier(table)
        let column = quoteIdentifier(newColumn.name)
        var stmts: [String] = []
        if oldColumn.name != newColumn.name {
            stmts.append("ALTER TABLE \(tableName) RENAME COLUMN \(quoteIdentifier(oldColumn.name)) TO \(column)")
        }
        let oldComment = oldColumn.comment ?? ""
        let newComment = newColumn.comment ?? ""
        let oldValue = ClickHouseColumnValue(oldColumn)
        let newValue = ClickHouseColumnValue(newColumn)
        let dataType = clickhouseDataType(newColumn, unwrapsNullable: oldColumn.isNullable)
        // MODIFY COLUMN changes only the properties it spells out, so an omitted expression or comment stays, and one the
        // edit leaves alone is not restated: the catalog hides a secret in it, which would be written back as `[HIDDEN]`.
        var value = newValue == oldValue ? nil : newValue?.clause
        var removed = newValue == nil ? oldValue?.keyword : nil
        // There is no REMOVE EPHEMERAL, so the column passes through a DEFAULT, which can be removed.
        if removed == ClickHouseColumnValue.keyword(for: .ephemeral) {
            value = "DEFAULT defaultValueOfTypeName('\(escapeStringLiteral(dataType))')"
            removed = "DEFAULT"
        }
        if oldColumn.dataType != newColumn.dataType || oldColumn.isNullable != newColumn.isNullable
            || value != nil || (!newComment.isEmpty && oldComment != newComment) {
            let definition = clickhouseColumnDefinition(newColumn, dataType: dataType, value: value)
            stmts.append("ALTER TABLE \(tableName) MODIFY COLUMN \(definition)")
        }
        if let removed {
            stmts.append("ALTER TABLE \(tableName) MODIFY COLUMN \(column) REMOVE \(removed)")
        }
        if !oldComment.isEmpty, newComment.isEmpty {
            stmts.append("ALTER TABLE \(tableName) MODIFY COLUMN \(column) REMOVE COMMENT")
        }
        return stmts.isEmpty ? nil : stmts
    }

    func generateDropColumnSQL(table: String, columnName: String) -> String? {
        "ALTER TABLE \(quoteIdentifier(table)) DROP COLUMN \(quoteIdentifier(columnName))"
    }

    /// `ALTER TABLE … MODIFY COLUMN name type FIRST | AFTER other`.
    ///
    /// Measured against 26.8: the type is mandatory (`MODIFY COLUMN c AFTER b` is a syntax error),
    /// and naming it alone is enough. `MODIFY COLUMN` changes only the properties the statement
    /// spells out, so the default, comment, codec, TTL and the MATERIALIZED, ALIAS and EPHEMERAL
    /// kinds all survive a move, and the statement rewrites metadata without starting a mutation.
    /// Restating the full definition instead would rewrite a MATERIALIZED column as a DEFAULT one
    /// and requote every expression default.
    ///
    /// The type comes from the server rather than from the caller's definition, because it has to
    /// be the stored type down to the `Nullable(…)` wrapper and a round trip is cheaper than a
    /// column that comes back with a different type than it went in with.
    func generateColumnReorderPlan(
        table: String,
        schema: String?,
        columns: [PluginColumnDefinition],
        desiredOrder: [String]
    ) async throws -> PluginColumnReorderPlan? {
        let storedTypes = try await fetchStoredColumnTypes(table: table)
        let currentOrder = storedTypes.map(\.name)
        let statements = PluginColumnReorderPlanner
            .moves(from: currentOrder, to: desiredOrder)
            .compactMap { move -> String? in
                guard let type = storedTypes.first(where: { $0.name == move.column })?.type else { return nil }
                let position = move.afterColumn.map { "AFTER \(quoteIdentifier($0))" } ?? "FIRST"
                return "ALTER TABLE \(quoteIdentifier(table)) "
                    + "MODIFY COLUMN \(quoteIdentifier(move.column)) \(type) \(position)"
            }
        guard !statements.isEmpty else { return nil }
        return PluginColumnReorderPlan(statements: statements, cost: .metadataOnly)
    }

    private func fetchStoredColumnTypes(table: String) async throws -> [(name: String, type: String)] {
        let result = try await execute(query: """
            SELECT name, type
            FROM system.columns
            WHERE database = currentDatabase() AND table = \(Self.stringLiteral(table))
            ORDER BY position
            """)
        return result.rows.compactMap { row in
            guard let name = row[safe: 0]?.asText, let type = row[safe: 1]?.asText else { return nil }
            return (name, type)
        }
    }

    /// Nil for every index. A data skipping index is an expression, a type with its arguments and a
    /// granularity, and an index row carries none of them: it holds a column list and says `BTREE`
    /// when new or `DATA_SKIPPING` when read. A changed index is a drop and an add, and the app builds
    /// every statement before it runs one, so declining here keeps the index the table has rather than
    /// dropping it ahead of an add that could not say what the index was.
    ///
    /// Not a `schemaOperationRefusal`: that also answers for the indexes of a copied `CREATE TABLE`,
    /// which this driver leaves out of the statement, and refusing those would refuse the whole copy.
    func generateAddIndexSQL(table: String, index: PluginIndexDefinition) -> String? {
        nil
    }

    func generateDropIndexSQL(table: String, indexName: String) -> String? {
        "ALTER TABLE \(quoteIdentifier(table)) DROP INDEX \(quoteIdentifier(indexName))"
    }
}

// MARK: - TLS Delegate

nonisolated final class ClickHouseTLSDelegate: PluginRedirectRefusingDelegate, @unchecked Sendable {
    private enum Strategy {
        case systemTrust
        case skipVerify
        case verifyChain(anchor: SecCertificate, checksHostname: Bool)
    }

    private let strategy: Strategy
    private let clientCredential: URLCredential?
    // Behind a tunnel the session dials 127.0.0.1, so the certificate is checked against this name instead.
    private let serverName: String?
    private let lock = NSLock()
    private var refusal: SSLHandshakeError?

    var recordedRefusal: SSLHandshakeError? {
        lock.withLock { refusal }
    }

    private init(strategy: Strategy, clientCredential: URLCredential?, serverName: String?) {
        self.strategy = strategy
        self.clientCredential = clientCredential
        self.serverName = serverName
    }

    static func make(for ssl: SSLConfiguration, serverName: String? = nil) throws -> ClickHouseTLSDelegate? {
        guard ssl.isEnabled else { return nil }
        let strategy = try serverTrustStrategy(for: ssl)
        let clientCredential = try clientCredential(for: ssl)
        if case .systemTrust = strategy, clientCredential == nil, serverName == nil {
            return nil
        }
        return ClickHouseTLSDelegate(strategy: strategy, clientCredential: clientCredential, serverName: serverName)
    }

    private static func serverTrustStrategy(for ssl: SSLConfiguration) throws -> Strategy {
        let caPath = ssl.caCertificatePath.trimmingCharacters(in: .whitespaces)
        switch ssl.mode {
        case .disabled:
            return .systemTrust
        case .preferred, .required:
            return .skipVerify
        case .verifyIdentity:
            guard !caPath.isEmpty else { return .systemTrust }
            return try anchored(at: caPath, checksHostname: true)
        case .verifyCa:
            guard !caPath.isEmpty else { throw ClickHouseError.verifyCaNeedsCertificate }
            return try anchored(at: caPath, checksHostname: false)
        }
    }

    private static func anchored(at path: String, checksHostname: Bool) throws -> Strategy {
        guard let anchor = loadAnchor(at: path) else {
            throw ClickHouseError.unreadableCACertificate(at: path)
        }
        return .verifyChain(anchor: anchor, checksHostname: checksHostname)
    }

    private static func loadAnchor(at path: String) -> SecCertificate? {
        guard let data = try? Data(contentsOf: URL(fileURLWithPath: path)),
              let der = PEMCertificateDecoder.certificateDER(from: data) else {
            return nil
        }
        return SecCertificateCreateWithData(nil, der as CFData)
    }

    private static func clientCredential(for ssl: SSLConfiguration) throws -> URLCredential? {
        let certificatePath = ssl.clientCertificatePath.trimmingCharacters(in: .whitespaces)
        let keyPath = ssl.clientKeyPath.trimmingCharacters(in: .whitespaces)
        guard !certificatePath.isEmpty else { return nil }
        guard !keyPath.isEmpty else { throw ClickHouseError.clientCertificateNeedsKey }
        do {
            return try TLSClientIdentity.credential(
                certificateFile: URL(fileURLWithPath: certificatePath),
                privateKeyFile: URL(fileURLWithPath: keyPath)
            )
        } catch let failure as TLSClientIdentityError {
            throw ClickHouseError(message: failure.message(certificatePath: certificatePath, keyPath: keyPath))
        }
    }

    func urlSession(
        _ session: URLSession,
        didReceive challenge: URLAuthenticationChallenge,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        switch challenge.protectionSpace.authenticationMethod {
        case NSURLAuthenticationMethodServerTrust:
            answerServerTrust(challenge, completionHandler: completionHandler)
        case NSURLAuthenticationMethodClientCertificate:
            answerClientCertificate(completionHandler: completionHandler)
        default:
            completionHandler(.performDefaultHandling, nil)
        }
    }

    private func answerServerTrust(
        _ challenge: URLAuthenticationChallenge,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        guard let serverTrust = challenge.protectionSpace.serverTrust else {
            completionHandler(.performDefaultHandling, nil)
            return
        }

        switch strategy {
        case .systemTrust:
            guard let serverName else {
                completionHandler(.performDefaultHandling, nil)
                return
            }
            evaluate(serverTrust, hostname: serverName as CFString, completionHandler: completionHandler)
        case .skipVerify:
            completionHandler(.useCredential, URLCredential(trust: serverTrust))
        case .verifyChain(let anchor, let checksHostname):
            SecTrustSetAnchorCertificates(serverTrust, [anchor] as CFArray)
            let hostname = checksHostname ? (serverName ?? challenge.protectionSpace.host) as CFString : nil
            evaluate(serverTrust, hostname: hostname, completionHandler: completionHandler)
        }
    }

    private func evaluate(
        _ serverTrust: SecTrust,
        hostname: CFString?,
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        SecTrustSetPolicies(serverTrust, [SecPolicyCreateSSL(true, hostname)] as CFArray)
        var evaluationError: CFError?
        guard SecTrustEvaluateWithError(serverTrust, &evaluationError) else {
            record(Self.refusal(for: evaluationError))
            completionHandler(.cancelAuthenticationChallenge, nil)
            return
        }
        completionHandler(.useCredential, URLCredential(trust: serverTrust))
    }

    private func answerClientCertificate(
        completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
    ) {
        guard let clientCredential else {
            completionHandler(.performDefaultHandling, nil)
            return
        }
        completionHandler(.useCredential, clientCredential)
    }

    static func refusal(for error: CFError?) -> SSLHandshakeError {
        let message = error.map { CFErrorCopyDescription($0) as String } ?? ""
        guard let error, CFErrorGetCode(error) == Int(errSecHostNameMismatch) else {
            return .untrustedCertificate(serverMessage: message)
        }
        return .hostnameMismatch(serverMessage: message)
    }

    private func record(_ refused: SSLHandshakeError) {
        lock.withLock { refusal = refused }
    }
}
