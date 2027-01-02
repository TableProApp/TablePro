//
//  MariaDBPluginConnection.swift
//  MySQLDriverPlugin
//
//  Swift wrapper around libmariadb (MariaDB Connector/C)
//  Provides thread-safe, async-friendly MySQL/MariaDB connections
//

import CMariaDB
import Foundation
import os
import OSLog
import TableProCoreTypes
import TableProKerberos
import TableProMySQLCore
import TableProPluginKit

private let logger = Logger(subsystem: "com.TablePro", category: "MariaDBPluginConnection")

// MARK: - Error Types

struct MariaDBPluginError: Error {
    let code: UInt32
    let message: String
    let sqlState: String?

    /// Set when the statement waited out the client's own socket timeout rather than the server
    /// dropping the connection. The two arrive as the same `2013`, and only this one leaves a copy
    /// of the statement running on the server, so it is never replayed.
    var outlastedSocketTimeout = false
    var isConnectionTimeout = false
    var wasNotSentAfterSessionEnded = false

    /// `1317 Query execution was interrupted` is what the server answers a `KILL QUERY`, so the
    /// deadline reports its own stop under the code and SQLSTATE a native statement timeout uses.
    static func queryTimeoutExceeded(seconds: Int) -> MariaDBPluginError {
        MariaDBPluginError(
            code: 1_317,
            message: String(
                format: String(localized: "Query stopped after running past the %d second query timeout"),
                seconds
            ),
            sqlState: "70100"
        )
    }

    static let notConnected = MariaDBPluginError(
        code: 0, message: String(localized: "Not connected to database"), sqlState: nil)
    static let notSentAfterSessionEnded = MariaDBPluginError(
        code: 0,
        message: String(localized: "Not connected to database"),
        sqlState: nil,
        wasNotSentAfterSessionEnded: true
    )
    static let connectionFailed = MariaDBPluginError(
        code: 0, message: String(localized: "Failed to establish connection"), sqlState: nil)
    static let connectionTimedOut = MariaDBPluginError(
        code: 0,
        message: String(localized: "Timed out while connecting to the server"),
        sqlState: nil,
        isConnectionTimeout: true
    )
    static let connectionTimeoutConfigurationFailed = MariaDBPluginError(
        code: 0, message: String(localized: "Failed to configure the connection timeout"), sqlState: nil)
    static let initFailed = MariaDBPluginError(
        code: 0, message: String(localized: "Failed to initialize MySQL client"), sqlState: nil)
}

// MARK: - Query Result

struct MariaDBPluginQueryResult {
    let columns: [String]
    let columnTypes: [UInt32]
    let columnTypeNames: [String]
    let rows: [[PluginCellValue]]
    let affectedRows: UInt64
    let insertId: UInt64
    let isTruncated: Bool
    let columnMeta: [PluginColumnInfo]

    /// Send to first row, measured from just before the statement goes out. Separates the server's
    /// own work from the time spent pulling the rest of the result across the wire.
    var firstRowTime: TimeInterval?

    var columnOrigins: [PluginColumnOrigin?]?
    // How many more result sets a CALL sent after the one read here.
    var resultSetsNotShown = 0
}

// The shape and run of a sink-filled text-protocol read (#4523), whose rows went into the sink. Mirrors
// `MariaDBPluginQueryResult` without the rows it no longer carries, their type codes or the insert id.
struct MariaDBSinkedQueryResult {
    let columns: [String]
    let columnTypeNames: [String]
    let affectedRows: UInt64
    let isTruncated: Bool
    let columnMeta: [PluginColumnInfo]
    var firstRowTime: TimeInterval?
    var columnOrigins: [PluginColumnOrigin?]?
    // How many more result sets a CALL sent after the one read here.
    var resultSetsNotShown = 0
}

// MARK: - Connection Class

// Set on the connection's queue as the user's statement goes out. One that failed before that, held back by a Stop,
// stopped during the `SQL_SELECT_LIMIT` round trip or behind a refused read-only begin, sent nothing.
final class MySQLStatementProgress: @unchecked Sendable {
    private let lock = NSLock()
    private var sent = false
    private var undelivered = false

    var wasSent: Bool {
        lock.withLock { sent }
    }

    var outcome: MySQLStatementOutcome {
        lock.withLock { sent && !undelivered ? .unknown : .neverSent }
    }

    func noteSent() {
        lock.withLock { sent = true }
    }

    // libmariadb could not write the command, so the server has no whole statement to run.
    func noteUndelivered() {
        lock.withLock { undelivered = true }
    }
}

final class MariaDBPluginConnection: @unchecked Sendable {
    // Under stateLock, which disconnect() clears it under. Only `queue` may call into the handle: the close is queued there.
    private var _mysql: UnsafeMutablePointer<MYSQL>?
    private var _serverThreadId: UInt = 0

    private var mysql: UnsafeMutablePointer<MYSQL>? {
        stateLock.withLock { _mysql }
    }

    // Read from the snapshot taken at connect: Stop runs off `queue`, where the handle may already be freed.
    private var connectedThreadId: UInt? {
        stateLock.withLock { _mysql == nil ? nil : _serverThreadId }
    }

    private let queue = DispatchQueue(label: "com.TablePro.mariadb.plugin", qos: .userInitiated)

    /// Serial, and separate from `queue`, which the read being cancelled is sitting on. Serial so a
    /// user pressing Stop repeatedly opens one connection at a time rather than one per press.
    private let cancelQueue = DispatchQueue(label: "com.TablePro.mariadb.plugin.cancel", qos: .userInitiated)

    /// The deadline's own queue, so a statement stopped by the query timeout never waits behind a
    /// Stop the user pressed, or the other way round.
    internal let deadlineQueue = DispatchQueue(label: "com.TablePro.mariadb.plugin.deadline", qos: .userInitiated)

    internal let statementWatch = MySQLStatementWatch()

    private let transport: MySQLTransport
    private let user: String
    private let password: String?
    private let database: String
    private let sslConfig: SSLConfiguration
    private let enableCleartextPlugin: Bool
    private let tunnelSecuresTransport: Bool
    private let tlsServerName: MariaDBTLSServerName?
    private let queryTimeoutSeconds: Int
    private let connectionEncoding: MySQLConnectionEncoding
    private let connectTimeoutMilliseconds: Int
    private let refreshPassword: (@Sendable () async throws -> String)?
    private let kerberos: MariaDBKerberosSignIn?

    /// How long a read may go silent before libmariadb reports the connection lost, which is the
    /// only thing separating its own timeout from a server-side drop.
    internal let socketTimeoutSeconds: UInt32

    private let stateLock = NSLock()
    private let cancellationGate = PluginQueryCancellationGate()
    private let statementTickets: PluginStatementTickets
    private var _isConnected: Bool = false
    private var _isShuttingDown: Bool = false
    private var _cachedServerVersion: String?

    /// The session's `SQL_SELECT_LIMIT` as this connection last confirmed it, `nil` while it still
    /// holds `baselineSelectLimit`. Only ever touched from `queue`, which every statement path runs on.
    private var appliedSelectLimit: UInt64?

    /// What the session held before this connection first took the variable over, so restoring it
    /// gives back a limit the server, an `init_connect` or the connection's own startup SQL had set
    /// rather than overwriting it with `DEFAULT`. Read lazily, because startup commands run after
    /// `connect()` returns. `nil` means it has not been captured, or could not be.
    private var baselineSelectLimit: UInt64?
    private var hasCapturedBaselineSelectLimit = false

    // Only touched from `queue`.
    internal var databaseProof = MySQLSessionDatabaseProof()

    // Set where a `USE` was left out. That `USE` used to reset the cap, so the next statement does it. Only touched
    // from `queue`.
    private var selectLimitMayHaveMoved = false

    // Set once this session accepted a cap, so a later cap can go out with its statement. Only touched from `queue`.
    private var hasAcceptedSelectLimit = false

    // Whether this session already waits long enough for a streaming reader. Only touched from `queue`.
    private var hasStreamingWriteTimeout = false

    /// Whether the connection that actually succeeded negotiated TLS. `.preferred` falls back to
    /// plaintext, so the configured mode does not say what the transport ended up being, and the
    /// `KILL` connection has to repeat what worked rather than what was asked for.
    private var effectiveSSLEnforced = false

    private var _flavor: MySQLServerFlavor = .mysql
    private var _killTarget: MySQLKillTarget = .threadId

    /// Set when the server has no statement timeout of its own, so the driver stops a statement
    /// that runs past the query timeout with `KILL QUERY` from a second connection.
    private var _statementDeadline: MySQLStatementDeadline?

    internal var statementDeadline: MySQLStatementDeadline? {
        stateLock.withLock { _statementDeadline }
    }

    internal func adopt(statementDeadline: MySQLStatementDeadline?) {
        stateLock.withLock { _statementDeadline = statementDeadline }
    }

    internal var flavor: MySQLServerFlavor {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _flavor
    }

    internal var killTarget: MySQLKillTarget {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _killTarget
    }

    /// Whether a `KILL QUERY` this connection sent is still sitting on the server waiting for the
    /// next statement to collect. Written from the cancel queue and the statement queue, so it lives
    /// under the same lock the flavor does.
    private var _killLatch = MySQLKillLatch()
    private var _runsHostCleanup = false
    private let pendingKills = DispatchGroup()

    private func recordKillDelivered(generation: Int) {
        stateLock.withLock { _killLatch.recordDelivered(generation: generation) }
    }

    private func recordKillInterrupted(generation: Int) {
        stateLock.withLock { _killLatch.recordInterrupted(generation: generation) }
    }

    private func takeKillAbsorption() -> Bool {
        stateLock.withLock { _killLatch.takeAbsorption() }
    }

    /// Notes the server's own interruption code on the way past, so a kill this statement collected
    /// is not absorbed a second time by the next one. It never changes the error it is handed.
    private func noting(_ error: MariaDBPluginError, generation: Int) -> MariaDBPluginError {
        guard flavor.isInterruptedByKill(errno: error.code, message: error.message) else { return error }
        recordKillInterrupted(generation: generation)
        return error
    }

    /// Runs before every statement this connection sends, on the statement queue.
    ///
    /// Draining the cancel queue first is what makes the latch mean anything: a kill dispatched for
    /// the statement that just ended may not have reached the server yet, and reading the latch
    /// before it went out would let it arrive during the statement below instead.
    internal func absorbLatchedKillIfNeeded() {
        cancelQueue.sync {}
        guard takeKillAbsorption(), !sessionEndedByKill, MySQLKillLatch.absorbsLatchedKill(flavor: flavor) else { return }
        consumePendingInterrupt()
    }

    private var _sessionEndedByKill = false
    private var _sessionEndedByApprovedKill = false

    /// Set once a `KILL <id>` this connection sent went out. The handle is dead from then on.
    var sessionEndedByKill: Bool {
        stateLock.withLock { _sessionEndedByKill }
    }

    /// Whether the kill that ended it was one the driver was asked about first, Stop or the
    /// deadline, rather than the cleanup of a statement the socket timeout gave up on.
    var sessionEndedByApprovedKill: Bool {
        stateLock.withLock { _sessionEndedByApprovedKill }
    }

    internal func recordSessionEndedByKill(approved: Bool) {
        stateLock.withLock {
            _sessionEndedByKill = true
            _sessionEndedByApprovedKill = _sessionEndedByApprovedKill || approved
        }
    }

    private var _isAbandoned = false

    // Its read-only transaction could not be ended, and nothing more runs on it.
    var isAbandoned: Bool {
        stateLock.withLock { _isAbandoned }
    }

    // The flight whose replies are still being read, which a Stop keeps killing until they are in.
    private var _flightGeneration: Int?

    private func isReadingFlight(_ generation: Int) -> Bool {
        stateLock.withLock { _flightGeneration == generation }
    }

    private func beginFlight(_ generation: Int) {
        stateLock.withLock { _flightGeneration = generation }
    }

    // A kill still on its way would land on the statement queued behind the flight, so the cancel queue drains first.
    private func endFlight() {
        stateLock.withLock { _flightGeneration = nil }
        cancelQueue.sync {}
    }

    private var _sessionMayEnd: @Sendable () -> Bool = { false }

    /// Whether the client deadline may end the session to stop a statement, answered by the driver
    /// from what the session holds.
    func adopt(sessionMayEnd: @escaping @Sendable () -> Bool) {
        stateLock.withLock { _sessionMayEnd = sessionMayEnd }
    }

    /// Asked outside `stateLock`, because the driver answers under its own lock.
    internal func deadlineMayEndSession() -> Bool {
        let sessionMayEnd = stateLock.withLock { _sessionMayEnd }
        return sessionMayEnd()
    }

    /// The charset a server before 5.5 sends its error text in, learned once the session is up.
    private var _errorLanguage: String.Encoding?

    private var errorLanguage: String.Encoding? {
        stateLock.withLock { _errorLanguage }
    }

    func adopt(flavor: MySQLServerFlavor, killTarget: MySQLKillTarget) {
        stateLock.lock()
        _flavor = flavor
        _killTarget = killTarget
        stateLock.unlock()
    }

    var isConnected: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _isConnected
    }

    /// Whether the server says the session is inside a transaction, from the status flags in the
    /// reply to the last statement. This is the one thing about the session the server does
    /// answer for free, and it is exact where reading the statement text is a guess: measured on
    /// MySQL 8.4.11, it reports the transaction that `SET autocommit = 0` plus a plain `SELECT`
    /// opens, the one inside `/*!40101 BEGIN */`, and the one an `XA START` opens, none of which
    /// the text can show.
    var isInTransaction: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _isInTransaction
    }

    private var _isInTransaction = false

    // The same answer with the number of the reply it came with, so of two read out of order the later one stands.
    var transactionReply: (number: UInt64, isOpen: Bool) {
        stateLock.withLock { (_transactionReplies, _isInTransaction) }
    }

    private var _transactionReplies: UInt64 = 0

    /// Whether the session runs with `NO_BACKSLASH_ESCAPES`, from the status flags of the last reply, or nil before
    /// any reply this connection read. Measured on MySQL 8.4.11 and MariaDB 11.8.9: the flag follows every session
    /// `sql_mode` change on the next OK packet, and a mode `init_connect` sets shows only from the first reply after
    /// connect, which is why it is read after the session setup statement rather than from the handshake.
    var noBackslashEscapes: Bool? {
        stateLock.withLock { _noBackslashEscapes }
    }

    private var _noBackslashEscapes: Bool?

    // Nil until the server behind this connection answered how it reads comments, and where it would not say.
    var commentRules: MySQLCommentRules? {
        stateLock.withLock { _commentRules }
    }

    private var _commentRules: MySQLCommentRules?

    func adopt(commentRules: MySQLCommentRules?) {
        stateLock.withLock { _commentRules = commentRules }
    }

    private func recordTransactionState(on mysql: UnsafeMutablePointer<MYSQL>) {
        var serverStatus: UInt32 = 0
        guard mariadb_get_info(mysql, MARIADB_CONNECTION_SERVER_STATUS, &serverStatus) == 0 else { return }
        let isOpen = (serverStatus & UInt32(SERVER_STATUS_IN_TRANS)) != 0
        let escapesOff = (serverStatus & UInt32(SERVER_STATUS_NO_BACKSLASH_ESCAPES)) != 0
        stateLock.lock()
        _isInTransaction = isOpen
        _transactionReplies += 1
        _noBackslashEscapes = escapesOff
        stateLock.unlock()
    }

    private var isShuttingDown: Bool {
        get {
            stateLock.lock()
            defer { stateLock.unlock() }
            return _isShuttingDown
        }
        set {
            stateLock.lock()
            _isShuttingDown = newValue
            stateLock.unlock()
        }
    }

    init(
        transport: MySQLTransport,
        user: String,
        password: String?,
        database: String,
        sslConfig: SSLConfiguration,
        enableCleartextPlugin: Bool = false,
        tunnelSecuresTransport: Bool = false,
        tlsServerName: String? = nil,
        queryTimeoutSeconds: Int = 0,
        connectionEncoding: MySQLConnectionEncoding = .utf8,
        connectTimeoutMilliseconds: Int = MySQLConnectTimeout.defaultMilliseconds,
        refreshPassword: (@Sendable () async throws -> String)? = nil,
        kerberos: MariaDBKerberosSignIn? = nil,
        statementTickets: PluginStatementTickets = PluginStatementTickets()
    ) {
        self.transport = transport
        self.user = user
        self.password = password
        self.database = database
        self.sslConfig = sslConfig
        self.enableCleartextPlugin = enableCleartextPlugin
        self.tunnelSecuresTransport = tunnelSecuresTransport
        self.tlsServerName = MariaDBTLSServerName(tlsServerName)
        self.queryTimeoutSeconds = queryTimeoutSeconds
        self.connectionEncoding = connectionEncoding
        self.connectTimeoutMilliseconds = MySQLConnectTimeout(milliseconds: connectTimeoutMilliseconds).milliseconds
        self.refreshPassword = refreshPassword
        self.kerberos = kerberos
        self.statementTickets = statementTickets
        self.socketTimeoutSeconds = mysqlSocketTimeoutSeconds(forQueryTimeout: queryTimeoutSeconds)
    }

    deinit {
        if let cachePath = kerberos?.cachePath {
            KerberosTicket.discard(cachePath)
        }
        let handle = _mysql
        let cleanupQueue = queue
        _mysql = nil
        if let handle = handle {
            cleanupQueue.async {
                mysql_close(handle)
            }
        }
    }

    // MARK: - Connection Management

    func connect(deadline suppliedDeadline: MySQLConnectDeadline? = nil) async throws {
        let deadline = suppliedDeadline
            ?? MySQLConnectDeadline(timeout: MySQLConnectTimeout(milliseconds: connectTimeoutMilliseconds))
        try await pluginDispatchAsync(on: queue) { [self] in
            if let issue = self.transport.pathIssue {
                throw MariaDBPluginError(issue)
            }
            if let issue = self.transport.hostIssue {
                throw MariaDBPluginError(code: 0, message: issue, sqlState: nil)
            }
            let mode = self.sslConfig.mode
            let startsWithTLS = MySQLLocalSocket.attemptsTLS(mode, overSocket: self.transport.isUnixSocket)
            // Connector/C 3.4.4 takes a requested TLS for an established one and answers caching_sha2_password's full
            // authentication with the typed password, so Preferred asks for TLS outright and falls back without it.
            let firstMode: SSLMode = startsWithTLS ? (mode == .preferred ? .required : mode) : .disabled
            let session: EstablishedSession
            do {
                session = try self.attemptConnect(mode: firstMode, deadline: deadline)
            } catch let error as MariaDBPluginError where startsWithTLS && mode == .preferred && MariaDBSSLClassifier.sslOnlyErrorCodes.contains(error.code) {
                logger.notice("MySQL SSL handshake failed (code \(error.code)); falling back to plaintext for .preferred mode")
                do {
                    session = try self.attemptConnect(mode: .disabled, deadline: deadline)
                } catch let fallbackError as MariaDBPluginError {
                    throw self.connectError(fallbackError)
                }
            } catch let error as MariaDBPluginError {
                throw self.connectError(error)
            }

            let handle = session.handle
            if let versionPtr = mysql_get_server_info(handle) {
                self._cachedServerVersion = String(cString: versionPtr)
            }

            self.effectiveSSLEnforced = mysql_get_ssl_cipher(handle) != nil
            self.appliedSelectLimit = nil
            self.baselineSelectLimit = nil
            self.hasCapturedBaselineSelectLimit = false
            self.hasStreamingWriteTimeout = false
            self.databaseProof = MySQLSessionDatabaseProof()
            self.selectLimitMayHaveMoved = false
            self.hasAcceptedSelectLimit = false

            let threadId = mysql_thread_id(handle)
            self.stateLock.lock()
            self._mysql = handle
            self._serverThreadId = threadId
            self._isConnected = true
            self._errorLanguage = session.errorLanguage
            self._sessionEndedByKill = false
            self._sessionEndedByApprovedKill = false
            self.stateLock.unlock()
            self.recordTransactionState(on: handle)
        }
    }

    private struct EstablishedSession {
        let handle: UnsafeMutablePointer<MYSQL>
        let errorLanguage: String.Encoding?
    }

    private func connectError(_ error: MariaDBPluginError) -> any Error {
        if MySQLPlaintextPassword.isKerberosRefusal(code: error.code, message: error.message) {
            return MariaDBPluginError(code: 0, message: MySQLPlaintextPassword.kerberosRefusalMessage, sqlState: nil)
        }
        if MySQLPlaintextPassword.isRefusal(code: error.code) {
            return MariaDBPluginError(code: 0, message: MySQLPlaintextPassword.refusalMessage, sqlState: nil)
        }
        if kerberos != nil, let kind = MariaDBKerberosSignIn.failureKind(for: error.message) {
            return MariaDBKerberosSignIn.failure(kind: kind, serverMessage: error.message, code: error.code)
        }
        return MariaDBSSLClassifier.classifySSLError(code: error.code, message: error.message) ?? error
    }

    // Once per process, since the table it writes is shared by every connection.
    private static let decodesPreparedVectors: Void = tablepro_mysql_decode_prepared_vectors()

    private func attemptConnect(
        mode: SSLMode,
        deadline: MySQLConnectDeadline
    ) throws -> EstablishedSession {
        var timeout = try connectSocketTimeoutSeconds(deadline: deadline)
        guard let mysql = mysql_init(nil) else {
            throw MariaDBPluginError.initFailed
        }
        _ = Self.decodesPreparedVectors

        var reconnect: my_bool = 0
        mysql_options(mysql, MYSQL_OPT_RECONNECT, &reconnect)

        mysql_options(mysql, MYSQL_OPT_CONNECT_TIMEOUT, &timeout)

        var readTimeout = timeout
        mysql_options(mysql, MYSQL_OPT_READ_TIMEOUT, &readTimeout)

        var writeTimeout = timeout
        mysql_options(mysql, MYSQL_OPT_WRITE_TIMEOUT, &writeTimeout)

        transport.configureProtocol(on: mysql)

        var allowLocalInfile: UInt32 = 0
        mysql_options(mysql, MYSQL_OPT_LOCAL_INFILE, &allowLocalInfile)

        applyTLS(mode, to: mysql)

        mysql_options(mysql, MYSQL_SET_CHARSET_NAME, "utf8mb4")

        if enableCleartextPlugin {
            var enableCleartext: my_bool = 1
            mysql_options(mysql, MYSQL_ENABLE_CLEARTEXT_PLUGIN, &enableCleartext)
        }

        let result: UnsafeMutablePointer<MYSQL>?
        do {
            result = try signingIn(on: mysql, until: deadline) {
                transport.realConnect(
                    mysql,
                    user: user,
                    password: password,
                    database: database.isEmpty ? nil : database
                )
            }
        } catch {
            mysql_close(mysql)
            throw error
        }

        guard result != nil else {
            let error = readConnectError(from: mysql)
            mysql_close(mysql)
            try checkConnectDeadline(deadline)
            throw error
        }

        do {
            let established = try MariaDBCharacterSet.establishSession(
                on: mysql,
                encoding: connectionEncoding
            ) { operation in
                try applyConnectSocketTimeout(deadline: deadline, to: mysql)
                let succeeded = operation()
                try checkConnectDeadline(deadline)
                return succeeded
            }
            guard established else {
                throw readConnectError(from: mysql)
            }
            try checkConnectDeadline(deadline)
            return EstablishedSession(handle: mysql, errorLanguage: learnErrorLanguage(on: mysql, deadline: deadline))
        } catch {
            mysql_close(mysql)
            throw error
        }
    }

    /// Best effort and bounded by the connect deadline: a probe that fails or finds no time left
    /// leaves the error text decoded the way it always was.
    private func learnErrorLanguage(
        on mysql: UnsafeMutablePointer<MYSQL>,
        deadline: MySQLConnectDeadline
    ) -> String.Encoding? {
        guard (try? applyConnectSocketTimeout(deadline: deadline, to: mysql)) != nil else { return nil }
        return MariaDBCharacterSet.errorLanguage(on: mysql)
    }

    func executeConnectQuery(
        _ query: String,
        deadline: MySQLConnectDeadline
    ) async throws -> MariaDBPluginQueryResult {
        let queryToRun = String(query)
        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown, let mysql else { throw MariaDBPluginError.notConnected }
            try applyConnectSocketTimeout(deadline: deadline, to: mysql)
            do {
                let result = try executeQuerySync(queryToRun)
                try checkConnectDeadline(deadline)
                return result
            } catch {
                try checkConnectDeadline(deadline)
                throw error
            }
        }
    }

    func completeConnect(deadline: MySQLConnectDeadline) async throws {
        try await pluginDispatchAsync(on: queue) { [self] in
            guard let mysql else { throw MariaDBPluginError.notConnected }
            try checkConnectDeadline(deadline)
            guard tablepro_mysql_set_io_timeout(mysql, socketTimeoutSeconds) == 0 else {
                throw MariaDBPluginError.connectionTimeoutConfigurationFailed
            }
            try checkConnectDeadline(deadline)
        }
    }

    private func applyConnectSocketTimeout(
        deadline: MySQLConnectDeadline,
        to mysql: UnsafeMutablePointer<MYSQL>
    ) throws {
        let timeout = try connectSocketTimeoutSeconds(deadline: deadline)
        guard tablepro_mysql_set_io_timeout(mysql, timeout) == 0 else {
            throw MariaDBPluginError.connectionTimeoutConfigurationFailed
        }
    }

    private func connectSocketTimeoutSeconds(deadline: MySQLConnectDeadline) throws -> UInt32 {
        guard let timeout = deadline.socketTimeoutSeconds() else {
            throw MariaDBPluginError.connectionTimedOut
        }
        return timeout
    }

    private func checkConnectDeadline(_ deadline: MySQLConnectDeadline) throws {
        guard deadline.remainingMilliseconds() != nil else {
            throw MariaDBPluginError.connectionTimedOut
        }
    }

    private func readConnectError(from mysql: UnsafeMutablePointer<MYSQL>) -> MariaDBPluginError {
        MariaDBPluginError(
            code: mysql_errno(mysql),
            message: mysql_error(mysql).map(decodedMessage) ?? "Unknown error",
            sqlState: sqlState(mysql_sqlstate(mysql))
        )
    }

    private func readError(from mysql: UnsafeMutablePointer<MYSQL>) -> MariaDBPluginError {
        onOpenSession(readConnectError(from: mysql))
    }

    private func onOpenSession(_ error: MariaDBPluginError) -> MariaDBPluginError {
        let failure = mysqlFailureOnOpenSession(
            MySQLStatementFailure(code: error.code, message: error.message), flavor: flavor
        )
        return MariaDBPluginError(code: failure.code, message: failure.message, sqlState: error.sqlState)
    }

    // A Kerberos sign-in can wait behind another one, so its socket timeouts are measured once it
    // holds the lock.
    private func signingIn<T>(
        on handle: UnsafeMutablePointer<MYSQL>,
        until deadline: MySQLConnectDeadline,
        _ body: () -> T
    ) throws -> T {
        guard let kerberos else { return body() }
        guard let remaining = deadline.remainingMilliseconds() else {
            throw MariaDBPluginError.connectionTimedOut
        }
        do {
            return try KerberosCredentialCache.using(
                kerberos.cachePath,
                until: Date(timeIntervalSinceNow: Double(remaining) / 1_000)
            ) {
                var timeout = try connectSocketTimeoutSeconds(deadline: deadline)
                mysql_options(handle, MYSQL_OPT_CONNECT_TIMEOUT, &timeout)
                mysql_options(handle, MYSQL_OPT_READ_TIMEOUT, &timeout)
                mysql_options(handle, MYSQL_OPT_WRITE_TIMEOUT, &timeout)
                return body()
            }
        } catch is KerberosCredentialCache.WaitTimedOut {
            throw MariaDBPluginError.connectionTimedOut
        }
    }

    func disconnect() {
        isShuttingDown = true
        if let cachePath = kerberos?.cachePath {
            KerberosTicket.discard(cachePath)
        }

        stateLock.lock()
        let handle = _mysql
        _mysql = nil
        _serverThreadId = 0
        _isConnected = false
        stateLock.unlock()

        _cachedServerVersion = nil

        if let handle = handle {
            queue.async {
                mysql_close(handle)
            }
        }
    }

    // MARK: - Query Cancellation

    /// Stop reaches the server over a second connection, and building one is a TCP connect, a TLS
    /// handshake and an auth exchange. `DatabaseManager.cancelRunningQuery` calls this synchronously
    /// from the main actor on purpose, because the user is waiting, so the connect cannot happen
    /// there: against a host that has stopped answering, which is exactly when someone presses Stop,
    /// `mysql_real_connect` blocks for the full five-second `MYSQL_OPT_CONNECT_TIMEOUT`.
    ///
    /// The half the caller needs is the gate, which is already synchronous: it is what makes the
    /// in-flight read give up. The kill is server-side cleanup and carries only a thread id, no
    /// handle, so it is safe to finish on its own queue.
    ///
    /// A kill that ends the session goes out only when the caller says nothing in it would be lost;
    /// otherwise only the gate is set, and the server runs the statement to its end.
    // `beforeEndingSession` runs only when the kill about to go out ends the session. The kill counts as pending from
    // the moment the generation is cancelled, so the host's cleanup waits for it to be out first.
    func cancelCurrentQuery(mayEndSession: Bool, beforeEndingSession: () -> Void = {}) {
        let cancelled: Int? = stateLock.withLock {
            guard !_runsHostCleanup, let generation = cancellationGate.cancel() else { return nil }
            pendingKills.enter()
            return generation
        }
        guard let generation = cancelled else { return }

        let target = killTarget
        guard mayEndSession || !target.endsSession,
              let threadId = connectedThreadId,
              let statement = target.statement(threadId: threadId)
        else {
            pendingKills.leave()
            return
        }
        if target.endsSession { beforeEndingSession() }
        cancelQueue.async { [self] in
            defer { pendingKills.leave() }
            let delivered = deliverKill(statement)
            if delivered, target.endsSession {
                recordSessionEndedByKill(approved: true)
            } else if delivered {
                recordKillDelivered(generation: generation)
            }
            guard !target.endsSession else { return }
            keepStoppingFlight(generation: generation, statement: statement)
        }
    }

    // A kill stops only the statement running when it lands, and the server drops one that lands between two queued
    // statements, so a Stop during a flight kills again until every reply is in.
    private func keepStoppingFlight(generation: Int, statement: String) {
        cancelQueue.asyncAfter(deadline: .now() + .milliseconds(Self.flightKillIntervalMilliseconds)) { [weak self] in
            guard let self, self.isReadingFlight(generation) else { return }
            if self.deliverKill(statement) {
                self.recordKillDelivered(generation: generation)
            }
            self.keepStoppingFlight(generation: generation, statement: statement)
        }
    }

    private static let flightKillIntervalMilliseconds = 250

    /// Stops a statement this connection is still reading so the rest can be drained. Never with a
    /// kill that ends the session: only Stop sends one, and only when the driver allows it.
    private func killStatementOnServer(on mysql: UnsafeMutablePointer<MYSQL>, generation: Int) {
        let target = killTarget
        guard !target.endsSession,
              let statement = target.statement(threadId: mysql_thread_id(mysql)),
              deliverKill(statement)
        else { return }
        recordKillDelivered(generation: generation)
    }

    // Read before a statement goes out, so a kill still has somewhere to go once the handle itself is unusable.
    internal var currentThreadId: UInt {
        connectedThreadId ?? 0
    }

    /// The kill has to reach the server the query is running on, which means repeating the transport
    /// the primary connection chose. Without `MYSQL_OPT_PROTOCOL` a host spelled `localhost` resolves
    /// to the default unix socket and the `port` argument is ignored, so `KILL QUERY` lands on a
    /// different server, where that thread id belongs to somebody else's session.
    ///
    /// It carries the same credentials, so it may not be a weaker channel than the primary, and it
    /// repeats the transport the primary actually got rather than the configured mode. Both TLS
    /// options are always set: left unset, the bundled connector requires TLS, so every kill against
    /// a server without TLS failed with 2026 and Stop did nothing. Reading the configured mode
    /// instead would break `.preferred`, the default, the same way: the primary succeeds through its
    /// plaintext fallback and every kill after it repeats the attempt that already failed.
    private func deliverKill(_ killQuery: String) -> Bool {
        guard let killConn = openKillConnection() else {
            logger.warning("\(killQuery, privacy: .private) could not open a connection")
            return false
        }
        defer { mysql_close(killConn) }
        return sendKill(killQuery, on: killConn)
    }

    /// Opened outside any lock the statement's own completion waits on: against a server across the
    /// internet this is 800-1900ms of TCP, TLS and auth.
    internal func openKillConnection() -> UnsafeMutablePointer<MYSQL>? {
        let killConn = mysql_init(nil)
        guard let killConn = killConn else { return nil }

        var killTimeout = Self.killTimeoutSeconds
        mysql_options(killConn, MYSQL_OPT_CONNECT_TIMEOUT, &killTimeout)
        mysql_options(killConn, MYSQL_OPT_READ_TIMEOUT, &killTimeout)
        mysql_options(killConn, MYSQL_OPT_WRITE_TIMEOUT, &killTimeout)

        transport.configureProtocol(on: killConn)

        var killAllowLocalInfile: UInt32 = 0
        mysql_options(killConn, MYSQL_OPT_LOCAL_INFILE, &killAllowLocalInfile)

        // A session that came up over TLS keeps the kill on TLS, so the kill never reveals the password.
        applyTLS(MariaDBTLSMode.killConnectionMode(sslConfig.mode, sessionUsedTLS: effectiveSSLEnforced), to: killConn)

        if enableCleartextPlugin {
            var killEnableCleartext: my_bool = 1
            mysql_options(killConn, MYSQL_ENABLE_CLEARTEXT_PLUGIN, &killEnableCleartext)
        }

        let killPassword = sideConnectionPassword()
        let killDeadline = MySQLConnectDeadline(
            timeout: MySQLConnectTimeout(milliseconds: Int(Self.killTimeoutSeconds) * 1_000)
        )
        let killResult = try? signingIn(on: killConn, until: killDeadline) {
            transport.realConnect(killConn, user: user, password: killPassword, database: nil)
        }

        guard killResult != nil else {
            logger.warning("KILL QUERY could not connect: \(self.errorMessage(from: killConn))")
            mysql_close(killConn)
            return nil
        }
        return killConn
    }

    private static let killTimeoutSeconds: UInt32 = 5

    // Connector/C turns TLS on for any CA, certificate or key it is given, so a plaintext attempt gets none.
    private func applyTLS(_ mode: SSLMode, to handle: UnsafeMutablePointer<MYSQL>) {
        MariaDBTLSMode.apply(mode, serverName: tlsServerName, to: handle)
        // A local socket never leaves this Mac, and the mysql client trusts it the same way. The Cloud SQL Auth Proxy and
        // an SSH forward to the server's socket encrypt the way there, which their loopback listener cannot show as TLS.
        let withoutTLS = (mode == .disabled || mode == .preferred) && !transport.isUnixSocket && !tunnelSecuresTransport
        if let methods = MySQLPlaintextPassword.allowedMethods(withoutTLS: withoutTLS, signsInWithKerberos: kerberos != nil) {
            _ = methods.withCString { mysql_options(handle, MARIADB_OPT_RESTRICTED_AUTH, $0) }
        }
        guard mode != .disabled else { return }
        if sslConfig.verifiesCertificate, !sslConfig.caCertificatePath.isEmpty {
            _ = sslConfig.caCertificatePath.withCString { mysql_options(handle, MYSQL_OPT_SSL_CA, $0) }
        }
        if !sslConfig.clientCertificatePath.isEmpty {
            _ = sslConfig.clientCertificatePath.withCString { mysql_options(handle, MYSQL_OPT_SSL_CERT, $0) }
        }
        if !sslConfig.clientKeyPath.isEmpty {
            _ = sslConfig.clientKeyPath.withCString { mysql_options(handle, MYSQL_OPT_SSL_KEY, $0) }
        }
    }

    /// The kill is a new sign-in, which an expired IAM token cannot make, so it asks the host for a
    /// current one. Every caller is on a dispatch queue that is about to block for the kill's own
    /// connect, so waiting for the token holds no thread the connect would not.
    private func sideConnectionPassword() -> String? {
        guard let refreshPassword else { return password }
        return MySQLBlockingPasswordRefresh.wait(
            for: refreshPassword,
            timeout: .seconds(Int(Self.killTimeoutSeconds))
        ) ?? password
    }

    /// Whether the kill went out. The caller records an interrupt only on `true`, so a refused or
    /// unreachable kill never leaves a statement reported as stopped when it is still running.
    @discardableResult
    internal func sendKill(_ killQuery: String, on killConn: UnsafeMutablePointer<MYSQL>) -> Bool {
        let killStatus = killQuery.withCString { queryPtr in
            mysql_real_query(killConn, queryPtr, UInt(killQuery.utf8.count))
        }
        guard killStatus == 0 else {
            logger.warning("\(killQuery, privacy: .private) rejected: \(self.errorMessage(from: killConn))")
            return false
        }
        return true
    }

    /// Runs a statement whose only job is to test and clear the server's `KILL QUERY` flag, for a
    /// kill that arrived after the statement it was meant for had already finished. Without it the
    /// flag reaches the next statement: measured on MySQL 5.5.62, 5.6.51 and MariaDB 5.5.64, the
    /// statement after an idle kill failed with `ERROR 1317` and an `INSERT ... SELECT` inserted
    /// nothing. It costs the session its `ROW_COUNT()` and `FOUND_ROWS()`, which installing the row
    /// cap already costs.
    internal func consumePendingInterrupt() {
        guard let mysql = self.mysql else { return }
        let probe = "SELECT 1"
        _ = probe.withCString { probePtr in
            mysql_real_query(mysql, probePtr, UInt(probe.utf8.count))
        }
        if let discarded = mysql_store_result(mysql) {
            while mysql_fetch_row(discarded) != nil {}
            mysql_free_result(discarded)
        }
    }

    /// Stops a statement the client gave up on while the server kept running it. The primary handle
    /// is already unusable, so the thread id captured before the statement went out is the only way
    /// back to it.
    internal func killOrphanedStatement(threadId: UInt) {
        let target = killTarget
        guard let statement = target.statement(threadId: threadId) else { return }
        cancelQueue.async { [self] in
            guard deliverKill(statement), target.endsSession else { return }
            recordSessionEndedByKill(approved: false)
        }
    }

    private func errorMessage(from mysql: UnsafeMutablePointer<MYSQL>) -> String {
        let code = mysql_errno(mysql)
        guard let messagePtr = mysql_error(mysql) else { return "error \(code)" }
        return "\(code) \(String(cString: messagePtr))"
    }

    // MARK: - Server-Side Row Cap

    /// `SQL_SELECT_LIMIT` is session state, so it is reconciled before every statement rather than
    /// left set: it bounds any later `SELECT` on this connection, `information_schema` and
    /// `SHOW FULL COLUMNS` included. The cache moves only once the server confirms the change, so a
    /// failed reset is something the next statement retries rather than a silent truncation.
    /// Taken the first time this connection is about to own the variable, not at connect: the
    /// connection's startup commands run after `connect()` returns, so a `SET SESSION
    /// SQL_SELECT_LIMIT` among them would otherwise be captured too late to be restored and lost.
    private func captureBaselineSelectLimit(from mysql: UnsafeMutablePointer<MYSQL>) {
        guard !hasCapturedBaselineSelectLimit else { return }
        hasCapturedBaselineSelectLimit = true

        let probe = flavor.selectLimitProbeStatement
        let status = probe.withCString { probePtr in
            mysql_real_query(mysql, probePtr, UInt(probe.utf8.count))
        }
        guard status == 0, let result = mysql_store_result(mysql) else { return }
        defer { mysql_free_result(result) }
        guard let row = mysql_fetch_row(result), let valuePtr = row[0] else { return }
        baselineSelectLimit = UInt64(String(cString: valuePtr))
    }

    // Answers the cap to send with the statement instead, which only a read on a session that accepted one before gets.
    @discardableResult
    private func reconcileSelectLimit(
        rowCap: Int?,
        statement query: String,
        on mysql: UnsafeMutablePointer<MYSQL>,
        mayFly: Bool = false
    ) throws -> UInt64? {
        let desired = mysqlClampedRowCap(rowCap).map { mysqlSelectLimitRows(forRowCap: $0) }
        let action: MySQLSelectLimitAction
        if selectLimitMayHaveMoved, appliedSelectLimit != nil {
            action = mysqlSelectLimitActionAfterSkippedUse(
                desired: desired,
                returnsAtMostOneRow: desired != nil && mysqlStatementReturnsAtMostOneRow(query)
            )
        } else {
            /// Only trustworthy while this connection holds no limit of its own: a statement misread as
            /// single-row would otherwise keep a stale cap installed and end early under it, and the
            /// client would compare that short count against the current cap and call it complete.
            if appliedSelectLimit == nil, rowCap != nil, mysqlStatementReturnsAtMostOneRow(query) {
                return nil
            }
            action = mysqlSelectLimitAction(applied: appliedSelectLimit, desired: desired)
        }

        let sessionFlavor = flavor
        let statement: String
        switch action {
        case .none:
            return nil
        case .apply(let rows):
            // Only where a refused `SET` would leave the read running under the limit main would run it under.
            if mayFly, hasAcceptedSelectLimit, appliedSelectLimit == nil || appliedSelectLimit == rows { return rows }
            captureBaselineSelectLimit(from: mysql)
            statement = sessionFlavor.selectLimitStatement(rows: rows)
        case .reset:
            statement = baselineSelectLimit.map { sessionFlavor.selectLimitStatement(rows: $0) }
                ?? sessionFlavor.selectLimitResetStatement
        }

        let status = statement.withCString { statementPtr in
            mysql_real_query(mysql, statementPtr, UInt(statement.utf8.count))
        }
        if let discarded = mysql_store_result(mysql) {
            mysql_free_result(discarded)
        }
        guard status == 0 else {
            let error = getError()
            logger.warning("SQL_SELECT_LIMIT not reconciled: \(self.errorMessage(from: mysql))")
            /// Failing to install a cap costs only the client-side fallback. Failing to move one that
            /// is already installed would run the statement under a stricter limit than it asked for
            /// and report the short result as complete.
            guard appliedSelectLimit == nil else { throw error }
            return nil
        }
        appliedSelectLimit = action == .reset ? nil : desired
        hasAcceptedSelectLimit = hasAcceptedSelectLimit || action != .reset
        selectLimitMayHaveMoved = false
        return nil
    }

    private func send(
        _ query: String,
        flightRows: UInt64?,
        on mysql: UnsafeMutablePointer<MYSQL>,
        generation: Int,
        progress: MySQLStatementProgress?
    ) throws {
        guard let flightRows else {
            try sendCommand(query, on: mysql, generation: generation, progress: progress)
            guard mysql_read_query_result(mysql) == 0 else { throw noting(getError(), generation: generation) }
            return
        }
        guard try sendWithSelectLimit(query, rows: flightRows, on: mysql, generation: generation, progress: progress) == 0
        else { throw noting(getError(), generation: generation) }
    }

    // Only what fails here is undelivered: an error read from a reply can follow a write the statement made.
    private func sendCommand(
        _ query: String,
        on mysql: UnsafeMutablePointer<MYSQL>,
        generation: Int,
        progress: MySQLStatementProgress?
    ) throws {
        guard query.withCString({ mysql_send_query(mysql, $0, UInt(query.utf8.count)) }) == 0 else {
            progress?.noteUndelivered()
            throw noting(getError(), generation: generation)
        }
    }

    // Both go out before either reply is read, so no statement of the driver's own lands between the cap and the read.
    // Answers what `mysql_real_query` would for the statement, whose reply is always read: it has run by then.
    private func sendWithSelectLimit(
        _ query: String,
        rows: UInt64,
        on mysql: UnsafeMutablePointer<MYSQL>,
        generation: Int,
        progress: MySQLStatementProgress?
    ) throws -> Int32 {
        try sendCommand(flavor.selectLimitStatement(rows: rows), on: mysql, generation: generation, progress: progress)
        do {
            try sendCommand(query, on: mysql, generation: generation, progress: progress)
        } catch {
            _ = mysql_read_query_result(mysql)
            throw error
        }
        guard mysql_read_query_result(mysql) == 0 else {
            let failure = noting(getError(), generation: generation)
            logger.warning("SQL_SELECT_LIMIT not reconciled: \(failure.code) \(failure.message)")
            guard !mysqlClientErrorCodes.contains(failure.code) else { throw failure }
            if cancellationGate.isCancelled(generation) {
                discardReply(on: mysql, generation: generation)
                throw CancellationError()
            }
            // A read that succeeds leaves the refused cap's error in `mysql_errno`; with no result pending, this
            // call clears it and reads nothing. Measured with Connector/C 3.4.4 on MySQL 8.4.11 and MariaDB 13.0.2.
            guard mysql_more_results(mysql) == 0, mysql_next_result(mysql) == -1 else {
                // The read's reply is still unread, and the session cannot be put back in step without it.
                mariadb_cancel(mysql)
                throw failure
            }
            return mysql_read_query_result(mysql) == 0 ? 0 : 1
        }
        if let discarded = mysql_store_result(mysql) {
            mysql_free_result(discarded)
        }
        appliedSelectLimit = rows
        selectLimitMayHaveMoved = false
        if cancellationGate.isCancelled(generation) {
            killStatementOnServer(on: mysql, generation: generation)
        }
        return mysql_read_query_result(mysql) == 0 ? 0 : 1
    }

    // The session refuses its next statement with 2014 until a reply already asked for is read.
    private func discardReply(on mysql: UnsafeMutablePointer<MYSQL>, generation: Int) {
        killStatementOnServer(on: mysql, generation: generation)
        guard mysql_read_query_result(mysql) == 0 else {
            _ = noting(readError(from: mysql), generation: generation)
            return
        }
        if let result = mysql_use_result(mysql) {
            while mysql_fetch_row(result) != nil {}
            mysql_free_result(result)
        }
        discardTrailingResults(on: mysql, generation: generation)
    }

    private func isExpectedInterruption(errno: UInt32, message: String, wasTruncated: Bool) -> Bool {
        wasTruncated && flavor.isInterruptedByKill(errno: errno, message: message)
    }

    // MARK: - Query Execution

    func executeQuery(
        _ query: String,
        rowCap: Int? = nil,
        byteLimit: Int? = nil,
        ticket: PluginStatementTickets.Ticket? = nil,
        progress: MySQLStatementProgress? = nil,
        isHostCleanup: Bool = false,
        floats: MySQLFloatRead = .serverText
    ) async throws -> MariaDBPluginQueryResult {
        let queryToRun = String(query)

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw MariaDBPluginError.notConnected }
            return try executeQuerySync(
                queryToRun, rowCap: rowCap, byteLimit: byteLimit, ticket: ticket, progress: progress,
                isHostCleanup: isHostCleanup, floats: floats
            )
        }
    }

    // The sink twin of `executeQuery` (#4523): writes each cell into `sink`.
    func executeQuery(
        _ query: String,
        rowCap: Int? = nil,
        byteLimit: Int? = nil,
        ticket: PluginStatementTickets.Ticket? = nil,
        progress: MySQLStatementProgress? = nil,
        floats: MySQLFloatRead = .serverText,
        into sink: PluginColumnBatchSink
    ) async throws -> MariaDBSinkedQueryResult {
        let queryToRun = String(query)

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw MariaDBPluginError.notConnected }
            return try executeQuerySink(
                queryToRun, rowCap: rowCap, byteLimit: byteLimit, ticket: ticket, progress: progress, floats: floats,
                into: sink
            )
        }
    }

    // Decided on `queue`, after every statement queued ahead of this one has run.
    func enterDatabase(
        _ database: String,
        statement: String,
        mayStay: @escaping @Sendable () -> Bool
    ) async throws {
        try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw MariaDBPluginError.notConnected }
            if databaseProof.proves(database), !sessionEndedByKill, mayStay() {
                selectLimitMayHaveMoved = selectLimitMayHaveMoved || appliedSelectLimit != nil
                return
            }
            _ = try executeQuerySync(statement)
            databaseProof.noteEntered(database)
        }
    }

    // Takes statements spelled with backslash escapes. Nil when `admits` declines once the statements queued ahead
    // have run. Throws for the flight as a whole only when it could not finish; a refused read is its own answer.
    func readInOneFlight(
        _ statements: [String],
        admits: @escaping @Sendable () -> Bool
    ) async throws -> [Result<MariaDBPluginQueryResult, MariaDBPluginError>]? {
        try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown, let first = statements.first else { throw MariaDBPluginError.notConnected }
            guard !isInTransaction, admits() else { return nil }
            return try runStatement(first) {
                try self.runCancellableStatement { mysql, generation in
                    try self.runFlight(statements, on: mysql, generation: generation)
                }
            }
        }
    }

    func executeParameterizedQuery(
        _ query: String,
        parameters: [PluginCellValue],
        kinds: [PluginColumnKind?]? = nil,
        rowCap: Int? = nil,
        byteLimit: Int? = nil,
        ticket: PluginStatementTickets.Ticket? = nil,
        progress: MySQLStatementProgress? = nil,
        floats: MySQLFloatRead = .serverText
    ) async throws -> MariaDBPluginQueryResult {
        let queryToRun = String(query)
        let params = parameters

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw MariaDBPluginError.notConnected }
            return try executeParameterizedQuerySync(
                queryToRun, parameters: params, kinds: kinds, rowCap: rowCap, byteLimit: byteLimit, ticket: ticket,
                progress: progress, floats: floats
            )
        }
    }

    func executeReadOnly(
        _ query: String,
        parameters: [PluginCellValue]?,
        kinds: [PluginColumnKind?]? = nil,
        rowCap: Int?,
        byteLimit: Int?,
        scope: MySQLReadOnlyTransaction.Scope,
        ticket: PluginStatementTickets.Ticket? = nil,
        progress: MySQLStatementProgress? = nil,
        floats: MySQLFloatRead = .serverText
    ) async throws -> MariaDBPluginQueryResult {
        let queryToRun = String(query)
        let params = parameters

        // Only the statement carries the ticket: the begin is harmless after a Stop, and the rollback has to run.
        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw MariaDBPluginError.notConnected }
            return try MySQLReadOnlyTransaction.run(
                state: scope.sessionState(isInTransaction),
                reason: scope.reason,
                runsInOpenTransaction: scope.runsInOpenTransaction,
                send: { _ = try executeQuerySync($0) },
                finish: { self.finishReadOnlyTransaction(with: MySQLReadOnlyTransaction.end) },
                statement: {
                    guard let params else {
                        return try executeQuerySync(
                            queryToRun, rowCap: rowCap, byteLimit: byteLimit, ticket: ticket, progress: progress,
                            floats: floats
                        )
                    }
                    return try executeParameterizedQuerySync(
                        queryToRun, parameters: params, kinds: kinds, rowCap: rowCap, byteLimit: byteLimit, ticket: ticket,
                        progress: progress, floats: floats
                    )
                }
            )
        }
    }

    // The second attempt of a read that may have run, in a transaction the server refuses a write in. It ends without a
    // chain: under a global `completion_type`, a bare ROLLBACK would open the next read-only transaction or drop the session.
    func replayReadOnly(
        _ query: String,
        rowCap: Int?,
        byteLimit: Int?,
        scope: MySQLReadOnlyTransaction.Scope,
        ticket: PluginStatementTickets.Ticket?,
        progress: MySQLStatementProgress,
        floats: MySQLFloatRead
    ) async throws -> MariaDBPluginQueryResult {
        let queryToRun = String(query)
        return try await replayingReadOnly(scope: scope) { [self] in
            try executeQuerySync(
                queryToRun, rowCap: rowCap, byteLimit: byteLimit, ticket: ticket, progress: progress, floats: floats
            )
        }
    }

    func replayReadOnly(
        _ query: String,
        rowCap: Int?,
        byteLimit: Int?,
        scope: MySQLReadOnlyTransaction.Scope,
        ticket: PluginStatementTickets.Ticket?,
        progress: MySQLStatementProgress,
        floats: MySQLFloatRead,
        into sink: PluginColumnBatchSink
    ) async throws -> MariaDBSinkedQueryResult {
        let queryToRun = String(query)
        return try await replayingReadOnly(scope: scope) { [self] in
            try executeQuerySink(
                queryToRun, rowCap: rowCap, byteLimit: byteLimit, ticket: ticket, progress: progress, floats: floats,
                into: sink
            )
        }
    }

    private func replayingReadOnly<T: Sendable>(
        scope: MySQLReadOnlyTransaction.Scope,
        _ statement: @escaping @Sendable () throws -> T
    ) async throws -> T {
        try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw MariaDBPluginError.notConnected }
            return try MySQLReadOnlyTransaction.run(
                state: scope.sessionState(isInTransaction),
                reason: scope.reason,
                send: { _ = try executeQuerySync($0) },
                finish: { self.finishReadOnlyTransaction(with: MySQLReadOnlyTransaction.endWithoutChain) },
                statement: statement
            )
        }
    }

    // The host's cleanup, so no Stop skips it. A session it cannot end the transaction on refuses every later write, so
    // that session is ended instead, which rolls back too.
    private func finishReadOnlyTransaction(with end: String) {
        do {
            _ = try executeQuerySync(end, isHostCleanup: true)
        } catch {
            logger.warning("A read-only transaction was not ended, so its session is dropped")
            mariadb_cancel(mysql)
            stateLock.withLock { _isAbandoned = true }
        }
    }

    private func executeQuerySync(
        _ query: String,
        rowCap: Int? = nil,
        byteLimit: Int? = nil,
        ticket: PluginStatementTickets.Ticket? = nil,
        progress: MySQLStatementProgress? = nil,
        isHostCleanup: Bool = false,
        floats: MySQLFloatRead = .serverText
    ) throws -> MariaDBPluginQueryResult {
        let run = { (mysql: UnsafeMutablePointer<MYSQL>, generation: Int) -> MariaDBPluginQueryResult in
            try self.readingFloats(floats, of: query, rowCap: rowCap, on: mysql, generation: generation) { refusesCutFloats in
                try self.runTextStatement(
                    query, rowCap: rowCap, byteLimit: byteLimit, on: mysql, generation: generation, progress: progress,
                    refusesCutFloats: refusesCutFloats
                )
            } prepared: { stmt, sentAt in
                try self.runPreparedStatement(
                    stmt, query: query, parameters: [], kinds: nil, rowCap: rowCap, byteLimit: byteLimit,
                    generation: generation, progress: progress, sentAt: sentAt, bindsFloats: true
                )
            }
        }
        // A kill a Stop sent for the statement before goes out first, so the latch check in `runStatement` sees it.
        if isHostCleanup { pendingKills.wait() }
        return try runStatement(query) {
            guard isHostCleanup else { return try self.runCancellableStatement(admitting: ticket, run) }
            return try self.runHostCleanup(run)
        }
    }

    // The sink twin of `executeQuerySync`, for a user read only: no host cleanup, each cell written into `sink`.
    private func executeQuerySink(
        _ query: String,
        rowCap: Int?,
        byteLimit: Int?,
        ticket: PluginStatementTickets.Ticket?,
        progress: MySQLStatementProgress?,
        floats: MySQLFloatRead,
        into sink: PluginColumnBatchSink
    ) throws -> MariaDBSinkedQueryResult {
        let run = { (mysql: UnsafeMutablePointer<MYSQL>, generation: Int) -> MariaDBSinkedQueryResult in
            try self.readingFloats(floats, of: query, rowCap: rowCap, on: mysql, generation: generation) { refusesCutFloats in
                try self.runTextStatement(
                    query, rowCap: rowCap, byteLimit: byteLimit, on: mysql, generation: generation, progress: progress,
                    refusesCutFloats: refusesCutFloats, into: sink
                )
            } prepared: { stmt, sentAt in
                try self.runPreparedStatement(
                    stmt, query: query, rowCap: rowCap, byteLimit: byteLimit, generation: generation,
                    progress: progress, sentAt: sentAt, into: sink
                )
            }
        }
        return try runStatement(query) {
            try self.runCancellableStatement(admitting: ticket, run)
        }
    }

    // The host's cleanup: the COMMIT or ROLLBACK that ends the transaction a Stop left open, and what it marks
    // `isHostCleanup`. A Stop meant for the statement before can reach the driver only now, and cancelling the
    // `SQL_SELECT_LIMIT` reset ahead of it skipped the statement, so no Stop reaches this one: its generation opens with
    // the flag under `stateLock`, where a Stop reads it.
    private func runHostCleanup<T>(_ body: (UnsafeMutablePointer<MYSQL>, Int) throws -> T) throws -> T {
        guard !isShuttingDown, let mysql = self.mysql else {
            throw MariaDBPluginError.notConnected
        }
        defer { recordTransactionState(on: mysql) }
        let generation = stateLock.withLock {
            _runsHostCleanup = true
            return cancellationGate.beginQuery()
        }
        defer {
            stateLock.withLock {
                cancellationGate.endQuery(generation)
                _runsHostCleanup = false
            }
        }
        return try body(mysql, generation)
    }

    /// One statement on the primary handle, under its own cancellation generation.
    ///
    /// Below 5.0 a statement stops only with its session, and the killed statement reports that as
    /// `1053`, `2013` or not at all (measured on 4.1.22). Once Stop has cancelled it, any failure is
    /// the stop, and as a cancellation it is never replayed on a new session.
    private func runCancellableStatement<T>(
        admitting ticket: PluginStatementTickets.Ticket? = nil,
        _ body: (UnsafeMutablePointer<MYSQL>, Int) throws -> T
    ) throws -> T {
        guard !isShuttingDown, let mysql = self.mysql else {
            throw MariaDBPluginError.notConnected
        }
        defer { recordTransactionState(on: mysql) }

        let generation = try statementTickets.admit(ticket) { cancellationGate.beginQuery() }
        defer { cancellationGate.endQuery(generation) }

        do {
            return try body(mysql, generation)
        } catch {
            guard cancellationGate.isCancelled(generation), killTarget.endsSession else { throw error }
            throw CancellationError()
        }
    }

    private func binaryStringsAreText(in query: String, flavor: MySQLServerFlavor) -> Bool {
        flavor.labelsTextResultsAsBinary
            || (MySQLServerVersion.labelsShowTextAsBinary(banner: serverVersion(), flavor: flavor)
                && mysqlStatementListsServerMetadata(query))
    }

    private func runTextStatement(
        _ query: String,
        rowCap: Int?,
        byteLimit: Int?,
        on mysql: UnsafeMutablePointer<MYSQL>,
        generation: Int,
        progress: MySQLStatementProgress? = nil,
        refusesCutFloats: Bool = false
    ) throws -> MariaDBPluginQueryResult {
        /// Started before the `SQL_SELECT_LIMIT` reconciliation rather than after it. That
        /// reconciliation is a round trip of its own, and leaving it outside this clock charges it
        /// to `total - firstRow`, which the breakdown presents as row transfer.
        let sentAt = Date()
        let flightRows = try reconcileSelectLimit(
            rowCap: rowCap,
            statement: query,
            on: mysql,
            mayFly: mysqlStatementIsReadOnly(query)
                && MySQLServerVersion.readsInOneFlight(banner: serverVersion(), flavor: flavor)
        )
        if cancellationGate.isCancelled(generation) { throw CancellationError() }
        progress?.noteSent()

        // The read waits behind the cap, and a kill landing between the two is dropped, so a Stop keeps killing until
        // the read is done.
        if flightRows != nil {
            beginFlight(generation)
        }
        defer {
            if flightRows != nil { endFlight() }
        }
        try send(query, flightRows: flightRows, on: mysql, generation: generation, progress: progress)

        let resultPtr = mysql_use_result(mysql)

        /// No result set, reported as the server sent it. A `SELECT` lands here when it projected
        /// nothing to the client (`INTO @var`, `INTO OUTFILE`, `INTO DUMPFILE`) and when a proxy
        /// answers the read with an OK packet, and an ordinary empty `SELECT` never does: measured on
        /// MySQL 5.5 to 9.7, MariaDB 11.4 and TiDB, every result set carries its columns. The driver
        /// used to guess the columns with a `DESCRIBE` of a name scraped out of the statement, which
        /// turned a statement the server had accepted into `1146 Table 'db.information_schema'
        /// doesn't exist`.
        if resultPtr == nil {
            let fieldCount = mysql_field_count(mysql)
            if fieldCount == 0 {
                let affected = mysql_affected_rows(mysql)
                let insertId = mysql_insert_id(mysql)
                try consumeTrailingResults(on: mysql, generation: generation)
                return MariaDBPluginQueryResult(
                    columns: [], columnTypes: [], columnTypeNames: [],
                    rows: [], affectedRows: affected, insertId: insertId, isTruncated: false,
                    columnMeta: [],
                    firstRowTime: Date().timeIntervalSince(sentAt)
                )
            } else {
                throw self.getError()
            }
        }

        let sessionFlavor = flavor
        let columns = MariaDBCharacterSet.describeColumns(
            of: mysql_fetch_fields(resultPtr),
            count: Int(mysql_num_fields(resultPtr)),
            encoding: connectionEncoding,
            flavor: sessionFlavor,
            binaryStringsAreText: binaryStringsAreText(in: query, flavor: sessionFlavor)
        )
        if refusesCutFloats, columns.cutsFloats {
            throw try discardingCutFloats(in: resultPtr, on: mysql, generation: generation)
        }
        let origins = MySQLColumnOrigins.origins(
            of: mysql_fetch_fields(resultPtr),
            count: Int(mysql_num_fields(resultPtr)),
            encoding: connectionEncoding,
            flavor: sessionFlavor,
            statement: query
        )

        var rows: [[PluginCellValue]] = []
        rows.reserveCapacity(min(1_000, PluginRowLimits.emergencyMax))

        let maxRows = mysqlClampedRowCap(rowCap) ?? PluginRowLimits.emergencyMax
        let fetchLimit = maxRows == PluginRowLimits.emergencyMax ? maxRows : maxRows + 1
        var serverSentMore = false
        var bytes = 0
        var stoppedAtByteLimit = false
        var firstRowTime: TimeInterval?

        while let rowPtr = mysql_fetch_row(resultPtr) {
            if firstRowTime == nil { firstRowTime = Date().timeIntervalSince(sentAt) }
            if cancellationGate.isCancelled(generation) {
                while mysql_fetch_row(resultPtr) != nil {}
                mysql_free_result(resultPtr)
                discardTrailingResults(on: mysql, generation: generation)
                throw CancellationError()
            }

            if rows.count >= fetchLimit {
                serverSentMore = true
                break
            }

            let row = textProtocolRow(rowPtr, lengths: mysql_fetch_lengths(resultPtr), columns: columns)
            rows.append(row)
            if let byteLimit {
                bytes += mysqlDecodedByteCount(of: row)
                if bytes > byteLimit {
                    stoppedAtByteLimit = true
                    break
                }
            }
        }

        let outcome = mysqlBoundedFetchOutcome(
            fetchedRows: rows.count,
            rowCap: maxRows,
            serverSentMore: serverSentMore,
            stoppedAtByteLimit: stoppedAtByteLimit
        )
        let truncated = outcome.isTruncated
        let stoppedEarly = outcome.serverIgnoredLimit || stoppedAtByteLimit
        if truncated {
            logger.warning("Result set truncated at \(outcome.keptRows) rows")
            rows.removeLast(rows.count - outcome.keptRows)
        }
        let endsAtCap = stoppedEarly && mysqlMayStopAtRowCap(query, flavor: sessionFlavor, comments: commentRules)
        if stoppedEarly {
            if endsAtCap, !sessionFlavor.dropsIdleSessionOnKillQuery {
                killStatementOnServer(on: mysql, generation: generation)
            }
            while mysql_fetch_row(resultPtr) != nil {}
        }

        if cancellationGate.isCancelled(generation) {
            mysql_free_result(resultPtr)
            discardTrailingResults(on: mysql, generation: generation)
            throw CancellationError()
        }

        let fetchErrno = mysql_errno(mysql)
        if fetchErrno != 0 {
            let error = noting(getError(), generation: generation)
            if !isExpectedInterruption(errno: fetchErrno, message: error.message, wasTruncated: endsAtCap) {
                mysql_free_result(resultPtr)
                throw error
            }
        }

        mysql_free_result(resultPtr)
        var resultSetsNotShown = 0
        do {
            resultSetsNotShown = try consumeTrailingResults(on: mysql, generation: generation)
        } catch let error as MariaDBPluginError where isExpectedInterruption(
            errno: error.code, message: error.message, wasTruncated: endsAtCap
        ) {
            // The row cap's own kill, the truncation already reported.
        }

        if sessionFlavor.isDatabend, let affected = DatabendResultShape.affectedRowCount(columns: columns.names, rows: rows) {
            return MariaDBPluginQueryResult(
                columns: [], columnTypes: [], columnTypeNames: [],
                rows: [], affectedRows: affected, insertId: 0, isTruncated: false,
                columnMeta: [],
                firstRowTime: firstRowTime ?? Date().timeIntervalSince(sentAt)
            )
        }

        return MariaDBPluginQueryResult(
            columns: columns.names, columnTypes: columns.typeCodes, columnTypeNames: columns.typeNames,
            rows: rows, affectedRows: UInt64(rows.count), insertId: 0, isTruncated: truncated,
            columnMeta: columns.metadata,
            firstRowTime: firstRowTime ?? Date().timeIntervalSince(sentAt),
            columnOrigins: origins,
            resultSetsNotShown: resultSetsNotShown
        )
    }

    // The sink twin of `runTextStatement` (#4523): the same send, cap, byte bound, kill and trailing-result handling,
    // each cell written into `sink` from the engine buffer instead of a `PluginCellValue`. The driver owns truncation,
    // so instead of fetching one extra row and trimming, it writes at most `maxRows` rows and counts the extra only to
    // set the same `isTruncated` and `serverSentMore`. The caller gates Databend out, so its rows-based affected count
    // is not needed here.
    private func runTextStatement(
        _ query: String,
        rowCap: Int?,
        byteLimit: Int?,
        on mysql: UnsafeMutablePointer<MYSQL>,
        generation: Int,
        progress: MySQLStatementProgress? = nil,
        refusesCutFloats: Bool = false,
        into sink: PluginColumnBatchSink
    ) throws -> MariaDBSinkedQueryResult {
        let sentAt = Date()
        let flightRows = try reconcileSelectLimit(
            rowCap: rowCap,
            statement: query,
            on: mysql,
            mayFly: mysqlStatementIsReadOnly(query)
                && MySQLServerVersion.readsInOneFlight(banner: serverVersion(), flavor: flavor)
        )
        if cancellationGate.isCancelled(generation) { throw CancellationError() }
        progress?.noteSent()

        if flightRows != nil {
            beginFlight(generation)
        }
        defer {
            if flightRows != nil { endFlight() }
        }
        try send(query, flightRows: flightRows, on: mysql, generation: generation, progress: progress)

        let resultPtr = mysql_use_result(mysql)

        if resultPtr == nil {
            let fieldCount = mysql_field_count(mysql)
            if fieldCount == 0 {
                let affected = mysql_affected_rows(mysql)
                try consumeTrailingResults(on: mysql, generation: generation)
                sink.begin(columns: [], columnTypeNames: [], columnKinds: nil)
                _ = sink.endBatch()
                return MariaDBSinkedQueryResult(
                    columns: [], columnTypeNames: [], affectedRows: affected, isTruncated: false,
                    columnMeta: [], firstRowTime: Date().timeIntervalSince(sentAt)
                )
            } else {
                throw self.getError()
            }
        }

        let sessionFlavor = flavor
        let columns = MariaDBCharacterSet.describeColumns(
            of: mysql_fetch_fields(resultPtr),
            count: Int(mysql_num_fields(resultPtr)),
            encoding: connectionEncoding,
            flavor: sessionFlavor,
            binaryStringsAreText: binaryStringsAreText(in: query, flavor: sessionFlavor)
        )
        if refusesCutFloats, columns.cutsFloats {
            throw try discardingCutFloats(in: resultPtr, on: mysql, generation: generation)
        }
        let origins = MySQLColumnOrigins.origins(
            of: mysql_fetch_fields(resultPtr),
            count: Int(mysql_num_fields(resultPtr)),
            encoding: connectionEncoding,
            flavor: sessionFlavor,
            statement: query
        )

        sink.begin(columns: columns.names, columnTypeNames: columns.typeNames, columnKinds: nil)

        let maxRows = mysqlClampedRowCap(rowCap) ?? PluginRowLimits.emergencyMax
        let fetchLimit = maxRows == PluginRowLimits.emergencyMax ? maxRows : maxRows + 1
        var fetched = 0
        var serverSentMore = false
        var bytes = 0
        var stoppedAtByteLimit = false
        var firstRowTime: TimeInterval?

        while let rowPtr = mysql_fetch_row(resultPtr) {
            if firstRowTime == nil { firstRowTime = Date().timeIntervalSince(sentAt) }
            if cancellationGate.isCancelled(generation) {
                while mysql_fetch_row(resultPtr) != nil {}
                mysql_free_result(resultPtr)
                discardTrailingResults(on: mysql, generation: generation)
                throw CancellationError()
            }

            if fetched >= fetchLimit {
                serverSentMore = true
                break
            }

            // The (maxRows + 1)th row is counted to match the frozen fetch, never written: it is trimmed from the result.
            if fetched < maxRows {
                let rowBytes = writeTextProtocolRow(
                    rowPtr, lengths: mysql_fetch_lengths(resultPtr), columns: columns, into: sink
                )
                _ = sink.endRow()
                fetched += 1
                if let byteLimit {
                    bytes += rowBytes
                    if bytes > byteLimit {
                        stoppedAtByteLimit = true
                        break
                    }
                }
            } else {
                fetched += 1
            }
        }
        _ = sink.endBatch()

        let outcome = mysqlBoundedFetchOutcome(
            fetchedRows: fetched,
            rowCap: maxRows,
            serverSentMore: serverSentMore,
            stoppedAtByteLimit: stoppedAtByteLimit
        )
        let truncated = outcome.isTruncated
        let stoppedEarly = outcome.serverIgnoredLimit || stoppedAtByteLimit
        if truncated {
            logger.warning("Result set truncated at \(outcome.keptRows) rows")
        }
        let endsAtCap = stoppedEarly && mysqlMayStopAtRowCap(query, flavor: sessionFlavor, comments: commentRules)
        if stoppedEarly {
            if endsAtCap, !sessionFlavor.dropsIdleSessionOnKillQuery {
                killStatementOnServer(on: mysql, generation: generation)
            }
            while mysql_fetch_row(resultPtr) != nil {}
        }

        if cancellationGate.isCancelled(generation) {
            mysql_free_result(resultPtr)
            discardTrailingResults(on: mysql, generation: generation)
            throw CancellationError()
        }

        let fetchErrno = mysql_errno(mysql)
        if fetchErrno != 0 {
            let error = noting(getError(), generation: generation)
            if !isExpectedInterruption(errno: fetchErrno, message: error.message, wasTruncated: endsAtCap) {
                mysql_free_result(resultPtr)
                throw error
            }
        }

        mysql_free_result(resultPtr)
        var resultSetsNotShown = 0
        do {
            resultSetsNotShown = try consumeTrailingResults(on: mysql, generation: generation)
        } catch let error as MariaDBPluginError where isExpectedInterruption(
            errno: error.code, message: error.message, wasTruncated: endsAtCap
        ) {
            // The row cap's own kill, the truncation already reported.
        }

        return MariaDBSinkedQueryResult(
            columns: columns.names, columnTypeNames: columns.typeNames,
            affectedRows: UInt64(outcome.keptRows), isTruncated: truncated,
            columnMeta: columns.metadata,
            firstRowTime: firstRowTime ?? Date().timeIntervalSince(sentAt),
            columnOrigins: origins,
            resultSetsNotShown: resultSetsNotShown
        )
    }

    // MARK: - FLOAT Values

    private struct CutFloats: Error {}

    private enum FloatPrepare {
        case prepared(UnsafeMutablePointer<MYSQL_STMT>)
        // The result cuts no FLOAT, or the server prepares nothing, saves included.
        case sendsText
        // The server prepares, but not this statement, or not now. Its text is good only while it cuts no FLOAT: a save could take
        // a cut value for a whole one and find another row.
        case refused(MariaDBPluginError)
    }

    // Both reads run as one statement: one Stop reaches either, and a lost connection replays them together.
    private func readingFloats<T>(
        _ floats: MySQLFloatRead,
        of query: String,
        rowCap: Int?,
        on mysql: UnsafeMutablePointer<MYSQL>,
        generation: Int,
        text: (_ refusesCutFloats: Bool) throws -> T,
        prepared: (UnsafeMutablePointer<MYSQL_STMT>, _ sentAt: Date) throws -> T
    ) throws -> T {
        let sentAt = Date()
        switch floats {
        case .serverText:
            return try text(false)
        case .whole:
            do {
                return try text(true)
            } catch is CutFloats {}
        case .wholeExpected:
            try reconcileSelectLimit(rowCap: rowCap, statement: query, on: mysql)
        }
        if cancellationGate.isCancelled(generation) { throw CancellationError() }
        switch try prepareForFloats(query, on: mysql, generation: generation) {
        case .prepared(let stmt):
            defer { mysql_stmt_close(stmt) }
            return try prepared(stmt, sentAt)
        case .sendsText:
            return try text(false)
        case .refused(let refusal):
            guard floats == .wholeExpected else { throw refusal }
            do {
                return try text(true)
            } catch is CutFloats {
                throw refusal
            }
        }
    }

    // Runs nothing. The caller closes the statement it gets.
    private func prepareForFloats(
        _ query: String,
        on mysql: UnsafeMutablePointer<MYSQL>,
        generation: Int
    ) throws -> FloatPrepare {
        guard let stmt = mysql_stmt_init(mysql) else {
            throw MariaDBPluginError(code: 0, message: "Failed to initialize prepared statement", sqlState: nil)
        }
        do {
            guard query.withCString({ mysql_stmt_prepare(stmt, $0, UInt(query.utf8.count)) }) == 0 else {
                let failure = getStmtError(stmt)
                let fallback: FloatPrepare
                switch Int32(clamping: failure.code) {
                case ER_UNKNOWN_COM_ERROR:
                    fallback = .sendsText
                case ER_UNSUPPORTED_PS, ER_MAX_PREPARED_STMT_COUNT_REACHED:
                    fallback = .refused(failure)
                default:
                    throw noting(failure, generation: generation)
                }
                mysql_stmt_close(stmt)
                return fallback
            }
            if cancellationGate.isCancelled(generation) { throw CancellationError() }
        } catch {
            mysql_stmt_close(stmt)
            throw error
        }
        // Some proxies describe the result only once it runs.
        guard let metadata = mysql_stmt_result_metadata(stmt) else { return .prepared(stmt) }
        let columns = MariaDBCharacterSet.describeColumns(
            of: mysql_fetch_fields(metadata), count: Int(mysql_num_fields(metadata)), encoding: connectionEncoding
        )
        mysql_free_result(metadata)
        guard columns.cutsFloats else {
            mysql_stmt_close(stmt)
            return .sendsText
        }
        return .prepared(stmt)
    }

    private func discardingCutFloats(
        in result: UnsafeMutablePointer<MYSQL_RES>?,
        on mysql: UnsafeMutablePointer<MYSQL>,
        generation: Int
    ) throws -> CutFloats {
        while mysql_fetch_row(result) != nil {}
        let failure = mysql_errno(mysql) != 0 ? noting(getError(), generation: generation) : nil
        mysql_free_result(result)
        if let failure { throw failure }
        try consumeTrailingResults(on: mysql, generation: generation)
        if cancellationGate.isCancelled(generation) { throw CancellationError() }
        return CutFloats()
    }

    // MARK: - One Flight

    // Connector/C 3.4.4 sends while the session is ready and reads each reply under its own packet numbers, so the
    // replies come back in send order. The whole flight holds `queue`, so no other statement, a queued COMMIT
    // included, runs until every reply is read.
    private func runFlight(
        _ ownStatements: [String],
        on mysql: UnsafeMutablePointer<MYSQL>,
        generation: Int
    ) throws -> [Result<MariaDBPluginQueryResult, MariaDBPluginError>] {
        try reconcileSelectLimit(rowCap: nil, statement: ownStatements[0], on: mysql)
        if cancellationGate.isCancelled(generation) { throw CancellationError() }

        // Spelled here, after every statement queued ahead has replied, so a `sql_mode` change cannot reopen a literal.
        let spelling = MySQLLiteralSpelling(noBackslashEscapes: noBackslashEscapes)
        let statements = ownStatements.map(spelling.respelled)
        for statement in statements.dropFirst() {
            databaseProof.observe(statement, flavor: flavor)
        }

        beginFlight(generation)
        defer { endFlight() }

        for statement in statements {
            guard statement.withCString({ mysql_send_query(mysql, $0, UInt(statement.utf8.count)) }) == 0 else {
                throw retiring(getError(), on: mysql)
            }
        }
        var answers: [Result<MariaDBPluginQueryResult, MariaDBPluginError>] = []
        answers.reserveCapacity(statements.count)
        for statement in statements {
            answers.append(try readFlightAnswer(of: statement, on: mysql, generation: generation))
        }
        if cancellationGate.isCancelled(generation) { throw CancellationError() }
        return answers
    }

    // A client error can stop inside a reply, so the next read would take the rest of it for another answer.
    private func retiring(_ failure: MariaDBPluginError, on mysql: UnsafeMutablePointer<MYSQL>) -> MariaDBPluginError {
        mariadb_cancel(mysql)
        return failure
    }

    // Each outcome comes from this reply's own return codes: `mysql_errno` keeps an earlier reply's error until the
    // next statement is sent.
    private func readFlightAnswer(
        of statement: String,
        on mysql: UnsafeMutablePointer<MYSQL>,
        generation: Int
    ) throws -> Result<MariaDBPluginQueryResult, MariaDBPluginError> {
        guard mysql_read_query_result(mysql) == 0 else {
            return try flightFailure(on: mysql, generation: generation)
        }
        // Read first: a connection lost during the rows resets the count to 0.
        let expectsRows = mysql_field_count(mysql) != 0
        guard let result = mysql_store_result(mysql) else {
            guard !expectsRows else { return try flightFailure(on: mysql, generation: generation) }
            return .success(MariaDBPluginQueryResult(
                columns: [], columnTypes: [], columnTypeNames: [],
                rows: [], affectedRows: mysql_affected_rows(mysql), insertId: 0, isTruncated: false,
                columnMeta: []
            ))
        }
        defer { mysql_free_result(result) }

        let sessionFlavor = flavor
        let columns = MariaDBCharacterSet.describeColumns(
            of: mysql_fetch_fields(result),
            count: Int(mysql_num_fields(result)),
            encoding: connectionEncoding,
            flavor: sessionFlavor,
            binaryStringsAreText: binaryStringsAreText(in: statement, flavor: sessionFlavor)
        )
        var rows: [[PluginCellValue]] = []
        rows.reserveCapacity(Int(clamping: mysql_num_rows(result)))
        while let row = mysql_fetch_row(result) {
            rows.append(textProtocolRow(row, lengths: mysql_fetch_lengths(result), columns: columns))
        }
        return .success(MariaDBPluginQueryResult(
            columns: columns.names, columnTypes: columns.typeCodes, columnTypeNames: columns.typeNames,
            rows: rows, affectedRows: UInt64(rows.count), insertId: 0, isTruncated: false,
            columnMeta: columns.metadata
        ))
    }

    private func flightFailure(
        on mysql: UnsafeMutablePointer<MYSQL>,
        generation: Int
    ) throws -> Result<MariaDBPluginQueryResult, MariaDBPluginError> {
        let failure = noting(readError(from: mysql), generation: generation)
        guard !mysqlClientErrorCodes.contains(failure.code) else { throw retiring(failure, on: mysql) }
        return .failure(failure)
    }

    // MARK: - Prepared Statements

    private struct ParameterBindings {
        var binds: [MYSQL_BIND]
        var buffers: [UnsafeMutableRawPointer?]

        func cleanup() {
            for buffer in buffers where buffer != nil {
                buffer?.deallocate()
            }
            for bind in binds {
                bind.length?.deallocate()
                bind.is_null?.deallocate()
            }
        }
    }

    private func bindParameters(
        _ parameters: [PluginCellValue],
        kinds: [PluginColumnKind?]?,
        toStatement stmt: UnsafeMutablePointer<MYSQL_STMT>
    ) throws -> ParameterBindings {
        let paramCount = parameters.count
        var binds: [MYSQL_BIND] = Array(repeating: MYSQL_BIND(), count: paramCount)
        var buffers: [UnsafeMutableRawPointer?] = []

        for (index, param) in parameters.enumerated() {
            let kind = kinds.flatMap { $0.indices.contains(index) ? $0[index] : nil }
            if case .text(let text) = param, let integer = MySQLIntegerParameter(text: text, kind: kind) {
                let buffer = UnsafeMutableRawPointer.allocate(byteCount: 8, alignment: 8)
                buffer.storeBytes(of: integer.bits, as: UInt64.self)
                binds[index].buffer_type = MYSQL_TYPE_LONGLONG
                binds[index].buffer = buffer
                binds[index].buffer_length = 8
                binds[index].is_unsigned = integer.isUnsigned ? 1 : 0
                binds[index].is_null = UnsafeMutablePointer<my_bool>.allocate(capacity: 1)
                binds[index].is_null?.pointee = 0
                buffers.append(buffer)
                continue
            }
            switch param {
            case .null:
                binds[index].buffer_type = MYSQL_TYPE_NULL
                binds[index].is_null = UnsafeMutablePointer<my_bool>.allocate(capacity: 1)
                binds[index].is_null?.pointee = 1

            case .text(let stringValue):
                let data = stringValue.data(using: .utf8) ?? Data()
                let buffer = UnsafeMutableRawPointer.allocate(byteCount: max(data.count, 1), alignment: 1)
                if !data.isEmpty {
                    data.copyBytes(to: buffer.assumingMemoryBound(to: UInt8.self), count: data.count)
                }

                binds[index].buffer_type = MYSQL_TYPE_STRING
                binds[index].buffer = buffer
                binds[index].buffer_length = UInt(data.count)
                binds[index].length = UnsafeMutablePointer<UInt>.allocate(capacity: 1)
                binds[index].length?.pointee = UInt(data.count)
                binds[index].is_null = UnsafeMutablePointer<my_bool>.allocate(capacity: 1)
                binds[index].is_null?.pointee = 0

                buffers.append(buffer)

            case .bytes(let data):
                let buffer = UnsafeMutableRawPointer.allocate(byteCount: max(data.count, 1), alignment: 1)
                if !data.isEmpty {
                    data.copyBytes(to: buffer.assumingMemoryBound(to: UInt8.self), count: data.count)
                }

                binds[index].buffer_type = MYSQL_TYPE_LONG_BLOB
                binds[index].buffer = buffer
                binds[index].buffer_length = UInt(data.count)
                binds[index].length = UnsafeMutablePointer<UInt>.allocate(capacity: 1)
                binds[index].length?.pointee = UInt(data.count)
                binds[index].is_null = UnsafeMutablePointer<my_bool>.allocate(capacity: 1)
                binds[index].is_null?.pointee = 0

                buffers.append(buffer)
            }
        }

        if mysql_stmt_bind_param(stmt, &binds) != 0 {
            let bindings = ParameterBindings(binds: binds, buffers: buffers)
            bindings.cleanup()
            throw getStmtError(stmt)
        }

        return ParameterBindings(binds: binds, buffers: buffers)
    }

    // One fetched row. Its bytes are valid until the next fetch.
    private struct PreparedRow {
        let binds: [MYSQL_BIND]
        let buffers: [UnsafeMutableRawPointer]

        func bytes(at column: Int) -> UnsafeRawBufferPointer? {
            guard binds[column].is_null?.pointee != 1 else { return nil }
            return UnsafeRawBufferPointer(start: buffers[column], count: Int(binds[column].length?.pointee ?? 0))
        }
    }

    // `onRow` answers whether to read on.
    private func readPreparedRows(
        of stmt: UnsafeMutablePointer<MYSQL_STMT>,
        columns: MySQLResultColumns,
        generation: Int,
        onRow: (PreparedRow) throws -> Bool
    ) throws {
        let numFields = columns.count
        var resultBinds: [MYSQL_BIND] = Array(repeating: MYSQL_BIND(), count: numFields)
        var resultBuffers: [UnsafeMutableRawPointer] = []

        defer {
            for buffer in resultBuffers {
                buffer.deallocate()
            }
            for bind in resultBinds {
                bind.length?.deallocate()
                bind.is_null?.deallocate()
                bind.error?.deallocate()
            }
        }

        for i in 0..<numFields {
            let isFloat = if case .float = columns.decodings[i] { true } else { false }
            let bufferSize = isFloat ? MemoryLayout<Float>.size : 65_536
            let buffer = UnsafeMutableRawPointer.allocate(byteCount: bufferSize, alignment: MemoryLayout<Float>.alignment)
            resultBuffers.append(buffer)

            resultBinds[i].buffer_type = isFloat ? MYSQL_TYPE_FLOAT : MYSQL_TYPE_STRING
            resultBinds[i].buffer = buffer
            resultBinds[i].buffer_length = UInt(bufferSize)
            resultBinds[i].length = UnsafeMutablePointer<UInt>.allocate(capacity: 1)
            resultBinds[i].length?.initialize(to: isFloat ? UInt(bufferSize) : 0)
            resultBinds[i].is_null = UnsafeMutablePointer<my_bool>.allocate(capacity: 1)
            resultBinds[i].error = UnsafeMutablePointer<my_bool>.allocate(capacity: 1)
        }

        if mysql_stmt_bind_result(stmt, &resultBinds) != 0 {
            throw getStmtError(stmt)
        }

        while true {
            let fetchStatus = mysql_stmt_fetch(stmt)
            if fetchStatus == MYSQL_NO_DATA { return }
            if fetchStatus != 0, fetchStatus != MYSQL_DATA_TRUNCATED {
                throw noting(getStmtError(stmt), generation: generation)
            }

            if fetchStatus == MYSQL_DATA_TRUNCATED {
                var grewBuffer = false
                for i in 0..<numFields {
                    let actualLength = Int(resultBinds[i].length?.pointee ?? 0)
                    if actualLength > Int(resultBinds[i].buffer_length) {
                        let newBuffer = UnsafeMutableRawPointer.allocate(
                            byteCount: actualLength, alignment: 1
                        )
                        resultBuffers[i].deallocate()
                        resultBuffers[i] = newBuffer
                        resultBinds[i].buffer = newBuffer
                        resultBinds[i].buffer_length = UInt(actualLength)
                        grewBuffer = true
                        if mysql_stmt_fetch_column(stmt, &resultBinds[i], UInt32(i), 0) != 0 {
                            logger.warning("mysql_stmt_fetch_column failed for column \(i)")
                        }
                    }
                }
                if grewBuffer, mysql_stmt_bind_result(stmt, &resultBinds) != 0 {
                    throw getStmtError(stmt)
                }
            }

            guard try onRow(PreparedRow(binds: resultBinds, buffers: resultBuffers)) else { return }
        }
    }

    private struct PreparedRowTally {
        let isTruncated: Bool
        let keptRows: Int
        let firstRowTime: TimeInterval
    }

    // `keep` takes each row up to the cap and answers its bytes. One row past the cap is read and not kept: it says the
    // server had more. `mysql_stmt_next_result` and `mysql_stmt_close` skip the rows left unread.
    private func readCappedRows(
        of stmt: UnsafeMutablePointer<MYSQL_STMT>,
        columns: MySQLResultColumns,
        rowCap: Int?,
        byteLimit: Int?,
        generation: Int,
        sentAt: Date,
        keep: (PreparedRow) -> Int
    ) throws -> PreparedRowTally {
        let maxRows = mysqlClampedRowCap(rowCap) ?? PluginRowLimits.emergencyMax
        let fetchLimit = maxRows == PluginRowLimits.emergencyMax ? maxRows : maxRows + 1
        var fetched = 0
        var serverSentMore = false
        var bytes = 0
        var stoppedAtByteLimit = false
        /// `mysql_stmt_execute` returns once the server has answered with a header, which on an
        /// unbuffered statement can be long before the first tuple exists. Only a fetch that
        /// returns a row proves the server produced one.
        var firstRowTime: TimeInterval?

        try readPreparedRows(of: stmt, columns: columns, generation: generation) { row in
            if firstRowTime == nil { firstRowTime = Date().timeIntervalSince(sentAt) }
            if cancellationGate.isCancelled(generation) { throw CancellationError() }
            if fetched >= fetchLimit {
                serverSentMore = true
                return false
            }
            fetched += 1
            guard fetched <= maxRows else { return true }
            bytes += keep(row)
            stoppedAtByteLimit = byteLimit.map { bytes > $0 } ?? false
            return !stoppedAtByteLimit
        }

        let outcome = mysqlBoundedFetchOutcome(
            fetchedRows: fetched,
            rowCap: maxRows,
            serverSentMore: serverSentMore,
            stoppedAtByteLimit: stoppedAtByteLimit
        )
        if outcome.isTruncated {
            logger.warning("Prepared statement result truncated at \(outcome.keptRows) rows")
        }
        return PreparedRowTally(
            isTruncated: outcome.isTruncated,
            keptRows: outcome.keptRows,
            firstRowTime: firstRowTime ?? Date().timeIntervalSince(sentAt)
        )
    }

    private func executeParameterizedQuerySync(
        _ query: String,
        parameters: [PluginCellValue],
        kinds: [PluginColumnKind?]? = nil,
        rowCap: Int? = nil,
        byteLimit: Int? = nil,
        ticket: PluginStatementTickets.Ticket? = nil,
        progress: MySQLStatementProgress? = nil,
        floats: MySQLFloatRead = .serverText
    ) throws -> MariaDBPluginQueryResult {
        guard flavor.preparesOnServer else {
            let inlined = flavor.isDatabend
                ? try DatabendLiteral.inline(query, parameters: parameters, serverVersion: serverVersion())
                : try StarRocksLiteral.inline(query, parameters: parameters)
            return try executeQuerySync(inlined, rowCap: rowCap, byteLimit: byteLimit, ticket: ticket, progress: progress)
        }
        return try runStatement(query) {
            try self.runCancellableStatement(admitting: ticket) { mysql, generation in
                /// Ahead of both the reconciliation and the prepare, for the reason the text path gives.
                let sentAt = Date()
                try self.reconcileSelectLimit(rowCap: rowCap, statement: query, on: mysql)
                if self.cancellationGate.isCancelled(generation) { throw CancellationError() }

                guard let stmt = mysql_stmt_init(mysql) else {
                    throw MariaDBPluginError(code: 0, message: "Failed to initialize prepared statement", sqlState: nil)
                }
                defer { mysql_stmt_close(stmt) }
                guard query.withCString({ mysql_stmt_prepare(stmt, $0, UInt(query.utf8.count)) }) == 0 else {
                    throw self.getStmtError(stmt)
                }
                return try self.runPreparedStatement(
                    stmt, query: query, parameters: parameters, kinds: kinds, rowCap: rowCap, byteLimit: byteLimit,
                    generation: generation, progress: progress, sentAt: sentAt, bindsFloats: floats != .serverText
                )
            }
        }
    }

    private func executePrepared(
        _ stmt: UnsafeMutablePointer<MYSQL_STMT>,
        parameters: [PluginCellValue],
        kinds: [PluginColumnKind?]?,
        generation: Int,
        progress: MySQLStatementProgress?
    ) throws {
        let paramCount = Int(mysql_stmt_param_count(stmt))
        guard paramCount == parameters.count else {
            throw MariaDBPluginError(
                code: 0,
                message: "Parameter count mismatch: expected \(paramCount), got \(parameters.count)",
                sqlState: nil
            )
        }

        let bindings = paramCount > 0 ? try bindParameters(parameters, kinds: kinds, toStatement: stmt) : nil
        defer { bindings?.cleanup() }

        progress?.noteSent()
        if mysql_stmt_execute(stmt) != 0 {
            throw noting(getStmtError(stmt), generation: generation)
        }
    }

    // Nil for a statement with no result set.
    private func describePreparedResult(
        of stmt: UnsafeMutablePointer<MYSQL_STMT>,
        query: String,
        bindsFloats: Bool
    ) throws -> (columns: MySQLResultColumns, origins: [PluginColumnOrigin?]?)? {
        guard mysql_stmt_field_count(stmt) > 0 else { return nil }
        guard let metadata = mysql_stmt_result_metadata(stmt) else {
            throw MariaDBPluginError(code: 0, message: "Failed to fetch result metadata", sqlState: nil)
        }
        defer { mysql_free_result(metadata) }

        let sessionFlavor = flavor
        let columns = MariaDBCharacterSet.describeColumns(
            of: mysql_fetch_fields(metadata),
            count: Int(mysql_num_fields(metadata)),
            encoding: connectionEncoding,
            flavor: sessionFlavor,
            binaryStringsAreText: binaryStringsAreText(in: query, flavor: sessionFlavor),
            bindsFloats: bindsFloats
        )
        let origins = MySQLColumnOrigins.origins(
            of: mysql_fetch_fields(metadata),
            count: Int(mysql_num_fields(metadata)),
            encoding: connectionEncoding,
            flavor: sessionFlavor,
            statement: query
        )
        return (columns, origins)
    }

    // The caller prepares the statement and closes it.
    private func runPreparedStatement(
        _ stmt: UnsafeMutablePointer<MYSQL_STMT>,
        query: String,
        parameters: [PluginCellValue],
        kinds: [PluginColumnKind?]?,
        rowCap: Int?,
        byteLimit: Int?,
        generation: Int,
        progress: MySQLStatementProgress?,
        sentAt: Date,
        bindsFloats: Bool
    ) throws -> MariaDBPluginQueryResult {
        try executePrepared(stmt, parameters: parameters, kinds: kinds, generation: generation, progress: progress)
        let executedAt = Date().timeIntervalSince(sentAt)

        guard let (columns, origins) = try describePreparedResult(of: stmt, query: query, bindsFloats: bindsFloats) else {
            let affected = mysql_stmt_affected_rows(stmt)
            let insertId = mysql_stmt_insert_id(stmt)
            try consumeTrailingResults(of: stmt, generation: generation)
            return MariaDBPluginQueryResult(
                columns: [], columnTypes: [], columnTypeNames: [],
                rows: [], affectedRows: UInt64(affected), insertId: UInt64(insertId), isTruncated: false,
                columnMeta: [],
                firstRowTime: executedAt
            )
        }

        var rows: [[PluginCellValue]] = []
        let tally = try readCappedRows(
            of: stmt, columns: columns, rowCap: rowCap, byteLimit: byteLimit, generation: generation, sentAt: sentAt
        ) { row in
            let cells = columns.row(encoding: connectionEncoding, value: row.bytes(at:))
            rows.append(cells)
            return byteLimit == nil ? 0 : mysqlDecodedByteCount(of: cells)
        }
        let resultSetsNotShown = try consumeTrailingResults(of: stmt, generation: generation)

        return MariaDBPluginQueryResult(
            columns: columns.names, columnTypes: columns.typeCodes, columnTypeNames: columns.typeNames,
            rows: rows, affectedRows: UInt64(rows.count),
            insertId: 0, isTruncated: tally.isTruncated,
            columnMeta: columns.metadata,
            firstRowTime: tally.firstRowTime,
            columnOrigins: origins,
            resultSetsNotShown: resultSetsNotShown
        )
    }

    // The sink twin of the read above, for a page whose FLOAT columns are read in full.
    private func runPreparedStatement(
        _ stmt: UnsafeMutablePointer<MYSQL_STMT>,
        query: String,
        rowCap: Int?,
        byteLimit: Int?,
        generation: Int,
        progress: MySQLStatementProgress?,
        sentAt: Date,
        into sink: PluginColumnBatchSink
    ) throws -> MariaDBSinkedQueryResult {
        try executePrepared(stmt, parameters: [], kinds: nil, generation: generation, progress: progress)
        guard let (columns, origins) = try describePreparedResult(of: stmt, query: query, bindsFloats: true) else {
            throw MariaDBPluginError(code: 0, message: "Failed to fetch result metadata", sqlState: nil)
        }

        sink.begin(columns: columns.names, columnTypeNames: columns.typeNames, columnKinds: nil)
        let tally = try readCappedRows(
            of: stmt, columns: columns, rowCap: rowCap, byteLimit: byteLimit, generation: generation, sentAt: sentAt
        ) { row in
            let bytes = columns.writeRow(encoding: connectionEncoding, into: sink, value: row.bytes(at:))
            _ = sink.endRow()
            return bytes
        }
        _ = sink.endBatch()
        let resultSetsNotShown = try consumeTrailingResults(of: stmt, generation: generation)

        return MariaDBSinkedQueryResult(
            columns: columns.names, columnTypeNames: columns.typeNames,
            affectedRows: UInt64(tally.keptRows), isTruncated: tally.isTruncated,
            columnMeta: columns.metadata,
            firstRowTime: tally.firstRowTime,
            columnOrigins: origins,
            resultSetsNotShown: resultSetsNotShown
        )
    }

    // MARK: - Streaming Query

    // With `readOnly` the whole stream runs inside `executeReadOnly`'s transaction.
    func streamQuery(
        _ query: String,
        readOnly: MySQLReadOnlyTransaction.Scope? = nil,
        floats: MySQLFloatRead = .serverText
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let queryToRun = String(query)

        /// The drain belongs to the producer. Enqueued from `onTermination` it would sit behind the
        /// producer on this one serial queue and run only after the whole result had been read,
        /// which is why the abort is a polled flag instead.
        return PluginRowStream.makeBounded { continuation, abort in
            self.queue.async { [self] in
                do {
                    let stream = {
                        try self.runStatement(queryToRun) {
                            try self.runCancellableStatement { mysql, generation in
                                try self.streamStatement(
                                    queryToRun, continuation: continuation, abort: abort, on: mysql, generation: generation,
                                    floats: floats
                                )
                            }
                        }
                    }
                    if let readOnly {
                        guard !abort.isAborted else {
                            continuation.finish()
                            return
                        }
                        try MySQLReadOnlyTransaction.run(
                            state: readOnly.sessionState(isInTransaction),
                            reason: readOnly.reason,
                            runsInOpenTransaction: readOnly.runsInOpenTransaction,
                            send: { _ = try executeQuerySync($0) },
                            finish: { self.finishReadOnlyTransaction(with: MySQLReadOnlyTransaction.end) },
                            statement: stream
                        )
                    } else {
                        try stream()
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
        }
    }

    private func streamStatement(
        _ queryToRun: String,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation,
        abort: PluginStreamAbort,
        on mysql: UnsafeMutablePointer<MYSQL>,
        generation: Int,
        floats: MySQLFloatRead
    ) throws {
        guard !abort.isAborted else { return }

        try reconcileSelectLimit(rowCap: nil, statement: queryToRun, on: mysql)
        raiseStreamingWriteTimeout(on: mysql)

        // Prepared first rather than read twice: abandoning a whole table costs a kill on a second connection.
        var refusal: MariaDBPluginError?
        if floats != .serverText {
            switch try prepareForFloats(queryToRun, on: mysql, generation: generation) {
            case .prepared(let stmt):
                defer { mysql_stmt_close(stmt) }
                return try streamPreparedStatement(
                    stmt, query: queryToRun, continuation: continuation, abort: abort, on: mysql, generation: generation
                )
            case .sendsText:
                break
            case .refused(let failure):
                refusal = failure
            }
            if abort.isAborted || cancellationGate.isCancelled(generation) { throw CancellationError() }
        }

        let queryStatus = queryToRun.withCString { queryPtr in
            mysql_real_query(mysql, queryPtr, UInt(queryToRun.utf8.count))
        }

        if queryStatus != 0 {
            throw noting(getError(), generation: generation)
        }

        let resultPtr = mysql_use_result(mysql)

        if resultPtr == nil {
            guard mysql_field_count(mysql) == 0 else { throw noting(getError(), generation: generation) }
            try consumeTrailingResults(on: mysql, generation: generation)
            return
        }

        let sessionFlavor = flavor
        let columns = MariaDBCharacterSet.describeColumns(
            of: mysql_fetch_fields(resultPtr),
            count: Int(mysql_num_fields(resultPtr)),
            encoding: connectionEncoding,
            flavor: sessionFlavor,
            binaryStringsAreText: binaryStringsAreText(in: queryToRun, flavor: sessionFlavor)
        )
        if let refusal, columns.cutsFloats {
            killStatementOnServer(on: mysql, generation: generation)
            while mysql_fetch_row(resultPtr) != nil {}
            mysql_free_result(resultPtr)
            discardTrailingResults(on: mysql, generation: generation)
            throw refusal
        }

        let stops = { self.cancellationGate.isCancelled(generation) }
        _ = PluginRowStream.deliverBlocking(.header(PluginStreamHeader(
            columns: columns.names,
            columnTypeNames: columns.typeNames,
            estimatedRowCount: nil
        )), to: continuation, stops: stops)

        var batch = PluginRowBatcher()
        while let rowPtr = mysql_fetch_row(resultPtr) {
            if abort.isAborted || cancellationGate.isCancelled(generation) {
                /// Same shape as the capped buffered read: stop the server first, then
                /// drain what is already in flight so the connection stays usable.
                killStatementOnServer(on: mysql, generation: generation)
                while mysql_fetch_row(resultPtr) != nil {}
                mysql_free_result(resultPtr)
                discardTrailingResults(on: mysql, generation: generation)
                throw CancellationError()
            }

            // A reader that left or a Stop is handled at the top of the loop.
            if batch.append(textProtocolRow(rowPtr, lengths: mysql_fetch_lengths(resultPtr), columns: columns)),
               PluginRowStream.deliverBlocking(.rows(batch.rows), to: continuation, stops: stops) {
                batch.removeAll()
            }
        }
        let delivered = batch.isEmpty
            || PluginRowStream.deliverBlocking(.rows(batch.rows), to: continuation, stops: stops)

        if mysql_errno(mysql) != 0 {
            let error = noting(getError(), generation: generation)
            mysql_free_result(resultPtr)
            throw error
        }

        mysql_free_result(resultPtr)
        try consumeTrailingResults(on: mysql, generation: generation)
        guard delivered else { throw CancellationError() }
    }

    // The prepared twin of `streamStatement`: the same batches, back pressure and Stop.
    private func streamPreparedStatement(
        _ stmt: UnsafeMutablePointer<MYSQL_STMT>,
        query: String,
        continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation,
        abort: PluginStreamAbort,
        on mysql: UnsafeMutablePointer<MYSQL>,
        generation: Int
    ) throws {
        if abort.isAborted || cancellationGate.isCancelled(generation) { throw CancellationError() }
        try executePrepared(stmt, parameters: [], kinds: nil, generation: generation, progress: nil)
        guard let (columns, _) = try describePreparedResult(of: stmt, query: query, bindsFloats: true) else {
            throw MariaDBPluginError(code: 0, message: "Failed to fetch result metadata", sqlState: nil)
        }

        let stops = { self.cancellationGate.isCancelled(generation) }
        _ = PluginRowStream.deliverBlocking(.header(PluginStreamHeader(
            columns: columns.names,
            columnTypeNames: columns.typeNames,
            estimatedRowCount: nil
        )), to: continuation, stops: stops)

        var batch = PluginRowBatcher()
        var isStopping = false
        do {
            try readPreparedRows(of: stmt, columns: columns, generation: generation) { row in
                if isStopping { return true }
                if abort.isAborted || stops() {
                    // The rest is read while its buffers are still bound, so no later statement pays for the kill.
                    isStopping = true
                    killStatementOnServer(on: mysql, generation: generation)
                    return true
                }
                if batch.append(columns.row(encoding: connectionEncoding, value: row.bytes(at:))),
                   PluginRowStream.deliverBlocking(.rows(batch.rows), to: continuation, stops: stops) {
                    batch.removeAll()
                }
                return true
            }
        } catch where isStopping {}
        if isStopping || abort.isAborted || stops() { throw CancellationError() }
        let delivered = batch.isEmpty
            || PluginRowStream.deliverBlocking(.rows(batch.rows), to: continuation, stops: stops)
        try consumeTrailingResults(of: stmt, generation: generation)
        guard delivered else { throw CancellationError() }
    }

    // While the stream waits for its reader the server waits on the socket, and gives up after `net_write_timeout`,
    // 60 seconds by default. 600 is the value MySQL Connector/J sets for a streaming result
    // (`netTimeoutForStreamingResults`). Asked once per session: a server that refuses it keeps its own.
    private func raiseStreamingWriteTimeout(on mysql: UnsafeMutablePointer<MYSQL>) {
        guard !hasStreamingWriteTimeout else { return }
        hasStreamingWriteTimeout = true
        let statement = "SET SESSION net_write_timeout = GREATEST(@@SESSION.net_write_timeout, 600)"
        let status = statement.withCString { mysql_real_query(mysql, $0, UInt(statement.utf8.count)) }
        if let discarded = mysql_store_result(mysql) {
            mysql_free_result(discarded)
        }
        guard status == 0 else {
            logger.warning("net_write_timeout not raised for a stream: \(self.errorMessage(from: mysql))")
            return
        }
    }

    // MARK: - Trailing Results

    /// The first result set is the statement's answer. A later one, such as a `CALL` that selects twice, is read and
    /// dropped because the session refuses the next statement with `2014` until it is, and an error in one fails this one.
    /// Answers how many result sets it passed over, which the caller reports: only the first one is shown.
    @discardableResult
    private func consumeTrailingResults(on mysql: UnsafeMutablePointer<MYSQL>, generation: Int) throws -> Int {
        var passedOver = 0
        while mysql_more_results(mysql) != 0 {
            let status = mysql_next_result(mysql)
            if status > 0 { throw noting(readError(from: mysql), generation: generation) }
            if status < 0 { return passedOver }
            guard let result = mysql_use_result(mysql) else {
                if mysql_field_count(mysql) != 0 { throw noting(readError(from: mysql), generation: generation) }
                continue
            }
            while mysql_fetch_row(result) != nil {}
            let failure = mysql_errno(mysql) != 0 ? noting(readError(from: mysql), generation: generation) : nil
            mysql_free_result(result)
            if let failure { throw failure }
            passedOver += 1
        }
        return passedOver
    }

    /// A stopped statement answers with the stop, so these are read only to free the session. A kill's `1317` among
    /// them is still noted, so the latch does not absorb that kill a second time.
    private func discardTrailingResults(on mysql: UnsafeMutablePointer<MYSQL>, generation: Int) {
        _ = try? consumeTrailingResults(on: mysql, generation: generation)
    }

    /// `mysql_stmt_close` reads these on its own but drops an error among them, so they are read here first.
    /// `mysql_stmt_next_result` skips any rows a capped fetch left unread.
    @discardableResult
    private func consumeTrailingResults(of stmt: UnsafeMutablePointer<MYSQL_STMT>, generation: Int) throws -> Int {
        var passedOver = 0
        while mysql_stmt_more_results(stmt) != 0 {
            let status = mysql_stmt_next_result(stmt)
            if status > 0 { throw noting(getStmtError(stmt), generation: generation) }
            if status < 0 { return passedOver }
            if mysql_stmt_field_count(stmt) > 0 { passedOver += 1 }
        }
        return passedOver
    }

    // MARK: - Server Information

    func serverVersion() -> String? {
        _cachedServerVersion
    }

    // MARK: - Private Helpers

    private func getError() -> MariaDBPluginError {
        guard let mysql = mysql else {
            return MariaDBPluginError.notConnected
        }
        return readError(from: mysql)
    }

    /// A killed or server-timed-out prepared fetch leaves `mysql_stmt_errno` at 0 and reports the
    /// reason on the connection handle instead: measured on MySQL 5.7.44, `fetch rc=1 stmt errno 0
    /// '' conn errno 3024`. Reading only the statement threw code 0 with an empty message, so the
    /// user was shown nothing at all.
    private func getStmtError(_ stmt: UnsafeMutablePointer<MYSQL_STMT>) -> MariaDBPluginError {
        let code = mysql_stmt_errno(stmt)
        guard code == 0, let mysql = self.mysql, mysql_errno(mysql) != 0 else {
            return onOpenSession(MariaDBPluginError(
                code: code,
                message: mysql_stmt_error(stmt).map(decodedMessage) ?? "Unknown statement error",
                sqlState: sqlState(mysql_stmt_sqlstate(stmt))
            ))
        }
        return readError(from: mysql)
    }

    private func decodedMessage(_ message: UnsafePointer<CChar>) -> String {
        MySQLErrorText.decode(cString: message, language: errorLanguage, encoding: connectionEncoding)
    }

    private func sqlState(_ state: UnsafePointer<CChar>?) -> String? {
        guard let state, state[0] != 0 else { return nil }
        return String(cString: state)
    }

    private func textProtocolRow(
        _ row: MYSQL_ROW,
        lengths: UnsafeMutablePointer<UInt>?,
        columns: MySQLResultColumns
    ) -> [PluginCellValue] {
        columns.row(encoding: connectionEncoding) { index in
            guard let value = row[index] else { return nil }
            return UnsafeRawBufferPointer(start: value, count: Int(clamping: lengths?[index] ?? 0))
        }
    }

    private func writeTextProtocolRow(
        _ row: MYSQL_ROW,
        lengths: UnsafeMutablePointer<UInt>?,
        columns: MySQLResultColumns,
        into sink: PluginColumnBatchSink
    ) -> Int {
        columns.writeRow(encoding: connectionEncoding, into: sink) { index in
            guard let value = row[index] else { return nil }
            return UnsafeRawBufferPointer(start: value, count: Int(clamping: lengths?[index] ?? 0))
        }
    }
}

// MARK: - PluginDriverError Conformance

extension MariaDBPluginError: PluginDriverError {
    var pluginErrorMessage: String { message }
    var pluginErrorCode: Int? { Int(code) }
    var pluginSqlState: String? { sqlState }
}

// A value the host typed as an integer goes as one. Sent as a string, MySQL 5.7 compares it with an integer column inside
// a row value as a double, where 9007199254740993 and 9007199254740992 are equal.
nonisolated internal struct MySQLIntegerParameter: Equatable {
    let bits: UInt64
    let isUnsigned: Bool

    init(bits: UInt64, isUnsigned: Bool) {
        self.bits = bits
        self.isUnsigned = isUnsigned
    }

    init?(text: String, kind: PluginColumnKind?) {
        // TRUE and FALSE are 1 and 0 here, while the text 'true' reads as 0 wherever a number is wanted.
        if kind == .boolean, let flag = ["true": 1, "false": 0][text.lowercased()] {
            bits = UInt64(flag)
            isUnsigned = false
            return
        }
        guard kind == .integer || kind == .boolean else { return nil }
        if let signed = Int64(text) {
            self.bits = UInt64(bitPattern: signed)
            self.isUnsigned = false
        } else if let unsigned = UInt64(text) {
            self.bits = unsigned
            self.isUnsigned = true
        } else {
            return nil
        }
    }
}
