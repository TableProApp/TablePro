import Foundation
import os
import TableProCoreTypes
import TableProDatabase
import TableProModels
import TableProMSSQLCore
import TableProPluginKit

nonisolated private extension MSSQLRawResult {
    nonisolated func toQueryResult(executionTime: TimeInterval) -> QueryResult {
        let columnInfos = columns.enumerated().map { idx, col in
            ColumnInfo(name: col.name, typeName: col.type.canonicalName, ordinalPosition: idx)
        }
        return QueryResult(
            columns: columnInfos,
            rows: rows.map { row in row.map { $0.stringValue } },
            rowsAffected: affectedRows,
            executionTime: executionTime,
            isTruncated: isTruncated
        )
    }

    // Bytes stay bytes, as the Mac's plugin bridges them.
    nonisolated func toPluginResult(executionTime: TimeInterval) -> PluginQueryResult {
        PluginQueryResult(
            columns: columns.map(\.name),
            columnTypeNames: columns.map(\.type.canonicalName),
            rows: rows.map { $0.map(\.pluginCell) },
            rowsAffected: affectedRows,
            executionTime: executionTime,
            isTruncated: isTruncated
        )
    }
}

nonisolated final class MSSQLDriver: DatabaseDriver, SessionDatabaseReporting, @unchecked Sendable {
    private static let logger = Logger(subsystem: "com.TablePro", category: "MSSQLDriver")

    nonisolated(unsafe) private var conn: FreeTDSConnection
    let options: MSSQLConnectionOptions
    let queryTimeoutSeconds: Int?
    private let additionalFields: [String: String]
    private let password: String
    private let host: String
    private let authMethod: MSSQLAuthMethod

    var supportsSchemas: Bool { true }
    var supportsTransactions: Bool { true }
    var sendsBatchesWhole: Bool { true }
    var reportsDatabaseWithoutStatement: Bool { false }

    nonisolated(unsafe) private(set) var currentSchema: String? = "dbo"
    // A connection that names no database opens in the login's default one, which only the server knows.
    private let sessionDatabaseName = OSAllocatedUnfairLock<String?>(initialState: nil)
    // Where the app last put the session (the open, a switch), which a `USE` the user runs never moves. Catalog reads
    // run there, so a list read while such a run is in flight still lists the picker's database.
    private let appDatabaseName = OSAllocatedUnfairLock<String?>(initialState: nil)

    var currentDatabase: String? {
        sessionDatabaseName.withLock { $0 }
    }
    nonisolated(unsafe) private(set) var serverVersion: String?

    // What an export learned of the server's principals, for the life of the connection, as on the Mac.
    let principalState = OSAllocatedUnfairLock(initialState: MSSQLPrincipalState())

    // This form collects no CA for FreeTDS, so a verify mode from the Mac or an import cannot be honoured here.
    static let verifyModeUnavailableMessage = String(localized: """
        SQL Server on this device cannot check the server's certificate. Set SSL Mode to Required in the \
        connection's settings, or connect from the Mac app.
        """)

    init(connection: DatabaseConnection, password: String?) {
        let authMethod = MSSQLConnectionOptions.authMethod(from: connection.additionalFields)
        let ssl = DriverSSLConfiguration(sslEnabled: connection.sslEnabled, configuration: connection.sslConfiguration)
        let options = MSSQLConnectionOptions(
            host: connection.host,
            port: connection.port,
            user: connection.username,
            password: password ?? "",
            database: connection.database,
            schema: MSSQLConnectionOptions.schema(from: connection.additionalFields),
            encryptionLevel: ssl.mssqlEncryptionLevel,
            certificateVerification: ssl.mssqlCertificateVerification,
            loginTimeoutSeconds: Int(connection.additionalFields["mssqlLoginTimeout"] ?? "") ?? MSSQLConnectionOptions.defaultLoginTimeoutSeconds,
            authMethod: authMethod
        )
        self.conn = FreeTDSConnection(options: options)
        self.options = options
        self.queryTimeoutSeconds = connection.queryTimeoutSeconds
        self.additionalFields = connection.additionalFields
        self.password = password ?? ""
        self.host = connection.host
        self.authMethod = authMethod
        self.currentSchema = options.schema
    }

    func escapeStringLiteral(_ value: String) -> String {
        MSSQLStringLiteral.escaped(value)
    }

    // MARK: - Connection

    private func resolveEntraToken() async throws -> String {
        guard EntraSignInMethod(fields: additionalFields) == .browser else {
            do {
                return try MSSQLAccessToken.validated(password)
            } catch let error as MSSQLCoreError {
                throw mapToConnectionError(error)
            }
        }
        return try await EntraCredentialResolver.shared.accessToken(fields: additionalFields)
    }

    func connect() async throws {
        guard !options.certificateVerification.needsAuthority else {
            throw DatabaseError(message: Self.verifyModeUnavailableMessage)
        }
        guard authMethod != .windows else {
            throw DatabaseError(message: String(localized: "Windows Authentication (Kerberos) isn't supported on iOS yet. Use SQL Server Authentication, or connect from the Mac app."))
        }
        // The token and a named instance's port are fetched asynchronously and FreeTDSConnection takes its options at
        // init, so the connection is rebuilt here once they are in hand.
        var dialed = options
        if authMethod == .entra {
            dialed.fedAuthToken = try await resolveEntraToken()
        }
        try await LocalNetworkPermission.shared.ensureAccess(for: ServerInstanceName(host).host)
        do {
            (dialed.host, dialed.port) = try await MSSQLBrowser.standard.endpoint(
                host: options.host,
                port: options.port,
                withinMilliseconds: options.loginTimeoutSeconds * 1_000
            )
        } catch let error as MSSQLInstanceLookupError {
            throw DatabaseError(message: error.localizedDescription)
        }
        if dialed != options {
            conn = FreeTDSConnection(options: dialed)
        }
        do {
            try await conn.connect()
        } catch let error as MSSQLCoreError {
            throw mapToConnectionError(error)
        }

        // A server that refuses the limit still runs queries, as on the Mac.
        for statement in Self.sessionSetupStatements(queryTimeoutSeconds: queryTimeoutSeconds) {
            do {
                _ = try await runQuery(statement)
            } catch {
                Self.logger.warning(
                    "Session setup failed with \(statement, privacy: .private): \(error.localizedDescription, privacy: .private)"
                )
            }
        }

        let session = (try? await runQuery(MSSQLSchemaQueries.openedSession).rows.first) ?? []
        let opened = session[safe: 0] ?? nil
        sessionDatabaseName.withLock { $0 = opened }
        appDatabaseName.withLock { $0 = opened }

        if let serverSchema = session[safe: 1] ?? nil, !serverSchema.isEmpty {
            currentSchema = serverSchema
        }

        if let version = session[safe: 2] ?? nil {
            serverVersion = String(version.prefix(50))
        }
    }

    // The Mac reads a query timeout on SQL Server as the session's lock wait. None, or 0, keeps the server's own wait.
    static func sessionSetupStatements(queryTimeoutSeconds: Int?) -> [String] {
        guard let queryTimeoutSeconds, queryTimeoutSeconds > 0 else { return [] }
        return ["SET LOCK_TIMEOUT \(PluginQueryTimeout.milliseconds(queryTimeoutSeconds))"]
    }

    func disconnect() async throws {
        await conn.disconnectAndWait()
    }

    func ping() async throws -> Bool {
        _ = try await runQuery(MSSQLSchemaQueries.ping)
        return true
    }

    // MARK: - Query Execution

    func execute(query: String) async throws -> QueryResult {
        try await runQuery(query)
    }

    private func runQuery(_ query: String) async throws -> QueryResult {
        let startTime = Date()
        do {
            let raw = try await conn.executeQuery(query)
            return raw.toQueryResult(executionTime: Date().timeIntervalSince(startTime))
        } catch let error as MSSQLCoreError {
            throw mapToConnectionError(error)
        }
    }

    private func pluginResult(_ query: String) async throws -> PluginQueryResult {
        let startTime = Date()
        do {
            let raw = try await conn.executeQuery(query)
            return raw.toPluginResult(executionTime: Date().timeIntervalSince(startTime))
        } catch let error as MSSQLCoreError {
            throw mapToConnectionError(error)
        }
    }

    func executeParameterized(query: String, parameters: [PluginCellValue], typeNames: [String?]?) async throws
        -> QueryResult {
        try await runQuery(Self.boundStatement(query, parameters: parameters, typeNames: typeNames))
    }

    // The Mac's binding: `?` placeholders become `sp_executesql` parameters typed by their values, and by their column
    // for a sql_variant.
    static func boundStatement(
        _ query: String,
        parameters: [PluginCellValue],
        typeNames: [String?]? = nil
    ) throws -> String {
        guard !parameters.isEmpty else { return query }
        let statement = try MSSQLParameterBatch.spExecuteSql(
            query: query, parameters: parameters.map(MSSQLParameter.init), typeNames: typeNames
        )
        return statement.isEmpty ? query : statement.executeSqlText
    }

    // In `database`, or where the app last put the session when it names none.
    func catalogCells(_ statement: String, parameters: [PluginCellValue] = [], in database: String?) async throws
        -> PluginQueryResult {
        try await pluginResult(catalogRead(try Self.boundStatement(statement, parameters: parameters), in: database))
    }

    // The first result set's rows, a FreeTDS batch at a time. A consumer that stops or lets the stream go ends the
    // request on the server.
    func exportRows(query: String, readOnly: Bool) -> AsyncThrowingStream<PluginStreamElement, Error> {
        streamedRows(query, addsVariantTypes: false)
    }

    func exportRowsWithValueTypes(query: String, readOnly: Bool) -> AsyncThrowingStream<PluginStreamElement, Error> {
        streamedRows(query, addsVariantTypes: true)
    }

    private func streamedRows(_ query: String, addsVariantTypes: Bool) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let conn = self.conn
        let abort = MSSQLStreamAbort()
        let coreStream = AsyncThrowingStream<MSSQLStreamElement, Error>(
            bufferingPolicy: .bufferingOldest(PluginRowStream.boundedBufferBatches)
        ) { continuation in
            continuation.onTermination = { @Sendable _ in abort.abort() }
            Task {
                do {
                    try await conn.streamQuery(
                        query, addsVariantTypes: addsVariantTypes, isAborted: { abort.isAborted }, continuation: continuation
                    )
                } catch {
                    continuation.finish(throwing: error)
                }
            }
        }
        let source = MSSQLPulledElements(coreStream)
        return AsyncThrowingStream(unfolding: { [self] in
            do {
                while let element = try await source.next() {
                    switch element {
                    case .header(let columns, let variantTypes):
                        var header = PluginStreamHeader(
                            columns: columns.map(\.name), columnTypeNames: columns.map(\.type.canonicalName)
                        )
                        header.valueTypeColumns = variantTypes.isEmpty ? nil : variantTypes
                        return .header(header)
                    case .rows(let batch):
                        return .rows(batch.map { $0.map(\.pluginCell) })
                    case .affectedRows:
                        continue
                    }
                }
                // A cancelled reader's iterator ends as if the rows had, which must not read as the whole table.
                try Task.checkCancellation()
                return nil
            } catch let error as MSSQLCoreError {
                throw mapToConnectionError(error)
            }
        })
    }

    func cancelCurrentQuery() async throws {
        conn.cancelCurrentQuery()
    }

    func executeStreaming(query: String, options: StreamOptions) -> AsyncThrowingStream<StreamElement, Error> {
        AsyncThrowingStream(bufferingPolicy: .unbounded) { continuation in
            let task = Task {
                // FreeTDS reads on its own queue, where no task cancellation reaches; a reader that stops sets the flag
                // it polls, or the session reads every remaining row before it takes the next statement.
                let abort = MSSQLStreamAbort()
                let coreStream = AsyncThrowingStream<MSSQLStreamElement, Error> { coreContinuation in
                    Task {
                        do {
                            try await conn.streamQuery(
                                query, addsVariantTypes: true, isAborted: { abort.isAborted },
                                continuation: coreContinuation
                            )
                        } catch {
                            coreContinuation.finish(throwing: error)
                        }
                    }
                    coreContinuation.onTermination = { @Sendable _ in abort.abort() }
                }
                var emitted = 0
                var headerColumns: [ColumnInfo] = []
                var typeColumns: [Int: Int] = [:]
                var rowKey: LazyCellKey?
                var isCapped = false
                do {
                    for try await element in coreStream {
                        if Task.isCancelled {
                            continuation.yield(.truncated(reason: .cancelled))
                            continuation.finish()
                            return
                        }
                        if isCapped { continue }
                        switch element {
                        case .header(let columns, let variantTypes):
                            typeColumns = variantTypes
                            headerColumns = columns.dropLast(variantTypes.count).enumerated().map { idx, col in
                                ColumnInfo(name: col.name, typeName: col.type.canonicalName, ordinalPosition: idx)
                            }
                            rowKey = LazyCellKey(options.lazyContext, columnNames: headerColumns.map(\.name))
                            continuation.yield(.columns(headerColumns))
                        case .rows(let batch):
                            for row in batch {
                                if emitted >= options.maxRows {
                                    continuation.yield(.truncated(reason: .rowCap(options.maxRows)))
                                    isCapped = true
                                    break
                                }
                                let primaryKey = rowKey?.primaryKey { row[safe: $0]?.keyText }
                                let cells = zip(headerColumns, row).map { columnInfo, rawCell in
                                    cell(
                                        from: rawCell,
                                        options: options,
                                        ref: rowKey?.ref(column: columnInfo.name, primaryKey: primaryKey)
                                    )
                                }
                                let valueTypes = typeColumns.compactMapValues { row[safe: $0]?.keyText }
                                continuation.yield(.row(Row(cells: cells, valueTypes: valueTypes)))
                                emitted += 1
                            }
                            // Any batch but a capped read runs on past the cap with its rows dropped, so a later UPDATE
                            // or COMMIT in it still runs and its error still reaches the run. Classified here, off the
                            // caller's thread and once. The abort ends the request with an attention, or reads the rest
                            // where the session's transaction would not survive one (MSSQLRequestEnding).
                            if isCapped, CappedRead.qualifies(query, databaseType: .mssql) {
                                abort.abort()
                                continuation.finish()
                                return
                            }
                        case .affectedRows(let count):
                            continuation.yield(.rowsAffected(count))
                        }
                    }
                    continuation.finish()
                } catch let error as MSSQLCoreError {
                    continuation.finish(throwing: mapToConnectionError(error))
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { @Sendable termination in
                if case .cancelled = termination { task.cancel() }
            }
        }
    }

    // A binary value reads back through `execute` as text, not its bytes, so it offers no full value to load.
    private func cell(from raw: MSSQLRawCell, options: StreamOptions, ref: CellRef?) -> Cell {
        switch raw {
        case .null:
            return .null
        case .string(let value):
            return Cell.from(text: value, options: options, ref: ref)
        case .bytes(let data):
            return .binary(byteCount: data.count, ref: nil)
        }
    }

    // MARK: - Transactions

    func beginTransaction() async throws {
        _ = try await runQuery(MSSQLSchemaQueries.beginTransaction)
    }

    func commitTransaction() async throws {
        _ = try await runQuery(MSSQLSchemaQueries.commitTransaction)
    }

    func rollbackTransaction() async throws {
        _ = try await runQuery(MSSQLSchemaQueries.rollbackTransaction)
    }

    func sessionTransactionState() async -> DriverTransactionState {
        guard let row = try? await runQuery(MSSQLSessionTransaction.probe).rows.first else { return .unknown }
        switch MSSQLSessionTransaction.state(tranCount: row[safe: 0] ?? nil, transactionState: row[safe: 1] ?? nil) {
        case .idle: return .idle
        case .open: return .explicitTransaction
        case .uncommittable: return .abortedTransaction
        case nil: return .unknown
        }
    }

    // MARK: - Database & Schema Navigation

    func fetchDatabases() async throws -> [String] {
        let result = try await runQuery(MSSQLSchemaQueries.databases)
        return result.rows.compactMap { $0.first ?? nil }
    }

    func switchDatabase(to name: String) async throws {
        do {
            try await conn.switchDatabase(name)
        } catch let error as MSSQLCoreError {
            throw mapToConnectionError(error)
        }
        sessionDatabaseName.withLock { $0 = name }
        appDatabaseName.withLock { $0 = name }
    }

    func fetchSchemas() async throws -> [String] {
        let result = try await runQuery(catalogRead(MSSQLSchemaQueries.schemas, in: nil))
        return result.rows.compactMap { $0.first ?? nil }
    }

    func switchSchema(to name: String) async throws {
        currentSchema = name
    }

    func sessionDatabase() async throws -> String? {
        let name = try await runQuery(MSSQLPrincipalQueries.currentDatabase).rows.first?.first ?? nil
        sessionDatabaseName.withLock { $0 = name }
        return name
    }

    // MARK: - Table Metadata

    var effectiveSchema: String { currentSchema ?? "dbo" }

    // An empty schema is the current one, as on the Mac, never a schema named "".
    private func schemaName(_ schema: String?) -> String {
        MSSQLExportCatalog.effectiveSchema(schema, current: effectiveSchema)
    }

    // A system procedure called through a database name runs in that database and leaves the session where it is.
    static func catalogStatement(_ statement: String, in database: String?) -> String {
        guard let database, !database.isEmpty else { return statement }
        return MSSQLPrincipalStatements.inDatabase(database, statement)
    }

    // The database a window names wins; a list, or a read that names none, goes where the app last put the session.
    static func catalogTarget(named database: String?, appDatabase: String?) -> String? {
        database.flatMap { $0.isEmpty ? nil : $0 } ?? appDatabase
    }

    private func catalogRead(_ statement: String, in database: String?) -> String {
        Self.catalogStatement(
            statement,
            in: Self.catalogTarget(named: database, appDatabase: appDatabaseName.withLock { $0 })
        )
    }

    func fetchTables(schema: String?) async throws -> [TableInfo] {
        let result = try await runQuery(
            catalogRead(MSSQLSchemaQueries.tables(schema: schemaName(schema)), in: nil)
        )
        return result.rows.compactMap { row in
            MSSQLSchemaQueries.parseTableRow(row).map {
                TableInfo(name: $0.name, type: $0.isView ? .view : .table)
            }
        }
    }

    func fetchColumns(table: String, schema: String?) async throws -> [ColumnInfo] {
        try await fetchColumns(table: table, schema: schema, database: nil)
    }

    func fetchColumns(table: String, schema: String?, database: String?) async throws -> [ColumnInfo] {
        let result = try await runQuery(
            catalogRead(MSSQLSchemaQueries.columns(schema: schemaName(schema), table: table), in: database)
        )
        return result.rows.enumerated().compactMap { idx, row in
            MSSQLSchemaQueries.parseColumnRow(row).map { parsed in
                ColumnInfo(
                    name: parsed.name,
                    typeName: parsed.displayType,
                    isPrimaryKey: parsed.isPrimaryKey,
                    isNullable: parsed.isNullable,
                    defaultValue: parsed.defaultValue,
                    characterMaxLength: parsed.characterMaxLength,
                    ordinalPosition: idx,
                    isAutoIncrement: parsed.isIdentity,
                    isGenerated: parsed.isGenerated,
                    rejectsWrittenValues: parsed.isIdentity
                )
            }
        }
    }

    func fetchIndexes(table: String, schema: String?) async throws -> [IndexInfo] {
        try await fetchIndexes(table: table, schema: schema, database: nil)
    }

    func fetchIndexes(table: String, schema: String?, database: String?) async throws -> [IndexInfo] {
        let result = try await runQuery(
            catalogRead(MSSQLSchemaQueries.indexes(schema: schemaName(schema), table: table), in: database)
        )
        var byName: [String: (unique: Bool, primary: Bool, cols: [String])] = [:]
        for row in result.rows {
            guard let parsed = MSSQLSchemaQueries.parseIndexRow(row) else { continue }
            if byName[parsed.name] == nil {
                byName[parsed.name] = (parsed.isUnique, parsed.isPrimary, [])
            }
            byName[parsed.name]?.cols.append(parsed.columnName)
        }
        return byName.map { name, info in
            IndexInfo(name: name, columns: info.cols, isUnique: info.unique, isPrimary: info.primary, type: "CLUSTERED")
        }.sorted { $0.name < $1.name }
    }

    func fetchForeignKeys(table: String, schema: String?) async throws -> [ForeignKeyInfo] {
        try await fetchForeignKeys(table: table, schema: schema, database: nil)
    }

    func fetchForeignKeys(table: String, schema: String?, database: String?) async throws -> [ForeignKeyInfo] {
        let result = try await runQuery(
            catalogRead(MSSQLSchemaQueries.foreignKeys(schema: schemaName(schema), table: table), in: database)
        )
        return result.rows.compactMap { row in
            MSSQLSchemaQueries.parseForeignKeyRow(row).map {
                ForeignKeyInfo(name: $0.constraintName, column: $0.columnName,
                               referencedTable: $0.referencedTable, referencedColumn: $0.referencedColumn,
                               referencedSchema: $0.referencedSchema,
                               onDelete: $0.onDelete, onUpdate: $0.onUpdate)
            }
        }
    }

    // MARK: - Error Mapping

    private func mapToConnectionError(_ error: MSSQLCoreError) -> Error {
        switch error {
        case .notConnected:
            return ConnectionError.notConnected
        case .connectionFailed(let msg):
            return DatabaseError(message: msg)
        case .tlsHandshakeFailed(_, let serverMessage):
            return DatabaseError(message: "TLS handshake failed: \(serverMessage)")
        case .kerberosAuthFailed(_, let serverMessage):
            return DatabaseError(message: "Kerberos authentication failed: \(serverMessage)")
        case .connectionTimedOut:
            return DatabaseError(message: error.localizedDescription)
        case .queryFailed(let msg):
            return DatabaseError(message: msg)
        case .cancelled:
            return CancellationError()
        }
    }
}

nonisolated private extension Array {
    subscript(safe index: Int) -> Element? {
        indices.contains(index) ? self[index] : nil
    }
}

nonisolated private extension MSSQLRawCell {
    // Nil for bytes: a binary key is no text a key predicate can match.
    var keyText: String? {
        guard case .string(let value) = self else { return nil }
        return value
    }

    var pluginCell: PluginCellValue {
        switch self {
        case .null: return .null
        case .string(let value): return .text(value)
        case .bytes(let data): return .bytes(data)
        }
    }
}

nonisolated private extension MSSQLParameter {
    init(_ value: PluginCellValue) {
        switch value {
        case .null: self = .null
        case .text(let text): self = .text(text)
        case .bytes(let data): self = .bytes(data)
        }
    }
}

// One consumer pulls the export stream, so one call at a time reaches the iterator.
nonisolated private final class MSSQLPulledElements: @unchecked Sendable {
    private var iterator: AsyncThrowingStream<MSSQLStreamElement, Error>.AsyncIterator

    init(_ stream: AsyncThrowingStream<MSSQLStreamElement, Error>) {
        iterator = stream.makeAsyncIterator()
    }

    func next() async throws -> MSSQLStreamElement? {
        try await iterator.next()
    }
}

nonisolated private final class MSSQLStreamAbort: @unchecked Sendable {
    private let lock = NSLock()
    private var aborted = false

    var isAborted: Bool {
        lock.lock()
        defer { lock.unlock() }
        return aborted
    }

    func abort() {
        lock.lock()
        defer { lock.unlock() }
        aborted = true
    }
}
