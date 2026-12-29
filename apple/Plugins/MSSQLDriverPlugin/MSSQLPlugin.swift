//
//  MSSQLPlugin.swift
//  TablePro
//

import Foundation
import os
import TableProCoreTypes
import TableProKerberos
import TableProMSSQLCore
import TableProPluginKit
import TableProSQLQuoting
import TableProSQLVocabulary

// MARK: - Core ↔ Plugin Bridges

private extension MSSQLRawCell {
    var asPluginCell: PluginCellValue {
        switch self {
        case .null: return .null
        case .string(let s): return PluginCellValue.fromOptional(s)
        case .bytes(let d): return .bytes(d)
        }
    }
}

private extension MSSQLRawResult {
    // Each read row is let go once it is converted, so a buffered result is never held twice at the hand-off.
    consuming func toPluginResult(executionTime: TimeInterval) -> PluginQueryResult {
        let columns = columns
        let affectedRows = affectedRows
        let isTruncated = isTruncated
        let note = resultSetsNotShownNote
        let variantTypes = variantTypes
        var source = (consume self).rows
        var rows: [[PluginCellValue]] = []
        rows.reserveCapacity(source.count)
        for index in source.indices {
            rows.append(source[index].map(\.asPluginCell))
            source[index] = []
        }
        var result = PluginQueryResult(
            columns: columns.map { $0.name },
            columnTypeNames: columns.map { $0.type.canonicalName },
            rows: rows,
            rowsAffected: affectedRows,
            executionTime: executionTime,
            isTruncated: isTruncated,
            statusMessage: note
        )
        result.valueTypes = variantTypes.isEmpty ? nil : variantTypes
        return result
    }

    /// A statement run on its own returns one result, so T-SQL written without semicolons, where several statements
    /// read as one, shows only the first of what it returned. The note says so rather than letting the rest vanish.
    private var resultSetsNotShownNote: String? {
        mssqlResultSetsNotShownNote(resultSetsNotShown)
    }
}

// Shared by the row path and the sink path, so the note's text lives once.
private func mssqlResultSetsNotShownNote(_ notShown: Int) -> String? {
    guard notShown > 0 else { return nil }
    return String(
        format: String(
            localized: "Showing the first of %d result sets. End each statement with a semicolon to see every result."
        ),
        notShown + 1
    )
}

private extension MSSQLBatchReadout {
    consuming func toPluginBatchResult(
        executionTime: TimeInterval,
        binding: MSSQLParameterBatch.BoundBatch?
    ) -> PluginBatchResult {
        let rowsAffected = rowsAffected
        let errors = errors.map { $0.pluginBatchError(binding: binding) } + [errorsNotKeptNotice].compactMap { $0 }
        let resultSetsReadPast = resultSetsReadPast
        var sets = (consume self).resultSets
        var converted: [PluginQueryResult] = []
        converted.reserveCapacity(sets.count)
        for index in sets.indices {
            let set = sets[index]
            sets[index] = MSSQLRawResult(columns: [], rows: [], affectedRows: 0, isTruncated: false)
            converted.append((consume set).toPluginResult(executionTime: 0))
        }
        return PluginBatchResult(
            resultSets: converted,
            rowsAffected: rowsAffected,
            errors: errors,
            discardedResultSetCount: resultSetsReadPast,
            executionTime: executionTime
        )
    }

    /// The errors a read counted without keeping, as one last error that says how many there were, so a loop that
    /// failed on every pass does not read as having failed only as often as the read kept.
    private var errorsNotKeptNotice: PluginBatchError? {
        guard errorsNotKept > 0 else { return nil }
        return PluginBatchError(
            message: String(format: String(localized: "%d more errors were not kept."), errorsNotKept),
            code: nil,
            line: nil,
            procedure: nil,
            precedingResultSetCount: resultSets.count
        )
    }
}

private extension MSSQLPlacedError {
    /// A line inside a procedure counts from the procedure's own start, which the binding never moved.
    func pluginBatchError(binding: MSSQLParameterBatch.BoundBatch?) -> PluginBatchError {
        let procedure = message.procedure.isEmpty ? nil : message.procedure
        let reported = message.line > 0 ? message.line : nil
        let line = reported.map { line in
            guard procedure == nil, let binding else { return line }
            return binding.batchLine(forReportedLine: line)
        }
        return PluginBatchError(
            message: message.text,
            code: message.number,
            line: line,
            procedure: procedure,
            precedingResultSetCount: precedingResultSetCount
        )
    }
}

private extension MSSQLPluginError {
    init(coreError: MSSQLCoreError) {
        switch coreError {
        case .notConnected:
            self = .notConnected
        case .connectionFailed(let m):
            self = .connectionFailed(m)
        case .queryFailed(let m):
            self = .queryFailed(m)
        case .cancelled:
            self = .queryFailed(String(localized: "Query was cancelled"))
        case .tlsHandshakeFailed(_, let serverMessage):
            self = .connectionFailed(String(format: String(localized: "TLS: %@"), serverMessage))
        case let .kerberosAuthFailed(kind, serverMessage):
            self = .connectionFailed(MSSQLKerberosMessage.describe(kind: kind, serverMessage: serverMessage))
        case .connectionTimedOut:
            self = .connectionFailed(coreError.localizedDescription)
        }
    }
}

private extension MSSQLTLSFailureKind {
    func sslHandshakeError(serverMessage: String) -> SSLHandshakeError {
        switch self {
        case .serverRejectedPlaintext: return .serverRejectedPlaintext(serverMessage: serverMessage)
        case .serverRequiresPlaintext: return .serverRequiresPlaintext(serverMessage: serverMessage)
        case .untrustedCertificate: return .untrustedCertificate(serverMessage: serverMessage)
        case .hostnameMismatch: return .hostnameMismatch(serverMessage: serverMessage)
        case .clientCertRequired: return .clientCertRequired(serverMessage: serverMessage)
        case .cipherMismatch: return .cipherMismatch(serverMessage: serverMessage)
        }
    }
}

final class MSSQLPlugin: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "MSSQL Driver"
    static let pluginVersion = "1.1.0"
    static let pluginDescription = "Microsoft SQL Server support via FreeTDS db-lib"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "SQL Server"

    static let supportsRenameTable = true
    static let databaseDisplayName = "SQL Server"
    static let iconName = "mssql-icon"
    static let defaultPort = 1_433
    // FreeTDS checks the hostname only against the host it dials, so Verify Identity cannot pass through a forward.
    static let sslModesThroughTunnel: [SSLMode] = [.disabled, .preferred, .required, .verifyCa]
    static let additionalConnectionFields: [ConnectionField] = [
        ConnectionField(
            id: MSSQLConnectionOptions.AdditionalFieldKey.authMethod,
            label: String(localized: "Authentication"),
            defaultValue: "sql",
            fieldType: .dropdown(options: [
                .init(value: "sql", label: "SQL Server Authentication"),
                .init(value: "windows", label: "Windows Authentication (Kerberos)"),
                .init(value: "entra", label: String(localized: "Microsoft Entra ID"))
            ]),
            section: .authentication
        ),
        ConnectionField(
            id: MSSQLKerberosField.principal,
            label: String(localized: "Kerberos Principal"),
            placeholder: "user@REALM.COM",
            section: .authentication,
            visibleWhen: FieldVisibilityRule(
                fieldId: MSSQLConnectionOptions.AdditionalFieldKey.authMethod,
                values: ["windows"]
            )
        ).withHidesUsername(true),
        ConnectionField(
            id: MSSQLKerberosField.password,
            label: String(localized: "Password"),
            fieldType: .secure,
            section: .authentication,
            hidesPassword: true,
            visibleWhen: FieldVisibilityRule(
                fieldId: MSSQLConnectionOptions.AdditionalFieldKey.authMethod,
                values: ["windows"]
            )
        ),
        ConnectionField(id: "mssqlSchema", label: "Schema", placeholder: "dbo", defaultValue: "dbo")
    ] + EntraAuthFields.browserOrToken(
        gatedBy: MSSQLConnectionOptions.AdditionalFieldKey.authMethod,
        value: MSSQLAuthMethod.entra.rawValue
    )

    // MARK: - UI/Capability Metadata

    static let supportsSchemaSwitching = true
    // The server resolves an unqualified name through the login's default schema, whatever the browsed one is.
    static let schemaSwitchScopesUnqualifiedNames = false
    static let urlSchemes: [String] = ["sqlserver", "mssql"]
    static let postConnectActions: [PostConnectAction] = [.selectDatabaseFromLastSession, .selectSchemaFromLastSession]
    static let brandColorHex = "#E34517"
    static let systemDatabaseNames: [String] = ["master", "tempdb", "model", "msdb"]
    static let defaultSchemaName = "dbo"
    static let databaseGroupingStrategy: GroupingStrategy = .bySchema
    static let columnTypesByCategory: [String: [String]] = [
        "Integer": ["TINYINT", "SMALLINT", "INT", "BIGINT"],
        "Float": ["FLOAT", "REAL", "DECIMAL", "NUMERIC", "MONEY", "SMALLMONEY"],
        "String": ["CHAR", "VARCHAR", "TEXT", "NCHAR", "NVARCHAR", "NTEXT"],
        "Date": ["DATE", "TIME", "DATETIME", "DATETIME2", "SMALLDATETIME", "DATETIMEOFFSET"],
        "Binary": ["BINARY", "VARBINARY", "IMAGE"],
        "Boolean": ["BIT"],
        "XML": ["XML"],
        "UUID": ["UNIQUEIDENTIFIER"],
        "Spatial": ["GEOMETRY", "GEOGRAPHY"],
        "Other": ["SQL_VARIANT", "TIMESTAMP", "ROWVERSION", "CURSOR", "TABLE", "HIERARCHYID"]
    ]

    static let sqlDialect: SQLDialectDescriptor? = SQLDialectDescriptor(
        identifierQuote: "[",
        keywords: [
            "SELECT", "FROM", "WHERE", "JOIN", "INNER", "LEFT", "RIGHT", "OUTER", "CROSS", "FULL",
            "ON", "USING", "AND", "OR", "NOT", "IN", "LIKE", "BETWEEN", "AS",
            "ORDER", "BY", "GROUP", "HAVING", "TOP", "OFFSET", "FETCH", "NEXT", "ROWS", "ONLY",
            "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE",
            "CREATE", "ALTER", "DROP", "TABLE", "INDEX", "VIEW", "DATABASE", "SCHEMA",
            "PRIMARY", "KEY", "FOREIGN", "REFERENCES", "UNIQUE", "CONSTRAINT",
            "ADD", "COLUMN", "RENAME", "EXEC",
            "NULL", "IS", "ASC", "DESC", "DISTINCT", "ALL", "ANY", "SOME",
            "IDENTITY", "NOLOCK", "WITH", "ROWCOUNT", "NEWID",
            "CASE", "WHEN", "THEN", "ELSE", "END", "COALESCE", "NULLIF", "IIF",
            "UNION", "INTERSECT", "EXCEPT",
            "DECLARE", "BEGIN", "COMMIT", "ROLLBACK", "TRANSACTION",
            "PRINT", "GO", "EXECUTE",
            "OVER", "PARTITION", "ROW_NUMBER", "RANK", "DENSE_RANK",
            "RETURNING", "OUTPUT", "INSERTED", "DELETED"
        ],
        functions: SQLEngineVocabulary.sqlServer.functions,
        dataTypes: SQLEngineVocabulary.sqlServer.dataTypes,
        tableOptions: SQLEngineVocabulary.sqlServer.tableOptions,
        regexSyntax: .unsupported,
        booleanLiteralStyle: .numeric,
        likeEscapeStyle: .explicit,
        paginationStyle: .offsetFetch,
        autoLimitStyle: .top,
        caseSensitivityStyle: .collationDefined,
        operators: SQLEngineVocabulary.sqlServer.operators.compactMap(SQLOperatorDescriptor.init(vocabulary:)),
        textCastTypeName: nil,
        functionNamesAreCaseInsensitive: SQLEngineVocabulary.sqlServer.functionNamesAreCaseInsensitive,
        typeNamesAreCaseInsensitive: true
    )

    static let supportsDropDatabase = true
    static let supportsDropSchema = true
    // DROP and TRUNCATE refuse a referenced table even with its constraints set to NOCHECK, and no session
    // setting suspends the checks, so the option would add no statement.
    static let supportsForeignKeyDisable = false
    static let supportsTriggers = true
    static let supportsRoutines = true
    static let supportsUserDefinedTypeBrowse = true
    static let supportsDatabaseTriggerBrowse = true
    static let supportsTriggerEditing = true
    static let supportsCheckConstraints = true
    static let supportsCheckConstraintEditing = true
    static let supportsGeneratedColumns = false
    static let explainVariants: [ExplainVariant] = [
        .driverPlan(
            id: MSSQLShowplan.estimated.variantId,
            label: String(localized: "Estimated Plan"),
            format: .sqlServerShowplanXML,
            runsStatement: false
        ),
        .driverPlan(
            id: MSSQLShowplan.actual.variantId,
            label: String(localized: "Actual Plan"),
            format: .sqlServerShowplanXML,
            runsStatement: true
        )
    ]

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        MSSQLPluginDriver(config: config)
    }
}

private extension SQLOperatorDescriptor {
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

// MARK: - MSSQL Plugin Driver

final class MSSQLPluginDriver: PluginDatabaseDriver, @unchecked Sendable {
    private let config: DriverConnectionConfig
    var freeTDSConn: FreeTDSConnection?
    var currentSchemaName: String
    private var _serverVersion: String?
    // Written by `connect()` and read on the main thread.
    private let identityState = OSAllocatedUnfairLock<PluginServerIdentity?>(initialState: nil)
    let principalState = OSAllocatedUnfairLock(initialState: MSSQLPrincipalState())

    private static let logger = Logger(subsystem: "com.TablePro", category: "MSSQLPluginDriver")

    private static let kerberosResolveQueue = DispatchQueue(
        label: "com.TablePro.mssql.kerberos-resolve",
        qos: .userInitiated
    )
    private static let kerberosResolveTimeoutSeconds = 5

    private struct KerberosRealmResolutionTimeout: Error {}

    var currentSchema: String? { currentSchemaName }
    var serverVersion: String? { _serverVersion }
    var serverIdentity: PluginServerIdentity? { identityState.withLock { $0 } }
    var supportsSchemas: Bool { true }
    var supportsTransactions: Bool { true }

    var capabilities: PluginCapabilities {
        [
            .parameterizedQueries,
            .transactions,
            .alterTableDDL,
            .multiSchema,
            .cancelQuery,
            .batchExecute,
            .schemaCompare,
            .dataCompare,
            .resultSetBatches,
            .cellExpressions,
            .uuidCellText,
            .userManagement,
            .temporaryTables,
            .columnDefaultMarks,
        ]
    }

    func quoteIdentifier(_ name: String) -> String {
        SQLQuoting.identifier(name, quote: .bracket)
    }

    // MARK: - View Templates

    private var hasCreateOrAlter: Bool {
        MSSQLServerBanner.server(from: serverVersion)?.hasCreateOrAlter ?? false
    }

    func createViewTemplate() -> String? {
        if hasCreateOrAlter {
            return "CREATE OR ALTER VIEW view_name AS\nSELECT column1, column2\nFROM table_name\nWHERE condition;"
        }
        return "CREATE VIEW view_name AS\nSELECT column1, column2\nFROM table_name\nWHERE condition;"
    }

    func editViewFallbackTemplate(viewName: String) -> String? {
        MSSQLObjectQueries.editViewTemplate(
            schema: effectiveSchema(nil),
            view: viewName,
            createOrAlter: hasCreateOrAlter
        )
    }

    func castColumnToText(_ column: String) -> String {
        "CAST(\(column) AS NVARCHAR(MAX))"
    }

    init(config: DriverConnectionConfig) {
        self.config = config
        self.currentSchemaName = config.additionalFields["mssqlSchema"].flatMap { $0.isEmpty ? nil : $0 } ?? "dbo"
    }

    // MARK: - Connection

    func connect() async throws {
        let authMethod = MSSQLConnectionOptions.authMethod(from: config.additionalFields)
        let deadline = MSSQLConnectDeadline(
            timeoutMilliseconds: MSSQLConnectionOptions.connectTimeoutMilliseconds(from: config.additionalFields)
        )
        let conn: FreeTDSConnection
        do {
            let server = try await MSSQLBrowser.standard.endpoint(
                host: config.host,
                port: config.port,
                withinMilliseconds: deadline.remainingMilliseconds
            )
            let kerberosCachePath = try await acquireKerberosTicketIfNeeded(
                authMethod: authMethod,
                deadline: deadline
            )
            var connectionOwnsKerberosCache = false
            defer {
                if !connectionOwnsKerberosCache, let kerberosCachePath {
                    try? FileManager.default.removeItem(atPath: kerberosCachePath)
                }
            }
            let kerberosServicePrincipal = try await resolveKerberosServicePrincipal(
                of: server,
                authMethod: authMethod,
                deadline: deadline
            )
            let fedAuthToken = try await resolveEntraTokenIfNeeded(authMethod: authMethod)
            let remainingMilliseconds = try remainingConnectTimeout(deadline, authMethod: authMethod)
            var options = MSSQLConnectionOptions(
                host: server.host,
                port: server.port,
                user: config.username,
                password: config.password,
                database: config.database,
                schema: currentSchemaName,
                encryptionLevel: MSSQLSSLMapping.encryptionLevel(for: config.ssl.mode),
                certificateVerification: MSSQLSSLMapping.certificateVerification(for: config.ssl.mode),
                loginTimeoutSeconds: max(1, (remainingMilliseconds + 999) / 1_000),
                authMethod: authMethod,
                kerberosCachePath: kerberosCachePath,
                kerberosServicePrincipal: kerberosServicePrincipal
            )
            options.caCertificatePath = config.ssl.caCertificatePath
            options.fedAuthToken = fedAuthToken
            conn = FreeTDSConnection(options: options, connectTimeoutMilliseconds: remainingMilliseconds)
            connectionOwnsKerberosCache = true
            try await conn.connect()
        } catch let error as MSSQLInstanceLookupError {
            throw MSSQLPluginError.connectionFailed(error.localizedDescription)
        } catch let error as MSSQLCoreError {
            switch error {
            case let .tlsHandshakeFailed(kind, serverMessage):
                throw kind.sslHandshakeError(serverMessage: serverMessage)
            case let .kerberosAuthFailed(kind, serverMessage):
                throw MSSQLPluginError.connectionFailed(
                    MSSQLKerberosMessage.describe(kind: kind, serverMessage: serverMessage)
                )
            default:
                throw MSSQLPluginError(coreError: error)
            }
        }
        self.freeTDSConn = conn

        let answer = await readSessionAnswer()
        if let serverSchema = answer[safe: 3]?.asText, !serverSchema.isEmpty {
            currentSchemaName = serverSchema
        } else {
            Self.logger.warning("SCHEMA_NAME() returned no value; keeping \(self.currentSchemaName, privacy: .private(mask: .hash))")
        }

        let formSchema = config.additionalFields["mssqlSchema"]
        if let formSchema, !formSchema.isEmpty, formSchema != currentSchemaName {
            currentSchemaName = formSchema
        }

        recordServerProduct(answer)
    }

    // The columns of `MSSQLServerProduct.query`. A server that refuses SERVERPROPERTY still answers `@@VERSION`, which
    // the version gates need, and the schema.
    private func readSessionAnswer() async -> [PluginCellValue] {
        if let answer = try? await executeInternal(MSSQLServerProduct.query).rows.first { return answer }
        let banner = try? await executeInternal(MSSQLSchemaQueries.serverVersion).rows.first?.first
        let schema = try? await executeInternal(MSSQLSchemaQueries.currentSchema).rows.first?.first
        return [banner ?? .null, .null, .null, schema ?? .null]
    }

    private func recordServerProduct(_ row: [PluginCellValue]) {
        guard let banner = row.first?.asText else { return }
        let reported = MSSQLServerBanner.displayText(from: banner)
        _serverVersion = reported
        let version = MSSQLServerProduct.version(productVersion: row[safe: 1]?.asText, banner: banner)
        identityState.withLock {
            $0 = PluginServerIdentity(
                product: MSSQLServerProduct.name(engineEdition: row[safe: 2]?.asText),
                version: version,
                report: reported == version ? nil : reported
            )
        }
    }

    private func resolveKerberosServicePrincipal(
        of server: (host: String, port: Int),
        authMethod: MSSQLAuthMethod,
        deadline: MSSQLConnectDeadline
    ) async throws -> String? {
        guard authMethod == .windows else { return nil }
        let tunneledHost = config.tunneledServerName
        let host = tunneledHost ?? server.host
        let port = tunneledHost == nil
            ? server.port
            : config.additionalFields["preTunnelPort"].flatMap { Int($0) } ?? config.port
        let fallback = tunneledHost == nil ? nil : MSSQLKerberosSPN.unrealmed(host: host, port: port)
        let timeoutMilliseconds = try remainingConnectTimeout(deadline, authMethod: authMethod)
        do {
            return try await runCancellableBlocking(
                on: Self.kerberosResolveQueue,
                deadline: .milliseconds(min(Self.kerberosResolveTimeoutSeconds * 1_000, timeoutMilliseconds)),
                timeoutError: { KerberosRealmResolutionTimeout() },
                work: {
                    MSSQLKerberosRealmResolver.canonicalService(forHost: host)
                        .flatMap { MSSQLKerberosSPN.build(host: $0.host, port: port, realm: $0.realm) }
                        ?? fallback
                }
            )
        } catch is KerberosRealmResolutionTimeout {
            if deadline.remainingMilliseconds == 0 {
                throw MSSQLCoreError.connectionTimedOut(isKerberos: true)
            }
            Self.logger.warning("Kerberos realm resolution timed out; using the default service principal")
            return fallback
        }
    }

    /// `EntraOAuthError` deliberately escapes unwrapped. The connection form checks for it to
    /// offer a browser sign-in, and wrapping it in a plugin error would erase that.
    private func resolveEntraTokenIfNeeded(authMethod: MSSQLAuthMethod) async throws -> String? {
        guard authMethod == .entra else { return nil }
        guard EntraSignInMethod(fields: config.additionalFields) == .browser else {
            return try MSSQLAccessToken.validated(config.password)
        }
        return try await EntraCredentialResolver.shared.accessToken(
            fields: config.additionalFields,
            session: MSSQLEntraConnectSession.shared
        )
    }

    private func acquireKerberosTicketIfNeeded(
        authMethod: MSSQLAuthMethod,
        deadline: MSSQLConnectDeadline
    ) async throws -> String? {
        guard authMethod == .windows else { return nil }
        let principal = (config.additionalFields[MSSQLKerberosField.principal] ?? "")
            .trimmingCharacters(in: .whitespaces)
        let password = config.additionalFields[MSSQLKerberosField.password] ?? ""
        guard !principal.isEmpty, !password.isEmpty else { return nil }
        do {
            return try await KerberosTicket.acquire(
                principal: principal,
                password: password,
                timeoutMilliseconds: try remainingConnectTimeout(deadline, authMethod: authMethod),
                timeoutError: { MSSQLCoreError.connectionTimedOut(isKerberos: true) }
            )
        } catch KerberosTicketError.rejected(let kind, let message) {
            throw MSSQLCoreError.kerberosAuthFailed(kind: kind, serverMessage: message)
        }
    }

    private func remainingConnectTimeout(
        _ deadline: MSSQLConnectDeadline,
        authMethod: MSSQLAuthMethod
    ) throws -> Int {
        let milliseconds = deadline.remainingMilliseconds
        guard milliseconds > 0 else {
            throw MSSQLCoreError.connectionTimedOut(isKerberos: authMethod == .windows)
        }
        return milliseconds
    }

    private func executeInternal(_ query: String) async throws -> PluginQueryResult {
        guard let conn = freeTDSConn else {
            throw MSSQLPluginError.notConnected
        }
        let startTime = Date()
        do {
            return try await conn.executeQuery(query).toPluginResult(executionTime: Date().timeIntervalSince(startTime))
        } catch let error as MSSQLCoreError {
            throw MSSQLPluginError(coreError: error)
        }
    }

    func disconnect() {
        freeTDSConn?.disconnect()
        freeTDSConn = nil
    }

    func ping() async throws {
        _ = try await execute(query: "SELECT 1")
    }

    // MARK: - Transaction Management

    func beginTransaction() async throws {
        _ = try await execute(query: MSSQLSessionTransaction.begin)
    }

    // executeInternal rather than execute, so the app's query cancellation and history never see the probe.
    func sessionTransactionState() async -> PluginSessionTransactionState {
        guard let result = try? await executeInternal(MSSQLSessionTransaction.probe) else { return .unknown }
        let row = result.rows.first
        let state = MSSQLSessionTransaction.state(
            tranCount: row?.first?.asText,
            transactionState: row?.dropFirst().first?.asText
        )
        switch state {
        case .idle: return .idle
        case .open: return .inTransaction
        case .uncommittable: return .abortedTransaction
        case nil: return .unknown
        }
    }

    // MARK: - Query Execution

    func execute(query: String) async throws -> PluginQueryResult {
        try await executeInternal(query)
    }

    // MARK: - DML Statement Generation

    func generateStatements(
        table: String,
        columns: [String],
        primaryKeyColumns: [String],
        changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>
    ) -> [(statement: String, parameters: [PluginCellValue])]? {
        generateStatements(
            table: table, schema: nil, columns: columns, primaryKeyColumns: primaryKeyColumns,
            changes: changes, insertedRowData: insertedRowData,
            deletedRowIndices: deletedRowIndices, insertedRowIndices: insertedRowIndices
        )
    }

    func generateStatements(
        table: String,
        schema: String?,
        columns: [String],
        primaryKeyColumns: [String],
        changes: [PluginRowChange],
        insertedRowData: [Int: [PluginCellValue]],
        deletedRowIndices: Set<Int>,
        insertedRowIndices: Set<Int>
    ) -> [(statement: String, parameters: [PluginCellValue])]? {
        let generator = MSSQLStatementGenerator(
            qualifiedTable: MSSQLSchemaQueries.qualifiedName(schema: schema, table: table),
            columns: columns,
            primaryKeyColumns: primaryKeyColumns
        )
        let statements = generator.statements(
            for: changes,
            insertedRowData: insertedRowData,
            deletedRowIndices: deletedRowIndices,
            insertedRowIndices: insertedRowIndices
        )
        return statements.isEmpty ? nil : statements
    }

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
        var generator = MSSQLStatementGenerator(
            qualifiedTable: MSSQLSchemaQueries.qualifiedName(schema: schema, table: table),
            columns: columns,
            primaryKeyColumns: primaryKeyColumns
        )
        generator.context = context
        let writes = try generator.rowWrites(
            for: changes,
            insertedRowData: insertedRowData,
            deletedRowIndices: deletedRowIndices,
            insertedRowIndices: insertedRowIndices
        )
        return writes.isEmpty ? nil : writes
    }

    // MARK: - Streaming

    func executeBoundedQuery(query: String, rowCap: Int) async throws -> PluginQueryResult? {
        try await boundedRead(query: query, rowCap: rowCap)
    }

    // An external read ends the request where its cap or byte limit is reached, as the bounded read does, instead of
    // reading up to the emergency ceiling and cutting here.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        if let byteLimit = context.resultByteLimit {
            return try await PluginParameterBinder.withHostContext(context) {
                try await boundedRead(
                    query: Self.userStatementText(query: query, parameters: parameters),
                    rowCap: rowCap.flatMap { $0 > 0 ? $0 : nil } ?? PluginRowLimits.emergencyMax,
                    byteLimit: byteLimit
                )
            }
        }
        guard context.readOnly, context.origin == .external, parameters?.isEmpty ?? true, let cap = rowCap, cap > 0 else {
            return try await PluginParameterBinder.withHostContext(context) {
                try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters)
            }
        }
        return try await boundedRead(query: query, rowCap: cap)
    }

    private func boundedRead(query: String, rowCap: Int, byteLimit: Int? = nil) async throws -> PluginQueryResult {
        guard let conn = freeTDSConn else {
            throw MSSQLPluginError.notConnected
        }
        let startTime = Date()
        do {
            return try await conn.executeQuery(query, rowCap: rowCap, byteLimit: byteLimit)
                .toPluginResult(executionTime: Date().timeIntervalSince(startTime))
        } catch let error as MSSQLCoreError {
            throw MSSQLPluginError(coreError: error)
        }
    }

    var providesColumnBatchSink: Bool { true }

    // The #4523 sink read: each cell goes straight into the store, no `[[MSSQLRawCell]]` and no `[[PluginCellValue]]`.
    // The branch follows the row path's host routing, so the shown rows, their order and the truncation flag match byte
    // for byte: a capped read with no parameters is the bounded read the grid takes (`fetchBoundedQueryData`); every
    // other read takes the whole first result set and the sink keeps its first `rowCap` rows, as the row path reads to
    // the end then trims.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext,
        into sink: PluginColumnBatchSink
    ) async throws -> PluginSinkedResult {
        guard let conn = freeTDSConn else {
            throw MSSQLPluginError.notConnected
        }
        let hasParameters = !(parameters?.isEmpty ?? true)
        let startTime = Date()
        do {
            if !hasParameters, let cap = rowCap, cap > 0 {
                let readout = try await conn.executeBoundedQuery(query, rowCap: cap, into: sink)
                return sinkedResult(readout, executionTime: Date().timeIntervalSince(startTime))
            }
            return try await PluginParameterBinder.withHostContext(context) {
                let statement = Self.userStatementText(query: query, parameters: parameters)
                let displayCap = rowCap.flatMap { $0 > 0 ? $0 : nil }
                let readout = try await conn.executeQuery(statement, displayCap: displayCap, into: sink)
                return sinkedResult(readout, executionTime: Date().timeIntervalSince(startTime))
            }
        } catch let error as MSSQLCoreError {
            throw MSSQLPluginError(coreError: error)
        }
    }

    private func sinkedResult(_ readout: MSSQLSinkReadout, executionTime: TimeInterval) -> PluginSinkedResult {
        var result = PluginSinkedResult(
            columns: readout.columns.map(\.name),
            columnTypeNames: readout.columns.map { $0.type.canonicalName },
            rowsAffected: readout.rowsAffected,
            timing: PluginQueryTiming(total: executionTime),
            isTruncated: readout.isTruncated,
            statusMessage: mssqlResultSetsNotShownNote(readout.resultSetsNotShown)
        )
        result.valueTypes = readout.variantTypes.isEmpty ? nil : readout.variantTypes
        return result
    }

    // The statement the row path runs: the query as written, or sp_executesql when parameters ride with it, as
    // executeParameterized builds it.
    private static func userStatementText(query: String, parameters: [PluginCellValue]?) -> String {
        guard let parameters, !parameters.isEmpty else { return query }
        let statement = MSSQLParameterBatch.spExecuteSql(query: query, parameters: parameters.map(Self.parameter))
        return statement.isEmpty ? query : statement.executeSqlText
    }

    func executeBatch(query: String, rowCap: Int?, parameters: [PluginCellValue]?) async throws -> PluginBatchResult? {
        try await runBatch(query: query, rowCap: rowCap, parameters: parameters, byteLimit: nil)
    }

    func executeBatch(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginBatchResult? {
        try await runBatch(query: query, rowCap: rowCap, parameters: parameters, byteLimit: context.resultByteLimit)
    }

    private func runBatch(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        byteLimit: Int?
    ) async throws -> PluginBatchResult? {
        guard let conn = freeTDSConn else {
            throw MSSQLPluginError.notConnected
        }
        let binding = parameters.flatMap { values in
            MSSQLParameterBatch.boundBatch(query: query, parameters: values.map(Self.parameter))
        }
        let startTime = Date()
        do {
            return try await conn.executeBatch(
                binding?.text ?? query,
                rowCap: rowCap,
                countsToSkip: binding?.prependedStatementCount ?? 0,
                byteLimit: byteLimit
            )
            .toPluginBatchResult(executionTime: Date().timeIntervalSince(startTime), binding: binding)
        } catch let error as MSSQLCoreError {
            throw MSSQLPluginError(coreError: error)
        }
    }

    func explainPlan(statement: String, variantId: String) async throws -> PluginQueryResult {
        guard let showplan = MSSQLShowplan(rawValue: variantId) else {
            throw PluginDriverUnsupportedOperation.explainPlan
        }
        guard let conn = freeTDSConn else {
            throw MSSQLPluginError.notConnected
        }
        let startTime = Date()
        do {
            let readout = try await conn.executeShowplan(statement, showplan: showplan)
            let documents = try showplan.planDocuments(in: readout)
            return PluginQueryResult(
                columns: [MSSQLShowplan.planColumnName],
                columnTypeNames: ["XML"],
                rows: documents.map { [.text($0)] },
                rowsAffected: 0,
                executionTime: Date().timeIntervalSince(startTime)
            )
        } catch let error as MSSQLCoreError {
            throw MSSQLPluginError(coreError: error)
        }
    }

    func fetchServerOutput() async throws -> PluginServerOutput {
        guard let conn = freeTDSConn else { return .none }
        let output = try await conn.takeServerOutput()
        return PluginServerOutput(lines: output.lines, isTruncated: output.isTruncated)
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        streamRows(query: query, context: PluginStatementContext())
    }

    func streamRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error> {
        guard let conn = freeTDSConn else {
            return AsyncThrowingStream { $0.finish(throwing: MSSQLPluginError.notConnected) }
        }
        return PluginRowStream.makeBounded { continuation, abort in
            let streamTask = Task {
                let coreStream = AsyncThrowingStream<MSSQLStreamElement, Error>(
                    bufferingPolicy: .bufferingOldest(PluginRowStream.boundedBufferBatches)
                ) { coreContinuation in
                    /// A plain `Task {}` inherits context but is not a child, so cancelling the
                    /// outer task never reaches this one. The abort closure is what does.
                    Task {
                        do {
                            try await conn.streamQuery(
                                query,
                                addsVariantTypes: context.addsValueTypeColumns,
                                isAborted: { abort.isAborted },
                                continuation: coreContinuation
                            )
                        } catch let error as MSSQLCoreError {
                            coreContinuation.finish(throwing: MSSQLPluginError(coreError: error))
                        } catch {
                            coreContinuation.finish(throwing: error)
                        }
                    }
                }
                do {
                    for try await element in coreStream {
                        let delivered: Bool
                        switch element {
                        case .header(let columns, let variantTypes):
                            var header = PluginStreamHeader(
                                columns: columns.map { $0.name },
                                columnTypeNames: columns.map { $0.type.canonicalName },
                                estimatedRowCount: nil
                            )
                            header.valueTypeColumns = variantTypes.isEmpty ? nil : variantTypes
                            delivered = await PluginRowStream.deliver(.header(header), to: continuation)
                        case .rows(let batch):
                            let pluginRows: [PluginRow] = batch.map { row in
                                row.map { $0.asPluginCell }
                            }
                            delivered = await PluginRowStream.deliver(.rows(pluginRows), to: continuation)
                        case .affectedRows:
                            delivered = true
                        }
                        guard delivered else { break }
                    }
                    continuation.finish()
                } catch let error as MSSQLCoreError {
                    continuation.finish(throwing: MSSQLPluginError(coreError: error))
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            abort.onAbort { streamTask.cancel() }
        }
    }

    func cancelQuery() throws {
        freeTDSConn?.cancelCurrentQuery()
    }

    func applyQueryTimeout(_ seconds: Int) async throws {
        let ms = seconds > 0 ? PluginQueryTimeout.milliseconds(seconds) : -1
        _ = try await execute(query: "SET LOCK_TIMEOUT \(ms)")
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        try await executeParameterized(query: query, parameters: parameters, context: PluginStatementContext())
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        let statement = try MSSQLParameterBatch.spExecuteSql(
            query: query, parameters: parameters.map(Self.parameter), typeNames: context.parameterTypeNames
        )
        return try await execute(query: statement.isEmpty ? query : statement.executeSqlText)
    }

    func fetchApproximateRowCount(table: String, schema: String?) async throws -> Int? {
        try await exportCatalog.fetchApproximateRowCount(table: table, schema: schema)
    }

    // MARK: - Query Building

    func buildBrowseQuery(
        table: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        buildBrowseQuery(
            table: table, schema: nil, sortColumns: sortColumns,
            columns: columns, limit: limit, offset: offset
        )
    }

    func buildBrowseQuery(
        table: String,
        schema: String?,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        let orderBy = PluginSQLFilter.buildOrderByClause(
            sortColumns: sortColumns, columns: columns, quoteIdentifier: mssqlQuoteIdentifier
        ) ?? "ORDER BY (SELECT NULL)"
        return MSSQLSchemaQueries.browse(
            schema: schema, table: table, orderByClause: orderBy, offset: offset, limit: limit
        )
    }

    func buildFilteredQuery(
        table: String,
        filters: [(column: String, op: String, value: String)],
        logicMode: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        buildFilteredQuery(
            table: table, schema: nil, filters: filters, logicMode: logicMode,
            sortColumns: sortColumns, columns: columns, limit: limit, offset: offset
        )
    }

    func buildFilteredQuery(
        table: String,
        schema: String?,
        filters: [(column: String, op: String, value: String)],
        logicMode: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        buildFilteredQuery(
            table: table, schema: schema, filters: filters, logicMode: logicMode,
            sortColumns: sortColumns, columns: columns, limit: limit, offset: offset, columnKinds: [:]
        )
    }

    func buildFilteredQuery(
        table: String,
        schema: String?,
        filters: [(column: String, op: String, value: String)],
        logicMode: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int,
        columnKinds: [String: PluginColumnKind]
    ) -> String? {
        // Nil hands the page back to the app, which refuses a pattern this server has no operator for.
        guard !filters.contains(where: { $0.column != Self.rawConditionColumn && $0.op == "REGEX" }) else { return nil }
        let whereClause = mssqlWhereClause(filters: filters, logicMode: logicMode, columnKinds: columnKinds)
        let orderBy = PluginSQLFilter.buildOrderByClause(
            sortColumns: sortColumns, columns: columns, quoteIdentifier: mssqlQuoteIdentifier
        ) ?? "ORDER BY (SELECT NULL)"
        return MSSQLSchemaQueries.filtered(
            schema: schema, table: table, whereClause: whereClause,
            orderByClause: orderBy, offset: offset, limit: limit
        )
    }

    // MARK: - Query Building Helpers

    private func mssqlQuoteIdentifier(_ identifier: String) -> String {
        quoteIdentifier(identifier)
    }

    /// The column the host names for a row holding the reader's own condition, which the shared
    /// builder writes as given whatever operator the row last showed.
    private static let rawConditionColumn = "__RAW__"

    /// The shared builder writes the `LIKE` arms' literal itself rather than asking for one, so
    /// SQL Server answers those arms first and lets every other operator fall through to it.
    private func mssqlWhereClause(
        filters: [(column: String, op: String, value: String)],
        logicMode: String,
        columnKinds: [String: PluginColumnKind]
    ) -> String {
        let conditions = filters.compactMap { filter -> String? in
            let quoted = mssqlQuoteIdentifier(filter.column)
            if filter.column != Self.rawConditionColumn, let like = MSSQLStringLiteral.likeCondition(
                quotedColumn: quoted, op: filter.op, value: filter.value
            ) {
                return like
            }
            return PluginSQLFilter.buildFilterCondition(
                column: filter.column,
                op: filter.op,
                value: filter.value,
                kind: columnKinds[filter.column],
                quoteIdentifier: mssqlQuoteIdentifier,
                escapeTypedValue: mssqlEscapeValue,
                regexCondition: { _, _ in nil }
            )
        }
        guard !conditions.isEmpty else { return "" }
        return conditions.joined(separator: logicMode == "and" ? " AND " : " OR ")
    }

    private func mssqlEscapeValue(_ value: String, kind: PluginColumnKind?) -> String {
        PluginSQLLiteral.escapedLiteral(
            value,
            kind: kind,
            trueLiteral: "1",
            falseLiteral: "0",
            quote: MSSQLStringLiteral.quoted
        )
    }


    // MARK: - Private Helpers

    /// Convert `?` placeholders to `@p1, @p2, ...` and build sp_executesql components.
    /// Returns: (convertedQuery, paramDeclarations, paramAssignments)
    /// A binary cell has no text, and asking it for some is how every one of them reached the
    /// server as `NULL`.
    private static func parameter(_ value: PluginCellValue) -> MSSQLParameter {
        switch value {
        case .null:
            return .null
        case .text(let text):
            return .text(text)
        case .bytes(let data):
            return .bytes(data)
        }
    }

    func escapeStringLiteral(_ value: String) -> String {
        MSSQLStringLiteral.escaped(value)
    }

    func literal(for value: PluginCellValue, valueType: String) -> String? {
        MSSQLStatementGenerator.literal(for: value, valueType: valueType)
    }

    func valueTypeExpression(forColumn column: String, typeName: String) -> String? {
        guard MSSQLVariantValue.isVariant(typeName: typeName) else { return nil }
        return MSSQLVariantType.propertiesExpression(ofColumn: quoteIdentifier(column))
    }

    var exportCatalog: MSSQLExportCatalog {
        MSSQLExportCatalog(
            run: { [self] query in try await execute(query: query) },
            currentSchema: currentSchemaName,
            principalState: principalState
        )
    }

    func effectiveSchema(_ schema: String?) -> String {
        MSSQLExportCatalog.effectiveSchema(schema, current: currentSchemaName)
    }

    func effectiveSchemaQuoted(_ schema: String?) -> String {
        MSSQLStringLiteral.quoted(effectiveSchema(schema))
    }
}

// MARK: - Kerberos

enum MSSQLKerberosField {
    static let principal = "mssqlKerberosPrincipal"
    static let password = "mssqlKerberosPassword"
}

enum MSSQLKerberosMessage {
    static func describe(kind: KerberosFailureKind, serverMessage: String) -> String {
        KerberosFailureMessage.describe(
            kind: kind,
            serverMessage: serverMessage,
            spnNotFound: (
                summary: String(localized: "The SQL Server Kerberos service principal name is not registered."),
                suggestion: String(localized: "Ask your administrator to register the SPN, for example MSSQLSvc/host.domain.com:1433, and connect by hostname rather than IP address.")
            )
        )
    }
}

// MARK: - Errors

enum MSSQLPluginError: Error {
    case connectionFailed(String)
    case notConnected
    case queryFailed(String)
}

extension MSSQLPluginError: PluginDriverError {
    var pluginErrorMessage: String {
        switch self {
        case .connectionFailed(let msg): return msg
        case .notConnected: return String(localized: "Not connected to database")
        case .queryFailed(let msg): return msg
        }
    }
}
