//
//  MySQLPluginDriver.swift
//  MySQLDriverPlugin
//
//  MySQL/MariaDB plugin driver conforming to PluginDatabaseDriver
//

import Foundation
import os
import TableProMySQLCore
import TableProPluginKit

final class MySQLPluginDriver: PluginDatabaseDriver, @unchecked Sendable {
    private let config: DriverConnectionConfig
    private var mariadbConnection: MariaDBPluginConnection?
    // Outlives each server connection, so a Stop while a released one is taken back still holds back the statement
    // waiting for it.
    private let statementTickets = PluginStatementTickets()
    private var _serverVersion: String?
    // What a fork reported of its own release at connect. Guarded by `sessionLock`, like `_serverVersion`.
    private var _serverReleaseText: String?
    private var _activeDatabase: String

    /// The database a metadata read is scoped to. MySQL has no schema level, so this is what a
    /// caller means by "schema" everywhere in the catalog queries.
    ///
    /// Guarded by `sessionLock`, because `switchDatabase` writes it from whichever task made the
    /// switch and `connect()` reads it from the reacquire task to decide what to reconnect to.
    var activeDatabaseName: String {
        sessionLock.withLock { _activeDatabase }
    }

    // StarRocks only: the catalog `_activeDatabase` lives in, which every reconnect enters again.
    private var _activeCatalog: String

    var starrocksScope: StarRocksCatalog.Scope {
        sessionLock.withLock { StarRocksCatalog.Scope(catalog: _activeCatalog, database: _activeDatabase) }
    }

    internal var cachedPrivilegeCatalog: PluginPrivilegeCatalog?

    /// One verdict per database about whether `information_schema` describes it, learned from the
    /// reads the driver already makes. It survives a reconnect, because the server on the other end
    /// is the same one, and `disconnect()` clears it because the next one may not be.
    internal let catalogVisibility = MySQLCatalogVisibilityLedger()

    private var _flavor: MySQLServerFlavor

    var flavor: MySQLServerFlavor { sessionLock.withLock { _flavor } }

    /// What the session is holding that a reconnect would destroy. The open transaction comes
    /// from the server's status flags; the rest is read from the statements that go through the
    /// driver, because MySQL will not answer those: measured on 8.4.11, an ordinary user is
    /// refused on every table that would report its own temporary tables, variables or locks.
    private var footprint: MySQLSessionFootprint {
        get { ledger.footprint }
        set { ledger.footprint = newValue }
    }
    private var ledger = MySQLFootprintLedger()

    /// Set by `applyQueryTimeout` so any reconnect can put it back. The server forgets it, and a
    /// silently untimed session is how a runaway query stopped being interruptible.
    private var appliedQueryTimeoutSeconds: Int?

    /// True while the server connection has been handed back and the session is waiting to take
    /// another on its next use.
    private var isReleased = false

    // True from retiring a dropped connection, or asking for a new one, until that one is open or has failed.
    private var isReplacing = false

    // The number of the reply `footprint` last took the transaction from, on the connection the driver holds.
    private var transactionReplyTaken: UInt64 = 0

    private let idleReleaseTimer = MySQLIdleReleaseTimer()

    private var sessionLoss = MySQLSessionLoss()

    /// Whether this server keeps database names that differ only in letter case apart. It survives a
    /// reconnect to the same server, and `disconnect()` clears it because the next one may differ.
    private var _schemaNamesAreCaseSensitive: Bool?

    internal var cachedSchemaNamesAreCaseSensitive: Bool? {
        get { sessionLock.withLock { _schemaNamesAreCaseSensitive } }
        set { sessionLock.withLock { _schemaNamesAreCaseSensitive = newValue } }
    }

    // Catalog reads that run side by side share this one `lower_case_table_names` read.
    private var _schemaNameCaseRead: Task<Bool?, Never>?

    internal enum SchemaNameCase {
        case known(Bool)
        case reading(Task<Bool?, Never>)
    }

    internal func schemaNameCase(startingRead read: @escaping @Sendable () async -> Bool?) -> SchemaNameCase {
        sessionLock.withLock {
            if let known = _schemaNamesAreCaseSensitive { return .known(known) }
            if let inFlight = _schemaNameCaseRead { return .reading(inFlight) }
            let task = Task { await read() }
            _schemaNameCaseRead = task
            return .reading(task)
        }
    }

    // A read a disconnect overtook or that failed stores nothing, so the next caller asks again.
    internal func settleSchemaNameCaseRead(_ read: Task<Bool?, Never>, answer: Bool?) {
        sessionLock.withLock {
            guard _schemaNameCaseRead == read else { return }
            _schemaNameCaseRead = nil
            if let answer { _schemaNamesAreCaseSensitive = answer }
        }
    }

    /// Which `information_schema` columns this server has, keyed `TABLE.COLUMN`. Kept and cleared like
    /// `_schemaNamesAreCaseSensitive`.
    private var _catalogColumnPresence: [String: Bool] = [:]

    internal func cachedCatalogColumnPresence(_ key: String) -> Bool? {
        sessionLock.withLock { _catalogColumnPresence[key] }
    }

    internal func cacheCatalogColumnPresence(_ key: String, _ present: Bool) {
        sessionLock.withLock { _catalogColumnPresence[key] = present }
    }

    // Guards `mariadbConnection`, `_flavor`, `footprint`, `appliedQueryTimeoutSeconds`, `isReleased`,
    // `isReplacing`, `transactionReplyTaken`, `sessionLoss`, `_schemaNamesAreCaseSensitive`, `_schemaNameCaseRead`,
    // `_catalogColumnPresence` and `lastActivity`. The idle timer and the reads of a schema load run beside each other,
    // and a connection swapped out while another task picks it up is freed under that task. Nothing calls into the
    // connection while holding it: the connection asks the driver back under this lock from its deadline queue.
    private let sessionLock = NSLock()

    private var lastActivity = ContinuousClock.now

    /// The re-acquisition in flight, so concurrent callers await one attempt instead of racing.
    private var reacquireTask: Task<Void, Error>?

    // Set around the re-acquisition's own query timeout statement, which must not wait on the attempt it is part of.
    @TaskLocal private static var isReacquiring = false

    /// Set by `disconnect()`. An idle release also leaves `mariadbConnection` nil, so nil alone
    /// cannot say whether the session is waiting to be used again or is over: without this, work
    /// still queued when the user disconnected would open a fresh server connection behind them.
    private var isDisconnected = false

    /// How many calls hold the connection right now. A release that ignores this can null the
    /// connection between `requireConnection` returning and the query reaching the server.
    private var activeOperations = 0

    var operationsInProgress: Int { sessionLock.withLock { activeOperations } }

    // Set once a flight breaks on this connection's path, so the reads go one by one until the next connect.
    private var flightsRefused = false

    internal static let logger = Logger(subsystem: "com.TablePro", category: "MySQLPluginDriver")

    var currentSchema: String? {
        guard flavor.isStarRocks else { return nil }
        return activeDatabaseName.nilIfEmpty
    }

    var currentDatabase: String? {
        guard flavor.isStarRocks else { return nil }
        return starrocksScope.catalog
    }

    var serverVersion: String? { sessionLock.withLock { _serverVersion } }

    var serverIdentity: PluginServerIdentity? {
        sessionLock.withLock {
            _serverVersion.map { _flavor.serverIdentity(banner: $0, releaseText: _serverReleaseText) }
        }
    }

    // The banner and the flavor together, taken under one lock. `connect()` writes both in the same block, so reading
    // them separately can pair a new banner with the old flavor: a `10.1.48-MariaDB` banner under `.mysql` clears an
    // 8.0.16 floor, because 10 is above 8.
    internal var bannerAndFlavor: (banner: String?, flavor: MySQLServerFlavor) {
        sessionLock.withLock { (_serverVersion, _flavor) }
    }

    internal var catalogQuotesDefaults: Bool {
        let identity = bannerAndFlavor
        return MySQLServerVersion.quotesColumnDefault(banner: identity.banner, flavor: identity.flavor)
    }
    var supportsSchemas: Bool { flavor.isStarRocks }
    var supportsTransactions: Bool { !flavor.isStarRocks }
    // The data dictionary keys a routine by schema, type and name, so function `calc` and procedure `calc` coexist.
    var routinesShareOneNamespace: Bool { false }
    var requiresBackslashEscapingInLiterals: Bool { true }

    /// `NO_BACKSLASH_ESCAPES` from the status flags of the last reply the connection read. Databend reports no such
    /// flag, so it says nothing.
    var sessionLexicalState: PluginSessionLexicalState? {
        guard !flavor.isDatabend else { return nil }
        let connection = sessionLock.withLock { mariadbConnection }
        return MySQLLexicalFeatures.sessionState(
            noBackslashEscapes: connection?.noBackslashEscapes, comments: connection?.commentRules
        )
    }

    /// The features this session's statements are split with when the plugin reads them itself.
    private var lexicalFeatures: SQLLexicalFeatures {
        let (connection, flavor) = sessionLock.withLock { (mariadbConnection, _flavor) }
        return MySQLLexicalFeatures.features(
            for: flavor, noBackslashEscapes: connection?.noBackslashEscapes, comments: connection?.commentRules
        )
    }

    private var noBackslashEscapes: Bool? {
        sessionLock.withLock { mariadbConnection }?.noBackslashEscapes
    }

    /// How this session reads a quoted literal. Databend reports no `NO_BACKSLASH_ESCAPES` flag and
    /// always reads backslash escapes.
    var literalSpelling: MySQLLiteralSpelling {
        guard !flavor.isDatabend else { return .backslashEscapes }
        return MySQLLiteralSpelling(noBackslashEscapes: noBackslashEscapes)
    }

    /// Read live by the app, after `connect()` has written the banner it is gated on.
    var capabilities: PluginCapabilities {
        guard !flavor.isDatabend else { return Self.databendCapabilities }
        guard !flavor.isStarRocks else { return Self.starrocksCapabilities }
        var capabilities: PluginCapabilities = [
            .parameterizedQueries,
            .transactions,
            .alterTableDDL,
            .foreignKeyToggle,
            .cancelQuery,
            .storedProcedures,
            .userFunctions,
            .schemaCompare,
            .dataCompare,
        ]
        if holdsForServer(MySQLServerVersion.hasCreateUser(banner:flavor:)) {
            capabilities.insert(.userManagement)
        }
        if listsTemporaryTables {
            capabilities.insert(.temporaryTables)
        }
        if flavor.enforcesReadOnlyTransactions {
            capabilities.insert(.readOnlyStatements)
        }
        if holdsForServer(MySQLReadOnlyTransaction.isAvailable(banner:flavor:)) {
            capabilities.insert(.enforcesReadOnlyMode)
        }
        return capabilities
    }

    func quoteIdentifier(_ name: String) -> String {
        flavor.isDatabend ? DatabendCatalog.quoteIdentifier(name) : mysqlQuoteIdentifier(name)
    }

    // The backslash form under every session: the host also writes dumps and copied INSERTs with this, and a dump
    // declares a mode without NO_BACKSLASH_ESCAPES, so the single-quote form would end early on restore.
    func escapeStringLiteral(_ value: String) -> String {
        flavor.isDatabend ? DatabendLiteral.escapeString(value) : mysqlEscapeStringLiteral(value)
    }

    init(config: DriverConnectionConfig) {
        let flavor = Self.initialFlavor(for: config)
        let scope = flavor.isStarRocks ? StarRocksCatalog.Scope(configuredDatabase: config.database) : nil
        self.config = config
        self._flavor = flavor
        self._activeDatabase = scope?.database ?? config.database
        self._activeCatalog = scope?.catalog ?? StarRocksCatalog.defaultCatalog
    }

    /// The timer's task outlives the driver it was started for, so a driver dropped without
    /// `disconnect()` leaves it waking forever on a connection nobody can reach.
    deinit {
        let timer = idleReleaseTimer
        Task { await timer.stop() }
    }

    // MARK: - Connection

    func connect() async throws {
        try await open(password: config.password)
    }

    private func open(password: String) async throws {
        let sslConfig = config.ssl
        let connectTimeout = MySQLConnectTimeout(additionalFields: config.additionalFields)
        let connectDeadline = MySQLConnectDeadline(timeout: connectTimeout)
        let kerberos = try await MariaDBKerberosSignIn.resolve(
            additionalFields: config.additionalFields,
            deadline: connectDeadline
        )

        // A StarRocks handshake database is read in default_catalog, so the scope is entered after connecting.
        let entersStarRocksScope = Self.initialFlavor(for: config).isStarRocks
        let transport = MySQLTransport(host: config.host, port: config.port, additionalFields: config.additionalFields)
        let conn = MariaDBPluginConnection(
            transport: transport,
            user: config.username,
            password: kerberos == nil ? password : nil,
            database: entersStarRocksScope ? "" : activeDatabaseName,
            sslConfig: sslConfig,
            enableCleartextPlugin: config.additionalFields["enableCleartextPlugin"] == "true",
            tunnelSecuresTransport: config.additionalFields["tunnelSecuresTransport"] == "true",
            tlsServerName: MariaDBTLSMode.serverName(for: config, transport: transport),
            queryTimeoutSeconds: config.additionalFields["queryTimeoutSeconds"].flatMap { Int($0) } ?? 0,
            connectionEncoding: MySQLConnectionEncoding(additionalFields: config.additionalFields),
            connectTimeoutMilliseconds: connectTimeout.milliseconds,
            refreshPassword: config.refreshPassword,
            kerberos: kerberos,
            statementTickets: statementTickets
        )

        try await conn.connect(deadline: connectDeadline)
        let resolvedFlavor: MySQLServerFlavor
        let releaseText: String?
        do {
            let resolved = try await resolveFlavor(
                on: conn,
                variant: config.additionalFields["driverVariant"],
                deadline: connectDeadline
            )
            resolvedFlavor = resolved.flavor
            releaseText = resolved.releaseText
            let killTarget = try await killTarget(
                for: resolvedFlavor,
                on: conn,
                deadline: connectDeadline
            )
            conn.adopt(flavor: resolvedFlavor, killTarget: killTarget)
            conn.adopt(commentRules: try await commentRules(for: resolvedFlavor, on: conn, deadline: connectDeadline))
            let connection = ObjectIdentifier(conn)
            conn.adopt(sessionMayEnd: { [weak self] in
                self?.noteSessionMayEnd(on: connection)
                return true
            })
            try await conn.completeConnect(deadline: connectDeadline)
            if entersStarRocksScope {
                let scope = starrocksScope
                if !scope.isServerDefault {
                    _ = try await conn.executeConnectQuery(scope.enterStatement, deadline: connectDeadline)
                }
            }
        } catch {
            conn.disconnect()
            throw error
        }
        let banner = conn.serverVersion()
        sessionLock.withLock {
            mariadbConnection = conn
            transactionReplyTaken = 0
            _serverVersion = banner
            _serverReleaseText = releaseText
            _flavor = resolvedFlavor
            isReleased = false
            isReplacing = false
            isDisconnected = false
            sessionLoss.reset()
            lastActivity = ContinuousClock.now
        }
        await startIdleReleaseIfRequested()
    }

    func disconnect() {
        let timer = idleReleaseTimer
        Task { await timer.stop() }
        catalogVisibility.clear()
        let initialFlavor = Self.initialFlavor(for: config)
        let ended = sessionLock.withLock { () -> (connection: MariaDBPluginConnection?, inFlight: Task<Void, Error>?) in
            let connection = mariadbConnection
            mariadbConnection = nil
            _serverVersion = nil
            _serverReleaseText = nil
            _flavor = initialFlavor
            _schemaNamesAreCaseSensitive = nil
            _schemaNameCaseRead = nil
            _catalogColumnPresence = [:]
            isReleased = false
            isReplacing = false
            isDisconnected = true
            flightsRefused = false
            footprint.reset()
            sessionLoss.reset()
            let task = reacquireTask
            reacquireTask = nil
            return (connection, task)
        }
        ended.connection?.disconnect()
        ended.inFlight?.cancel()
    }

    /// A ping is TablePro asking whether the connection still works, not the user using it, so it
    /// neither counts as activity nor takes a released connection back.
    ///
    /// Both halves matter. The health monitor pings every 30 seconds, so a ping that counted as
    /// activity would keep `lastActivity` fresh forever and the idle timer would never once fire.
    /// And a released connection is healthy by definition: nothing is wrong with it, it is waiting
    /// to be used, so reconnecting to prove it works would undo the release 30 seconds after it
    /// happened and pay the reconnect cost for nothing.
    /// And it never reconnects, through either door, which is what makes the answer mean anything.
    ///
    /// A private reconnect restores none of the session state the app put there: the startup
    /// commands, the query timeout, the database and the schema all belong to
    /// `DatabaseManager.reconnectDriver`. A ping that healed itself would report success into a
    /// server session reset behind the user's back, and their next statement would run without the
    /// role, search path or time zone their startup SQL set. Failing instead routes recovery
    /// through the manager, which restores all of it.
    ///
    /// It still takes an operation slot, because `release(idleFor:)` only hands the connection
    /// back while `activeOperations` is zero and would otherwise null the handle mid-ping.
    ///
    /// A session a stop ended is left for the next statement: it is released if it held nothing,
    /// and otherwise that statement says what was lost before the app replaces the driver.
    func ping() async throws {
        guard let conn = try takeConnectionToPing() else { return }
        // A lost connection reads as outside a transaction, and a read that met the same loss must not replay on that.
        defer { giveBackOperation() }
        guard !conn.sessionEndedByKill else { return }
        do {
            _ = try await conn.executeQuery("SELECT 1", rowCap: nil)
        } catch let error as MariaDBPluginError where error.wasNotSentAfterSessionEnded {
            return
        } catch let error as MariaDBPluginError
            where mysqlConnectionLossMayReplay(code: error.code, outlastedSocketTimeout: error.outlastedSocketTimeout)
            && isSettledByAnotherOperation(conn) {
            return
        }
    }

    // Looking and taking are one step: a read that retired the connection in between would fail a healthy session.
    private func takeConnectionToPing() throws -> MariaDBPluginConnection? {
        try sessionLock.withLock {
            guard !isDisconnected, !sessionLoss.isLost else { throw MariaDBPluginError.notConnected }
            guard !isReleased, !isReplacing else { return nil }
            guard let conn = mariadbConnection else { throw MariaDBPluginError.notConnected }
            activeOperations += 1
            return conn
        }
    }

    // A read that met the same loss replaces the connection or reports it, so the ping leaves the answer to that read.
    private func isSettledByAnotherOperation(_ conn: MariaDBPluginConnection) -> Bool {
        sessionLock.withLock {
            guard !isDisconnected else { return false }
            guard mariadbConnection !== conn else { return activeOperations > 1 }
            return mariadbConnection != nil || isReleased || isReplacing
        }
    }

    // MARK: - Transaction Management

    func beginTransaction() async throws {
        try await beginTransaction(mode: .serverDefault)
    }

    func beginTransaction(mode: PluginTransactionAccessMode) async throws {
        _ = try await execute(query: flavor.beginTransactionStatement(mode: mode))
    }

    // The host ends the transaction a Stop left open through these, so no Stop reaches them.
    func commitTransaction() async throws {
        _ = try await retryingAfterStop {
            try await self.executeWithReconnect(query: "COMMIT", isRetry: false, isHostCleanup: true)
        }
    }

    func rollbackTransaction() async throws {
        _ = try await retryingAfterStop {
            try await self.executeWithReconnect(query: "ROLLBACK", isRetry: false, isHostCleanup: true)
        }
    }

    /// No round trip: the transaction is the flag the server put in the reply to the last statement,
    /// and the table lock is what the footprint saw go past. The connection's flags are read before
    /// the lock is taken, which is the order `endOperation` writes them in.
    ///
    /// A released connection answers `.idle` rather than `.unknown`, because a release only happens
    /// over a footprint that is holding nothing at all. A flavour whose replies may not carry the
    /// status flags answers `.unknown`, which leaves the caller deciding as if it had not asked.
    func sessionTransactionState() async -> PluginSessionTransactionState {
        guard flavor.reportsSessionStatusFlags else { return .unknown }
        let state = sessionLock.withLock {
            (released: isReleased, disconnected: isDisconnected, connection: mariadbConnection)
        }
        guard !state.disconnected else { return .unknown }
        guard !state.released else { return .idle }
        guard let conn = state.connection else { return .unknown }
        let isInTransaction = conn.isInTransaction
        return sessionLock.withLock { footprint.transactionState(isInTransaction: isInTransaction) }
    }

    // MARK: - Query Execution

    func execute(query: String) async throws -> PluginQueryResult {
        try await retryingAfterStop { try await self.executeWithReconnect(query: query, isRetry: false) }
    }

    /// A statement the plugin wrote itself, spelled with backslash escapes, run with its literals
    /// spelled for this session.
    func execute(ownStatement statement: String) async throws -> PluginQueryResult {
        try await execute(query: literalSpelling.respelled(statement))
    }

    func executeUserQuery(query: String, rowCap: Int?, parameters: [PluginCellValue]?) async throws -> PluginQueryResult {
        try await statementTickets.ticketed { ticket in
            try await runUserQuery(query: query, rowCap: rowCap, parameters: parameters, byteLimit: nil, ticket: ticket)
        }
    }

    private func runUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        kinds: [PluginColumnKind?]? = nil,
        byteLimit: Int?,
        ticket: PluginStatementTickets.Ticket? = nil,
        floats: MySQLFloatRead = .serverText
    ) async throws -> PluginQueryResult {
        let cap = rowCap.flatMap { $0 > 0 ? $0 : nil }
        guard let parameters else {
            return try await retryingAfterStop {
                try await self.executeWithReconnect(
                    query: query, isRetry: false, rowCap: cap, byteLimit: byteLimit, ticket: ticket, floats: floats
                )
            }
        }
        return try await retryingAfterStop {
            try await self.executeParameterizedOnce(
                query: query, parameters: parameters, kinds: kinds, rowCap: cap, byteLimit: byteLimit, ticket: ticket,
                floats: floats
            )
        }
    }

    // A grid tab's own page shows each FLOAT in full, as does any read the host sends with an empty parameter list,
    // which is how it says that it knows of such a column. The rest, the statements people type among them, keep the
    // server's text.
    private func floatRead(
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) -> (parameters: [PluginCellValue]?, floats: MySQLFloatRead) {
        guard flavor.sendsWholeFloats, !context.isTyped else { return (parameters, .serverText) }
        if let parameters, parameters.isEmpty { return (nil, .wholeExpected) }
        return (parameters, context.browse == nil ? .serverText : .whole)
    }

    /// The read is already bounded at its source: the connection caps the statement with
    /// `SQL_SELECT_LIMIT` before running it, so the server never produces the rows past the cap.
    func executeBoundedQuery(query: String, rowCap: Int) async throws -> PluginQueryResult? {
        try await executeUserQuery(query: query, rowCap: rowCap, parameters: nil)
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        try await statementTickets.ticketed { ticket in
            try await retryingAfterStop {
                try await self.executeParameterizedOnce(
                    query: query, parameters: parameters, rowCap: nil, byteLimit: nil, ticket: ticket
                )
            }
        }
    }

    /// A statement refused because a stop's `KILL <id>` had already ended the session never reached
    /// the server, so once the session is settled it runs again, whatever kind of statement it is.
    private func retryingAfterStop<T>(_ attempt: () async throws -> T) async throws -> T {
        do {
            return try await attempt()
        } catch let error as MariaDBPluginError where error.wasNotSentAfterSessionEnded {
            try settleSessionEndedByKill()
            return try await attempt()
        }
    }

    private func executeParameterizedOnce(
        query: String,
        parameters: [PluginCellValue],
        kinds: [PluginColumnKind?]? = nil,
        rowCap: Int?,
        byteLimit: Int?,
        ticket: PluginStatementTickets.Ticket? = nil,
        floats: MySQLFloatRead = .serverText
    ) async throws -> PluginQueryResult {
        let conn = try await requireConnection()
        defer { endOperation(on: conn) }
        let noted = noteActivity(query)
        let progress = MySQLStatementProgress()
        let startTime = Date()
        let result: MariaDBPluginQueryResult
        do {
            result = try await conn.executeParameterizedQuery(
                query, parameters: parameters, kinds: kinds, rowCap: rowCap, byteLimit: byteLimit, ticket: ticket,
                progress: progress, floats: floats
            )
        } catch {
            noteFailure(query, noted: noted, wasSent: progress.wasSent)
            if error is PluginStatementTickets.HeldBack { throw CancellationError() }
            await refreshTransactionFlag(after: error, on: conn)
            throw error
        }
        return Self.pluginResult(result, startedAt: startTime)
    }

    private static func pluginResult(_ result: MariaDBPluginQueryResult, startedAt startTime: Date) -> PluginQueryResult {
        var answer = PluginQueryResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rows: result.rows,
            rowsAffected: Int(result.affectedRows),
            timing: PluginQueryTiming(
                total: Date().timeIntervalSince(startTime),
                firstRow: result.firstRowTime
            ),
            isTruncated: result.isTruncated,
            statusMessage: Self.resultSetsNotShownNote(result.resultSetsNotShown),
            columnMeta: result.columnMeta
        )
        answer.columnOrigins = result.columnOrigins
        return answer
    }

    // Read under the stop, so a statement admitted on a connection that was just taken back is cancelled there.
    func cancelQuery() throws {
        statementTickets.stop {
            guard let conn = sessionLock.withLock({ mariadbConnection }) else { return }
            conn.cancelCurrentQuery(mayEndSession: true) { noteSessionMayEnd(on: ObjectIdentifier(conn)) }
        }
    }

    var hasLostConnection: Bool {
        sessionLock.withLock { sessionLoss.isLost }
    }

    /// With no operation holding the connection there is no statement to stop and no kill goes out,
    /// so nothing is noted that a later stop over a clean session would misreport.
    private func noteSessionMayEnd(on connection: ObjectIdentifier) {
        sessionLock.withLock {
            guard activeOperations > 0 else { return }
            sessionLoss.noteKill(on: connection, holding: footprint.blockingReason)
        }
    }

    // Recovery from a connection the server dropped, so the session state is already gone and `mysqlMayReplay` decides.
    // `lost` is the first attempt's error when that attempt may have run.
    private func executeWithReconnect(
        query: String,
        isRetry: Bool,
        replaying lost: MariaDBPluginError? = nil,
        rowCap: Int? = nil,
        byteLimit: Int? = nil,
        countsAsActivity: Bool = true,
        ticket: PluginStatementTickets.Ticket? = nil,
        isHostCleanup: Bool = false,
        floats: MySQLFloatRead = .serverText
    ) async throws -> PluginQueryResult {
        let startTime = Date()

        let conn = try await requireConnection()
        defer { endOperation(on: conn) }
        let noted = countsAsActivity ? noteActivity(query) : nil
        let progress = MySQLStatementProgress()

        do {
            let result = if lost != nil, let scope = replayScope {
                try await conn.replayReadOnly(
                    query, rowCap: rowCap, byteLimit: byteLimit, scope: scope, ticket: ticket, progress: progress,
                    floats: floats
                )
            } else {
                try await conn.executeQuery(
                    query, rowCap: rowCap, byteLimit: byteLimit, ticket: ticket, progress: progress,
                    isHostCleanup: isHostCleanup, floats: floats
                )
            }
            return Self.pluginResult(result, startedAt: startTime)
        } catch let error as MariaDBPluginError where !isRetry
            && mysqlConnectionLossMayReplay(code: error.code, outlastedSocketTimeout: error.outlastedSocketTimeout)
            && mayReplay(query, after: progress.outcome) {
            retire(conn)
            return try await executeWithReconnect(
                query: query,
                isRetry: true,
                replaying: progress.outcome == .unknown ? error : nil,
                rowCap: rowCap,
                byteLimit: byteLimit,
                countsAsActivity: countsAsActivity,
                ticket: ticket,
                isHostCleanup: isHostCleanup,
                floats: floats
            )
        } catch {
            if let noted {
                noteFailure(query, noted: noted, wasSent: progress.wasSent)
            }
            if error is PluginStatementTickets.HeldBack { throw CancellationError() }
            await refreshTransactionFlag(after: error, on: conn)
            throw Self.failure(error, wasSent: progress.wasSent, replaying: lost)
        }
    }

    // The sink twin of `executeWithReconnect` (#4523). A reconnect replay re-enters here and the read calls the sink's
    // `begin` again, which opens a fresh store, so the rows a lost attempt wrote are dropped, never doubled.
    private func executeSinkWithReconnect(
        query: String,
        isRetry: Bool,
        replaying lost: MariaDBPluginError? = nil,
        rowCap: Int?,
        byteLimit: Int?,
        ticket: PluginStatementTickets.Ticket?,
        floats: MySQLFloatRead,
        into sink: PluginColumnBatchSink
    ) async throws -> PluginSinkedResult {
        let startTime = Date()

        let conn = try await requireConnection()
        defer { endOperation(on: conn) }
        let noted = noteActivity(query)
        let progress = MySQLStatementProgress()

        do {
            let result = if lost != nil, let scope = replayScope {
                try await conn.replayReadOnly(
                    query, rowCap: rowCap, byteLimit: byteLimit, scope: scope, ticket: ticket, progress: progress,
                    floats: floats, into: sink
                )
            } else {
                try await conn.executeQuery(
                    query, rowCap: rowCap, byteLimit: byteLimit, ticket: ticket, progress: progress, floats: floats,
                    into: sink
                )
            }
            return Self.sinkedResult(result, startedAt: startTime)
        } catch let error as MariaDBPluginError where !isRetry
            && mysqlConnectionLossMayReplay(code: error.code, outlastedSocketTimeout: error.outlastedSocketTimeout)
            && mayReplay(query, after: progress.outcome) {
            retire(conn)
            return try await executeSinkWithReconnect(
                query: query, isRetry: true, replaying: progress.outcome == .unknown ? error : nil,
                rowCap: rowCap, byteLimit: byteLimit, ticket: ticket, floats: floats, into: sink
            )
        } catch {
            noteFailure(query, noted: noted, wasSent: progress.wasSent)
            if error is PluginStatementTickets.HeldBack { throw CancellationError() }
            await refreshTransactionFlag(after: error, on: conn)
            throw Self.failure(error, wasSent: progress.wasSent, replaying: lost)
        }
    }

    // Nil on a server with no read-only transaction, where `mysqlMayReplay` admits only an engine whose functions cannot write.
    private var replayScope: MySQLReadOnlyTransaction.Scope? {
        guard holdsForServer(MySQLReadOnlyTransaction.isAvailable(banner:flavor:)) else { return nil }
        return readOnlyScope(reason: .safeMode, runsInOpenTransaction: false)
    }

    private static func failure(_ error: Error, wasSent: Bool, replaying lost: MariaDBPluginError?) -> Error {
        guard let lost else { return error }
        return MySQLReadOnlyTransaction.failure(ofReplay: error, wasSent: wasSent, lost: lost)
    }

    // Shared by the row path and the sink path, so the note's text lives once.
    private static func resultSetsNotShownNote(_ notShown: Int) -> String? {
        guard notShown > 0 else { return nil }
        return String(format: String(localized: "Showing the first of %d result sets this call returned."), notShown + 1)
    }

    private static func sinkedResult(_ result: MariaDBSinkedQueryResult, startedAt startTime: Date) -> PluginSinkedResult {
        PluginSinkedResult(
            columns: result.columns,
            columnTypeNames: result.columnTypeNames,
            rowsAffected: Int(result.affectedRows),
            timing: PluginQueryTiming(total: Date().timeIntervalSince(startTime), firstRow: result.firstRowTime),
            isTruncated: result.isTruncated,
            statusMessage: Self.resultSetsNotShownNote(result.resultSetsNotShown),
            columnMeta: result.columnMeta,
            columnOrigins: result.columnOrigins
        )
    }

    /// One `DO 0` on the same connection, sent as driver setup, so the reply's status flags replace the ones the
    /// failed statement's ERR packet left in place. Its own failure changes nothing the caller hears.
    private func refreshTransactionFlag(after error: Error, on conn: MariaDBPluginConnection) async {
        guard let failure = error as? MariaDBPluginError,
              !failure.wasNotSentAfterSessionEnded,
              mysqlTransactionFlagMayBeStale(
                  afterFailureCode: failure.code,
                  isFlagOpen: conn.isInTransaction,
                  hasStatusFlags: flavor.reportsSessionStatusFlags
              )
        else { return }
        _ = try? await conn.executeQuery("DO 0", rowCap: nil)
    }

    private var flightMayRun: Bool {
        sessionLock.withLock { MySQLColumnFlight.mayRun(on: footprint, isRefused: flightsRefused) }
    }

    // Nil when the flight could not run, and the caller then reads the same statements one by one.
    func readInOneFlight(_ statements: [String]) async throws -> [Result<PluginQueryResult, MariaDBPluginError>]? {
        guard flightMayRun else { return nil }
        let conn = try await requireConnection()
        defer { endOperation(on: conn) }
        statements.forEach { noteActivity($0) }
        let startTime = Date()
        let answers: [Result<MariaDBPluginQueryResult, MariaDBPluginError>]
        do {
            let admits: @Sendable () -> Bool = { [weak self] in self?.flightMayRun ?? false }
            guard let read = try await conn.readInOneFlight(statements, admits: admits) else { return nil }
            answers = read
        } catch let error as MariaDBPluginError {
            let response = MySQLColumnFlight.FailureResponse(to: error)
            if response.stopsFlights {
                sessionLock.withLock { flightsRefused = true }
            }
            if response.reportsFailure { throw error }
            Self.logger.warning("A one-flight read fell back to single reads: code=\(error.code, privacy: .public)")
            return nil
        }
        return answers.map { answer in answer.map { Self.pluginResult($0, startedAt: startTime) } }
    }

    // MARK: - Idle connection release

    // Answers the statement's reading, for `noteFailure` to take back if the statement never goes out.
    @discardableResult
    private func noteActivity(_ sql: String) -> MySQLFootprintLedger.Reading {
        let features = lexicalFeatures
        return sessionLock.withLock {
            lastActivity = ContinuousClock.now
            return ledger.observe(sql, lexicalFeatures: features)
        }
    }

    /// The footprint reads the statement before it runs, so a statement the server refused has to
    /// be taken back. Only what a failure provably did not leave behind is cleared, which today is
    /// the table lock: a `LOCK TABLES` that errors holds nothing, and releases what the session held
    /// before it.
    private func noteFailure(_ sql: String) {
        let features = lexicalFeatures
        sessionLock.withLock { footprint.observeFailure(of: sql, lexicalFeatures: features) }
    }

    private func noteFailure(_ sql: String, noted reading: MySQLFootprintLedger.Reading, wasSent: Bool) {
        guard !wasSent else { return noteFailure(sql) }
        sessionLock.withLock { ledger.takeBack(reading) }
    }

    private func mayReplay(_ query: String, after outcome: MySQLStatementOutcome) -> Bool {
        let (held, server, banner, connection) = sessionLock.withLock {
            (footprint, _flavor, _serverVersion, mariadbConnection)
        }
        return mysqlMayReplay(
            query, on: held, after: outcome, flavor: server, comments: connection?.commentRules, banner: banner
        )
    }

    /// A statement the driver runs on its own behalf, like the query timeout's `SET`: spelled for this session, and
    /// left out of the footprint and the idle clock.
    func executeSetup(_ statement: String) async throws -> PluginQueryResult {
        try await executeWithReconnect(query: literalSpelling.respelled(statement), isRetry: false, countsAsActivity: false)
    }

    var temporaryTableCandidates: [String] {
        sessionLock.withLock { footprint.temporaryTableNames }
    }

    /// For what `executeSetup` changed, which the footprint cannot read from the statements.
    func adjustFootprint(_ change: (inout MySQLSessionFootprint) -> Void) {
        sessionLock.withLock { change(&footprint) }
    }

    // Takes a server connection again if the last one was handed back or retired. Seeing the connection and taking it
    // are one step: a read that saw it just before another read retired it would fail instead of waiting for the
    // replacement.
    private func requireConnection() async throws -> MariaDBPluginConnection {
        try settleSessionEndedByKill()
        if let conn = try takeConnection() { return conn }
        guard !Self.isReacquiring else { throw MariaDBPluginError.notConnected }
        try await reacquireOnce()
        guard let conn = try takeConnection() else { throw MariaDBPluginError.notConnected }
        return conn
    }

    private func takeConnection() throws -> MariaDBPluginConnection? {
        try sessionLock.withLock {
            guard !isDisconnected else { throw MariaDBPluginError.notConnected }
            guard !isReleased, let conn = mariadbConnection else { return nil }
            activeOperations += 1
            return conn
        }
    }

    /// After a `KILL <id>` every statement on the handle fails with 2013, then 2006. A session that
    /// held nothing is handed back as the idle release does, so the next call takes a new one. One
    /// that held something is reported once and the driver stays lost: a silent reconnect would run
    /// the next statement without the transaction, locks or variables the user was relying on.
    private func settleSessionEndedByKill() throws {
        let connection = sessionLock.withLock { mariadbConnection }
        let ended = connection?.sessionEndedByKill ?? false
        let approved = connection?.sessionEndedByApprovedKill ?? false
        let settled = sessionLock.withLock { () -> (verdict: MySQLSessionLoss.Verdict, retired: MariaDBPluginConnection?) in
            guard !isDisconnected, mariadbConnection === connection else { return (.useConnection, nil) }
            let verdict = sessionLoss.verdict(
                for: connection.map { ObjectIdentifier($0) },
                sessionEndedByKill: ended,
                killWasApproved: approved,
                holding: footprint.blockingReason
            )
            guard verdict == .reacquire, let dead = connection else { return (verdict, nil) }
            mariadbConnection = nil
            isReleased = true
            footprint.reset()
            /// An operation still on the dead handle keeps it, and the handle closes itself when that
            /// operation lets go, rather than being closed under it.
            return (verdict, activeOperations == 0 ? dead : nil)
        }
        switch settled.verdict {
        case .useConnection:
            return
        case .reacquire:
            settled.retired?.disconnect()
            Self.logger.info("A stop ended a MySQL session that held nothing; the next statement takes a new one")
        case .report(let reason):
            Self.logger.warning("A stop ended a MySQL session that held state: \(reason, privacy: .public)")
            // swiftlint:disable:next line_length
            let notice = String(localized: "The query was stopped by closing its connection, because MySQL before 5.0 cannot stop a query any other way. The session's open transaction, table locks and variables were discarded. Run the statements again.")
            throw MariaDBPluginError(code: 0, message: notice, sqlState: nil)
        case .lost:
            throw MariaDBPluginError.notConnected
        }
    }

    /// The server's answer about the transaction arrives with the reply to the statement, so it
    /// is taken where the statement is handed back rather than guessed from the text.
    private func endOperation(on conn: MariaDBPluginConnection) {
        let reply = conn.transactionReply
        let isAbandoned = conn.isAbandoned
        sessionLock.withLock {
            // A retired connection says nothing about the session that took its place, nor an older reply about a newer.
            if mariadbConnection === conn, reply.number >= transactionReplyTaken {
                transactionReplyTaken = reply.number
                footprint.observeServerTransaction(isOpen: reply.isOpen && !isAbandoned)
            }
            // One that held something stays, and its next statement reports the loss.
            if isAbandoned, mariadbConnection === conn, footprint.isClean {
                mariadbConnection = nil
                isReleased = true
            }
            activeOperations = max(0, activeOperations - 1)
        }
    }

    private func giveBackOperation() {
        sessionLock.withLock { activeOperations = max(0, activeOperations - 1) }
    }

    // Concurrent callers wait on the one attempt rather than each starting their own: two `connect()` calls would open
    // two server connections and leak whichever lost. A caller that arrives after the attempt it needed has ended uses
    // the connection that attempt left.
    private func reacquireOnce() async throws {
        let attempt = sessionLock.withLock { () -> Task<Void, Error>? in
            if let inFlight = reacquireTask { return inFlight }
            guard isReleased || mariadbConnection == nil else { return nil }
            let started = Task { try await self.reacquire() }
            reacquireTask = started
            isReplacing = true
            return started
        }
        guard let attempt else { return }
        defer {
            sessionLock.withLock {
                guard reacquireTask == attempt else { return }
                reacquireTask = nil
                isReplacing = false
            }
        }
        try await attempt.value
    }

    /// An IAM token signs in once, so the new server connection asks the host for a current one.
    private func reacquire() async throws {
        try await open(password: try await config.passwordForNewSignIn())
        if let seconds = sessionLock.withLock({ appliedQueryTimeoutSeconds }) {
            try await Self.$isReacquiring.withValue(true) {
                try await applyQueryTimeout(seconds)
            }
        }
    }

    /// A server connection is worth giving back for the slot it occupies, not because anything is
    /// blocked on it: measured against MariaDB 12.3.3, an idle connection costs about 186KB and one
    /// of 151 slots, and nothing else is waiting for it. That is a much smaller prize than DuckDB's
    /// file lock, and re-taking it is much more expensive: measured, 1.7-5.8ms on loopback but
    /// 800-1900ms against a server across the internet. So this is off unless a user turns it on
    /// per connection, and the first query after an idle period pays that cost.
    var releasableResourceCommandTitle: String? {
        guard sessionLock.withLock({ mariadbConnection != nil && !isReleased }) else { return nil }
        return String(localized: "Release Server Connection")
    }

    func releaseIdleResource() async throws -> PluginResourceRelease {
        release(idleFor: nil)
    }

    /// Both the command and the timer land here. `minimumIdle` is what separates them: the command
    /// releases now, the timer only once the connection has actually gone quiet for that long.
    private func release(idleFor minimumIdle: Duration?) -> PluginResourceRelease {
        /// The decision and the handover happen under one lock so a query arriving cannot land
        /// between them and be run on a connection that is about to go away.
        let handover: (outcome: PluginResourceRelease, connection: MariaDBPluginConnection?) =
            sessionLock.withLock {
                guard let connection = mariadbConnection, !isReleased, !isDisconnected else {
                    return (.nothingToRelease, nil)
                }
                guard activeOperations == 0 else { return (.nothingToRelease, nil) }
                if let minimumIdle, ContinuousClock.now - lastActivity < minimumIdle {
                    return (.nothingToRelease, nil)
                }
                if let reason = footprint.blockingReason {
                    return (.kept(reason), nil)
                }
                mariadbConnection = nil
                isReleased = true
                footprint.reset()
                return (.released, connection)
            }

        guard let connection = handover.connection else { return handover.outcome }
        connection.disconnect()
        Self.logger.info("Released the MySQL server connection")
        return handover.outcome
    }

    private func releaseIfIdle(interval: Duration) {
        let outcome = release(idleFor: interval)
        guard !outcome.didRelease, let reason = outcome.reason else { return }
        Self.logger.debug("MySQL kept its server connection: \(reason, privacy: .public)")
    }

    private func startIdleReleaseIfRequested() async {
        guard let interval = MySQLIdleRelease.interval(
            fromFieldValue: config.additionalFields[MySQLIdleRelease.fieldId]
        ) else { return }
        await idleReleaseTimer.start(interval: interval) { [weak self] in
            self?.releaseIfIdle(interval: interval)
        }
    }

    // Every read of a schema load that the server's hang-up failed lands here, so only the first clears the connection,
    // and the replays share the one `reacquireOnce()` opens: with a current IAM token, a clean footprint and the query
    // timeout put back. The dead handle closes itself once the last statement queued on it lets go.
    private func retire(_ lost: MariaDBPluginConnection) {
        sessionLock.withLock {
            guard mariadbConnection === lost else { return }
            mariadbConnection = nil
            isReplacing = true
            footprint.reset()
        }
    }

    // MARK: - Schema Operations

    /// A session with no database selected has no tables to list, so nothing is asked of the server:
    /// `SHOW FULL TABLES FROM` an empty name is `ERROR 1102`, not an empty answer.
    ///
    /// A server before 5.0.2 has neither the catalog nor `SHOW FULL TABLES`, so it is asked
    /// `SHOW TABLES` alone, and nothing is recorded about a catalog it does not have.
    func fetchTables(schema: String?) async throws -> [PluginTableInfo] {
        let database = effectiveSchema(schema)
        let listsSequencesAsTables = flavor.listsSequencesAsTables
        let appendsInnoDBStatus = serverAppendsInnoDBStatus
        guard !flavor.isDatabend else {
            let query = MySQLObjectQueries.tableList(schema: database, includePartitions: false)
            let result = try await execute(query: query)
            return MySQLTableListing.tables(
                from: result.rows, listsSequencesAsTables: listsSequencesAsTables, appendsInnoDBStatus: appendsInnoDBStatus
            )
        }
        guard !database.isEmpty else { return [] }
        guard !flavor.isStarRocks else { return try await starrocksTables(database: database) }

        let rows: [[PluginCellValue]]
        if serverHasInformationSchema {
            let includePartitions = holdsForServer(MySQLServerVersion.hasPartitionAndEventCatalogs(banner:flavor:))
            rows = try await MySQLCatalogFallback.list(
                database: database,
                ledger: catalogVisibility,
                catalog: { try await self.catalogTableRows(database: database, includePartitions: includePartitions) },
                settlesBlindness: Self.settlesBlindness,
                show: { try await self.listedTableRows(database: database, hasInformationSchema: true) }
            )
        } else {
            rows = try await listedTableRows(database: database, hasInformationSchema: false)
        }
        return MySQLTableListing.tables(
            from: rows, listsSequencesAsTables: listsSequencesAsTables, appendsInnoDBStatus: appendsInnoDBStatus
        )
    }

    /// Logged where the server refused, because the answer that stands instead comes from `SHOW` and
    /// carries neither table comments nor partition counts. The error is rethrown either way: what a
    /// refusal says about the database is `MySQLCatalogFallback.list`'s to decide, not this read's.
    ///
    /// `includePartitions` is false before 5.1.6, which has no `PARTITIONS` table: 5.0.96 answers `1109`.
    private func catalogTableRows(database: String, includePartitions: Bool) async throws -> [[PluginCellValue]] {
        do {
            let query = MySQLObjectQueries.tableList(schema: database, includePartitions: includePartitions)
            return try await execute(ownStatement: query).rows
        } catch let error as MariaDBPluginError
            where MySQLCatalogVisibilityRule.settlesBlindness(code: error.code) {
            Self.logger.warning(
                "information_schema table list refused code=\(error.code, privacy: .public) message=\(error.message)"
            )
            throw error
        }
    }

    private func listedTableRows(database: String, hasInformationSchema: Bool) async throws -> [[PluginCellValue]] {
        let query = MySQLObjectQueries.listedTables(schema: database, hasInformationSchema: hasInformationSchema)
        return try await execute(query: query).rows
    }

    /// A subpartition arrives as its own row carrying its parent partition's name, so the list is
    /// returned whole and the tree nests it. `SUBPARTITION_METHOD` states the subpartition's own
    /// shape, and `PARTITION_DESCRIPTION` on such a row repeats the parent's bound rather than
    /// describing the subpartition, so a subpartition reports no bound of its own.
    func fetchPartitionDetails(table: String, schema: String?) async throws -> [PluginPartitionInfo] {
        guard flavor.hasMySQLObjectCatalogs,
              holdsForServer(MySQLServerVersion.hasPartitionAndEventCatalogs(banner:flavor:))
        else { return [] }
        let query = MySQLObjectQueries.partitionList(
            schema: effectiveSchema(schema),
            table: table
        )
        let result = try await execute(ownStatement: query)

        var emittedPartitions: Set<String> = []
        var ordered: [PluginPartitionInfo] = []
        for row in result.rows {
            guard let partitionName = row[safe: 0]?.asText else { continue }
            let subpartitionName = row[safe: 1]?.asText?.nilIfEmpty
            let rowCount = row[safe: 6]?.asText.flatMap(Int.init)
            let isSubpartitionRow = subpartitionName != nil

            if emittedPartitions.insert(partitionName).inserted {
                ordered.append(
                    PluginPartitionInfo(
                        name: partitionName,
                        bound: MySQLPartitionBound.display(
                            method: row[safe: 2]?.asText,
                            description: row[safe: 3]?.asText
                        ),
                        ordinalPosition: row[safe: 4]?.asText.flatMap(Int.init),
                        rowCount: isSubpartitionRow ? nil : rowCount,
                        relationType: nil,
                        isSubpartitioned: isSubpartitionRow
                    )
                )
            }

            guard let subpartitionName else { continue }
            ordered.append(
                PluginPartitionInfo(
                    name: subpartitionName,
                    ordinalPosition: row[safe: 5]?.asText.flatMap(Int.init),
                    rowCount: rowCount,
                    relationType: nil,
                    parentPartitionName: partitionName
                )
            )
        }
        return ordered
    }

    func fetchIndexes(table: String, schema: String?) async throws -> [PluginIndexInfo] {
        guard flavor.hasMySQLObjectCatalogs else { return [] }
        let result = try await execute(query: "SHOW INDEX FROM \(qualifiedName(table, schema: schema))")
        let expressionColumn = result.columns.firstIndex(of: "Expression")
        let visibleColumn = result.columns.firstIndex(of: "Visible")
        let ignoredColumn = result.columns.firstIndex(of: "Ignored")

        let rows = result.rows.compactMap { row -> MySQLIndexRow? in
            guard let indexName = row[safe: 2]?.asText else { return nil }
            let invisible = visibleColumn.flatMap { row[safe: $0]?.asText } == "NO" ? "INVISIBLE" : nil
            let ignored = ignoredColumn.flatMap { row[safe: $0]?.asText } == "YES" ? "IGNORED" : nil
            var read = MySQLIndexRow(
                table: table,
                index: indexName,
                column: row[safe: 4]?.asText,
                catalogExpression: expressionColumn.flatMap { row[safe: $0]?.asText },
                prefixLength: (row[safe: 7]?.asText).flatMap { Int($0) },
                collation: row[safe: 5]?.asText,
                isNonUnique: (row[safe: 1]?.asText) == "1",
                type: (row[safe: 10]?.asText) ?? "BTREE"
            )
            read?.options = MySQLIndexRow.options(comment: row[safe: 12]?.asText, hidden: invisible ?? ignored)
            return read
        }
        return MySQLIndexGrouping.group(rows)[table] ?? []
    }

    /// The same builder the schema-wide list uses, with one more predicate.
    func fetchTriggers(table: String, schema: String?) async throws -> [PluginTriggerInfo] {
        // A temporary table cannot carry a trigger.
        guard flavor.hasMySQLObjectCatalogs, await !resolvesToTemporaryTable(table, schema: schema) else { return [] }
        let dbName = effectiveSchema(schema)
        let triggers = try await exportCatalog.triggerList(schema: dbName, table: table)
        Self.logger.info("[trigger] mysql fetchTriggers db=\(dbName, privacy: .private(mask: .hash)) table=\(table, privacy: .private(mask: .hash)) parsed=\(triggers.count)")
        return triggers
    }

    func createTriggerTemplate(table: String, schema: String?) -> String? {
        guard flavor.hasMySQLObjectCatalogs else { return nil }
        return """
        CREATE TRIGGER \(qualifiedName("trigger_name", schema: schema)) BEFORE INSERT
        ON \(qualifiedName(table, schema: schema)) FOR EACH ROW
        BEGIN
            -- SET NEW.column = ...;
        END
        """
    }

    func generateDropTriggerSQL(name: String, table: String, schema: String?) -> String? {
        exportCatalog.dropTriggerStatement(name: name, schema: schema)
    }

    func fetchApproximateRowCount(table: String, schema: String?) async throws -> Int? {
        guard !flavor.isStarRocks else {
            return try await starrocksTableStatus(table: table, schema: schema)?.rowCount.map { Int($0) }
        }
        guard await !resolvesToTemporaryTable(table, schema: schema) else { return nil }
        guard serverHasInformationSchema else {
            return try await tableStatusRow(table: table, schema: schema)?[safe: 4]?.asText.flatMap { Int($0) }
        }
        return try await exportCatalog.approximateRowCount(table: table, schema: schema)
    }

    func fetchTableDDL(table: String, schema: String?) async throws -> String {
        guard let ddl = try await exportCatalog.tableDDL(table: table, schema: schema) else {
            throw MariaDBPluginError(code: 0, message: "Failed to fetch DDL for table '\(table)'", sqlState: nil)
        }
        return ddl
    }

    func fetchEvents(schema: String?) async throws -> [PluginEventInfo] {
        try await exportCatalog.events(schema: schema)
    }

    func fetchEventDDL(_ event: PluginEventInfo) async throws -> String {
        try await exportCatalog.eventDDL(event)
    }

    func fetchViewDefinition(view: String, schema: String?) async throws -> String {
        guard !flavor.isDatabend else { return try await databendViewDefinition(view: view, schema: schema) }
        guard let ddl = try await exportCatalog.viewDefinition(view: view, schema: schema) else {
            throw MariaDBPluginError(code: 0, message: "Failed to fetch definition for view '\(view)'", sqlState: nil)
        }
        return ddl
    }

    func fetchTableMetadata(table: String, schema: String?) async throws -> PluginTableMetadata {
        guard !flavor.isDatabend else { return try await databendTableMetadata(table: table, schema: schema) }
        guard !flavor.isStarRocks else {
            return try await starrocksTableStatus(table: table, schema: schema) ?? PluginTableMetadata(tableName: table)
        }
        guard await !resolvesToTemporaryTable(table, schema: schema),
              let row = try await tableStatusRow(table: table, schema: schema) else {
            return PluginTableMetadata(tableName: table)
        }
        return MySQLTableStatusRow.metadata(from: row, tableName: table, appendsInnoDBStatus: serverAppendsInnoDBStatus)
    }

    // MARK: - Streaming

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        streamRows(query: query, context: PluginStatementContext())
    }

    func streamRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginStreamElement, Error> {
        streamRows(
            query: query,
            readOnly: readOnlyScope(context),
            floats: flavor.sendsWholeFloats && !context.isTyped ? .wholeExpected : .serverText
        )
    }

    /// The bridge task is retained and cancelled from `onTermination`. Without that, a consumer
    /// that stops reading, which an export or a copy does on cancel, leaves this task draining the
    /// whole result and holding the connection open: the inner stream's abort never fires because
    /// nothing ever cancels the task awaiting it.
    private func streamRows(
        query: String,
        readOnly: MySQLReadOnlyTransaction.Scope?,
        floats: MySQLFloatRead
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        // Bounded like the connection's own stream, or this relay would read it dry into an unbounded buffer.
        AsyncThrowingStream(bufferingPolicy: .bufferingOldest(PluginRowStream.boundedBufferBatches)) { continuation in
            let task = Task {
                do {
                    try await retryingAfterStop {
                        let conn = try await requireConnection()
                        defer { self.endOperation(on: conn) }
                        noteActivity(query)
                        for try await element in conn.streamQuery(query, readOnly: readOnly, floats: floats) {
                            guard await PluginRowStream.deliver(element, to: continuation) else { break }
                        }
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    // MARK: - Database Operations

    func fetchDatabases() async throws -> [String] {
        guard !flavor.isStarRocks else {
            return StarRocksCatalog.names(from: try await execute(query: StarRocksCatalog.showCatalogs).rows)
        }
        let result = try await execute(query: "SHOW DATABASES")
        return result.rows.compactMap { row in row[safe: 0]?.asText }
    }

    func fetchSchemas() async throws -> [String] {
        guard flavor.isStarRocks else { return [] }
        return StarRocksCatalog.names(from: try await execute(query: StarRocksCatalog.showDatabases).rows)
    }

    /// Classified by the type the connection was saved as, the same list the app classifies the database list by,
    /// rather than by the flavor the banner resolves: the two used to disagree for a TiDB server saved as MySQL.
    var systemDatabaseNamesForConnectionType: [String] {
        MySQLSystemDatabases.names(forVariant: config.additionalFields["driverVariant"])
    }

    func dropDatabase(name: String) async throws {
        _ = try await execute(query: "DROP DATABASE \(quoteIdentifier(name))")
    }

    /// `RENAME TABLE` rather than `ALTER TABLE ... RENAME TO`, because it is the only form that
    /// takes a view, and both sides are qualified with the same schema so the statement cannot
    /// move the object anywhere.
    func renameTable(name: String, schema: String?, to newName: String, objectType: String) async throws {
        let old = qualifiedIdentifier(schema: schema, name: name)
        let new = qualifiedIdentifier(schema: schema, name: newName)
        _ = try await execute(query: "RENAME TABLE \(old) TO \(new)")
    }

    private func qualifiedIdentifier(schema: String?, name: String) -> String {
        guard flavor.isDatabend else { return MySQLObjectQueries.qualifiedIdentifier(schema: schema, name: name) }
        guard let schema, !schema.isEmpty else { return quoteIdentifier(name) }
        return "\(quoteIdentifier(schema)).\(quoteIdentifier(name))"
    }

    func objectCommentStatement(name: String, objectType: String, schema: String?, comment: String?) -> String? {
        guard MySQLObjectQueries.takesTableComment(objectType: objectType) else { return nil }
        let table = qualifiedIdentifier(schema: schema, name: name)
        guard !flavor.isDatabend else {
            return DatabendCatalog.tableCommentStatement(qualifiedTable: table, objectType: objectType, comment: comment)
        }
        return MySQLObjectQueries.tableCommentStatement(qualifiedTable: table, objectType: objectType, comment: comment)
            .map(literalSpelling.respelled)
    }

    // MARK: - Database Switching

    /// The `USE` goes in the way the query timeout does, as the driver's own setup rather than as
    /// use. `_activeDatabase` is what every reconnect connects to, so the database the driver
    /// switched to is not the session's to lose, and counting it would leave the footprint dirty
    /// from the first database switch onward. A `USE` the user types is a different statement: the
    /// driver does not know about it, a reconnect silently undoes it, and the footprint says so.
    ///
    /// The clock still moves, because a database switch is the user using the connection: leaving
    /// it alone let the idle timer fire seconds after a switch and charge the next click a full
    /// reconnect.
    ///
    /// The `USE` stays unsent only while this session is proven on the database: the connection saw its own `USE`
    /// succeed and every statement since stay put, and the footprint is clean. Every other case sends it. A `USE` left
    /// out no longer resets `ROW_COUNT()` or the warning list, so they answer for the user's own last statement.
    func switchDatabase(to database: String) async throws {
        guard !flavor.isStarRocks else {
            return try await enterStarRocks(starrocksScope.entering(catalog: database))
        }
        let conn = try await requireConnection()
        defer { endOperation(on: conn) }
        do {
            try await conn.enterDatabase(
                database,
                statement: "USE \(quoteIdentifier(database))",
                mayStay: { [weak self] in self?.sessionMayStay(on: database) ?? false }
            )
        } catch {
            await refreshTransactionFlag(after: error, on: conn)
            throw error
        }
        sessionLock.withLock {
            _activeDatabase = database
            lastActivity = ContinuousClock.now
        }
    }

    private func sessionMayStay(on database: String) -> Bool {
        sessionLock.withLock {
            _activeDatabase.utf8.elementsEqual(database.utf8) && footprint.isClean
                && MySQLServerVersion.keepsDatabaseBetweenStatements(banner: _serverVersion, flavor: _flavor)
        }
    }

    func switchSchema(to schema: String) async throws {
        guard flavor.isStarRocks else { return }
        try await enterStarRocks(StarRocksCatalog.Scope(catalog: starrocksScope.catalog, database: schema))
    }

    // One statement re-asserts both levels, as `USE` does on MySQL.
    private func enterStarRocks(_ scope: StarRocksCatalog.Scope) async throws {
        _ = try await executeWithReconnect(query: scope.enterStatement, isRetry: false, countsAsActivity: false)
        sessionLock.withLock {
            _activeCatalog = scope.catalog
            _activeDatabase = scope.database
            lastActivity = ContinuousClock.now
        }
    }

    // MARK: - Query Timeout

    /// The statement goes in as driver setup, not as use. It is a `SET SESSION`, so counting it
    /// would mark the session as carrying a changed setting, and `DatabaseManager` applies the
    /// timeout on every connect: the footprint would be dirty before the user ran anything and no
    /// connection would ever be released. It is the driver's own setting and the reconnect puts it
    /// back, so it is not the session's to lose.
    ///
    /// Which enforcement the session gets is the server's own answer rather than a reading of its
    /// banner: the `SET SESSION` runs, and only `ERROR 1193 Unknown system variable` switches the
    /// session to a client-side deadline. MySQL gained `max_execution_time` in 5.7.8 and MariaDB
    /// `max_statement_time` in 10.1.1, but a proxy or a fork misreports its version in both
    /// directions, and ProxySQL defaults its banner to 5.5.30 in front of a modern server.
    func applyQueryTimeout(_ seconds: Int) async throws {
        sessionLock.withLock { appliedQueryTimeoutSeconds = seconds }
        let sessionFlavor = flavor
        let deadline = await installServerQueryTimeout(seconds: seconds, flavor: sessionFlavor)
        adopt(clientDeadline: deadline)
    }

    /// Sends the flavor's statements in order and answers with the client-side deadline the session
    /// is left needing, which is `nil` whenever the server is enforcing one of its own.
    private func installServerQueryTimeout(
        seconds: Int,
        flavor: MySQLServerFlavor
    ) async -> MySQLStatementDeadline? {
        var installation = MySQLQueryTimeoutInstallation(seconds: seconds, flavor: flavor)
        for statement in flavor.queryTimeoutStatements(seconds: seconds) {
            let step: MySQLQueryTimeoutInstallation.Step
            do {
                _ = try await executeWithReconnect(query: statement, isRetry: false, countsAsActivity: false)
                step = installation.accepted()
            } catch let error as MariaDBPluginError where mysqlRejectsStatementTimeout(code: error.code) {
                step = installation.refusedAsUnknownVariable()
            } catch {
                Self.logger.warning(
                    "Failed to set query timeout with \(statement, privacy: .private): \(error.localizedDescription)"
                )
                step = installation.failed()
            }
            guard case .adopt(let deadline) = step else { continue }
            return deadline
        }
        return nil
    }

    private func adopt(clientDeadline: MySQLStatementDeadline?) {
        sessionLock.withLock { mariadbConnection }?.adopt(statementDeadline: clientDeadline)
        guard let clientDeadline else { return }
        Self.logger.info(
            "Server has no statement timeout; a statement past \(clientDeadline.seconds, privacy: .public)s is killed from a second connection"
        )
    }

    // MARK: - EXPLAIN

    func buildExplainQuery(_ sql: String) -> String? {
        "EXPLAIN \(sql)"
    }

    // MARK: - Maintenance

    func supportedMaintenanceOperations() -> [String]? {
        flavor.maintenanceOperations.map(\.name)
    }

    func maintenanceOperations() -> [PluginMaintenanceOperation]? {
        flavor.maintenanceOperations
    }

    func maintenanceStatements(operation: String, table: String?, schema: String?, options: [String: String]) -> [String]? {
        MySQLMaintenance.statements(
            operation: operation,
            table: table,
            schema: schema,
            options: options,
            flavor: flavor
        )
    }

    private var serverHasInvisibleColumns: Bool {
        let identity = bannerAndFlavor
        return MySQLServerVersion.hasInvisibleColumns(banner: identity.banner, flavor: identity.flavor)
    }

    // MARK: - Create Table DDL

    func generateCreateTableSQL(definition: PluginCreateTableDefinition) -> String? {
        guard !flavor.isDatabend else { return DatabendCatalog.createTableSQL(definition: definition) }
        return mysqlCreateTableSQL(
            definition: definition,
            isMariaDB: flavor.isMariaDB,
            takesInvisible: serverHasInvisibleColumns,
            indexOptions: serverIndexOptions
        ).map(literalSpelling.respelled)
    }

    // MARK: - Definition SQL (clipboard copy)

    func generateColumnDefinitionSQL(column: PluginColumnDefinition) -> String? {
        guard !flavor.isDatabend else { return DatabendCatalog.columnDefinitionSQL(column) }
        return mysqlColumnDefinitionSQL(
            column.keepingInvisible(serverHasInvisibleColumns, onMariaDB: flavor.isMariaDB), isMariaDB: flavor.isMariaDB
        )
    }

    func generateIndexDefinitionSQL(index: PluginIndexDefinition, tableName: String?) -> String? {
        guard !flavor.isDatabend else { return nil }
        return mysqlIndexDefinitionSQL(index, options: serverIndexOptions)
    }

    func generateForeignKeyDefinitionSQL(fk: PluginForeignKeyDefinition) -> String? {
        guard !flavor.isDatabend else { return nil }
        return mysqlForeignKeyDefinitionSQL(fk)
    }

    // MARK: - ALTER TABLE DDL

    func generateAddColumnSQL(table: String, column: PluginColumnDefinition) -> String? {
        let definition = flavor.isDatabend
            ? DatabendCatalog.columnDefinitionSQL(column)
            : mysqlColumnDefinitionSQL(
                column.keepingInvisible(serverHasInvisibleColumns, onMariaDB: flavor.isMariaDB), isMariaDB: flavor.isMariaDB
            )
        return literalSpelling.respelled("ALTER TABLE \(quoteIdentifier(table)) ADD COLUMN \(definition)")
    }

    func generateModifyColumnStatements(
        table: String,
        schema: String?,
        oldColumn: PluginColumnDefinition,
        newColumn: PluginColumnDefinition
    ) -> [String]? {
        guard !flavor.isDatabend else {
            return DatabendCatalog.modifyColumnStatements(table: table, oldColumn: oldColumn, newColumn: newColumn)
        }
        return generateModifyColumnSQL(table: table, oldColumn: oldColumn, newColumn: newColumn).map { [$0] }
    }

    func generateModifyColumnSQL(table: String, oldColumn: PluginColumnDefinition, newColumn: PluginColumnDefinition) -> String? {
        guard !flavor.isDatabend else { return nil }
        let tableName = quoteIdentifier(table)
        let isMariaDB = flavor.isMariaDB
        let check = isMariaDB
            ? MySQLColumnChecks.restated(newColumn.columnCheck, renaming: oldColumn.name, to: newColumn.name)
            : nil
        // A proxy can report an older version than its server, so a column that already is invisible settles it. It stays
        // so in an edit MariaDB refuses, which says why, rather than turn visible unasked.
        let definition = mysqlColumnDefinitionSQL(
            newColumn.keepingInvisible(
                oldColumn.isInvisible || serverHasInvisibleColumns, onMariaDB: isMariaDB && !oldColumn.isInvisible
            ),
            isMariaDB: isMariaDB,
            columnCheck: check
        )
        if oldColumn.name != newColumn.name {
            return literalSpelling.respelled(
                "ALTER TABLE \(tableName) CHANGE COLUMN \(quoteIdentifier(oldColumn.name)) \(definition)"
            )
        }
        return literalSpelling.respelled("ALTER TABLE \(tableName) MODIFY COLUMN \(definition)")
    }

    func generateDropColumnSQL(table: String, columnName: String) -> String? {
        "ALTER TABLE \(quoteIdentifier(table)) DROP COLUMN \(quoteIdentifier(columnName))"
    }

    func generateAddIndexSQL(table: String, index: PluginIndexDefinition) -> String? {
        guard !flavor.isDatabend else { return nil }
        return mysqlAddIndexSQL(table: table, index: index, spelling: literalSpelling, options: serverIndexOptions)
    }

    func generateDropIndexSQL(table: String, indexName: String) -> String? {
        guard !flavor.isDatabend else { return nil }
        return "ALTER TABLE \(quoteIdentifier(table)) DROP INDEX \(quoteIdentifier(indexName))"
    }

    func generateModifyIndexSQL(table: String, oldIndexName: String, newIndex: PluginIndexDefinition) -> String? {
        mysqlModifyIndexSQL(
            table: table,
            oldIndexName: oldIndexName,
            newIndex: newIndex,
            flavor: flavor,
            spelling: literalSpelling,
            options: serverIndexOptions
        )
    }

    func schemaOperationRefusal(_ operation: PluginSchemaOperation) -> String? {
        let identity = bannerAndFlavor
        switch operation {
        case .modifyIndex(let old, let new):
            return mysqlHiddenIndexRefusal(from: old, to: new, options: serverIndexOptions)
        case .addIndex(let index):
            return mysqlReservedIndexNameRefusal(for: index)
                ?? MySQLFunctionalKeyParts.refusal(for: index, banner: identity.banner, flavor: identity.flavor)
                ?? mysqlIndexExpressionRefusal(for: index, flavor: identity.flavor)
        case .addColumn(let column), .modifyColumn(_, let column):
            return mysqlColumnTextRefusal(for: column, flavor: identity.flavor)
        default:
            return nil
        }
    }

    func generateAddForeignKeySQL(table: String, fk: PluginForeignKeyDefinition) -> String? {
        guard !flavor.isDatabend else { return nil }
        return "ALTER TABLE \(quoteIdentifier(table)) ADD \(mysqlForeignKeyDefinitionSQL(fk))"
    }

    func generateDropForeignKeySQL(table: String, constraintName: String) -> String? {
        guard !flavor.isDatabend else { return nil }
        return "ALTER TABLE \(quoteIdentifier(table)) DROP FOREIGN KEY \(quoteIdentifier(constraintName))"
    }

    func generateAddCheckConstraintSQL(table: String, constraint: PluginCheckConstraintDefinition) -> String? {
        let identity = bannerAndFlavor
        guard MySQLCheckConstraints.supportsEditing(banner: identity.banner, flavor: identity.flavor) else {
            return nil
        }
        let expression = constraint.expression.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !expression.isEmpty, !constraint.name.isEmpty,
              mysqlIsSingleExpression(expression, flavor: identity.flavor)
        else { return nil }
        return literalSpelling.respelled(
            "ALTER TABLE \(quoteIdentifier(table)) ADD CONSTRAINT \(quoteIdentifier(constraint.name)) CHECK (\(expression))"
        )
    }

    func generateDropCheckConstraintSQL(table: String, constraintName: String) -> String? {
        let identity = bannerAndFlavor
        guard MySQLCheckConstraints.supportsEditing(banner: identity.banner, flavor: identity.flavor),
              !constraintName.isEmpty
        else { return nil }
        return MySQLCheckConstraints.dropStatement(
            quotedTable: quoteIdentifier(table),
            quotedName: quoteIdentifier(constraintName),
            banner: identity.banner,
            flavor: identity.flavor
        )
    }

    func generateModifyPrimaryKeySQL(table: String, oldColumns: [String], newColumns: [String], constraintName: String?) -> [String]? {
        guard !flavor.isDatabend else { return nil }
        let tableName = quoteIdentifier(table)
        var stmts: [String] = []
        if !oldColumns.isEmpty {
            stmts.append("ALTER TABLE \(tableName) DROP PRIMARY KEY")
        }
        if !newColumns.isEmpty {
            let cols = newColumns.map { quoteIdentifier($0) }.joined(separator: ", ")
            stmts.append("ALTER TABLE \(tableName) ADD PRIMARY KEY (\(cols))")
        }
        return stmts.isEmpty ? nil : stmts
    }

    // MARK: - Column Reorder DDL

    func generateMoveColumnSQL(table: String, column: PluginColumnDefinition, afterColumn: String?) -> String? {
        guard !flavor.isDatabend else { return nil }
        let tableName = quoteIdentifier(table)
        let position = afterColumn.map { "AFTER \(quoteIdentifier($0))" } ?? "FIRST"
        /// The same builder `ADD COLUMN` uses, rather than the attribute list alone. `MODIFY`
        /// replaces the whole definition, and the attribute list does not carry
        /// `GENERATED ALWAYS AS`, so moving a generated column with it dropped the expression and
        /// left a plain column of stored defaults behind.
        let isMariaDB = flavor.isMariaDB
        let definition = mysqlColumnDefinitionSQL(
            column, isMariaDB: isMariaDB, columnCheck: isMariaDB ? column.columnCheck : nil
        )
        return literalSpelling.respelled("ALTER TABLE \(tableName) MODIFY COLUMN \(definition) \(position)")
    }

    // `MODIFY COLUMN` replaces the whole definition, so every move restates the column in full.
    func generateColumnReorderPlan(
        table: String,
        schema: String?,
        columns: [PluginColumnDefinition],
        desiredOrder: [String]
    ) async throws -> PluginColumnReorderPlan? {
        let flavor = self.flavor
        guard !flavor.isDatabend else { return nil }
        let byName = Dictionary(columns.map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
        let moved = PluginColumnReorderPlanner
            .moves(from: columns.map(\.name), to: desiredOrder)
            .compactMap { move in byName[move.column].map { (column: $0, afterColumn: move.afterColumn) } }
        // Only a moved column is restated, so only its text has to pass.
        if let refusal = moved.lazy.compactMap({ mysqlColumnTextRefusal(for: $0.column, flavor: flavor) }).first {
            throw MariaDBPluginError(code: 0, message: refusal, sqlState: nil)
        }
        let statements = moved.compactMap { move in
            generateMoveColumnSQL(table: table, column: move.column, afterColumn: move.afterColumn)
        }
        guard !statements.isEmpty else { return nil }
        return PluginColumnReorderPlan(statements: statements, cost: .metadataOnly)
    }

    // MARK: - View Templates

    func createViewTemplate() -> String? {
        "CREATE VIEW view_name AS\nSELECT column1, column2\nFROM table_name\nWHERE condition;"
    }

    func editViewFallbackTemplate(viewName: String) -> String? {
        let quoted = quoteIdentifier(viewName)
        return "ALTER VIEW \(quoted) AS\nSELECT * FROM table_name;"
    }

    func castColumnToText(_ column: String) -> String {
        "CAST(\(column) AS CHAR)"
    }

    // MARK: - Foreign Key Checks

    func foreignKeyDisableStatements() -> [String]? {
        flavor.foreignKeyCheckStatements(enabled: false)
    }

    func foreignKeyEnableStatements() -> [String]? {
        flavor.foreignKeyCheckStatements(enabled: true)
    }
}

// MARK: - Statement Context

// An app read marked `readOnly` alone, a catalog read or a dashboard tile, runs as it is. `enforcesReadOnly` from any
// origin, and `readOnly` from an external one, run in `START TRANSACTION READ ONLY` on a flavor that enforces it.
extension MySQLPluginDriver {
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        let (parameters, floats) = floatRead(parameters: parameters, context: context)
        return try await statementTickets.ticketed { ticket in
            guard let scope = readOnlyScope(context) else {
                return try await runUserQuery(
                    query: query, rowCap: rowCap, parameters: parameters, kinds: context.parameterKinds,
                    byteLimit: context.resultByteLimit, ticket: ticket, floats: floats
                )
            }
            return try await readOnlyRead(
                query: query, parameters: parameters, kinds: context.parameterKinds, rowCap: rowCap,
                byteLimit: context.resultByteLimit, scope: scope, ticket: ticket, floats: floats
            )
        }
    }

    var providesColumnBatchSink: Bool { true }

    // The column-batch sink read (#4523): a plain user statement (no parameters, no read-only transaction, not Databend)
    // writes each cell straight into the store, byte-identical to the row path. Every other shape keeps the frozen
    // `[[PluginCellValue]]` path and replays it through the sink, so nothing regresses.
    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext,
        into sink: PluginColumnBatchSink
    ) async throws -> PluginSinkedResult {
        let (values, floats) = floatRead(parameters: parameters, context: context)
        guard values == nil, readOnlyScope(context) == nil, !flavor.isDatabend else {
            let result = try await executeUserQuery(query: query, rowCap: rowCap, parameters: parameters, context: context)
            sink.append(result: result)
            return PluginSinkedResult(from: result)
        }
        let cap = rowCap.flatMap { $0 > 0 ? $0 : nil }
        return try await statementTickets.ticketed { ticket in
            try await self.retryingAfterStop {
                try await self.executeSinkWithReconnect(
                    query: query, isRetry: false, rowCap: cap, byteLimit: context.resultByteLimit, ticket: ticket,
                    floats: floats, into: sink
                )
            }
        }
    }

    // Host cleanup after a Stop comes here too, so only a statement the host marks as the user's takes a ticket, and one
    // it marks as its cleanup runs where no Stop reaches it.
    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        if context.isHostCleanup {
            return try await retryingAfterStop {
                try await self.executeWithReconnect(query: query, isRetry: false, isHostCleanup: true)
            }
        }
        guard context.isUserStatement else { return try await execute(query: query, context: context, ticket: nil) }
        return try await statementTickets.ticketed { ticket in
            try await execute(query: query, context: context, ticket: ticket)
        }
    }

    private func execute(
        query: String,
        context: PluginStatementContext,
        ticket: PluginStatementTickets.Ticket?
    ) async throws -> PluginQueryResult {
        guard let scope = readOnlyScope(context) else {
            return try await runUserQuery(
                query: query, rowCap: nil, parameters: nil, byteLimit: context.resultByteLimit, ticket: ticket
            )
        }
        return try await readOnlyRead(
            query: query, parameters: nil, rowCap: nil, byteLimit: context.resultByteLimit, scope: scope, ticket: ticket
        )
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        try await statementTickets.ticketed { ticket in
            guard let scope = readOnlyScope(context) else {
                return try await runUserQuery(
                    query: query, rowCap: nil, parameters: parameters, kinds: context.parameterKinds,
                    byteLimit: context.resultByteLimit, ticket: ticket
                )
            }
            return try await readOnlyRead(
                query: query, parameters: parameters, kinds: context.parameterKinds, rowCap: nil,
                byteLimit: context.resultByteLimit, scope: scope, ticket: ticket
            )
        }
    }

    // A context the read-only mode does not cover goes back to the host as PluginKit's default sends it, so TiDB,
    // OceanBase, Databend and StarRocks never run an `enforcesReadOnly` read without the mode.
    func executeBoundedQuery(
        query: String,
        rowCap: Int,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult? {
        let floats = floatRead(parameters: nil, context: context).floats
        guard let scope = readOnlyScope(context) else {
            guard !context.enforcesReadOnly, !context.readOnly, !context.readsCatalog,
                  context.allowsDestructive, context.allowsServerCode
            else { return nil }
            return try await statementTickets.ticketed { ticket in
                try await runUserQuery(
                    query: query, rowCap: rowCap, parameters: nil, byteLimit: context.resultByteLimit, ticket: ticket,
                    floats: floats
                )
            }
        }
        return try await statementTickets.ticketed { ticket in
            try await readOnlyRead(
                query: query, parameters: nil, rowCap: rowCap, byteLimit: context.resultByteLimit, scope: scope,
                ticket: ticket, floats: floats
            )
        }
    }

    private func readOnlyScope(_ context: PluginStatementContext) -> MySQLReadOnlyTransaction.Scope? {
        let identity = bannerAndFlavor
        guard let reason = MySQLReadOnlyTransaction.reason(for: context, flavor: identity.flavor, banner: identity.banner)
        else { return nil }
        return readOnlyScope(
            reason: reason,
            runsInOpenTransaction: context.enforcesReadOnly && !context.callsUnlistedFunction
        )
    }

    private func readOnlyScope(
        reason: MySQLReadOnlyTransaction.Reason,
        runsInOpenTransaction: Bool
    ) -> MySQLReadOnlyTransaction.Scope {
        // The lock comes from the footprint, because the status flags never show it.
        MySQLReadOnlyTransaction.Scope(
            reason: reason,
            runsInOpenTransaction: runsInOpenTransaction,
            sessionState: { isInTransaction in
                self.sessionLock.withLock { self.footprint.transactionState(isInTransaction: isInTransaction) }
            }
        )
    }

    private func readOnlyRead(
        query: String,
        parameters: [PluginCellValue]?,
        kinds: [PluginColumnKind?]? = nil,
        rowCap: Int?,
        byteLimit: Int?,
        scope: MySQLReadOnlyTransaction.Scope,
        ticket: PluginStatementTickets.Ticket? = nil,
        floats: MySQLFloatRead = .serverText
    ) async throws -> PluginQueryResult {
        let cap = rowCap.flatMap { $0 > 0 ? $0 : nil }
        return try await retryingAfterStop {
            try await self.executeReadOnly(
                query: query, parameters: parameters, kinds: kinds, rowCap: cap, byteLimit: byteLimit, scope: scope,
                isRetry: false, ticket: ticket, floats: floats
            )
        }
    }

    // Replays on a lost connection exactly when `executeWithReconnect` would.
    private func executeReadOnly(
        query: String,
        parameters: [PluginCellValue]?,
        kinds: [PluginColumnKind?]? = nil,
        rowCap: Int?,
        byteLimit: Int?,
        scope: MySQLReadOnlyTransaction.Scope,
        isRetry: Bool,
        ticket: PluginStatementTickets.Ticket?,
        floats: MySQLFloatRead
    ) async throws -> PluginQueryResult {
        let startTime = Date()

        let conn = try await requireConnection()
        defer { endOperation(on: conn) }
        let noted = noteActivity(query)
        let progress = MySQLStatementProgress()

        do {
            let result = try await conn.executeReadOnly(
                query, parameters: parameters, kinds: kinds, rowCap: rowCap, byteLimit: byteLimit, scope: scope,
                ticket: ticket, progress: progress, floats: floats
            )
            return Self.pluginResult(result, startedAt: startTime)
        } catch let error as MariaDBPluginError where !isRetry
            && parameters == nil
            && mysqlConnectionLossMayReplay(code: error.code, outlastedSocketTimeout: error.outlastedSocketTimeout)
            && mayReplay(query, after: progress.outcome) {
            retire(conn)
            return try await executeReadOnly(
                query: query, parameters: nil, rowCap: rowCap, byteLimit: byteLimit, scope: scope, isRetry: true,
                ticket: ticket, floats: floats
            )
        } catch {
            noteFailure(query, noted: noted, wasSent: progress.wasSent)
            if error is PluginStatementTickets.HeldBack { throw CancellationError() }
            await refreshTransactionFlag(after: error, on: conn)
            throw error
        }
    }
}

// The session footprint and a count of every change to it. A statement that never went out changed nothing, so its
// reading is taken back whole while nothing else has changed the footprint since. Equal values are not enough: a second
// `LOCK TABLES` leaves the footprint as the first one did. Otherwise what the statement would have released stays held.
struct MySQLFootprintLedger {
    struct Reading {
        fileprivate let earlier: MySQLSessionFootprint
        fileprivate let revision: UInt64
    }

    var footprint = MySQLSessionFootprint() {
        didSet { revision &+= 1 }
    }
    private var revision: UInt64 = 0

    mutating func observe(_ sql: String, lexicalFeatures: SQLLexicalFeatures) -> Reading {
        let earlier = footprint
        footprint.observe(sql, lexicalFeatures: lexicalFeatures)
        return Reading(earlier: earlier, revision: revision)
    }

    mutating func takeBack(_ reading: Reading) {
        if revision == reading.revision {
            footprint = reading.earlier
        } else {
            footprint.keepHolding(reading.earlier)
        }
    }
}
