import CLibPQ
import Foundation
import os
import TableProDatabase
import TableProModels
import TableProPluginKit
import TableProPostgreSQLCore
import TableProQuery
import TableProSQLGrammar
import TableProSQLQuoting

nonisolated final class PostgreSQLDriver: DatabaseDriver, SessionSchemaReporting, @unchecked Sendable {
    static let logger = Logger(subsystem: "com.TablePro", category: "PostgreSQLDriver")

    private let actor = PostgreSQLActor()
    private let host: String
    private let port: Int
    private let user: String
    private let password: String
    private let database: String
    private let ssl: DriverSSLConfiguration
    let databaseType: DatabaseType
    let queryTimeoutSeconds: Int?

    var supportsSchemas: Bool { true }
    var supportsTransactions: Bool { true }
    // As on the Mac, where the PostgreSQL plugin driver declares the mode and Redshift's does not.
    var enforcesReadOnlyMode: Bool { databaseType == .postgresql }

    private let settledFacts = OSAllocatedUnfairLock<SQLSessionLexicalFacts?>(initialState: nil)

    var settledLexicalFacts: SQLSessionLexicalFacts? {
        settledFacts.withLock { $0 }
    }

    func escapeStringLiteral(_ value: String) -> String {
        let escapes = SQLLexicalReadings.stringEscapes(
            databaseTypeId: databaseType.rawValue, declared: nil, session: settledLexicalFacts
        )
        return SQLQuoting.stringLiteralBody(value, escapes: escapes)
    }

    // A run's end writes it while a window reads it, so it sits behind a lock.
    private let sessionSchema = OSAllocatedUnfairLock<String?>(initialState: "public")

    var currentSchema: String? {
        sessionSchema.withLock { $0 }
    }
    nonisolated(unsafe) private(set) var serverVersion: String?
    nonisolated(unsafe) private(set) var serverVersionNumber: Int32 = 0
    nonisolated(unsafe) private(set) var catalogPresence = PostgreSQLDriver.presence(probedRows: nil)

    nonisolated(unsafe) var columnReadSupport = PostgreSQLColumnReadSupport()

    var effectiveSchema: String { currentSchema ?? "public" }

    // Redshift's svv_external_* views carry rows for every database on the cluster.
    var connectedDatabase: String { database }

    init(
        host: String,
        port: Int,
        user: String,
        password: String,
        database: String,
        ssl: DriverSSLConfiguration = .disabled,
        databaseType: DatabaseType = .postgresql,
        queryTimeoutSeconds: Int? = nil
    ) {
        self.host = host
        self.port = port
        self.user = user
        self.password = password
        self.database = database
        self.ssl = ssl
        self.databaseType = databaseType
        self.queryTimeoutSeconds = queryTimeoutSeconds
    }

    // MARK: - Connection

    // None, or 0, keeps the limit the server or the role sets.
    static func sessionSetupStatements(queryTimeoutSeconds: Int?) -> [String] {
        guard let queryTimeoutSeconds, queryTimeoutSeconds > 0 else { return [] }
        return ["SET statement_timeout = \(PluginQueryTimeout.milliseconds(queryTimeoutSeconds))"]
    }

    func connect() async throws {
        try await LocalNetworkPermission.shared.ensureAccess(for: host)
        try await actor.connect(host: host, port: port, user: user, password: password, database: database, ssl: ssl)
        _ = try? await actor.execute("SET standard_conforming_strings = on")
        // A server that refuses the limit still runs queries, as on the Mac.
        for statement in Self.sessionSetupStatements(queryTimeoutSeconds: queryTimeoutSeconds) {
            do {
                _ = try await actor.execute(statement)
            } catch {
                Self.logger.warning(
                    "Session setup failed with \(statement, privacy: .private): \(error.localizedDescription, privacy: .private)"
                )
            }
        }
        serverVersion = await actor.serverVersion()
        serverVersionNumber = await actor.serverVersionNumber()
        catalogPresence = await probeCatalogPresence()
        columnReadSupport = PostgreSQLColumnReadSupport()
        await settleCurrentSchema()
        await settleLexicalFacts()
    }

    // libpq keeps the value the server last reported, so a `SET standard_conforming_strings` is read once it has run.
    private func settleLexicalFacts() async {
        let facts = await sessionLexicalFacts()
        settledFacts.withLock { $0 = facts }
    }

    private func probeCatalogPresence() async -> PostgreSQLCatalogPresence {
        guard databaseType != .redshift else { return Self.presence(probedRows: nil) }
        do {
            let rows = try await catalogRead(PostgreSQLCatalogPresence.probeQuery).rows
            return Self.presence(probedRows: rows)
        } catch {
            Self.logger.warning(
                "Catalog presence probe failed; listing without the optional catalogs: \(error.localizedDescription, privacy: .private)"
            )
            return Self.presence(probedRows: nil)
        }
    }

    // A typed `SET search_path` moves it, and a transaction's end takes back a `SET` made inside it, the picker's own
    // among them. Inside a transaction block the schema waits for the block to end.
    func settleCurrentSchema() async {
        guard let schema = await actor.currentSchemaOutsideBlock(), !schema.isEmpty else { return }
        sessionSchema.withLock { $0 = schema }
    }

    func disconnect() async throws {
        await actor.close()
    }

    func ping() async throws -> Bool {
        try await actor.ping()
        return true
    }

    // MARK: - Query Execution

    func execute(query: String) async throws -> QueryResult {
        let raw = try await actor.execute(query)
        await settleLexicalFacts()
        return Self.queryResult(from: raw)
    }

    /// Every statement this driver writes against the catalogs runs here, under `PostgreSQLCatalogSearchPath`, so a
    /// function or operator in the schema the session is switched to cannot stand in for a `pg_catalog` one. Redshift
    /// has no user-defined operators and was never measured with that path, so its statements run as they are.
    func catalogRead(_ statement: String) async throws -> QueryResult {
        Self.queryResult(from: try await actor.executeCatalogRead(statement, pinsSearchPath: databaseType != .redshift))
    }

    // What the shared catalog and an export read: every row, bytes kept. `schema` puts that schema after pg_catalog on
    // the path, for a read the server deparses names in.
    func catalogCells(
        _ statement: String,
        parameters: [PluginCellValue] = [],
        namesRelativeTo schema: String? = nil
    ) async throws -> PluginQueryResult {
        let path = databaseType == .redshift
            ? nil
            : schema.map(PostgreSQLCatalogSearchPath.relative(to:)) ?? PostgreSQLCatalogSearchPath.pinned
        return try await actor.catalogCells(statement, parameters: parameters, searchPath: path).pluginResult
    }

    func executeParameterized(query: String, parameters: [PluginCellValue], typeNames: [String?]?) async throws
        -> QueryResult {
        let raw = try await actor.executeParameterized(query, parameters: parameters)
        await settleLexicalFacts()
        return Self.queryResult(from: raw)
    }

    func foreignKeyCheckStatements(enabled: Bool) -> [String] {
        guard databaseType == .postgresql else { return [] }
        return enabled ? PostgreSQLForeignKeyChecks.enableStatements : PostgreSQLForeignKeyChecks.disableStatements
    }

    // An export's session-scope statement, as the Mac's `executeSessionSetting` sends it.
    func executeSessionSetting(
        _ statement: String,
        parameters: [PluginCellValue],
        requiresIdleSession: Bool
    ) async throws -> [[PluginCellValue]] {
        let rows = try await actor.executeSessionSetting(
            statement, parameters: parameters, requiresIdleSession: requiresIdleSession
        )
        await settleLexicalFacts()
        return rows
    }

    // Redshift's COPY reads only its cloud sources, as on the Mac.
    func copyFromStandardInput(statement: String, rows: PluginCopyData) async throws -> QueryResult {
        guard databaseType == .postgresql else { throw PluginDriverUnsupportedOperation.copyFromStandardInput }
        let actor = self.actor
        let cancelHandle = actor.cancelHandle
        let id = cancelHandle.reserveQuery()
        let raw = try await withTaskCancellationHandler {
            try await actor.copyFromStandardInput(statement, rows: rows, id: id)
        } onCancel: {
            cancelHandle.cancel(id)
        }
        await settleLexicalFacts()
        return Self.queryResult(from: raw)
    }

    // Pulled a batch at a time; a consumer that cancels stops the statement on the server, and one that lets the
    // stream go cancels the rows it never read.
    func exportRows(query: String, readOnly: Bool) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let cursor = PostgreSQLExportCursor(
            actor: actor,
            query: query,
            readsOnly: !SQLWriteClassifier.isWriteQuery(query, databaseType: databaseType),
            inReadOnlyTransaction: readOnly && enforcesReadOnlyMode
        )
        return AsyncThrowingStream(unfolding: { try await cursor.next() })
    }

    private static func queryResult(from raw: RawPGResult) -> QueryResult {
        QueryResult(
            columns: raw.columns.enumerated().map { i, name in
                ColumnInfo(
                    name: name,
                    typeName: i < raw.columnTypes.count ? raw.columnTypes[i] : "",
                    isPrimaryKey: false,
                    isNullable: true,
                    defaultValue: nil,
                    comment: nil,
                    characterMaxLength: nil,
                    ordinalPosition: i
                )
            },
            rows: raw.rows,
            rowsAffected: raw.rowsAffected,
            executionTime: raw.executionTime,
            isTruncated: raw.isTruncated,
            statusMessage: nil
        )
    }

    /// Runs without the actor, which stays blocked in libpq for as long as the statement runs.
    func cancelCurrentQuery() async throws {
        actor.cancelHandle.cancelInFlight()
    }

    /// The query id is taken before the producer starts, so `onTermination` always knows which query
    /// is this stream's, and a consumer going away cancels that query and never another surface's.
    func executeStreaming(query: String, options: StreamOptions) -> AsyncThrowingStream<StreamElement, Error> {
        let actor = self.actor
        let cancelHandle = actor.cancelHandle
        let id = cancelHandle.reserveQuery()
        let readsOnly = !SQLWriteClassifier.isWriteQuery(query, databaseType: databaseType)
        let inReadOnlyTransaction = options.enforcesReadOnly && enforcesReadOnlyMode
        return AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    switch try await actor.beginStream(
                        query: query, id: id, readsOnly: readsOnly, inReadOnlyTransaction: inReadOnlyTransaction
                    ) {
                    case .commandOk(let affectedRows, let statusMessage):
                        if affectedRows != 0 {
                            continuation.yield(.rowsAffected(affectedRows))
                        }
                        if let statusMessage {
                            continuation.yield(.statusMessage(statusMessage))
                        }
                    case .tuples(let columns):
                        continuation.yield(.columns(columns))
                        var emitted = 0
                        while !Task.isCancelled, emitted < options.maxRows {
                            guard let cells = try await actor.fetchNextRow(stream: id, options: options, columns: columns) else {
                                break
                            }
                            continuation.yield(.row(Row(cells: cells)))
                            emitted += 1
                        }
                        if Task.isCancelled {
                            continuation.yield(.truncated(reason: .cancelled))
                            try await actor.endStream(id)
                        } else if emitted >= options.maxRows {
                            continuation.yield(.truncated(reason: .rowCap(options.maxRows)))
                            try await actor.endStreamAtRowCap(id)
                        } else {
                            try await actor.endStream(id)
                        }
                    }
                    await self.settleLexicalFacts()
                    continuation.finish()
                } catch is CancellationError {
                    try? await actor.endStream(id)
                    continuation.yield(.truncated(reason: .cancelled))
                    continuation.finish()
                } catch {
                    try? await actor.endStream(id)
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { reason in
                task.cancel()
                if case .cancelled = reason {
                    cancelHandle.cancel(id)
                }
            }
        }
    }

    // MARK: - Schema

    func fetchForeignKeys(table: String, schema: String?) async throws -> [ForeignKeyInfo] {
        let result = try await catalogRead(
            Self.foreignKeysQuery(
                schema: schema ?? effectiveSchema,
                table: table,
                serverVersionNumber: serverVersionNumber
            )
        )

        return PostgreSQLCatalogForeignKeys.foreignKeys(from: result.rows).map { key in
            ForeignKeyInfo(
                name: key.name,
                column: key.column,
                referencedTable: key.referencedTable,
                referencedColumn: key.referencedColumn,
                referencedSchema: key.referencedSchema,
                onDelete: key.onDelete,
                onUpdate: key.onUpdate
            )
        }
    }

    static func foreignKeysQuery(schema: String, table: String, serverVersionNumber: Int32) -> String {
        PostgreSQLCatalogForeignKeys.query(
            schema: schema,
            table: table,
            excludesPartitionClones: PostgreSQLCatalogForeignKeys.excludesPartitionClones(
                serverVersionNumber: serverVersionNumber
            )
        )
    }

    func fetchDatabases() async throws -> [String] {
        let result = try await catalogRead(
            "SELECT datname FROM pg_catalog.pg_database WHERE datistemplate = false ORDER BY datname"
        )
        return result.rows.compactMap { $0.first ?? nil }
    }

    func switchDatabase(to name: String) async throws {
        throw PostgreSQLError.unsupported("PostgreSQL requires a new connection to switch databases")
    }

    func switchSchema(to name: String) async throws {
        _ = try await actor.execute("SET search_path TO \(SQLQuoting.identifier(name))")
        sessionSchema.withLock { $0 = name }
    }

    func fetchSchemas() async throws -> [String] {
        let result = try await catalogRead("SELECT schema_name FROM information_schema.schemata ORDER BY schema_name")
        return result.rows.compactMap { $0.first ?? nil }
    }

    func beginTransaction() async throws {
        try await beginTransaction(mode: .serverDefault)
    }

    func beginTransaction(mode: PluginTransactionAccessMode) async throws {
        _ = try await actor.execute(postgresBeginTransactionStatement(mode: mode))
    }

    func commitTransaction() async throws {
        _ = try await actor.execute("COMMIT")
    }

    // A rollback also undoes a `SET` the transaction made.
    func rollbackTransaction() async throws {
        _ = try await actor.execute("ROLLBACK")
        await settleLexicalFacts()
    }

    func sessionTransactionState() async -> DriverTransactionState {
        await actor.transactionState()
    }

    func sessionLexicalFacts() async -> SQLSessionLexicalFacts? {
        await actor.lexicalFacts()
    }
}

nonisolated enum PostgreSQLSessionTransaction {
    static func state(
        from status: PGTransactionStatusType,
        statusAtSend: PGTransactionStatusType? = nil
    ) -> DriverTransactionState {
        switch status {
        case PQTRANS_IDLE:
            return .idle
        case PQTRANS_INTRANS:
            return .explicitTransaction
        case PQTRANS_INERROR:
            return .abortedTransaction
        // A statement still in flight says nothing about the transaction around it; the status before it went out does.
        case PQTRANS_ACTIVE:
            guard let statusAtSend, statusAtSend != PQTRANS_ACTIVE else { return .unknown }
            return state(from: statusAtSend)
        default:
            return .unknown
        }
    }

    // A SET LOCAL sent inside an open or aborted block would outlast the statement that needed it.
    static func isInsideBlock(_ status: PGTransactionStatusType) -> Bool {
        status == PQTRANS_INTRANS || status == PQTRANS_INERROR
    }

    // An aborted block refuses SELECT 1 on a live session, an open one takes its snapshot from it, and a stream would end.
    static func pingSendsStatement(in status: PGTransactionStatusType) -> Bool {
        status == PQTRANS_IDLE
    }

    // A COMMIT in an aborted block answers the tag ROLLBACK with no error, so it would read as a success.
    static func statusMessage(
        statusAtSend: PGTransactionStatusType,
        commandTag: String,
        statusAfter: PGTransactionStatusType
    ) -> String? {
        guard statusAtSend == PQTRANS_INERROR, commandTag == "ROLLBACK", statusAfter == PQTRANS_IDLE else {
            return nil
        }
        return failedTransactionRolledBackMessage
    }

    static var failedTransactionRolledBackMessage: String {
        String(localized: "The failed transaction was rolled back. None of its changes were kept.")
    }
}

// MARK: - PostgreSQL Actor (thread-safe C API access)

private actor PostgreSQLActor {
    // libpq blocks its thread for a whole statement, and Swift's own pool has about one thread per core.
    nonisolated private let queue = DispatchSerialQueue(label: "com.TablePro.mobile.postgresql")
    nonisolated var unownedExecutor: UnownedSerialExecutor { queue.asUnownedSerialExecutor() }

    nonisolated let cancelHandle = PostgreSQLCancelHandle()
    private var conn: OpaquePointer?

    private static let connectTimeout: TimeInterval = 15
    private static let pollSliceMilliseconds: Int32 = 100

    /// `PQconnectdb` blocks with no way to abort, so a cancelled connect can never stop dialing.
    func connect(host: String, port: Int, user: String, password: String, database: String, ssl: DriverSSLConfiguration = .disabled) async throws {
        guard (1...65_535).contains(port) else {
            throw PostgreSQLError.connectionFailed(
                "Port \(port) is out of range. Use a value between 1 and 65535."
            )
        }
        close()

        let connStr = try PostgreSQLConnectionString.build(
            host: host,
            port: port,
            database: database,
            user: user,
            password: password,
            ssl: ssl
        )

        guard let connection = PQconnectStart(connStr) else {
            throw PostgreSQLError.unreachable(String(localized: "Could not start a connection."))
        }

        var adopted = false
        defer { if !adopted { PQfinish(connection) } }

        guard PQstatus(connection) != CONNECTION_BAD else {
            throw PostgreSQLError.connectionFailed(Self.message(from: connection))
        }

        try await pollUntilConnected(connection)
        // This libpq is built without `__darwin__`, so it takes keepalives_idle and never sets it on the socket.
        guard SessionSocketKeepalive.enable(on: PQsocket(connection)) else {
            throw PostgreSQLError.connectionFailed(String(localized: "Failed to configure the connection timeout"))
        }

        self.conn = connection
        adopted = true
        cancelHandle.attach(PostgreSQLCancelKey(connection: connection))
    }

    private func pollUntilConnected(_ connection: OpaquePointer) async throws {
        let deadline = Date().addingTimeInterval(Self.connectTimeout)
        var status = PGRES_POLLING_WRITING

        while true {
            try Task.checkCancellation()

            switch status {
            case PGRES_POLLING_OK:
                return
            case PGRES_POLLING_FAILED:
                throw PostgreSQLError.connectionFailed(Self.message(from: connection))
            case PGRES_POLLING_READING, PGRES_POLLING_WRITING:
                let socket = PQsocket(connection)
                guard socket >= 0 else {
                    throw PostgreSQLError.connectionFailed(Self.message(from: connection))
                }
                guard Date() < deadline else {
                    throw PostgreSQLError.unreachable(String(localized: "Connection timed out."))
                }

                let events = status == PGRES_POLLING_READING ? Int16(POLLIN) : Int16(POLLOUT)
                var descriptor = pollfd(fd: socket, events: events, revents: 0)
                let ready = poll(&descriptor, 1, Self.pollSliceMilliseconds)
                guard ready >= 0 else {
                    throw PostgreSQLError.unreachable(String(localized: "Connection failed while waiting on the socket."))
                }
                guard ready > 0 else { continue }

                status = PQconnectPoll(connection)
            default:
                status = PQconnectPoll(connection)
            }
        }
    }

    private static func message(from connection: OpaquePointer?) -> String {
        guard let connection else { return String(localized: "Unknown error") }
        let text = String(cString: PQerrorMessage(connection))
        return text.isEmpty ? String(localized: "Unknown error") : text
    }

    func close() {
        cancelHandle.detach()
        discardStream()
        if let conn {
            PQfinish(conn)
            self.conn = nil
        }
    }

    func serverVersionNumber() -> Int32 {
        guard let conn else { return 0 }
        return PQserverVersion(conn)
    }

    func transactionState() -> DriverTransactionState {
        guard let conn else { return .unknown }
        return PostgreSQLSessionTransaction.state(
            from: PQtransactionStatus(conn),
            statusAtSend: stream?.transactionStatusAtSend
        )
    }

    // A read inside a block would take a REPEATABLE READ transaction's snapshot, and a later SET TRANSACTION would fail.
    func currentSchemaOutsideBlock() -> String? {
        guard let conn, !PostgreSQLSessionTransaction.isInsideBlock(PQtransactionStatus(conn)) else { return nil }
        return (try? execute("SELECT pg_catalog.current_schema()"))?.rows.first?.first ?? nil
    }

    func ping() throws {
        guard let conn else { throw PostgreSQLError.notConnected }
        guard PostgreSQLSessionTransaction.pingSendsStatement(in: PQtransactionStatus(conn)) else {
            try checkSocket(conn)
            return
        }
        _ = try execute("SELECT 1")
    }

    // Measured on the Mac driver: one read leaves a closed session CONNECTION_OK, the second turns it CONNECTION_BAD.
    private func checkSocket(_ conn: OpaquePointer) throws {
        if PQstatus(conn) == CONNECTION_OK {
            _ = PQconsumeInput(conn)
            _ = PQisBusy(conn)
            _ = PQconsumeInput(conn)
        }
        guard PQstatus(conn) == CONNECTION_OK else {
            throw PostgreSQLError.connectionFailed(Self.message(from: conn))
        }
    }

    /// libpq keeps the value the server last reported in a `ParameterStatus`, so a `SET` the user ran is already in it.
    func lexicalFacts() -> SQLSessionLexicalFacts? {
        guard let conn, let reported = PQparameterStatus(conn, "standard_conforming_strings") else { return nil }
        let backslashEscapes = String(cString: reported) != "on"
        return SQLSessionLexicalFacts(
            determined: .backslashEscapesInSingleQuotes,
            enabled: backslashEscapes ? .backslashEscapesInSingleQuotes : []
        )
    }

    func serverVersion() -> String? {
        guard let conn else { return nil }
        let version = PQserverVersion(conn)
        if version == 0 { return nil }
        let major = version / 10000 // swiftlint:disable:this number_separator
        let minor = (version / 100) % 100
        let patch = version % 100
        // PostgreSQL 10+ uses two-component versioning (major.patch)
        // PostgreSQL 9.x and earlier uses three-component versioning (major.minor.patch)
        if major >= 10 {
            return "\(major).\(patch)"
        }
        return "\(major).\(minor).\(patch)"
    }

    func executeCatalogRead(_ statement: String, pinsSearchPath: Bool) throws -> RawPGResult {
        guard pinsSearchPath else { return try execute(statement) }
        return try scopingSearchPath(PostgreSQLCatalogSearchPath.pinned, sendsPathAlone: false) { path in
            try execute(path + statement)
        }
    }

    func catalogCells(_ statement: String, parameters: [PluginCellValue], searchPath: String?) throws -> PGCellResult {
        let bound = parameters.isEmpty ? nil : parameters
        guard let searchPath else { return try cells(statement, parameters: bound) }
        return try scopingSearchPath(searchPath, sendsPathAlone: bound != nil) { path in
            try cells(path + statement, parameters: bound)
        }
    }

    /// The search path lasts only as long as the read: outside a transaction block the pair is one implicit
    /// transaction, and inside one a savepoint rolled back straight after scopes it. One actor call, so no other
    /// statement on this session runs between the savepoint and its rollback. The extended protocol takes one
    /// statement, so a read with parameters sets the path on its own first, in a block it opens when there is none.
    private func scopingSearchPath<T>(
        _ path: String,
        sendsPathAlone: Bool,
        _ read: (_ pathPrefix: String) throws -> T
    ) throws -> T {
        endLeftoverStream()
        guard let conn else { throw PostgreSQLError.notConnected }
        let insideBlock = PostgreSQLSessionTransaction.isInsideBlock(PQtransactionStatus(conn))
        guard insideBlock || sendsPathAlone else { return try read(path) }
        _ = try execute(insideBlock ? Self.catalogReadSavepoint : Self.catalogReadBegin)
        let closing = insideBlock ? Self.catalogReadRollback : Self.catalogReadEnd
        let result: T
        do {
            if sendsPathAlone { _ = try execute(path) }
            result = try read(sendsPathAlone ? "" : path)
        } catch {
            _ = try? execute(closing)
            throw error
        }
        _ = try execute(closing)
        return result
    }

    private static let catalogReadSavepoint = "SAVEPOINT tablepro_catalog_read"
    private static let catalogReadRollback =
        "ROLLBACK TO SAVEPOINT tablepro_catalog_read; RELEASE SAVEPOINT tablepro_catalog_read"
    private static let catalogReadBegin = "BEGIN"
    private static let catalogReadEnd = "ROLLBACK"

    func execute(_ query: String) throws -> RawPGResult {
        let start = Date()
        let result = try sendStatement(query, parameters: nil)
        defer { PQclear(result) }
        return Self.textResult(of: result, since: start)
    }

    func executeParameterized(_ query: String, parameters: [PluginCellValue]) throws -> RawPGResult {
        let start = Date()
        let result = try sendStatement(query, parameters: parameters)
        defer { PQclear(result) }
        return Self.textResult(of: result, since: start)
    }

    // Every row, unlike `execute`, and each value as the Mac's driver reads it.
    func cells(_ query: String, parameters: [PluginCellValue]?) throws -> PGCellResult {
        let start = Date()
        let result = try sendStatement(query, parameters: parameters)
        defer { PQclear(result) }
        return Self.cellResult(of: result, since: start)
    }

    // Inside a transaction a savepoint holds the statement, so a refusal leaves the user's transaction open. The idle
    // check and the statement go out in this one call, so no transaction opens between them.
    func executeSessionSetting(
        _ statement: String,
        parameters: [PluginCellValue],
        requiresIdleSession: Bool
    ) throws -> [[PluginCellValue]] {
        endLeftoverStream()
        guard let conn else { throw PostgreSQLError.notConnected }
        let status = PQtransactionStatus(conn)
        if requiresIdleSession, status != PQTRANS_IDLE { throw PostgreSQLSessionScopeError.sessionNotIdle }
        guard status == PQTRANS_INTRANS else { return try cells(statement, parameters: parameters).rows }
        _ = try execute(PostgreSQLSessionScopeSQL.settingSavepoint)
        let rows: [[PluginCellValue]]
        do {
            rows = try cells(statement, parameters: parameters).rows
        } catch {
            _ = try? execute(PostgreSQLSessionScopeSQL.settingRollback)
            throw error
        }
        _ = try execute(PostgreSQLSessionScopeSQL.settingRelease)
        return rows
    }

    /// The statement's result once it succeeded: a COPY is refused and a failure thrown here. The caller clears it.
    /// With `parameters` the statement goes through the extended protocol, which takes one statement.
    private func sendStatement(_ query: String, parameters: [PluginCellValue]?) throws -> OpaquePointer {
        endLeftoverStream()
        guard let conn else { throw PostgreSQLError.notConnected }

        let cancelsOutput = cancelsAbandonedOutput(conn)
        let id = cancelHandle.reserveQuery()
        cancelHandle.waitForPendingCancels()
        cancelHandle.querySent(id)
        defer { cancelHandle.queryFinished(id) }
        let result: OpaquePointer?
        if let parameters {
            result = try LibPQParameterBuffers.with(parameters) { values, lengths, formats in
                PQexecParams(conn, query, Int32(parameters.count), nil, values, lengths, formats, 0)
            }
        } else {
            result = PQexec(conn, query)
        }
        return try succeeded(result, conn: conn, cancelsOutput: cancelsOutput, id: id)
    }

    private func succeeded(
        _ result: OpaquePointer?,
        conn: OpaquePointer,
        cancelsOutput: Bool,
        id: UInt64
    ) throws -> OpaquePointer {
        if let copy = result.flatMap(LibPQCopyState.copy(of:)) {
            PQclear(result)
            _ = finishPendingResults(conn, cancellingOutput: cancelsOutput)
            throw PostgreSQLError.unsupported(copy.direction.mobileUnsupportedMessage)
        }
        let status = PQresultStatus(result)
        guard let result, status == PGRES_COMMAND_OK || status == PGRES_TUPLES_OK else {
            let message = result.map { String(cString: PQresultErrorMessage($0)) }
            if result != nil { PQclear(result) }
            if status == PGRES_FATAL_ERROR, cancelHandle.isCancelled(id) { throw CancellationError() }
            throw PostgreSQLError.queryFailed(
                message ?? (status == PGRES_FATAL_ERROR ? "Unknown error" : "Unexpected result status")
            )
        }
        return result
    }

    private static func textResult(of result: OpaquePointer, since start: Date) -> RawPGResult {
        guard PQresultStatus(result) == PGRES_TUPLES_OK else {
            return RawPGResult(
                columns: [], columnTypes: [], rows: [],
                rowsAffected: Int(String(cString: PQcmdTuples(result))) ?? 0,
                executionTime: Date().timeIntervalSince(start), isTruncated: false
            )
        }

        let rowCount = Int(PQntuples(result))
        let colCount = Int32(PQnfields(result))
        let oids = (0..<colCount).map { PQftype(result, $0) }
        let columns = (0..<colCount).map { i in PQfname(result, i).map { String(cString: $0) } ?? "col_\(i)" }
        let columnTypes = oids.map(pgTypeName)
        // A text result keeps a bytea's `\x` form.
        let keepsText = columnTypes.map { $0 == "bytea" }

        let maxRows = min(rowCount, 100_000)
        let rows: [[String?]] = (0..<Int32(maxRows)).map { r in
            (0..<colCount).map { c -> String? in
                guard PQgetisnull(result, r, c) == 0, let value = PQgetvalue(result, r, c) else { return nil }
                let bytes = UnsafeRawBufferPointer(start: value, count: Int(PQgetlength(result, r, c)))
                guard !keepsText[Int(c)] else { return LibPQCellDecoding.text(from: bytes) }
                return LibPQCellDecoding.value(from: bytes, oid: oids[Int(c)]).asText
            }
        }

        return RawPGResult(
            columns: columns, columnTypes: columnTypes, rows: rows,
            rowsAffected: 0, executionTime: Date().timeIntervalSince(start), isTruncated: rowCount > 100_000
        )
    }

    private static func cellResult(of result: OpaquePointer, since start: Date) -> PGCellResult {
        guard PQresultStatus(result) == PGRES_TUPLES_OK else {
            return PGCellResult(
                columns: [], columnTypeNames: [], rows: [],
                rowsAffected: Int(String(cString: PQcmdTuples(result))) ?? 0,
                executionTime: Date().timeIntervalSince(start)
            )
        }
        let colCount = Int32(PQnfields(result))
        let oids = (0..<colCount).map { PQftype(result, $0) }
        let rows = (0..<PQntuples(result)).map { r in
            (0..<colCount).map { c in Self.cell(in: result, row: r, column: c, oid: oids[Int(c)]) }
        }
        return PGCellResult(
            columns: (0..<colCount).map { i in PQfname(result, i).map { String(cString: $0) } ?? "col_\(i)" },
            columnTypeNames: oids.map(pgTypeName),
            rows: rows,
            rowsAffected: 0,
            executionTime: Date().timeIntervalSince(start)
        )
    }

    static func cell(in result: OpaquePointer, row: Int32, column: Int32, oid: UInt32) -> PluginCellValue {
        guard PQgetisnull(result, row, column) == 0, let value = PQgetvalue(result, row, column) else { return .null }
        let bytes = UnsafeRawBufferPointer(start: value, count: Int(PQgetlength(result, row, column)))
        return LibPQCellDecoding.value(from: bytes, oid: oid)
    }

    // MARK: - COPY FROM STDIN

    /// One actor call holds the connection from the COPY to its last result, as on the Mac: a statement sent between
    /// them would end the copy. `id` is reserved by the caller, so a Stop reaches the copy while this call runs.
    func copyFromStandardInput(_ statement: String, rows: PluginCopyData, id: UInt64) throws -> RawPGResult {
        endLeftoverStream()
        guard let conn else { throw PostgreSQLError.notConnected }

        let start = Date()
        let cancelsOutput = cancelsAbandonedOutput(conn)
        let handle = cancelHandle
        handle.waitForPendingCancels()
        handle.querySent(id)
        defer { handle.queryFinished(id) }
        let stop = LibPQCopyIn.Stop(
            requested: { handle.isCancelled(id) },
            closing: { false },
            sendCancelRequest: { Self.cancelAndWait(conn) }
        )
        if Task.isCancelled || handle.isCancelled(id) { throw CancellationError() }
        guard let begun = LibPQCopyIn.begin(statement, conn: conn, stop: stop) else {
            throw PostgreSQLError.queryFailed(Self.message(from: conn))
        }
        // A statement that is not a copy-in, the server's refusal of the COPY among them, reads as any other result.
        guard let copy = LibPQCopyState.copy(of: begun), copy.direction == .copyIn else {
            let result = try succeeded(begun, conn: conn, cancelsOutput: cancelsOutput, id: id)
            defer { PQclear(result) }
            return Self.textResult(of: result, since: start)
        }
        PQclear(begun)

        let sent = LibPQCopyIn.send(rows, format: copy.format, conn: conn, stop: stop)
        guard let result = sent.result else { throw PostgreSQLError.queryFailed(Self.message(from: conn)) }
        defer { PQclear(result) }
        switch sent.interruption {
        case .cancelled:
            throw CancellationError()
        case .source(let error):
            throw error
        case .binaryFormat:
            throw PostgreSQLError.unsupported(LibPQCopyIn.binaryRefusal)
        case .connection, nil:
            break
        }
        guard PQresultStatus(result) == PGRES_COMMAND_OK else {
            if cancelHandle.isCancelled(id) { throw CancellationError() }
            throw PostgreSQLError.queryFailed(String(cString: PQresultErrorMessage(result)))
        }
        return Self.textResult(of: result, since: start)
    }

    // From the copy's own thread, so the cancel has reached the server before the copy's results are read.
    private static func cancelAndWait(_ conn: OpaquePointer) {
        guard let cancel = PQgetCancel(conn) else { return }
        defer { PQfreeCancel(cancel) }
        var errbuf = [CChar](repeating: 0, count: 256)
        PQcancel(cancel, &errbuf, Int32(errbuf.count))
    }

    // MARK: - Streaming

    /// One query streams at a time on a connection. Each stream carries its query's id, so the producer
    /// of a stream that a later query replaced can neither read nor end the later one.
    private var stream: PostgreSQLStreamState?

    // With `inReadOnlyTransaction` the state check, the transaction and the statement go out in this one actor call, so
    // nothing else on the session runs between them.
    func beginStream(
        query: String,
        id: UInt64,
        readsOnly: Bool,
        inReadOnlyTransaction: Bool = false
    ) throws -> PGBeginStreamResult {
        endLeftoverStream()
        guard let conn else { throw PostgreSQLError.notConnected }

        let cancelsOutput = cancelsAbandonedOutput(conn)
        let statusAtSend = PQtransactionStatus(conn)
        if inReadOnlyTransaction { try beginReadOnlyTransaction(from: statusAtSend) }
        let state = PostgreSQLStreamState(
            id: id,
            cancelsAbandonedOutput: cancelsOutput,
            cancelsUnreadRows: cancelsOutput && readsOnly,
            transactionStatusAtSend: statusAtSend,
            runsReadOnly: inReadOnlyTransaction
        )
        do {
            try send(query, id: id, on: conn, singleStatement: inReadOnlyTransaction)
        } catch {
            _ = endReadOnlyTransaction(of: state)
            throw error
        }
        guard PQsetSingleRowMode(conn) == 1 else {
            _ = drain(state)
            throw PostgreSQLError.queryFailed("Failed to enter single-row streaming mode")
        }
        guard let firstResult = PQgetResult(conn) else {
            markDrained(state)
            return .commandOk(affectedRows: 0, statusMessage: nil)
        }

        switch PQresultStatus(firstResult) {
        case PGRES_SINGLE_TUPLE:
            state.pendingResult = firstResult
            stream = state
            return .tuples(parseColumns(firstResult))
        case PGRES_TUPLES_OK:
            let columns = parseColumns(firstResult)
            PQclear(firstResult)
            if let error = drainFailure(state) { throw error }
            stream = state
            return .tuples(columns)
        case PGRES_COMMAND_OK:
            let affected = Int(String(cString: PQcmdTuples(firstResult))) ?? 0
            let commandTag = String(cString: PQcmdStatus(firstResult))
            PQclear(firstResult)
            if let error = drainFailure(state) { throw error }
            return .commandOk(
                affectedRows: affected,
                statusMessage: PostgreSQLSessionTransaction.statusMessage(
                    statusAtSend: state.transactionStatusAtSend,
                    commandTag: commandTag,
                    statusAfter: self.conn.map { PQtransactionStatus($0) } ?? PQTRANS_UNKNOWN
                )
            )
        default:
            state.pendingResult = firstResult
            if let error = drainFailure(state) { throw error }
            return .commandOk(affectedRows: 0, statusMessage: nil)
        }
    }

    // Inside an open transaction the wrap would make the user's own transaction read-only.
    private func beginReadOnlyTransaction(from status: PGTransactionStatusType) throws {
        guard status == PQTRANS_IDLE else {
            throw ReadOnlyModeRefusal.sessionNotIdle(message: LibPQReadOnlyTransaction.notIdleMessage(.safeMode))
        }
        do {
            _ = try execute(LibPQReadOnlyTransaction.begin)
        } catch {
            _ = rollBackReadOnlyTransaction()
            throw error
        }
    }

    // Once per stream, after its last result. Nil when the ROLLBACK went through or there was none to send.
    private func endReadOnlyTransaction(of state: PostgreSQLStreamState) -> String? {
        guard state.holdsReadOnlyTransaction else { return nil }
        state.holdsReadOnlyTransaction = false
        return rollBackReadOnlyTransaction()
    }

    // Registered with no query id, so Stop cannot cancel it and leave the read-only transaction open. A connection the
    // drain dropped has nothing to roll back.
    private func rollBackReadOnlyTransaction() -> String? {
        guard let conn else { return nil }
        cancelHandle.waitForPendingCancels()
        guard let result = PQexec(conn, LibPQReadOnlyTransaction.end) else { return Self.message(from: conn) }
        defer { PQclear(result) }
        guard PQresultStatus(result) == PGRES_COMMAND_OK else { return String(cString: PQresultErrorMessage(result)) }
        return nil
    }

    private func drainFailure(_ state: PostgreSQLStreamState) -> (any Error)? {
        drain(state).error(inReadOnlyTransaction: state.runsReadOnly)
    }

    /// A cancel still on its way could reach the server after this query and stop it instead, so the
    /// query waits for it. A consumer that leaves as the query goes out finds nothing in flight to
    /// cancel, so its cancel is sent here once the query is registered.
    private func send(_ query: String, id: UInt64, on conn: OpaquePointer, singleStatement: Bool) throws {
        cancelHandle.waitForPendingCancels()
        try Task.checkCancellation()
        // The extended protocol takes one statement, so no `COMMIT; DELETE ...` can follow a read-only read.
        let sent = singleStatement ? PQsendQueryParams(conn, query, 0, nil, nil, nil, nil, 0) : PQsendQuery(conn, query)
        guard sent == 1 else {
            throw PostgreSQLError.queryFailed(String(cString: PQerrorMessage(conn)))
        }
        cancelHandle.querySent(id)
        if Task.isCancelled {
            cancelHandle.cancel(id)
        }
    }

    /// Returns nil at the end of the rows. Single-row mode reports a statement that fails after its
    /// first rows as an error result in place of the next row, and that error ends the stream.
    /// A stream that a later query replaced ends as cancelled.
    func fetchNextRow(stream id: UInt64, options: StreamOptions, columns: [ColumnInfo]) throws -> [Cell]? {
        guard let state = stream, state.id == id else { throw CancellationError() }
        guard !state.isDrained else { return nil }
        guard let conn else { throw PostgreSQLError.notConnected }

        let readAhead = state.pendingResult
        state.pendingResult = nil
        guard let result = readAhead ?? PQgetResult(conn) else {
            markDrained(state)
            return nil
        }
        guard PQresultStatus(result) == PGRES_SINGLE_TUPLE else {
            state.pendingResult = result
            if let error = drainFailure(state) { throw error }
            return nil
        }
        defer { PQclear(result) }
        return cells(of: result, options: options, columns: columns)
    }

    // Up to `limit` rows of an export stream, nil at its end. A failure behind the rows ends the stream with it.
    func fetchExportRows(stream id: UInt64, limit: Int) throws -> [[PluginCellValue]]? {
        guard let state = stream, state.id == id else { throw CancellationError() }
        guard let conn else { throw PostgreSQLError.notConnected }
        var rows: [[PluginCellValue]] = []
        while rows.count < limit, !state.isDrained {
            let readAhead = state.pendingResult
            state.pendingResult = nil
            guard let result = readAhead ?? PQgetResult(conn) else {
                markDrained(state)
                break
            }
            guard PQresultStatus(result) == PGRES_SINGLE_TUPLE else {
                state.pendingResult = result
                if let error = drainFailure(state) { throw error }
                break
            }
            rows.append((0..<PQnfields(result)).map { c in Self.cell(in: result, row: 0, column: c, oid: PQftype(result, c)) })
            PQclear(result)
        }
        return rows.isEmpty ? nil : rows
    }

    /// An error after a cancel is the cancel's own, so it ends the stream without a failure.
    func endStream(_ id: UInt64) throws {
        guard let state = stream, state.id == id else { return }
        stream = nil
        let end = drain(state)
        guard end != .cancelled, let error = end.error(inReadOnlyTransaction: state.runsReadOnly) else { return }
        throw error
    }

    func endStreamAtRowCap(_ id: UInt64) throws {
        if let state = stream, state.id == id {
            cancelUnreadRows(of: state)
        }
        try endStream(id)
    }

    /// Draining rows nobody will read would pull every one of them over the network, so the statement is
    /// cancelled first, as the Mac does; not when the rows have all arrived, or when the cancel would abort the
    /// open transaction.
    private func cancelUnreadRows(of state: PostgreSQLStreamState) {
        guard state.cancelsUnreadRows, let conn, rowsRemain(in: state, conn: conn) else { return }
        cancelHandle.cancel(state.id)
    }

    /// Reads only what has already arrived, so the cap never waits on the server for a row it would
    /// discard. A result taken here that is not a row is left for the drain to report.
    private func rowsRemain(in state: PostgreSQLStreamState, conn: OpaquePointer) -> Bool {
        guard !state.isDrained else { return false }
        if let readAhead = state.pendingResult {
            return PQresultStatus(readAhead) == PGRES_SINGLE_TUPLE
        }
        guard PQconsumeInput(conn) == 1 else { return false }
        guard PQisBusy(conn) == 0 else { return true }
        guard let next = PQgetResult(conn) else {
            markDrained(state)
            return false
        }
        guard PQresultStatus(next) == PGRES_SINGLE_TUPLE else {
            state.pendingResult = next
            return false
        }
        PQclear(next)
        return true
    }

    /// A new query ends the stream still in flight; that stream's producer then finds its id gone.
    private func endLeftoverStream() {
        guard let leftover = stream else { return }
        stream = nil
        cancelUnreadRows(of: leftover)
        _ = drain(leftover)
    }

    // The connection closes next, which ends a read-only transaction on the server.
    private func discardStream() {
        guard let state = stream else { return }
        stream = nil
        if let readAhead = state.pendingResult { PQclear(readAhead) }
        state.pendingResult = nil
        state.holdsReadOnlyTransaction = false
        markDrained(state)
    }

    private func markDrained(_ state: PostgreSQLStreamState) {
        state.isDrained = true
        cancelHandle.queryFinished(state.id)
        if let failure = endReadOnlyTransaction(of: state) {
            Self.logger.warning("The read-only transaction did not roll back: \(failure, privacy: .private)")
        }
    }

    // The ROLLBACK goes out once the results are read and the query is no longer in flight. Its failure is the stream's
    // when the statement itself ended cleanly.
    private func drain(_ state: PostgreSQLStreamState) -> PostgreSQLStreamEnd {
        guard !state.isDrained else { return .completed }
        let end = drainResults(state)
        let rollbackFailure = endReadOnlyTransaction(of: state)
        guard end == .completed, let rollbackFailure else { return end }
        return .failed(rollbackFailure)
    }

    // Reads every result the stream's query still has in flight, ending any COPY among them.
    private func drainResults(_ state: PostgreSQLStreamState) -> PostgreSQLStreamEnd {
        state.isDrained = true
        defer { cancelHandle.queryFinished(state.id) }
        var readAhead = state.pendingResult
        state.pendingResult = nil
        guard let conn else {
            if let readAhead { PQclear(readAhead) }
            return .completed
        }
        let cancellingOutput = state.cancelsAbandonedOutput
        let drained = PostgreSQLStreamDrain.drain(
            nextResult: {
                guard let result = readAhead ?? PQgetResult(conn) else { return nil }
                readAhead = nil
                defer { PQclear(result) }
                return Self.pendingResult(of: result)
            },
            endCopy: { LibPQCopyState.end($0, conn: conn, cancellingOutput: cancellingOutput) },
            afterCancel: cancelHandle.isCancelled(state.id)
        )
        dropConnectionIfStuck(drained.outcome)
        return drained.end
    }

    private static func pendingResult(of result: OpaquePointer) -> PostgreSQLPendingResult {
        if let copy = LibPQCopyState.copy(of: result) { return .copy(copy) }
        guard PostgreSQLStreamDrain.isFailure(PQresultStatus(result)) else { return .completed }
        return .failed(
            String(cString: PQresultErrorMessage(result)),
            sqlState: PQresultErrorField(result, sqlStateField).map { String(cString: $0) }
        )
    }

    // PG_DIAG_SQLSTATE, a character macro Swift does not import.
    private static let sqlStateField = Int32(UInt8(ascii: "C"))

    private func cells(of result: OpaquePointer, options: StreamOptions, columns: [ColumnInfo]) -> [Cell] {
        columns.indices.map { c -> Cell in
            let col = Int32(c)
            let value = Self.cell(in: result, row: 0, column: col, oid: PQftype(result, col))
            guard !value.isNull else { return .null }
            let ref = makeCellRef(column: columns[c].name, columns: columns, result: result, options: options)
            return PostgreSQLDriver.cell(from: value, columnTypeName: columns[c].typeName, options: options, ref: ref)
        }
    }

    private func finishPendingResults(_ conn: OpaquePointer, cancellingOutput: Bool) -> LibPQDrainOutcome {
        let outcome = LibPQCopyState.finishPendingResults(conn, cancellingOutput: cancellingOutput)
        dropConnectionIfStuck(outcome)
        return outcome
    }

    private func dropConnectionIfStuck(_ outcome: LibPQDrainOutcome) {
        guard let stuck = outcome.stuckInCopy else { return }
        Self.logger.fault(
            "libpq stayed in \(String(describing: stuck.direction), privacy: .public); dropping the connection"
        )
        close()
    }

    /// Cancelling inside a transaction block aborts it, so the cancel that keeps a `COPY TO STDOUT`
    /// from transferring the whole table is sent only outside one.
    private func cancelsAbandonedOutput(_ conn: OpaquePointer) -> Bool {
        PQtransactionStatus(conn) != PQTRANS_INTRANS
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "PostgreSQLActor")

    private func parseColumns(_ result: OpaquePointer) -> [ColumnInfo] {
        let colCount = Int(PQnfields(result))
        var cols: [ColumnInfo] = []
        for i in 0..<colCount {
            let name = PQfname(result, Int32(i)).map { String(cString: $0) } ?? "col_\(i)"
            let oid = PQftype(result, Int32(i))
            cols.append(ColumnInfo(
                name: name,
                typeName: pgTypeName(oid),
                isPrimaryKey: false,
                isNullable: true,
                defaultValue: nil,
                comment: nil,
                characterMaxLength: nil,
                ordinalPosition: i
            ))
        }
        return cols
    }

    private func makeCellRef(column: String, columns: [ColumnInfo], result: OpaquePointer, options: StreamOptions) -> CellRef? {
        guard let lazyContext = options.lazyContext, !lazyContext.primaryKeyColumns.isEmpty else { return nil }
        var pkComponents: [PrimaryKeyComponent] = []
        for pkColumn in lazyContext.primaryKeyColumns {
            guard let columnIndex = columns.firstIndex(where: { $0.name == pkColumn }) else { return nil }
            let col = Int32(columnIndex)
            guard PQgetisnull(result, 0, col) == 0 else { return nil }
            guard let cValue = PQgetvalue(result, 0, col) else { return nil }
            pkComponents.append(PrimaryKeyComponent(column: pkColumn, value: String(cString: cValue)))
        }
        return CellRef(table: lazyContext.table, column: column, primaryKey: pkComponents)
    }
}

nonisolated enum PGBeginStreamResult: Sendable {
    case tuples([ColumnInfo])
    case commandOk(affectedRows: Int, statusMessage: String?)
}

/// Confined to `PostgreSQLActor`, which owns the connection the stream reads.
nonisolated private final class PostgreSQLStreamState {
    let id: UInt64
    /// Read before the query goes out: once it is in flight the status is PQTRANS_ACTIVE.
    let cancelsAbandonedOutput: Bool
    /// A cancel rolls back the whole statement, so rows nobody will read are cut short only for a read: an
    /// `UPDATE ... RETURNING` past the row cap has to finish, or its write is undone.
    let cancelsUnreadRows: Bool
    let transactionStatusAtSend: PGTransactionStatusType
    // The statement ran in Read-Only's read-only transaction, so a refusal state is Read-Only's refusal.
    let runsReadOnly: Bool
    /// A result read before its turn: the first row, or what the row-cap check took off the wire.
    var pendingResult: OpaquePointer?
    var isDrained = false
    // Until the ROLLBACK goes out.
    var holdsReadOnlyTransaction: Bool

    init(
        id: UInt64,
        cancelsAbandonedOutput: Bool,
        cancelsUnreadRows: Bool,
        transactionStatusAtSend: PGTransactionStatusType,
        runsReadOnly: Bool = false
    ) {
        self.id = id
        self.cancelsAbandonedOutput = cancelsAbandonedOutput
        self.cancelsUnreadRows = cancelsUnreadRows
        self.transactionStatusAtSend = transactionStatusAtSend
        self.runsReadOnly = runsReadOnly
        holdsReadOnlyTransaction = runsReadOnly
    }
}

// MARK: - Cancellation

/// Which query a cancel is for. A connection runs one query at a time, so a cancel is taken only for
/// the query in flight; one that arrives before its query is sent, or after it ends, is dropped and
/// can never mark the next query.
nonisolated struct PostgreSQLQueryCancels: Equatable, Sendable {
    private var lastQuery: UInt64 = 0
    private(set) var inFlight: UInt64?
    private var cancelled: UInt64?

    mutating func reserve() -> UInt64 {
        lastQuery &+= 1
        return lastQuery
    }

    mutating func sent(_ query: UInt64) {
        inFlight = query
    }

    mutating func finished(_ query: UInt64) {
        guard inFlight == query else { return }
        inFlight = nil
    }

    mutating func detach() {
        inFlight = nil
    }

    /// Returns whether a cancel has to go out: once per query, and only while that query is in flight.
    mutating func cancel(_ query: UInt64) -> Bool {
        guard inFlight == query, cancelled != query else { return false }
        cancelled = query
        return true
    }

    mutating func cancelInFlight() -> Bool {
        guard let inFlight else { return false }
        return cancel(inFlight)
    }

    func isCancelled(_ query: UInt64) -> Bool {
        cancelled == query
    }
}

/// A copy of the backend's identity that holds none of the connection, so `PQcancel` may run on any
/// thread, even while the connection closes. It is freed when its last holder lets go, so a cancel
/// still under way never meets a freed object.
nonisolated private final class PostgreSQLCancelKey: @unchecked Sendable {
    private let object: OpaquePointer

    init?(connection: OpaquePointer) {
        guard let object = PQgetCancel(connection) else { return nil }
        self.object = object
    }

    deinit {
        PQfreeCancel(object)
    }

    func send() {
        var errbuf = [CChar](repeating: 0, count: 256)
        PQcancel(object, &errbuf, Int32(errbuf.count))
    }
}

/// Stop has to reach a statement while the actor sits blocked in libpq on it, so the cancel key and
/// the query in flight live here, outside the actor. The lock is never held across a libpq call:
/// `PQcancel` is a network round trip, and holding it there would stall every query start and close.
nonisolated private final class PostgreSQLCancelHandle: @unchecked Sendable {
    private static let queue = DispatchQueue(
        label: "com.TablePro.mobile.libpq.cancel",
        qos: .userInitiated,
        attributes: .concurrent
    )

    private let lock = NSLock()
    private let sending = DispatchGroup()
    private var key: PostgreSQLCancelKey?
    private var queries = PostgreSQLQueryCancels()

    func attach(_ key: PostgreSQLCancelKey?) {
        lock.withLock { self.key = key }
    }

    /// Runs before `PQfinish`. A cancel already under way holds its own reference to the key.
    func detach() {
        lock.withLock {
            key = nil
            queries.detach()
        }
    }

    func reserveQuery() -> UInt64 {
        lock.withLock { queries.reserve() }
    }

    func querySent(_ query: UInt64) {
        lock.withLock { queries.sent(query) }
    }

    func queryFinished(_ query: UInt64) {
        lock.withLock { queries.finished(query) }
    }

    func isCancelled(_ query: UInt64) -> Bool {
        lock.withLock { queries.isCancelled(query) }
    }

    /// The send is registered in the same critical section that marks the query, so a query that ends
    /// right after the mark still finds the cancel pending and waits for it before the next one goes out.
    func cancel(_ query: UInt64) {
        send(lock.withLock { pendingSend(if: queries.cancel(query)) })
    }

    func cancelInFlight() {
        send(lock.withLock { pendingSend(if: queries.cancelInFlight()) })
    }

    private func pendingSend(if accepted: Bool) -> PostgreSQLCancelKey? {
        guard accepted, let key else { return nil }
        sending.enter()
        return key
    }

    /// A cancel still on its way could reach the server after the next query and stop that one instead.
    func waitForPendingCancels() {
        sending.wait()
    }

    /// `PQcancel` connects to the server and waits on it, so it never runs on the caller's thread,
    /// which can be the main thread.
    private func send(_ key: PostgreSQLCancelKey?) {
        guard let key else { return }
        Self.queue.async {
            key.send()
            self.sending.leave()
        }
    }
}

/// A result read while a stream ends, reduced to what decides how the stream ends.
nonisolated enum PostgreSQLPendingResult: Equatable, Sendable {
    case copy(LibPQCopy)
    case failed(String, sqlState: String? = nil)
    case completed
}

nonisolated enum PostgreSQLStreamEnd: Equatable, Sendable {
    case completed
    case cancelled
    case abandonedCopy(LibPQCopyDirection)
    case failed(String, sqlState: String? = nil)

    var error: (any Error)? {
        error(inReadOnlyTransaction: false)
    }

    // In Read-Only's read-only transaction a refusal state is the engine holding Read-Only, not a failed query.
    func error(inReadOnlyTransaction: Bool) -> (any Error)? {
        switch self {
        case .completed:
            return nil
        case .cancelled:
            return CancellationError()
        case .abandonedCopy(let direction):
            return PostgreSQLError.unsupported(direction.mobileUnsupportedMessage)
        case .failed(let message, let sqlState):
            guard inReadOnlyTransaction, LibPQReadOnlyTransaction.isRefusal(sqlState: sqlState) else {
                return PostgreSQLError.queryFailed(message)
            }
            return ReadOnlyModeRefusal.refused(
                message: LibPQReadOnlyTransaction.refusalMessage(.safeMode), serverMessage: message
            )
        }
    }
}

nonisolated enum PostgreSQLStreamDrain {
    /// libpq reports a failed statement as FATAL_ERROR and a reply it could not parse as BAD_RESPONSE.
    static func isFailure(_ status: ExecStatusType) -> Bool {
        status == PGRES_FATAL_ERROR || status == PGRES_BAD_RESPONSE
    }

    /// `LibPQPendingResultDrain` keeps COPY states alone, so a statement that failed behind the first
    /// result ended as a success. The first failure is kept here; after a cancel it is that cancel's
    /// error, which is asked only once the results are in, since Stop can land while they drain.
    /// A COPY wins, because ending it is what provokes an error after it.
    static func drain(
        nextResult: () -> PostgreSQLPendingResult?,
        endCopy: (LibPQCopy) -> Void,
        afterCancel: @autoclosure () -> Bool
    ) -> (end: PostgreSQLStreamEnd, outcome: LibPQDrainOutcome) {
        var firstFailure: (message: String, sqlState: String?)?
        let outcome = LibPQPendingResultDrain.drain(
            nextResult: {
                switch nextResult() {
                case .copy(let copy):
                    return .copy(copy)
                case .failed(let message, let sqlState):
                    if firstFailure == nil { firstFailure = (message, sqlState) }
                    return .completed
                case .completed:
                    return .completed
                case nil:
                    return nil
                }
            },
            endCopy: endCopy
        )
        let end: PostgreSQLStreamEnd
        if let copy = outcome.abandonedCopy {
            end = .abandonedCopy(copy.direction)
        } else if let firstFailure {
            end = afterCancel() ? .cancelled : .failed(firstFailure.message, sqlState: firstFailure.sqlState)
        } else {
            end = .completed
        }
        return (end: end, outcome: outcome)
    }
}

nonisolated private func pgTypeName(_ oid: UInt32) -> String {
    PostgreSQLCatalogTypeNames.builtinTypeName(for: oid) ?? PostgreSQLCatalogTypeNames.unresolved
}

nonisolated private struct RawPGResult: Sendable {
    let columns: [String]
    let columnTypes: [String]
    let rows: [[String?]]
    let rowsAffected: Int
    let executionTime: TimeInterval
    let isTruncated: Bool
}

nonisolated private struct PGCellResult: Sendable {
    let columns: [String]
    let columnTypeNames: [String]
    let rows: [[PluginCellValue]]
    let rowsAffected: Int
    let executionTime: TimeInterval

    var pluginResult: PluginQueryResult {
        PluginQueryResult(
            columns: columns,
            columnTypeNames: columnTypeNames,
            rows: rows,
            rowsAffected: rowsAffected,
            executionTime: executionTime
        )
    }
}

nonisolated extension PostgreSQLDriver {
    // The grid's cell for a value decoded as the Mac decodes it: a boolean reads `true`, a bytea is its bytes.
    static func cell(from value: PluginCellValue, columnTypeName: String, options: StreamOptions, ref: CellRef?) -> Cell {
        switch value {
        case .null:
            return .null
        case .bytes(let data):
            return .binary(byteCount: data.count, ref: ref)
        case .text(let text):
            return Cell.from(legacyValue: text, columnTypeName: columnTypeName, options: options, ref: ref)
        }
    }
}

// One consumer pulls it, so one call at a time reaches it.
nonisolated private final class PostgreSQLExportCursor: @unchecked Sendable {
    private enum Phase {
        case pending
        case streaming
        case finished
    }

    // Rows per actor call: single-row mode hands over one row per result.
    private static let rowsPerBatch = 1_000

    private let actor: PostgreSQLActor
    private let query: String
    private let readsOnly: Bool
    private let inReadOnlyTransaction: Bool
    private let id: UInt64
    private var phase = Phase.pending

    init(actor: PostgreSQLActor, query: String, readsOnly: Bool, inReadOnlyTransaction: Bool) {
        self.actor = actor
        self.query = query
        self.readsOnly = readsOnly
        self.inReadOnlyTransaction = inReadOnlyTransaction
        self.id = actor.cancelHandle.reserveQuery()
    }

    // A stream let go before its end: the rows it never read are cancelled where that cannot abort a transaction.
    deinit {
        guard phase == .streaming else { return }
        let actor = actor
        let id = id
        Task { try? await actor.endStreamAtRowCap(id) }
    }

    func next() async throws -> PluginStreamElement? {
        do {
            switch phase {
            case .finished:
                return nil
            case .pending:
                let begun = try await cancellingOnStop {
                    try await $0.beginStream(
                        query: self.query,
                        id: self.id,
                        readsOnly: self.readsOnly,
                        inReadOnlyTransaction: self.inReadOnlyTransaction
                    )
                }
                guard case .tuples(let columns) = begun else {
                    phase = .finished
                    return .header(PluginStreamHeader(columns: [], columnTypeNames: []))
                }
                phase = .streaming
                return .header(PluginStreamHeader(columns: columns.map(\.name), columnTypeNames: columns.map(\.typeName)))
            case .streaming:
                if let rows = try await cancellingOnStop({ try await $0.fetchExportRows(stream: self.id, limit: Self.rowsPerBatch) }) {
                    return .rows(rows)
                }
                phase = .finished
                try await actor.endStream(id)
                return nil
            }
        } catch {
            phase = .finished
            try? await actor.endStream(id)
            throw error
        }
    }

    private func cancellingOnStop<T: Sendable>(_ body: @Sendable (PostgreSQLActor) async throws -> T) async throws -> T {
        let actor = actor
        let id = id
        return try await withTaskCancellationHandler {
            try await body(actor)
        } onCancel: {
            actor.cancelHandle.cancel(id)
        }
    }
}

// MARK: - Errors

nonisolated enum PostgreSQLError: Error, LocalizedError {
    case connectionFailed(String)
    // The connect never reached the server: it timed out or the socket failed on this device.
    case unreachable(String)
    case notConnected
    case queryFailed(String)
    case unsupported(String)

    var errorDescription: String? {
        switch self {
        case .connectionFailed(let msg), .unreachable(let msg): return "PostgreSQL connection failed: \(Self.trimmed(msg))"
        case .notConnected: return "Not connected to PostgreSQL database"
        case .queryFailed(let msg): return "PostgreSQL query failed: \(Self.trimmed(msg))"
        case .unsupported(let msg): return msg
        }
    }

    // libpq ends each message with a line break and starts a hint's line with a tab, laid out for a terminal.
    private static func trimmed(_ message: String) -> String {
        message.split(separator: "\n")
            .map { $0.drop { $0 == "\t" } }
            .joined(separator: "\n")
            .trimmingCharacters(in: .whitespacesAndNewlines)
    }
}
