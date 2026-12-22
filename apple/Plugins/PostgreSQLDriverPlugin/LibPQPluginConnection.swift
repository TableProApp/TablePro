//
//  LibPQPluginConnection.swift
//  PostgreSQLDriverPlugin
//
//  Swift wrapper around libpq (PostgreSQL C API)
//  Provides thread-safe, async-friendly PostgreSQL connections.
//  Adapted from TablePro's LibPQConnection for the plugin architecture.
//

import CLibPQ
import Foundation
import os
import OSLog
import TableProCoreTypes
import TableProGeometry
import TableProKerberos
import TableProPluginKit
import TableProPostgreSQLCore
import TableProSQLGrammar
import TableProTLSClientIdentity

private final class LibPQCancelRequest: @unchecked Sendable {
    private let cancelObject: OpaquePointer

    init(_ cancelObject: OpaquePointer) {
        self.cancelObject = cancelObject
    }

    func perform() {
        defer { PQfreeCancel(cancelObject) }
        var errorBuffer = [CChar](repeating: 0, count: 256)
        PQcancel(cancelObject, &errorBuffer, Int32(errorBuffer.count))
    }
}

// MARK: - Connection Class

// libpq allows one thread at a time on a `PGconn`, so every libpq call on `conn` runs on `queue`,
// and a member that other files can reach and that makes such a call opens with
// `preconditionOnQueue()`. `stateLock` guards `conn`, `serverMessages` and the underscored state,
// is never held across a libpq call, and is taken in this file only. Cancelling a running query
// is the one path that calls libpq off the queue.
final class LibPQPluginConnection: @unchecked Sendable {
    static let logger = Logger(subsystem: "com.TablePro.PostgreSQLDriver", category: "LibPQPluginConnection")

    private static let pollSliceMicroseconds: pg_usec_time_t = 100_000
    private static let cancellationQueue = DispatchQueue(
        label: "com.TablePro.libpq.plugin.cancel",
        qos: .userInitiated,
        attributes: .concurrent
    )

    private var conn: OpaquePointer?
    private let queue = DispatchQueue(label: "com.TablePro.libpq.plugin", qos: .userInitiated)

    private let host: String
    private let port: Int
    private let user: String
    private let password: String?
    private let database: String
    private let sslConfig: SSLConfiguration
    private let options: String?
    private let applicationName: String?
    private let suppressServerSideCancel: Bool
    private let connectTimeout: LibPQConnectTimeout
    private let kerberos: LibPQKerberosSignIn?
    private let serverName: String?
    private let directTLS: LibPQDirectTLSMemory?
    let pinsCatalogSearchPath: Bool

    private let stateLock = NSLock()
    let cancellationGate = PluginQueryCancellationGate()
    private let statementTickets: PluginStatementTickets
    // Queue-confined. The ticket of the user statement the running dispatch carries, spent by the first generation it
    // opens, so the driver's own round trips after that are never held back.
    private var admittingTicket: PluginStatementTickets.Ticket?
    let typeNames = LibPQTypeNameRegistry()
    private var _isConnected: Bool = false
    private var _isShuttingDown: Bool = false
    private var _cachedServerVersion: String?
    private var _cachedServerVersionNumber: Int32 = 0
    private var _cachedServerVersionSetting: String?
    private var _backendProcessID: Int32 = 0
    private var _isConnectCancelled: Bool = false
    private var _lastTransactionState: LibPQTransactionState = .idle
    private var _hasLostConnection = false
    private var _interruptsBlockedCallOnDisconnect = false
    // A copy-in sends its own cancel request (LibPQCopyIn), so none outlives it.
    private var copyInRunning = false
    private var hostCleanupRunning = false
    // A cancel `stopRunningQuery()` agreed to, until it is out. The host's cleanup waits for it, so a cancel meant for
    // the statement before lands while the session is idle, where the server drops it.
    private let pendingStopCancels = DispatchGroup()
    private var serverMessages: Unmanaged<LibPQServerMessageSink>?
    private var _standardConformingStrings = true
    // Queue-confined. Non-nil until every schema/flavor/catalog bootstrap probe has completed.
    private var activeConnectDeadline: LibPQConnectDeadline?
    private var bootstrapTransportFailed = false
    // Queue-confined. Nil until a probe, sent while no block was open, showed whether the server takes savepoints:
    // inside the user's block a refused SAVEPOINT aborts the block, so none is sent there until this is true.
    private var takesSavepoints: Bool?

    var isConnected: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _isConnected
    }

    var standardConformingStrings: Bool {
        stateLock.withLock { _standardConformingStrings }
    }

    var backendProcessID: Int32 {
        stateLock.withLock { _backendProcessID }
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

    var connectionHandle: OpaquePointer? {
        preconditionOnQueue()
        return stateLock.withLock { conn }
    }

    func preconditionOnQueue() {
        dispatchPrecondition(condition: .onQueue(queue))
    }

    init(
        host: String,
        port: Int,
        user: String,
        password: String?,
        database: String,
        sslConfig: SSLConfiguration = SSLConfiguration(),
        options: String? = nil,
        applicationName: String? = nil,
        suppressServerSideCancel: Bool = false,
        connectTimeout: LibPQConnectTimeout = LibPQConnectTimeout(
            milliseconds: LibPQConnectTimeout.defaultMilliseconds
        ),
        kerberos: LibPQKerberosSignIn? = nil,
        serverName: String? = nil,
        pinsCatalogSearchPath: Bool = true,
        directTLS: LibPQDirectTLSMemory? = nil,
        statementTickets: PluginStatementTickets = PluginStatementTickets()
    ) {
        self.host = host
        self.port = port
        self.user = user
        self.password = password
        self.database = database
        self.sslConfig = sslConfig
        self.options = options
        self.applicationName = applicationName
        self.suppressServerSideCancel = suppressServerSideCancel
        self.connectTimeout = connectTimeout
        self.kerberos = kerberos
        self.serverName = serverName
        self.pinsCatalogSearchPath = pinsCatalogSearchPath
        self.directTLS = directTLS
        self.statementTickets = statementTickets
    }

    deinit {
        if let cachePath = kerberos?.cachePath {
            KerberosTicket.discard(cachePath)
        }
        let handle = conn
        let sink = serverMessages
        let cleanupQueue = queue
        conn = nil
        serverMessages = nil
        if let handle = handle {
            cleanupQueue.async {
                PQfinish(handle)
                sink?.release()
            }
        }
    }

    // MARK: - Connection Management

    func connect(reportingStage report: @escaping ConnectionStageReporter = { _ in }) async throws {
        stateLock.withLock { _isConnectCancelled = false }

        try await withTaskCancellationHandler {
            try await pluginDispatchAsyncCancellable(
                on: queue,
                cancellationCheck: { [weak self] in self?.isConnectCancelled ?? true }
            ) { [self] in
                try performConnect(reportingStage: report)
            }
        } onCancel: {
            cancelConnect()
        }
    }

    func cancelConnect() {
        stateLock.withLock { _isConnectCancelled = true }
        requestServerCancelOnCurrentConnection(evenWhenSuppressed: true)
    }

    private var isConnectCancelled: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _isConnectCancelled
    }

    private func performConnect(reportingStage report: @escaping ConnectionStageReporter) throws {
        let deadline = LibPQConnectDeadline(
            timeout: connectTimeout,
            nowMicroseconds: Int64(PQgetCurrentTimeUSec())
        )
        // The ticket is only read while signing in.
        defer {
            if let cachePath = kerberos?.cachePath {
                KerberosTicket.discard(cachePath)
            }
        }
        // libpq reads the roots file while it polls, and every reconnect writes a new one.
        let trustAnchors = try systemTrustAnchorsFile()
        defer { trustAnchors?.remove() }
        let trustAnchorsPath = trustAnchors?.url.path
        let connection = try signingIn(until: deadline) { () throws -> OpaquePointer in
            try openConnection(trustAnchorsPath: trustAnchorsPath, deadline: deadline, reportingStage: report)
        }
        bootstrapTransportFailed = false

        var adopted = false
        defer {
            if !adopted { PQfinish(connection) }
        }

        guard PQsetnonblocking(connection, 1) == 0 else { throw connectionError(from: connection) }
        try configureEstablishedConnection(connection, deadline: deadline)
        let sink = LibPQServerMessageSink.install(on: connection)

        stateLock.lock()
        conn = connection
        serverMessages = sink
        _backendProcessID = PQbackendPID(connection)
        _lastTransactionState = .idle
        _hasLostConnection = false
        _isConnected = false
        stateLock.unlock()
        activeConnectDeadline = deadline
        adopted = true
    }

    private var directTLSEndpoint: LibPQDirectTLSMemory.Endpoint {
        LibPQDirectTLSMemory.Endpoint(host: host, port: port, serverName: serverName)
    }

    // A server that turns direct TLS away gets the standard negotiation once more, under the same `sslmode`, and only
    // when the attempt ended before sign-in: a wrong password is never sent twice.
    private func openConnection(
        trustAnchorsPath: String?,
        deadline: LibPQConnectDeadline,
        reportingStage report: @escaping ConnectionStageReporter
    ) throws -> OpaquePointer {
        let endpoint = directTLSEndpoint
        var progress = LibPQHandshakeProgress()
        guard LibPQConnectionString.allowsDirectTLS(sslConfig: sslConfig, kerberos: kerberos),
              let directTLS, directTLS.allowsDirect(endpoint) else {
            return try attemptConnection(
                trustAnchorsPath: trustAnchorsPath, directTLS: false, deadline: deadline, report: report, progress: &progress
            )
        }
        do {
            return try attemptConnection(
                trustAnchorsPath: trustAnchorsPath, directTLS: true, deadline: deadline, report: report, progress: &progress
            )
        } catch {
            guard progress.refusedDirectTLS, !(error is CancellationError),
                  deadline.remainingMicroseconds(nowMicroseconds: Int64(PQgetCurrentTimeUSec())) != nil else { throw error }
            directTLS.noteRefused(endpoint)
            Self.logger.info("Direct TLS was refused, negotiating TLS the standard way")
            var retryProgress = LibPQHandshakeProgress()
            return try attemptConnection(
                trustAnchorsPath: trustAnchorsPath, directTLS: false, deadline: deadline, report: report, progress: &retryProgress
            )
        }
    }

    private func attemptConnection(
        trustAnchorsPath: String?,
        directTLS: Bool,
        deadline: LibPQConnectDeadline,
        report: @escaping ConnectionStageReporter,
        progress: inout LibPQHandshakeProgress
    ) throws -> OpaquePointer {
        let conninfo = try connectionString(systemTrustAnchorsPath: trustAnchorsPath, directTLS: directTLS)
        guard let connection = conninfo.withCString({ PQconnectStart($0) }) else {
            throw LibPQPluginError.connectionFailed
        }
        do {
            guard PQstatus(connection) != CONNECTION_BAD else {
                throw connectionError(from: connection)
            }
            try pollUntilConnected(connection, deadline: deadline, reportingStage: report, progress: &progress)
            return connection
        } catch {
            PQfinish(connection)
            throw error
        }
    }

    // A failure fails the connect: without sslrootcert libpq would look for a file that is not there.
    private func systemTrustAnchorsFile() throws -> SystemTrustAnchorFile? {
        guard LibPQConnectionString.rootCertificateSource(for: sslConfig, host: host) == .systemTrustAnchors else {
            return nil
        }
        do {
            return try SystemTrustAnchors.shared.writeFile()
        } catch {
            throw LibPQPluginError(message: error.localizedDescription, sqlState: nil, detail: nil)
        }
    }

    // PQconnectStart can already acquire the GSS credential, so the whole start sits in the scope.
    private func signingIn<T>(until deadline: LibPQConnectDeadline, _ body: () throws -> T) throws -> T {
        guard let kerberos else { return try body() }
        let remaining = deadline.remainingMicroseconds(nowMicroseconds: Int64(PQgetCurrentTimeUSec())) ?? 0
        do {
            return try KerberosCredentialCache.using(
                kerberos.cachePath,
                until: Date(timeIntervalSinceNow: Double(remaining) / 1_000_000),
                body
            )
        } catch is KerberosCredentialCache.WaitTimedOut {
            throw LibPQPluginError.connectionTimedOut
        }
    }

    // The core calls this only after schema and flavor-specific catalog probes. Until then every
    // statement uses libpq's nonblocking API and the original absolute connect deadline.
    func finishConnecting() async throws {
        try await pluginDispatchAsync(on: queue) { [self] in
            try checkConnectCancellation()
            guard let deadline = activeConnectDeadline else { return }
            guard deadline.remainingMicroseconds(nowMicroseconds: Int64(PQgetCurrentTimeUSec())) != nil else {
                throw LibPQPluginError.connectionTimedOut
            }
            guard let connection = connectionHandle else { throw LibPQPluginError.notConnected }
            guard !bootstrapTransportFailed, PQstatus(connection) == CONNECTION_OK else {
                throw connectionError(from: connection)
            }
            guard PQsetnonblocking(connection, 0) == 0 else { throw connectionError(from: connection) }
            try checkConnectCancellation()
            guard deadline.remainingMicroseconds(nowMicroseconds: Int64(PQgetCurrentTimeUSec())) != nil else {
                throw LibPQPluginError.connectionTimedOut
            }
            activeConnectDeadline = nil
            stateLock.withLock { _isConnected = true }
        }
    }

    private func pollUntilConnected(
        _ connection: OpaquePointer,
        deadline: LibPQConnectDeadline,
        reportingStage report: @escaping ConnectionStageReporter,
        progress: inout LibPQHandshakeProgress
    ) throws {
        var status = PGRES_POLLING_WRITING
        var lastHandshakeStatus: ConnStatusType?

        while true {
            try checkConnectCancellation()
            reportHandshakeStage(of: connection, last: &lastHandshakeStatus, report: report, progress: &progress)

            switch status {
            case PGRES_POLLING_OK:
                return
            case PGRES_POLLING_FAILED:
                throw connectionError(from: connection)
            case PGRES_POLLING_READING, PGRES_POLLING_WRITING:
                let socket = PQsocket(connection)
                guard socket >= 0 else { throw connectionError(from: connection) }

                let now = Int64(PQgetCurrentTimeUSec())
                guard let pollDeadline = deadline.nextPollDeadline(
                    nowMicroseconds: now,
                    maximumSliceMicroseconds: Int64(Self.pollSliceMicroseconds)
                ) else {
                    throw LibPQPluginError.connectionTimedOut
                }

                let ready = PQsocketPoll(
                    socket,
                    status == PGRES_POLLING_READING ? 1 : 0,
                    status == PGRES_POLLING_WRITING ? 1 : 0,
                    pg_usec_time_t(pollDeadline)
                )
                guard ready >= 0 else { throw LibPQPluginError.connectionFailed }
                guard ready > 0 else { continue }

                status = PQconnectPoll(connection)
            default:
                status = PQconnectPoll(connection)
            }
        }
    }

    // `PGRES_POLLING_*` only says whether the socket wants a read or a write, so it cannot tell
    // a TLS handshake from an authentication exchange. `PQstatus` can, and reading it costs one
    // pointer dereference per poll slice.
    private func reportHandshakeStage(
        of connection: OpaquePointer,
        last: inout ConnStatusType?,
        report: ConnectionStageReporter,
        progress: inout LibPQHandshakeProgress
    ) {
        let current = PQstatus(connection)
        guard current != last else { return }
        last = current

        switch current {
        case CONNECTION_SSL_STARTUP:
            progress.startedEncryption = true
            report(.negotiatingEncryption)
        case CONNECTION_AWAITING_RESPONSE, CONNECTION_AUTH_OK:
            progress.startedSignIn = true
            report(.authenticating)
        default:
            break
        }
    }

    private func checkConnectCancellation() throws {
        guard isConnectCancelled else { return }
        throw CancellationError()
    }

    private func connectionError(from connection: OpaquePointer) -> Error {
        let error = getError(from: connection)
        if let missingRoots = LibPQSSLMapping.missingRootCertificateError(error.message, sslConfig: sslConfig) {
            return missingRoots
        }
        if let sslError = LibPQSSLClassifier.classifySSLError(error.message) {
            return sslError
        }
        if kerberos != nil, let kind = KerberosFailureClassifier.classify(error.message) {
            return LibPQKerberosSignIn.failure(kind: kind, serverMessage: error.message)
        }
        if kerberos == nil, let refusal = LibPQKerberosSignIn.refusedForAnotherSignIn(error.message) {
            return refusal
        }
        return error
    }

    private func configureEstablishedConnection(
        _ connection: OpaquePointer,
        deadline: LibPQConnectDeadline
    ) throws {
        logUnexpectedClientEncoding(of: connection)
        // Every server since 8.2 reports the setting and PgBouncer tracks it, so a reported `on` needs no round trip.
        if reportedStandardConformingStrings(on: connection) != true {
            try runSessionSetupStatement(
                LibPQStringConformance.enableStatement,
                on: connection,
                deadline: deadline
            )
        }
        let standardConformingStrings = try (
            reportedStandardConformingStrings(on: connection)
                ?? queriedStandardConformingStrings(on: connection, deadline: deadline)
        )
        storeStandardConformingStrings(standardConformingStrings ?? true)

        let version = PQserverVersion(connection)
        guard version > 0 else { return }
        let setting = PQparameterStatus(connection, "server_version").map { String(cString: $0) }

        let major = version / 10_000
        let displayVersion: String
        if major >= 10 {
            let minor = version % 10_000
            displayVersion = "\(major).\(minor)"
        } else {
            let minor = (version / 100) % 100
            let revision = version % 100
            displayVersion = "\(major).\(minor).\(revision)"
        }

        stateLock.withLock {
            _cachedServerVersionNumber = version
            _cachedServerVersion = displayVersion
            _cachedServerVersionSetting = setting
        }
    }

    private func logUnexpectedClientEncoding(of connection: OpaquePointer) {
        let reported = PQparameterStatus(connection, "client_encoding").map { String(cString: $0) }
        guard !LibPQConnectionString.isClientEncoding(reportedByServer: reported) else { return }
        Self.logger.warning(
            "Server reports client_encoding \(reported ?? "none", privacy: .public) instead of UTF8"
        )
    }

    private func runSessionSetupStatement(
        _ statement: String,
        on connection: OpaquePointer,
        deadline: LibPQConnectDeadline
    ) throws {
        let result = try bootstrapResult(for: statement, on: connection, deadline: deadline)
        defer { PQclear(result) }
        guard PQresultStatus(result) != PGRES_COMMAND_OK else { return }
        let message = PQresultErrorMessage(result).map { String(cString: $0) } ?? ""
        Self.logger.warning(
            "Session setup statement failed: \(statement, privacy: .private) \(message, privacy: .private)"
        )
    }

    private func reportedStandardConformingStrings(on connection: OpaquePointer) -> Bool? {
        guard let value = PQparameterStatus(connection, LibPQStringConformance.parameterName) else {
            return nil
        }
        return LibPQStringConformance.isOn(String(cString: value))
    }

    private func queriedStandardConformingStrings(
        on connection: OpaquePointer,
        deadline: LibPQConnectDeadline
    ) throws -> Bool? {
        let result = try bootstrapResult(
            for: LibPQStringConformance.showQuery,
            on: connection,
            deadline: deadline
        )
        defer { PQclear(result) }
        guard PQresultStatus(result) == PGRES_TUPLES_OK,
              PQntuples(result) > 0,
              let value = PQgetvalue(result, 0, 0) else {
            return nil
        }
        return LibPQStringConformance.isOn(String(cString: value))
    }

    // Executes a bootstrap statement without ever entering libpq's blocking `PQexec` path. A
    // statement can produce more than one result, so this mirrors `PQexec` by returning the last
    // one while still polling every byte under the same connect deadline.
    private func bootstrapResult(
        for statement: String,
        on connection: OpaquePointer,
        deadline: LibPQConnectDeadline
    ) throws -> OpaquePointer {
        // One element: only the last result is kept, and no result at all throws.
        try bootstrapResults(for: statement, on: connection, deadline: deadline, keepsOnlyLast: true)[0]
    }

    private func bootstrapResults(
        for statements: String,
        on connection: OpaquePointer,
        deadline: LibPQConnectDeadline,
        keepsOnlyLast: Bool
    ) throws -> [OpaquePointer] {
        do {
            return try uncheckedBootstrapResults(
                for: statements,
                on: connection,
                deadline: deadline,
                keepsOnlyLast: keepsOnlyLast
            )
        } catch {
            bootstrapTransportFailed = true
            throw error
        }
    }

    private func uncheckedBootstrapResults(
        for statements: String,
        on connection: OpaquePointer,
        deadline: LibPQConnectDeadline,
        keepsOnlyLast: Bool
    ) throws -> [OpaquePointer] {
        try checkBootstrapState(connection, deadline: deadline)
        let sent = statements.withCString { PQsendQuery(connection, $0) }
        guard sent != 0 else { throw connectionError(from: connection) }

        while true {
            try checkBootstrapState(connection, deadline: deadline)
            let flush = PQflush(connection)
            guard flush >= 0 else { throw connectionError(from: connection) }
            guard flush != 0 else { break }
            try pollBootstrapSocket(connection, reads: false, writes: true, deadline: deadline)
        }

        var results: [OpaquePointer] = []
        var returnsResults = false
        defer {
            if !returnsResults { results.forEach { PQclear($0) } }
        }
        while true {
            while PQisBusy(connection) != 0 {
                try checkBootstrapState(connection, deadline: deadline)
                guard PQconsumeInput(connection) != 0 else { throw connectionError(from: connection) }
                guard PQisBusy(connection) != 0 else { break }
                try pollBootstrapSocket(connection, reads: true, writes: false, deadline: deadline)
            }

            guard let result = PQgetResult(connection) else { break }
            if keepsOnlyLast, let earlier = results.popLast() { PQclear(earlier) }
            results.append(result)
        }

        guard !results.isEmpty else { throw connectionError(from: connection) }
        returnsResults = true
        return results
    }

    private func pollBootstrapSocket(
        _ connection: OpaquePointer,
        reads: Bool,
        writes: Bool,
        deadline: LibPQConnectDeadline
    ) throws {
        try checkBootstrapState(connection, deadline: deadline)
        let now = Int64(PQgetCurrentTimeUSec())
        guard let pollDeadline = deadline.nextPollDeadline(
            nowMicroseconds: now,
            maximumSliceMicroseconds: Int64(Self.pollSliceMicroseconds)
        ) else {
            requestServerCancel(on: connection, evenWhenSuppressed: true)
            throw LibPQPluginError.connectionTimedOut
        }
        let socket = PQsocket(connection)
        guard socket >= 0 else { throw connectionError(from: connection) }
        let ready = PQsocketPoll(
            socket,
            reads ? 1 : 0,
            writes ? 1 : 0,
            pg_usec_time_t(pollDeadline)
        )
        guard ready >= 0 else { throw connectionError(from: connection) }
    }

    private func checkBootstrapState(
        _ connection: OpaquePointer,
        deadline: LibPQConnectDeadline
    ) throws {
        if isConnectCancelled {
            requestServerCancel(on: connection, evenWhenSuppressed: true)
            throw CancellationError()
        }
        guard deadline.remainingMicroseconds(nowMicroseconds: Int64(PQgetCurrentTimeUSec())) != nil else {
            requestServerCancel(on: connection, evenWhenSuppressed: true)
            throw LibPQPluginError.connectionTimedOut
        }
    }

    // PQgetCancel copies what the request needs while the lock is held: disconnect() takes `conn` under that lock
    // before the PQfinish it queues can free the connection.
    private func requestServerCancelOnCurrentConnection(
        evenWhenSuppressed: Bool = false,
        whenSent: @escaping @Sendable () -> Void = {}
    ) {
        let request: LibPQCancelRequest? = stateLock.withLock {
            guard evenWhenSuppressed || !suppressServerSideCancel, let conn, let cancelObject = PQgetCancel(conn) else {
                return nil
            }
            return LibPQCancelRequest(cancelObject)
        }
        guard let request else { return whenSent() }
        Self.cancellationQueue.async {
            request.perform()
            whenSent()
        }
    }

    private func requestServerCancel(on connection: OpaquePointer, evenWhenSuppressed: Bool = false) {
        guard evenWhenSuppressed || !suppressServerSideCancel,
              let cancelObject = PQgetCancel(connection) else { return }
        // PGcancel owns a snapshot of the backend identity, independent of PGconn. Running the
        // potentially blocking cancellation exchange here would let it overrun the very deadline
        // it is enforcing; the connection can be closed safely once this object has been created.
        let request = LibPQCancelRequest(cancelObject)
        Self.cancellationQueue.async { request.perform() }
    }

    private func refreshStandardConformingStrings(from connection: OpaquePointer) {
        guard let reported = reportedStandardConformingStrings(on: connection) else { return }
        storeStandardConformingStrings(reported)
    }

    private func storeStandardConformingStrings(_ value: Bool) {
        let changed = stateLock.withLock {
            defer { _standardConformingStrings = value }
            return _standardConformingStrings != value
        }
        guard changed, !value else { return }
        Self.logger.warning("standard_conforming_strings is off; string literals escape backslashes")
    }

    private func connectionString(systemTrustAnchorsPath: String?, directTLS: Bool) throws -> String {
        try LibPQConnectionString.build(
            host: host,
            port: port,
            user: user,
            password: kerberos == nil ? password : nil,
            database: database,
            sslConfig: sslConfig,
            options: options,
            applicationName: applicationName,
            connectTimeoutSeconds: connectTimeout.nativeSeconds,
            kerberos: kerberos,
            serverName: serverName,
            systemTrustAnchorsPath: systemTrustAnchorsPath,
            directTLS: directTLS
        )
    }

    func disconnect() {
        isShuttingDown = true

        stateLock.lock()
        _isConnected = false
        _isConnectCancelled = true
        let handle = conn
        let sink = serverMessages
        let interruptsBlockedCall = _interruptsBlockedCallOnDisconnect
        conn = nil
        serverMessages = nil
        _cachedServerVersion = nil
        _cachedServerVersionNumber = 0
        _cachedServerVersionSetting = nil
        stateLock.unlock()
        // The descriptor stays this connection's until the PQfinish queued below runs.
        if interruptsBlockedCall, let handle {
            let socket = PQsocket(handle)
            if socket >= 0 { _ = Darwin.shutdown(socket, SHUT_RDWR) }
        }
        queue.async { [self] in
            activeConnectDeadline = nil
            if let handle {
                PQfinish(handle)
                sink?.release()
            }
        }
    }

    // MARK: - Catalog Type Names

    func setPostgisOidMap(_ map: [UInt32: String]) {
        typeNames.setPostgisTypes(map)
    }

    func mergeCatalogTypeNames(_ names: [UInt32: String]) {
        typeNames.merge(names)
    }

    // MARK: - Notifications

    // Waits at most `waitMicroseconds` on the queue, so a NOTIFY sent on this session gets its turn between waits.
    func nextNotifications(waitMicroseconds: Int64) async throws -> [LibPQNotification] {
        try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown, let conn = connectionHandle else { throw LibPQPluginError.notConnected }
            var received = Self.drainNotifications(conn)
            guard received.isEmpty else { return received }
            let socket = PQsocket(conn)
            guard socket >= 0 else { throw connectionError(from: conn) }
            let deadline = pg_usec_time_t(Int64(PQgetCurrentTimeUSec()) + waitMicroseconds)
            guard PQsocketPoll(socket, 1, 0, deadline) >= 0 else { throw connectionError(from: conn) }
            guard PQconsumeInput(conn) != 0, PQstatus(conn) == CONNECTION_OK else {
                stateLock.withLock { _hasLostConnection = true }
                throw connectionError(from: conn)
            }
            received = Self.drainNotifications(conn)
            return received
        }
    }

    private static func drainNotifications(_ conn: OpaquePointer) -> [LibPQNotification] {
        var received: [LibPQNotification] = []
        while let notify = PQnotifies(conn) {
            received.append(LibPQNotification(
                channel: String(cString: notify.pointee.relname),
                payload: notify.pointee.extra.map { String(cString: $0) } ?? ""
            ))
            PQfreemem(notify)
        }
        return received
    }

    // MARK: - Query Cancellation

    func cancelCurrentQuery() {
        guard stopRunningQuery() else { return }
        requestServerCancelForStop()
    }

    // The half of a Stop that runs under the driver's ticket lock. Whether a server cancel has to follow, which
    // `requestServerCancelForStop()` sends once the lock is let go.
    func stopRunningQuery() -> Bool {
        stateLock.withLock {
            guard !hostCleanupRunning, cancellationGate.cancel() != nil, !copyInRunning else { return false }
            pendingStopCancels.enter()
            return true
        }
    }

    // The host's cleanup: the COMMIT or ROLLBACK that ends the transaction a Stop left open, and what it marks
    // `isHostCleanup`. A cancel that lands while a COMMIT runs its deferred triggers rolls the whole transaction back
    // (measured on PostgreSQL 18.7), and a Stop meant for the statement before can reach the driver only now. So no Stop
    // reaches this one: its generation opens with the flag under `stateLock`, where a Stop reads it.
    private func beginHostCleanup() -> Int {
        stateLock.withLock {
            hostCleanupRunning = true
            return cancellationGate.beginQuery()
        }
    }

    // Bounded as `sendServerCancelAndWait` is: a cancel connection that never answers must not hold the cleanup, or the
    // disconnect queued behind it, for good. Its cancel can then still reach a COMMIT, which the server rolls back.
    private func awaitPendingStopCancels() {
        let deadline = DispatchTime.now() + .milliseconds(connectTimeout.milliseconds)
        while pendingStopCancels.wait(timeout: .now() + .milliseconds(100)) == .timedOut {
            guard !isShuttingDown, DispatchTime.now() < deadline else { return }
        }
    }

    private func endHostCleanup(_ generation: Int) {
        stateLock.withLock {
            cancellationGate.endQuery(generation)
            hostCleanupRunning = false
        }
    }

    func requestServerCancelForStop() {
        requestServerCancelOnCurrentConnection { [pendingStopCancels] in pendingStopCancels.leave() }
    }

    private func beginGeneration() throws -> Int {
        let ticket = admittingTicket
        admittingTicket = nil
        return try statementTickets.admit(ticket) { cancellationGate.beginQuery() }
    }

    private func admitting<T>(_ ticket: PluginStatementTickets.Ticket?, _ body: () throws -> T) rethrows -> T {
        admittingTicket = ticket
        defer { admittingTicket = nil }
        return try body()
    }

    // MARK: - Query Execution

    func executeQuery(
        _ query: String,
        probesBeforeBlock: Bool = false,
        ticket: PluginStatementTickets.Ticket? = nil,
        isHostCleanup: Bool = false
    ) async throws -> LibPQPluginQueryResult {
        let queryToRun = String(query)

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw LibPQPluginError.notConnected }
            return try admitting(ticket) {
                if let deadline = activeConnectDeadline {
                    return try executeConnectQuerySync(queryToRun, deadline: deadline)
                }
                return try executeQuerySync(
                    queryToRun, probesBeforeBlock: probesBeforeBlock, isHostCleanup: isHostCleanup
                )
            }
        }
    }

    // The extended query protocol refuses a text holding a second statement, so one the host's split missed fails.
    func executeSingleStatement(
        _ query: String,
        keeping: Int = PluginRowLimits.emergencyMax,
        probesBeforeBlock: Bool = false,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> LibPQPluginQueryResult {
        let queryToRun = String(query)

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw LibPQPluginError.notConnected }
            return try admitting(ticket) {
                try rowByRowReadSync(queryToRun, parameters: [], keeping: keeping, probesBeforeBlock: probesBeforeBlock)
            }
        }
    }

    // Runs a read whose statement changes session settings with `SET LOCAL`, and confines those
    // settings to the read whether or not the session has a transaction block open.
    // With no block open, the settings and the read are one implicit transaction that ends with it.
    // Inside a block they would outlast the read, so a savepoint scopes them and is rolled back
    // straight after. The status check and every statement run in one block on this connection's
    // queue. Split into separate dispatches, another caller sharing the session could run between
    // the savepoint and its rollback, and the rollback silently undid that caller's work. PGlite has
    // no pooled connection, so a query tab and the metadata reads share one session.
    // The `ROLLBACK TO` is its own `PQexec`, because `PQexec` returns only a string's last result
    // and the rows are the read's. A rollback that fails after a read that succeeded is reported
    // rather than the rows: the session would otherwise keep the read's settings for the rest of
    // the user's transaction.
    func executeTransactionScopedRead(_ statement: String) async throws -> LibPQPluginQueryResult {
        let statementToRun = String(statement)

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw LibPQPluginError.notConnected }
            // The post-connect probes read the catalogs too; no transaction can be open yet.
            if let deadline = activeConnectDeadline {
                return try executeConnectQuerySync(statementToRun, deadline: deadline)
            }
            guard isInsideTransactionBlockOnQueue() else {
                return try executeQuerySync(statementToRun)
            }
            _ = try executeQuerySync(Self.scopedReadSavepoint)
            let result: LibPQPluginQueryResult
            do {
                result = try executeQuerySync(statementToRun)
            } catch {
                _ = try? executeQuerySync(Self.scopedReadRollback)
                throw error
            }
            _ = try executeQuerySync(Self.scopedReadRollback)
            return result
        }
    }

    // One Query for several statements. Nil when the session cannot take one: a block a failed statement aborted, where
    // the caller's reads each report that themselves.
    func executeStatementBatch(_ statements: String) async throws -> [Result<LibPQPluginQueryResult, Error>]? {
        let statementsToRun = String(statements)

        return try await pluginDispatchAsync(on: queue) { [self] () throws -> [Result<LibPQPluginQueryResult, Error>]? in
            guard !isShuttingDown else { throw LibPQPluginError.notConnected }
            if let deadline = activeConnectDeadline {
                return try executeConnectStatementsSync(statementsToRun, deadline: deadline)
            }
            switch transactionStateOnQueue() {
            case .idle:
                return try executeStatementsSync(statementsToRun)
            case .inTransaction:
                return try executeStatementsInUserBlockSync(statementsToRun)
            default:
                return nil
            }
        }
    }

    // Whether this session reached a version 17 backend over TLS, which is what lets its endpoint skip the SSLRequest.
    func noteDirectBackend() async {
        _ = try? await pluginDispatchAsync(on: queue) { [self] in
            guard let directTLS, !isShuttingDown, let conn = connectionHandle, PQsslInUse(conn) != 0,
                  PQserverVersion(conn) >= LibPQDirectTLSMemory.minimumServerVersion else { return }
            directTLS.noteDirectBackend(directTLSEndpoint)
        }
    }

    // A catalog query the driver sends on its own while reading a result, on the connection's queue, scoped the way
    // `executeTransactionScopedRead` scopes one. The caller clears the result. Inside an aborted block it hands back
    // the savepoint's own `25P02` failure.
    func pinnedCatalogSideQueryOnQueue(_ statement: String, conn: OpaquePointer) -> OpaquePointer? {
        preconditionOnQueue()
        guard pinsCatalogSearchPath else { return statement.withCString { PQexec(conn, $0) } }
        let pinned = PostgreSQLCatalogSearchPath.pinned + statement
        guard isInsideTransactionBlockOnQueue() else { return pinned.withCString { PQexec(conn, $0) } }
        guard let savepoint = Self.scopedReadSavepoint.withCString({ PQexec(conn, $0) }) else { return nil }
        guard PQresultStatus(savepoint) == PGRES_COMMAND_OK else { return savepoint }
        PQclear(savepoint)
        let result = pinned.withCString { PQexec(conn, $0) }
        if let rollback = Self.scopedReadRollback.withCString({ PQexec(conn, $0) }) { PQclear(rollback) }
        return result
    }

    // One dispatch for the state check, the transaction and the statement, as `executeTransactionScopedRead` does.
    // The begin and the rollback go without a generation, so the statement is the first to spend the ticket.
    func executeReadOnlyStatement(
        _ statement: String,
        parameters: [PluginCellValue]?,
        scope: LibPQReadOnlyTransaction.Scope,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> LibPQPluginQueryResult {
        let statementToRun = String(statement)
        let params = parameters

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown, let conn = connectionHandle else { throw LibPQPluginError.notConnected }
            if let ended = sessionEndedBeforeSending(conn) { throw ended }
            return try admitting(ticket) {
                try LibPQReadOnlyTransaction.run(
                    state: transactionStateOnQueue().sessionTransactionState,
                    scope: scope,
                    send: { try runReadOnlyControl($0, on: conn) }
                ) {
                    guard let params else { return try executeQuerySync(statementToRun, singleStatement: true) }
                    return try rowByRowReadSync(statementToRun, parameters: params)
                }
            }
        }
    }

    private func runReadOnlyControl(_ statement: String, on conn: OpaquePointer) throws {
        guard let result = statement.withCString({ PQexec(conn, $0) }) else {
            throw lostConnection(getError(from: conn), on: conn, sent: true)
        }
        defer { PQclear(result) }
        recordTransactionState(of: conn)
        let status = PQresultStatus(result)
        guard status == PGRES_COMMAND_OK || status == PGRES_TUPLES_OK else {
            throw lostConnection(getResultError(from: result), on: conn, sent: true)
        }
    }

    private static let scopedReadSavepoint = "SAVEPOINT tablepro_scoped_read"
    private static let scopedReadRollback = "ROLLBACK TO SAVEPOINT tablepro_scoped_read; RELEASE SAVEPOINT tablepro_scoped_read"

    // Runs one of the driver's own session-setting statements so a failure cannot abort a transaction block the
    // user has open. Inside one, a savepoint holds the statement: rolled back when it fails, released when it
    // succeeds, which keeps what it set in the block. One dispatch, for the reason `executeTransactionScopedRead`
    // gives. In an aborted block the statement goes as it is and the server answers `25P02`. `requiresIdleSession`
    // refuses in the same dispatch, so no transaction can open between the check and the statement.
    func executeSessionSetting(
        _ statement: String,
        parameters: [PluginCellValue],
        requiresIdleSession: Bool
    ) async throws -> LibPQPluginQueryResult {
        let statementToRun = String(statement)
        let params = parameters

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw LibPQPluginError.notConnected }
            let state = transactionStateOnQueue()
            if requiresIdleSession, state != .idle { throw PostgreSQLSessionScopeError.sessionNotIdle }
            guard state == .inTransaction else {
                return try rowByRowReadSync(statementToRun, parameters: params)
            }
            _ = try executeQuerySync(PostgreSQLSessionScopeSQL.settingSavepoint)
            let result: LibPQPluginQueryResult
            do {
                result = try rowByRowReadSync(statementToRun, parameters: params)
            } catch {
                _ = try? executeQuerySync(PostgreSQLSessionScopeSQL.settingRollback)
                throw error
            }
            _ = try executeQuerySync(PostgreSQLSessionScopeSQL.settingRelease)
            return result
        }
    }

    // Whether the session is inside a transaction block, including one a failed statement has
    // aborted, so a statement sent now joins it. Called on the connection's queue only: one `PGconn`
    // may not be used from two threads at once, and the lock guards the pointer rather than the call.
    private func isInsideTransactionBlockOnQueue() -> Bool {
        let state = transactionStateOnQueue()
        return state == .inTransaction || state == .inError
    }

    // What the session has open, from the `ReadyForQuery` status libpq keeps from the last reply.
    // No round trip and no server work: measured against PostgreSQL 17.11, a million calls took
    // 1.5ms, and the answer is local enough to survive a backend another session terminated
    // (`PQtransactionStatus` still reported `INTRANS` with `PQstatus` OK).
    func transactionState() async -> LibPQTransactionState {
        do {
            return try await pluginDispatchAsync(on: queue) { [self] in
                guard !isShuttingDown else { return LibPQTransactionState.unknown }
                return transactionStateOnQueue()
            }
        } catch {
            return .unknown
        }
    }

    private func transactionStateOnQueue() -> LibPQTransactionState {
        guard let conn = connectionHandle, PQstatus(conn) == CONNECTION_OK else { return .unknown }
        return Self.transactionState(PQtransactionStatus(conn))
    }

    // libpq has no round trip that sends no statement, so the socket is read first: that sees a
    // server that closed the session, and inside a transaction block it is the whole check
    // (`LibPQSessionCheck.sendsStatement`). A statement the server refuses still proves the
    // backend answered, so it does not fail the ping.
    func ping() async throws {
        try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown, let conn = connectionHandle else { throw LibPQPluginError.notConnected }
            if let ended = sessionEndedBeforeSending(conn) { throw ended }
            guard LibPQSessionCheck.sendsStatement(in: transactionStateOnQueue()) else { return }
            do {
                if let deadline = activeConnectDeadline {
                    _ = try executeConnectQuerySync(LibPQSessionCheck.statement, deadline: deadline)
                } else {
                    _ = try executeQuerySync(LibPQSessionCheck.statement)
                }
            } catch {
                guard PQstatus(conn) == CONNECTION_OK,
                      let sqlState = LibPQSessionCheck.refusalState(of: error)
                else { throw error }
                Self.logger.info("Ping refused with SQLSTATE \(sqlState, privacy: .public) on a live session")
            }
        }
    }

    func boundedQuery(
        _ query: String,
        rowCap: Int,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> LibPQPluginQueryResult {
        let queryToRun = String(query)
        let cap = max(rowCap, 1)

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw LibPQPluginError.notConnected }
            return try admitting(ticket) { try boundedQuerySync(queryToRun, rowCap: cap) }
        }
    }

    func executeParameterizedQuery(
        _ query: String,
        parameters: [PluginCellValue],
        keeping: Int = PluginRowLimits.emergencyMax,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> LibPQPluginQueryResult {
        let queryToRun = String(query)
        let params = parameters

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw LibPQPluginError.notConnected }
            return try admitting(ticket) { try rowByRowReadSync(queryToRun, parameters: params, keeping: keeping) }
        }
    }

    // One dispatch holds the connection from the COPY to its last result: a PQexec sent in between would end the copy.
    func copyFromStandardInput(
        _ statement: String,
        rows: PluginCopyData,
        readOnly: LibPQReadOnlyTransaction.Reason?,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> LibPQPluginQueryResult {
        let statementToRun = String(statement)

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown, let conn = connectionHandle else { throw LibPQPluginError.notConnected }
            return try admitting(ticket) {
                guard let readOnly else { return try copyFromStandardInputSync(statementToRun, rows: rows, conn: conn) }
                if let ended = sessionEndedBeforeSending(conn) { throw ended }
                return try LibPQReadOnlyTransaction.run(
                    state: transactionStateOnQueue().sessionTransactionState,
                    reason: readOnly,
                    send: { try runReadOnlyControl($0, on: conn) }
                ) {
                    try copyFromStandardInputSync(statementToRun, rows: rows, conn: conn)
                }
            }
        }
    }

    // MARK: - Server Information

    func serverVersion() -> String? {
        stateLock.withLock { _cachedServerVersion }
    }

    func serverVersionNumber() -> Int32 {
        stateLock.withLock { _cachedServerVersionNumber }
    }

    // `server_version` as the server reported it at startup, with any packager's suffix.
    func serverVersionSetting() -> String? {
        stateLock.withLock { _cachedServerVersionSetting }
    }

    func currentDatabase() -> String {
        database
    }

    // MARK: - Synchronous Query Execution

    private func executeConnectQuerySync(
        _ query: String,
        deadline: LibPQConnectDeadline
    ) throws -> LibPQPluginQueryResult {
        guard !isShuttingDown, let connection = connectionHandle else {
            throw LibPQPluginError.notConnected
        }

        let generation = try beginGeneration()
        defer { cancellationGate.endQuery(generation) }
        defer { refreshStandardConformingStrings(from: connection) }

        let cancelsOutput = cancelsAbandonedOutput(connection)
        if let ended = sessionEndedBeforeSending(connection) { throw ended }
        let result = try bootstrapResult(for: query, on: connection, deadline: deadline)
        recordTransactionState(of: connection)
        let decoded = try queryResult(
            from: result,
            connection: connection,
            generation: generation,
            cancelsOutput: cancelsOutput,
            allowsSideQueries: false
        )
        try checkBootstrapState(connection, deadline: deadline)
        return decoded
    }

    // One simple Query: the server answers each statement in order and runs none after the first that fails.
    private func executeConnectStatementsSync(
        _ statements: String,
        deadline: LibPQConnectDeadline
    ) throws -> [Result<LibPQPluginQueryResult, Error>] {
        guard !isShuttingDown, let connection = connectionHandle else {
            throw LibPQPluginError.notConnected
        }

        let generation = try beginGeneration()
        defer { cancellationGate.endQuery(generation) }
        defer { refreshStandardConformingStrings(from: connection) }

        let cancelsOutput = cancelsAbandonedOutput(connection)
        if let ended = sessionEndedBeforeSending(connection) { throw ended }
        let results = try bootstrapResults(for: statements, on: connection, deadline: deadline, keepsOnlyLast: false)
        recordTransactionState(of: connection)
        let decoded = results.map { result in
            Result<LibPQPluginQueryResult, Error> {
                try queryResult(
                    from: result,
                    connection: connection,
                    generation: generation,
                    cancelsOutput: cancelsOutput,
                    allowsSideQueries: false
                )
            }
        }
        try checkBootstrapState(connection, deadline: deadline)
        return decoded
    }

    private func executeQuerySync(
        _ query: String,
        singleStatement: Bool = false,
        probesBeforeBlock: Bool = false,
        isHostCleanup: Bool = false
    ) throws -> LibPQPluginQueryResult {
        if singleStatement { return try rowByRowReadSync(query, parameters: [], probesBeforeBlock: probesBeforeBlock) }
        let conn = connectionHandle

        guard !isShuttingDown, let conn else {
            throw LibPQPluginError.notConnected
        }

        if isHostCleanup { awaitPendingStopCancels() }
        let generation = isHostCleanup ? beginHostCleanup() : try beginGeneration()
        defer {
            if isHostCleanup { endHostCleanup(generation) } else { cancellationGate.endQuery(generation) }
        }
        defer { refreshStandardConformingStrings(from: conn) }

        let cancelsOutput = cancelsAbandonedOutput(conn)
        if let ended = sessionEndedBeforeSending(conn) { throw ended }
        if probesBeforeBlock { try probeSavepointsBeforeBlock(opening: query, conn: conn, generation: generation) }

        let localQuery = String(query)
        let result: OpaquePointer? = localQuery.withCString { queryPtr in
            PQexec(conn, queryPtr)
        }

        guard let result = result else {
            throw lostConnection(getError(from: conn), on: conn, sent: true)
        }
        recordTransactionState(of: conn)

        return try queryResult(
            from: result,
            connection: conn,
            generation: generation,
            cancelsOutput: cancelsOutput,
            allowsSideQueries: true
        )
    }

    // A statement that is not a copy-in, the server's refusal of the COPY among them, reads as any other result.
    private func copyFromStandardInputSync(
        _ statement: String,
        rows: PluginCopyData,
        conn: OpaquePointer
    ) throws -> LibPQPluginQueryResult {
        // Set around the whole generation, so no Stop finds it running without the flag.
        stateLock.withLock { copyInRunning = true }
        let generation: Int
        do {
            generation = try beginGeneration()
        } catch {
            stateLock.withLock { copyInRunning = false }
            throw error
        }
        defer {
            cancellationGate.endQuery(generation)
            stateLock.withLock { copyInRunning = false }
        }
        defer { refreshStandardConformingStrings(from: conn) }

        // PQexec drained them itself; PQsendQuery refuses while any are left.
        let cancelsOutput = cancelsAbandonedOutput(conn)
        finishAbandonedResults(conn, cancellingOutput: cancelsOutput)
        if let ended = sessionEndedBeforeSending(conn) { throw ended }
        if cancellationGate.isCancelled(generation) { throw CancellationError() }
        let stop = LibPQCopyIn.Stop(
            requested: { [cancellationGate] in cancellationGate.isCancelled(generation) },
            closing: { [self] in isShuttingDown },
            sendCancelRequest: { [self] in sendServerCancelAndWait(on: conn) }
        )
        guard let start = LibPQCopyIn.begin(statement, conn: conn, stop: stop) else {
            throw lostConnection(getError(from: conn), on: conn, sent: true)
        }
        recordTransactionState(of: conn)
        guard let copy = LibPQCopyState.copy(of: start), copy.direction == .copyIn else {
            return try queryResult(
                from: start,
                connection: conn,
                generation: generation,
                cancelsOutput: cancelsOutput,
                allowsSideQueries: true
            )
        }
        PQclear(start)

        let sent = LibPQCopyIn.send(rows, format: copy.format, conn: conn, stop: stop)
        recordTransactionState(of: conn)
        guard let result = sent.result else {
            throw lostConnection(getError(from: conn), on: conn, sent: true)
        }
        defer { PQclear(result) }
        switch sent.interruption {
        case .cancelled:
            throw CancellationError()
        case .source(let error):
            throw error
        case .binaryFormat:
            throw LibPQPluginError(message: LibPQCopyIn.binaryRefusal, sqlState: nil, detail: nil)
        case .connection, nil:
            break
        }
        guard PQresultStatus(result) == PGRES_COMMAND_OK else {
            let error = getResultError(from: result)
            if cancellationGate.isCancelled(generation) { throw CancellationError() }
            throw lostConnection(error, on: conn, sent: true)
        }
        return LibPQPluginQueryResult(
            columns: [],
            columnOids: [],
            columnTypeNames: [],
            rows: [],
            affectedRows: getAffectedRows(from: result),
            commandTag: getCommandTag(from: result),
            isTruncated: false
        )
    }

    private func queryResult(
        from result: OpaquePointer,
        connection conn: OpaquePointer,
        generation: Int,
        cancelsOutput: Bool,
        allowsSideQueries: Bool
    ) throws -> LibPQPluginQueryResult {
        let status = PQresultStatus(result)

        switch status {
        case PGRES_COMMAND_OK:
            let affected = getAffectedRows(from: result)
            let cmdTag = getCommandTag(from: result)
            PQclear(result)
            if allowsSideQueries { noteCommandTag(cmdTag, conn: conn) }
            return LibPQPluginQueryResult(
                columns: [],
                columnOids: [],
                columnTypeNames: [],
                rows: [],
                affectedRows: affected,
                commandTag: cmdTag,
                isTruncated: false
            )

        case PGRES_TUPLES_OK:
            defer { PQclear(result) }
            return try fetchResults(
                from: result,
                conn: conn,
                generation: generation,
                allowsSideQueries: allowsSideQueries
            )

        default:
            if let copy = LibPQCopyState.copy(of: result) {
                PQclear(result)
                throw abandonedCopyError(copy, conn: conn, cancellingOutput: cancelsOutput, generation: generation)
            }
            let error = getResultError(from: result)
            PQclear(result)
            if cancellationGate.isCancelled(generation) { throw CancellationError() }
            throw lostConnection(error, on: conn, sent: true)
        }
    }

    // Reads at most `rowCap` rows, plus one to tell "exactly `rowCap`" from "more", then stops the server producing
    // the rest. The stop is not an optimization: libpq drains an abandoned result inside the next `PQexec`, and the
    // backend holds its snapshot until it has written the whole result to the client.
    private func boundedQuerySync(_ query: String, rowCap: Int) throws -> LibPQPluginQueryResult {
        let conn = connectionHandle

        guard !isShuttingDown, let conn else {
            throw LibPQPluginError.notConnected
        }

        let generation = try beginGeneration()
        defer { cancellationGate.endQuery(generation) }
        defer { refreshStandardConformingStrings(from: conn) }

        // Started before the drain, so a result the previous statement abandoned is charged to the time before the
        // first row rather than to this query's row transfer.
        let sentAt = Date()

        // A cancel inside a transaction block aborts the block the user opened, and outside one it rolls back what the
        // statement wrote, so the statement is read through a cursor, and where it cannot be the connection is
        // drained inside a block and cancelled outside one.
        let cancelsOutput = cancelsAbandonedOutput(conn)
        finishAbandonedResults(conn, cancellingOutput: cancelsOutput)
        if let ended = sessionEndedBeforeSending(conn) { throw ended }

        // A Stop during the cursor's own round trip is spent there, so it is followed by a check before the user's
        // statement goes out.
        var writes = false
        if let plan = cappedCursorPlan(for: query, rowCap: rowCap, conn: conn) {
            switch try cappedCursorRead(plan, rowCap: rowCap, conn: conn, generation: generation, sentAt: sentAt) {
            case .read(let read):
                return read
            case .refused:
                break
            // Every row's writes are kept, so the read runs to its end on the server, the tail unsent.
            case .writes:
                writes = true
                if cancellationGate.isCancelled(generation) { throw CancellationError() }
                if let own = LibPQCappedCursorRead.plan(for: query, rowCap: rowCap, scope: .ownTransaction),
                   case .read(let read) = try cappedCursorRead(
                       own, rowCap: rowCap, conn: conn, generation: generation, sentAt: sentAt
                   ) {
                    return read
                }
            }
        }
        if cancellationGate.isCancelled(generation) { throw CancellationError() }
        let suppressCancel = !cancelsOutput || writes

        let localQuery = String(query)
        let sendOk = localQuery.withCString { queryPtr in
            PQsendQuery(conn, queryPtr)
        }
        guard sendOk != 0 else {
            throw lostConnection(getError(from: conn), on: conn, sent: false)
        }

        guard LibPQRowMode.enter(conn) else {
            _ = cancelAndDrain(conn, suppressCancel: suppressCancel)
            throw LibPQPluginError(message: "Failed to enter row-by-row mode", sqlState: nil, detail: nil)
        }

        var metadata: ColumnMetadata?
        var rows: [[PluginCellValue]] = []
        rows.reserveCapacity(min(rowCap, 10_000))
        var affectedRows = 0
        var commandTag: String?
        var truncated = false
        var pendingError: Error?
        var firstRowTime: TimeInterval?
        var failedStatement: LibPQPluginError?

        while let result = PQgetResult(conn) {
            let status = PQresultStatus(result)
            if firstRowTime == nil { firstRowTime = Date().timeIntervalSince(sentAt) }

            if LibPQRowMode.carriesRows(status) {
                let columns = metadata ?? readColumnMetadata(from: result)
                metadata = columns

                // One past the cap tells "exactly `rowCap`" from "more"; the rest of the chunk is never decoded.
                for rowIndex in 0..<PQntuples(result) where rows.count <= rowCap {
                    rows.append(Self.row(rowIndex, of: result, oids: columns.columnOids))
                }
                PQclear(result)

                if cancellationGate.isCancelled(generation) {
                    _ = cancelAndDrain(conn, suppressCancel: suppressCancel)
                    throw CancellationError()
                }
                if rows.count > rowCap {
                    truncated = true
                    break
                }
                continue
            }

            if status == PGRES_TUPLES_OK {
                if metadata == nil { metadata = readColumnMetadata(from: result) }
                PQclear(result)
                continue
            }

            if status == PGRES_COMMAND_OK {
                affectedRows = getAffectedRows(from: result)
                commandTag = getCommandTag(from: result)
                PQclear(result)
                continue
            }

            if let copy = LibPQCopyState.copy(of: result) {
                pendingError = Self.unsupportedCopyError(copy)
                PQclear(result)
                break
            }

            failedStatement = getResultError(from: result)
            PQclear(result)
            break
        }

        // Drained with no cancel sent, an error past the cap is the statement's own: inside the user's block it aborted
        // the block, and a truncated success would leave a later COMMIT to roll back what looked done.
        var drainFailure: LibPQPluginError?
        let outcome = truncated
            ? cancelAndDrain(conn, suppressCancel: suppressCancel, inspecting: { result in
                guard suppressCancel, drainFailure == nil, PQresultStatus(result) == PGRES_FATAL_ERROR else { return }
                drainFailure = getResultError(from: result)
            })
            : finishPendingResults(conn, cancellingOutput: cancelsOutput)
        recordTransactionState(of: conn)

        if let failedStatement = failedStatement ?? drainFailure {
            if cancellationGate.isCancelled(generation) { throw CancellationError() }
            throw lostConnection(failedStatement, on: conn, sent: true)
        }
        if let pendingError {
            if cancellationGate.isCancelled(generation) { throw CancellationError() }
            throw pendingError
        }
        if cancellationGate.isCancelled(generation) { throw CancellationError() }
        if let abandoned = abandonedCopyError(outcome, generation: generation) { throw abandoned }

        if truncated { rows.removeLast() }

        noteCommandTag(commandTag, conn: conn)
        let resolvedMetadata = metadata.map { resolvingUnknownTypes($0, conn: conn) }
        let bounded = LibPQPluginQueryResult(
            columns: resolvedMetadata?.columns ?? [],
            columnOids: resolvedMetadata?.columnOids ?? [],
            columnTypeNames: resolvedMetadata?.columnTypeNames ?? [],
            rows: rows,
            affectedRows: affectedRows,
            commandTag: commandTag,
            isTruncated: truncated,
            firstRowTime: firstRowTime ?? Date().timeIntervalSince(sentAt)
        )
        return PostGISTypes.rendering(bounded, types: typeNames.postgisTypes)
    }

    private static let savepointProbe =
        "BEGIN; SAVEPOINT tablepro_probe; RELEASE SAVEPOINT tablepro_probe; ROLLBACK"

    // Unpinned connections (Redshift, CockroachDB) never get a driver savepoint inside the user's block. A PG-wire
    // server that refuses one is found here, outside any block, where the refusal costs one round trip.
    private func probeSavepointsWhileIdle(_ conn: OpaquePointer) {
        guard pinsCatalogSearchPath, takesSavepoints == nil, PQtransactionStatus(conn) == PQTRANS_IDLE,
              let result = Self.savepointProbe.withCString({ PQexec(conn, $0) })
        else { return }
        let accepted = PQresultStatus(result) == PGRES_COMMAND_OK
        let cancelled = !accepted && getResultError(from: result).sqlState == "57014"
        PQclear(result)
        if PQtransactionStatus(conn) != PQTRANS_IDLE, let rollback = "ROLLBACK".withCString({ PQexec(conn, $0) }) {
            PQclear(rollback)
        }
        recordTransactionState(of: conn)
        guard PQstatus(conn) == CONNECTION_OK, !cancelled else { return }
        takesSavepoints = accepted
    }

    // The answer is used only inside a block, so the probe waits for the statement that opens one and runs in that
    // statement's generation: a Stop during it sends none of the statement.
    private func probeSavepointsBeforeBlock(opening query: String, conn: OpaquePointer, generation: Int) throws {
        guard takesSavepoints == nil, Self.opensTransactionBlock(query) else { return }
        probeSavepointsWhileIdle(conn)
        if cancellationGate.isCancelled(generation) { throw CancellationError() }
    }

    // The head read as `LibPQPipelineAdmission.admits` reads it. The session's backslash setting changes only literals,
    // never the blanks and comments before the first word.
    static func opensTransactionBlock(_ query: String) -> Bool {
        let grammar = SQLLexicalReadings.resolve(
            databaseTypeId: PostgreSQLPlugin.databaseTypeId, declared: nil, session: nil
        ).execution
        let keyword = SQLStatementRowLimit.leadingKeyword(query, grammar: grammar)
        return keyword == "BEGIN" || keyword == "START"
    }

    private func cappedCursorPlan(for query: String, rowCap: Int, conn: OpaquePointer) -> LibPQCappedCursorRead.Plan? {
        guard pinsCatalogSearchPath else { return nil }
        let scope: LibPQCappedCursorRead.Scope
        switch PQtransactionStatus(conn) {
        case PQTRANS_INTRANS where takesSavepoints == true:
            scope = .insideTransaction
        case PQTRANS_IDLE:
            scope = .readOnlyTransaction
        default:
            return nil
        }
        return LibPQCappedCursorRead.plan(for: query, rowCap: rowCap, scope: scope)
    }

    enum CappedCursorOutcome {
        case read(LibPQPluginQueryResult)
        // Undone before the statement ran: the plain run reports any error of its own in the user's text.
        case refused
        // A read-only read the server refused for a write, rolled back: the statement runs again where it may write.
        case writes
    }

    // A failure after DECLARE is the statement's own and leaves the user's block aborted, as the plain read does.
    private func cappedCursorRead(
        _ plan: LibPQCappedCursorRead.Plan,
        rowCap: Int,
        conn: OpaquePointer,
        generation: Int,
        sentAt: Date
    ) throws -> CappedCursorOutcome {
        if let opening = plan.opening {
            guard let opened = opening.withCString({ PQexec(conn, $0) }) else {
                throw lostConnection(getError(from: conn), on: conn, sent: true)
            }
            let openingFailure = PQresultStatus(opened) == PGRES_COMMAND_OK ? nil : getResultError(from: opened)
            PQclear(opened)
            recordTransactionState(of: conn)
            if let openingFailure {
                guard PQstatus(conn) == CONNECTION_OK else { throw lostConnection(openingFailure, on: conn, sent: true) }
                if cancellationGate.isCancelled(generation) { throw CancellationError() }
                takesSavepoints = false
                if PQtransactionStatus(conn) == PQTRANS_INERROR { throw openingFailure }
                return .refused
            }
            if cancellationGate.isCancelled(generation) {
                _ = undoCappedCursorRead(plan, conn: conn)
                throw CancellationError()
            }
        }

        let sendOk = plan.statement.withCString { PQsendQuery(conn, $0) }
        guard sendOk != 0 else {
            throw lostConnection(getError(from: conn), on: conn, sent: false)
        }
        guard LibPQRowMode.enter(conn) else {
            _ = finishPendingResults(conn, cancellingOutput: false)
            recordTransactionState(of: conn)
            throw LibPQPluginError(message: "Failed to enter row-by-row mode", sqlState: nil, detail: nil)
        }

        var metadata: ColumnMetadata?
        var rows: [[PluginCellValue]] = []
        rows.reserveCapacity(min(plan.fetchCount, 10_000))
        var firstRowTime: TimeInterval?
        var declared = false
        var failure: LibPQPluginError?

        while let result = PQgetResult(conn) {
            let status = PQresultStatus(result)
            if LibPQRowMode.carriesRows(status) || status == PGRES_TUPLES_OK {
                if firstRowTime == nil { firstRowTime = Date().timeIntervalSince(sentAt) }
                let columns = metadata ?? readColumnMetadata(from: result)
                metadata = columns
                for rowIndex in 0..<PQntuples(result) {
                    rows.append(Self.row(rowIndex, of: result, oids: columns.columnOids))
                }
            } else if status == PGRES_COMMAND_OK {
                if getCommandTag(from: result) == "DECLARE CURSOR" { declared = true }
            } else {
                failure = getResultError(from: result)
            }
            PQclear(result)

            // MOVE runs every row before the reply ends, so the rest is cancelled on the server where it takes one.
            if failure == nil, cancellationGate.isCancelled(generation) {
                _ = cancelAndDrain(conn, suppressCancel: suppressServerSideCancel)
                recordTransactionState(of: conn)
                if plan.scope != .insideTransaction, PQtransactionStatus(conn) != PQTRANS_IDLE {
                    _ = undoCappedCursorRead(plan, conn: conn)
                }
                throw CancellationError()
            }
        }
        recordTransactionState(of: conn)

        if let failure {
            guard PQstatus(conn) == CONNECTION_OK else { throw lostConnection(failure, on: conn, sent: true) }
            let cancelled = cancellationGate.isCancelled(generation)
            if !declared, !cancelled {
                guard undoCappedCursorReadIfOpen(plan, conn: conn) else {
                    if cancellationGate.isCancelled(generation) { throw CancellationError() }
                    throw failure
                }
                return .refused
            }
            if plan.scope != .insideTransaction {
                let undone = undoCappedCursorReadIfOpen(plan, conn: conn)
                if !cancelled, undone, plan.scope == .readOnlyTransaction,
                   failure.sqlState == Self.readOnlyRefusalState {
                    return .writes
                }
            }
            if cancelled { throw CancellationError() }
            throw failure
        }
        if cancellationGate.isCancelled(generation) { throw CancellationError() }

        let truncated = rows.count > rowCap
        if truncated { rows.removeLast() }
        let resolvedMetadata = metadata.map { resolvingUnknownTypes($0, conn: conn) }
        let bounded = LibPQPluginQueryResult(
            columns: resolvedMetadata?.columns ?? [],
            columnOids: resolvedMetadata?.columnOids ?? [],
            columnTypeNames: resolvedMetadata?.columnTypeNames ?? [],
            rows: rows,
            affectedRows: 0,
            commandTag: nil,
            isTruncated: truncated,
            firstRowTime: firstRowTime ?? Date().timeIntervalSince(sentAt)
        )
        return .read(PostGISTypes.rendering(bounded, types: typeNames.postgisTypes))
    }

    // `cannot execute ... in a read-only transaction`.
    private static let readOnlyRefusalState = "25006"

    // A text the server could not parse ran nothing, a read-only read's BEGIN included, and a ROLLBACK there would only
    // warn the user of a transaction they never saw.
    private func undoCappedCursorReadIfOpen(_ plan: LibPQCappedCursorRead.Plan, conn: OpaquePointer) -> Bool {
        PQtransactionStatus(conn) == PQTRANS_IDLE || undoCappedCursorRead(plan, conn: conn)
    }

    private func undoCappedCursorRead(_ plan: LibPQCappedCursorRead.Plan, conn: OpaquePointer) -> Bool {
        guard let result = plan.recovery.withCString({ PQexec(conn, $0) }) else { return false }
        defer { PQclear(result) }
        recordTransactionState(of: conn)
        return PQresultStatus(result) == PGRES_COMMAND_OK
    }

    // MARK: - Pending Results

    // A statement the user did not get to see is worse than a slow one, so a COPY ended by any
    // drain is reported rather than swallowed: `INSERT INTO t VALUES (1); COPY t FROM STDIN` used
    // to come back as "INSERT 0 1" with the COPY discarded.
    private func abandonedCopyError(_ outcome: LibPQDrainOutcome, generation: Int) -> Error? {
        guard let copy = outcome.abandonedCopy else { return nil }
        if cancellationGate.isCancelled(generation) { return CancellationError() }
        return Self.unsupportedCopyError(copy)
    }

    private func abandonedCopyError(
        _ copy: LibPQCopy,
        conn: OpaquePointer,
        cancellingOutput: Bool,
        generation: Int
    ) -> Error {
        _ = finishPendingResults(conn, cancellingOutput: cancellingOutput)
        if cancellationGate.isCancelled(generation) { return CancellationError() }
        return Self.unsupportedCopyError(copy)
    }

    private static func unsupportedCopyError(_ copy: LibPQCopy) -> LibPQPluginError {
        LibPQPluginError(message: copy.direction.unsupportedMessage, sqlState: nil, detail: nil)
    }

    // Reading `COPY TO STDOUT` to its end defeats the row cap the bounded read exists for, so the
    // statement is cancelled first wherever a cancel is safe. Inside a transaction block it is not,
    // because a cancel aborts the transaction the user opened.
    private func cancelsAbandonedOutput(_ conn: OpaquePointer) -> Bool {
        !suppressServerSideCancel && PQtransactionStatus(conn) != PQTRANS_INTRANS
    }

    private func finishPendingResults(
        _ conn: OpaquePointer,
        cancellingOutput: Bool,
        inspecting inspect: (OpaquePointer) -> Void = { _ in }
    ) -> LibPQDrainOutcome {
        let outcome = LibPQCopyState.finishPendingResults(conn, cancellingOutput: cancellingOutput, inspecting: inspect)
        guard let stuck = outcome.stuckInCopy else { return outcome }
        Self.logger.fault(
            "libpq stayed in \(String(describing: stuck.direction), privacy: .public); dropping the connection"
        )
        stateLock.withLock { _hasLostConnection = true }
        disconnect()
        return outcome
    }

    // MARK: - Streaming Query

    private func cancelAndDrain(
        _ conn: OpaquePointer,
        suppressCancel: Bool,
        inspecting inspect: (OpaquePointer) -> Void = { _ in }
    ) -> LibPQDrainOutcome {
        if !suppressCancel {
            let cancelObj = PQgetCancel(conn)
            if let cancelObj {
                var errbuf = [CChar](repeating: 0, count: 256)
                PQcancel(cancelObj, &errbuf, Int32(errbuf.count))
                PQfreeCancel(cancelObj)
            }
        }
        return finishPendingResults(conn, cancellingOutput: false, inspecting: inspect)
    }

    // The abort is polled by the producer rather than acted on from `onTermination`, because both
    // run on one serial queue: a drain enqueued from the handler sits behind the producer and runs
    // only once the whole result has been read, which is no abort at all.
    func streamQuery(
        _ query: String,
        readOnly: LibPQReadOnlyTransaction.Scope? = nil
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let queryToRun = String(query)

        return PluginRowStream.makeBounded { continuation, abort in
            self.queue.async { [self] in
                let handle = connectionHandle

                guard !isShuttingDown, let conn = handle else {
                    continuation.finish(throwing: LibPQPluginError.notConnected)
                    return
                }

                let generation = cancellationGate.beginQuery()
                defer { cancellationGate.endQuery(generation) }
                defer { refreshStandardConformingStrings(from: conn) }

                // The consumer can go away before this block is scheduled, in which case the
                // query is never sent at all.
                guard !abort.isAborted else {
                    continuation.finish()
                    return
                }

                // Read before the query goes out: once it is in flight the status is
                // PQTRANS_ACTIVE, and the transaction this guard exists for is invisible.
                let cancelsOutput = cancelsAbandonedOutput(conn)
                finishAbandonedResults(conn, cancellingOutput: cancelsOutput)
                if let ended = sessionEndedBeforeSending(conn) {
                    continuation.finish(throwing: ended)
                    return
                }

                let stream = StreamRun(
                    query: queryToRun,
                    conn: conn,
                    continuation: continuation,
                    abort: abort,
                    generation: generation,
                    cancelsOutput: cancelsOutput
                )
                do {
                    if let readOnly {
                        // The extended protocol takes one statement, so no `COMMIT; INSERT` can follow the read.
                        try LibPQReadOnlyTransaction.run(
                            state: transactionStateOnQueue().sessionTransactionState,
                            scope: readOnly,
                            send: { try runReadOnlyControl($0, on: conn) }
                        ) {
                            try streamResults(stream, singleStatement: true)
                        }
                    } else {
                        try streamResults(stream, singleStatement: false)
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
        }
    }

    private struct StreamRun {
        let query: String
        let conn: OpaquePointer
        let continuation: AsyncThrowingStream<PluginStreamElement, Error>.Continuation
        let abort: PluginStreamAbort
        let generation: Int
        let cancelsOutput: Bool
    }

    // In row-by-row mode a result with no rows arrives as one zero-row PGRES_TUPLES_OK, which carries the same row
    // description every chunk of rows does.
    static func carriesRowDescription(_ status: ExecStatusType) -> Bool {
        LibPQRowMode.carriesRows(status) || status == PGRES_TUPLES_OK
    }

    func streamHeader(from result: OpaquePointer) -> (header: PluginStreamHeader, columnOids: [UInt32]) {
        let metadata = readColumnMetadata(from: result)
        let header = PluginStreamHeader(
            columns: metadata.columns,
            columnTypeNames: metadata.columnTypeNames,
            estimatedRowCount: nil
        )
        return (header, metadata.columnOids)
    }

    private func streamResults(_ run: StreamRun, singleStatement: Bool) throws {
        let conn = run.conn
        let continuation = run.continuation
        let generation = run.generation
        let cancelsOutput = run.cancelsOutput
        // Inside the user's block a cancel aborts the block, so a savepoint holds the read: a reader that goes away
        // cancels it and rolls back to the savepoint instead of draining the rest of the result. The abandoned read
        // then keeps nothing it did, as a cancelled statement outside a block.
        if !singleStatement { probeSavepointsWhileIdle(conn) }
        if run.abort.isAborted || cancellationGate.isCancelled(generation) { throw CancellationError() }
        let holdsSavepoint = !singleStatement && !cancelsOutput && openStreamSavepoint(for: run.query, conn: conn)
        let suppressCancel = !cancelsOutput && !holdsSavepoint
        if holdsSavepoint, run.abort.isAborted || cancellationGate.isCancelled(generation) {
            if let aborted = endStreamSavepoint(conn, undoing: true) { throw aborted }
            throw CancellationError()
        }

        let sendOk = run.query.withCString { queryPtr in
            singleStatement
                ? PQsendQueryParams(conn, queryPtr, 0, nil, nil, nil, nil, 0)
                : PQsendQuery(conn, queryPtr)
        }

        if sendOk == 0 {
            throw lostConnection(getError(from: conn), on: conn, sent: false)
        }

        if !LibPQRowMode.enter(conn) {
            _ = cancelAndDrain(conn, suppressCancel: suppressCancel)
            if holdsSavepoint, let aborted = endStreamSavepoint(conn, undoing: true) { throw aborted }
            throw LibPQPluginError(message: "Failed to enter row-by-row mode", sqlState: nil, detail: nil)
        }

        var headerSent = false
        var columnOids: [UInt32] = []
        var lastCommandTag: String?
        var batch = PluginRowBatcher()
        let stops = { self.cancellationGate.isCancelled(generation) }

        while let result = PQgetResult(conn) {
            let status = PQresultStatus(result)

            if !headerSent, Self.carriesRowDescription(status) {
                let described = streamHeader(from: result)
                columnOids = described.columnOids
                _ = PluginRowStream.deliverBlocking(.header(described.header), to: continuation, stops: stops)
                headerSent = true
            }

            if LibPQRowMode.carriesRows(status) {
                for rowIndex in 0..<PQntuples(result) {
                    guard batch.append(Self.row(rowIndex, of: result, oids: columnOids)) else { continue }
                    // A reader that left or a Stop is handled just below, so the rest of the chunk is dropped.
                    guard PluginRowStream.deliverBlocking(.rows(batch.rows), to: continuation, stops: stops) else {
                        break
                    }
                    batch.removeAll()
                }
                PQclear(result)

                if run.abort.isAborted || cancellationGate.isCancelled(generation) {
                    _ = cancelAndDrain(conn, suppressCancel: suppressCancel)
                    // A Stop leaves the block aborted, as it does for any statement; only a reader that left is undone.
                    let undoing = !cancellationGate.isCancelled(generation)
                    if holdsSavepoint, let aborted = endStreamSavepoint(conn, undoing: undoing) { throw aborted }
                    throw CancellationError()
                }
            } else if status == PGRES_TUPLES_OK {
                PQclear(result)
                break
            } else if status == PGRES_COMMAND_OK {
                lastCommandTag = getCommandTag(from: result)
                PQclear(result)
                break
            } else if let copy = LibPQCopyState.copy(of: result) {
                PQclear(result)
                throw abandonedCopyError(copy, conn: conn, cancellingOutput: cancelsOutput, generation: generation)
            } else {
                let error = getResultError(from: result)
                PQclear(result)
                _ = finishPendingResults(conn, cancellingOutput: cancelsOutput)
                recordTransactionState(of: conn)
                if cancellationGate.isCancelled(generation) {
                    throw CancellationError()
                }
                throw lostConnection(error, on: conn, sent: true)
            }
        }

        let delivered = batch.isEmpty
            || PluginRowStream.deliverBlocking(.rows(batch.rows), to: continuation, stops: stops)

        let outcome = finishPendingResults(conn, cancellingOutput: cancelsOutput)
        recordTransactionState(of: conn)
        if holdsSavepoint, let aborted = endStreamSavepoint(conn, undoing: false) { throw aborted }
        // The header went out with the first row, so this stream keeps what it said; the lookup is for the results
        // that follow.
        let missing = typeNames.unresolvedOids(in: columnOids)
        if !missing.isEmpty {
            learnTypeNames(for: missing, conn: conn)
        }
        noteCommandTag(lastCommandTag, conn: conn)
        if let abandoned = abandonedCopyError(outcome, generation: generation) {
            throw abandoned
        }
        guard delivered else { throw CancellationError() }
    }

    private static let streamSavepoint = "SAVEPOINT tablepro_stream_read"
    private static let streamSavepointRelease = "RELEASE SAVEPOINT tablepro_stream_read"
    private static let streamSavepointRollback =
        "ROLLBACK TO SAVEPOINT tablepro_stream_read; RELEASE SAVEPOINT tablepro_stream_read"

    // Only one read statement, since rolling back to the savepoint would undo a write, a lock or a second statement.
    // Unpinned connections (Redshift, CockroachDB) never get a driver savepoint inside the user's block.
    private func openStreamSavepoint(for query: String, conn: OpaquePointer) -> Bool {
        guard pinsCatalogSearchPath, !suppressServerSideCancel, takesSavepoints == true,
              PQtransactionStatus(conn) == PQTRANS_INTRANS,
              LibPQCappedCursorRead.cursorBody(of: query) != nil,
              let result = Self.streamSavepoint.withCString({ PQexec(conn, $0) })
        else { return false }
        defer { PQclear(result) }
        recordTransactionState(of: conn)
        guard PQresultStatus(result) == PGRES_COMMAND_OK else {
            takesSavepoints = false
            return false
        }
        return true
    }

    // Undoing rolls back to the savepoint whatever state the cancel left, so an abandoned read keeps nothing. Without
    // it, a read that ended keeps its work and one a failure aborted stays aborted. The error is a release or rollback
    // the server refused, which leaves the user's block aborted: a late cancel can land on it, and the block's state
    // is reported then rather than found by the next statement.
    private func endStreamSavepoint(_ conn: OpaquePointer, undoing: Bool) -> LibPQPluginError? {
        let status = PQtransactionStatus(conn)
        let statement: String
        if undoing, status == PQTRANS_INTRANS || status == PQTRANS_INERROR {
            statement = Self.streamSavepointRollback
        } else if status == PQTRANS_INTRANS {
            statement = Self.streamSavepointRelease
        } else {
            return nil
        }
        guard let result = statement.withCString({ PQexec(conn, $0) }) else { return getError(from: conn) }
        defer { PQclear(result) }
        recordTransactionState(of: conn)
        guard PQresultStatus(result) != PGRES_COMMAND_OK else { return nil }
        let refused = getResultError(from: result)
        Self.logger.error("A stream savepoint was refused, so the transaction block is aborted")
        return refused
    }

    // MARK: - Private Helpers

    var hasLostConnection: Bool {
        stateLock.withLock { _hasLostConnection }
    }

    private var lastTransactionState: LibPQTransactionState {
        stateLock.withLock { _lastTransactionState }
    }

    private var sessionEndingMessage: LibPQPluginError? {
        stateLock.withLock { serverMessages }?.takeUnretainedValue().sessionEndingMessage
    }

    private func recordTransactionState(of conn: OpaquePointer) {
        guard PQstatus(conn) == CONNECTION_OK else { return }
        let state = Self.transactionState(PQtransactionStatus(conn))
        stateLock.withLock { _lastTransactionState = state }
    }

    private func sessionEndedBeforeSending(_ conn: OpaquePointer) -> LibPQConnectionLostError? {
        recordTransactionState(of: conn)
        // All three calls earn their place, measured against a terminated backend on 9.1.24 and
        // 17.11. One `PQconsumeInput` leaves the status `CONNECTION_OK`, so a single read never
        // sees the loss; the second one turns it `CONNECTION_BAD`. `PQisBusy` never moves the
        // status, but it is what parses the buffered message: without it every closed-session
        // case loses the server's FATAL and its SQLSTATE and reports libpq's own "server closed
        // the connection unexpectedly" instead.
        if PQstatus(conn) == CONNECTION_OK {
            _ = PQconsumeInput(conn)
            _ = PQisBusy(conn)
            _ = PQconsumeInput(conn)
        }
        guard PQstatus(conn) == CONNECTION_BAD else {
            stateLock.withLock { serverMessages }?.takeUnretainedValue().clearIfHealthy()
            return nil
        }
        let serverMessage = sessionEndingMessage
        let loss = LibPQConnectionLoss(sent: false, recordedState: lastTransactionState)
        stateLock.withLock { _hasLostConnection = true }
        Self.logger.info("Server closed the session before a statement was sent")
        return LibPQConnectionLostError(loss: loss, underlying: serverMessage ?? getError(from: conn))
    }

    private func lostConnection(_ error: LibPQPluginError, on conn: OpaquePointer, sent: Bool) -> Error {
        guard PQstatus(conn) == CONNECTION_BAD else { return error }
        let loss = LibPQConnectionLoss(sent: sent, recordedState: lastTransactionState)
        stateLock.withLock {
            if sent { _lastTransactionState = .unknown }
            _hasLostConnection = true
        }
        let phase = sent ? "while a statement was running" : "while sending a statement"
        Self.logger.warning("Connection lost \(phase, privacy: .public)")
        return LibPQConnectionLostError(loss: loss, underlying: sessionEndingMessage ?? error)
    }

    private static func transactionState(_ status: PGTransactionStatusType) -> LibPQTransactionState {
        switch status {
        case PQTRANS_IDLE: return .idle
        case PQTRANS_ACTIVE: return .active
        case PQTRANS_INTRANS: return .inTransaction
        case PQTRANS_INERROR: return .inError
        default: return .unknown
        }
    }

    private func getError(from conn: OpaquePointer) -> LibPQPluginError {
        var message = "Unknown error"
        if let msgPtr = PQerrorMessage(conn) {
            message = String(cString: msgPtr).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        return LibPQPluginError(message: message, sqlState: nil, detail: nil)
    }
}

extension LibPQPluginConnection {
    func observeServerNotices(_ observer: (@Sendable (LibPQServerNotice) -> Void)?) {
        let sink = stateLock.withLock { serverMessages?.takeUnretainedValue() }
        sink?.observeNotices(observer)
    }

    func takeServerOutput() -> PluginServerOutput {
        guard let sink = stateLock.withLock({ serverMessages?.takeUnretainedValue() }) else { return .none }
        return sink.takeOutput()
    }

    // Notices from a result an earlier statement left unread would otherwise show as this statement's output.
    private func finishAbandonedResults(_ conn: OpaquePointer, cancellingOutput: Bool) {
        guard let sink = stateLock.withLock({ serverMessages?.takeUnretainedValue() }) else {
            _ = finishPendingResults(conn, cancellingOutput: cancellingOutput)
            return
        }
        sink.discardingOutput { _ = finishPendingResults(conn, cancellingOutput: cancellingOutput) }
    }

    // A debug session runs with no statement timeout, so a call blocked on a server that stopped answering would
    // otherwise keep the socket, and the PQfinish queued behind it, for as long as TCP keeps the connection open.
    func interruptBlockedCallOnDisconnect() {
        stateLock.withLock { _interruptsBlockedCallOnDisconnect = true }
    }

    // Leaves the cancellation gate alone, so the server's reply decides how the call ended: a cancel that lands
    // after a routine returned must not turn its committed result into a cancellation.
    func requestServerCancelKeepingReply() {
        requestServerCancelOnCurrentConnection()
    }
}

// MARK: - Bounded Read-Only Read

// Outside the class body, which is at its length limit. An extension in this file still reaches its private members.
extension LibPQPluginConnection {
    // The call waits for it, unlike the queued requests: PQcancel returns once the server has the request, so it
    // cannot reach a statement the call sends later. PQcancel has no timeout of its own, so the wait ends at the
    // connect timeout or a disconnect.
    fileprivate func sendServerCancelAndWait(on connection: OpaquePointer) {
        guard !suppressServerSideCancel, let cancelObject = PQgetCancel(connection) else { return }
        let request = LibPQCancelRequest(cancelObject)
        let delivered = DispatchSemaphore(value: 0)
        Self.cancellationQueue.async {
            request.perform()
            delivered.signal()
        }
        let deadline = DispatchTime.now() + .milliseconds(connectTimeout.milliseconds)
        while delivered.wait(timeout: .now() + .milliseconds(100)) == .timedOut {
            guard !isShuttingDown, DispatchTime.now() < deadline else { return }
        }
    }

    // `executeReadOnlyStatement` bounded at the source: the statement stops at `bound`, so no more than that is ever
    // held. Stopping ends only the read-only transaction this opened. Unknown column types are looked up after its
    // ROLLBACK, since a cancel can leave it aborted.
    func boundedReadOnlyStatement(
        _ statement: String,
        parameters: [PluginCellValue]?,
        bound: LibPQReadBound,
        scope: LibPQReadOnlyTransaction.Scope,
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> LibPQPluginQueryResult {
        let statementToRun = String(statement)
        let params = parameters ?? []

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown, let conn = connectionHandle else { throw LibPQPluginError.notConnected }
            if let ended = sessionEndedBeforeSending(conn) { throw ended }
            let read = try LibPQReadOnlyTransaction.run(
                state: transactionStateOnQueue().sessionTransactionState,
                scope: scope,
                send: { try runReadOnlyControl($0, on: conn) }
            ) {
                if suppressServerSideCancel,
                   let cursorRead = try admitting(ticket, {
                       try cursorBoundedReadSync(statementToRun, parameters: params, bound: bound, conn: conn)
                   }) {
                    return cursorRead
                }
                // A DECLARE the server refused ran nothing, so the plain read is still the user's statement and takes
                // the same ticket: a Stop during the savepoint rollback holds it back.
                return try admitting(ticket) {
                    try boundedReadSync(statementToRun, parameters: params, bound: bound, conn: conn)
                }
            }
            let metadata = read.metadata.map { resolvingUnknownTypes($0, conn: conn) }
            var result = PostGISTypes.rendering(
                LibPQPluginQueryResult(
                    columns: metadata?.columns ?? [],
                    columnOids: metadata?.columnOids ?? [],
                    columnTypeNames: metadata?.columnTypeNames ?? [],
                    rows: read.rows,
                    affectedRows: read.affectedRows,
                    commandTag: read.commandTag,
                    isTruncated: read.isTruncated,
                    firstRowTime: read.firstRowTime
                ),
                types: typeNames.postgisTypes
            )
            result.columnSources = read.columnSources
            return result
        }
    }

    private struct BoundedRead {
        var metadata: ColumnMetadata?
        var columnSources: [PostgreSQLColumnOrigins.Source?] = []
        var rows: [[PluginCellValue]] = []
        var affectedRows = 0
        var commandTag: String?
        var isTruncated = false
        var firstRowTime: TimeInterval?
    }

    // Runs inside the read-only transaction `boundedReadOnlyStatement` opened. The session reports a block open, but
    // the block is this read's own and ends in ROLLBACK, so the server is cancelled wherever it takes a cancel, which
    // `cancelsAbandonedOutput` would refuse inside a block the user opened. A server that takes none reaches this only
    // for a statement no cursor can hold or whose DECLARE it refused, and its rest is drained. The column sources come
    // from the first row description, as every chunk of rows carries one.
    private func boundedReadSync(
        _ query: String,
        parameters: [PluginCellValue],
        bound: LibPQReadBound,
        conn: OpaquePointer
    ) throws -> BoundedRead {
        let generation = try beginGeneration()
        defer { cancellationGate.endQuery(generation) }
        defer { refreshStandardConformingStrings(from: conn) }

        let sentAt = Date()
        let suppressCancel = suppressServerSideCancel
        let localQuery = String(query)
        let sent: Int32 = try LibPQParameterBuffers.with(parameters) { values, lengths, formats in
            if let ended = sessionEndedBeforeSending(conn) { throw ended }
            return localQuery.withCString { queryPtr in
                PQsendQueryParams(conn, queryPtr, Int32(parameters.count), nil, values, lengths, formats, 0)
            }
        }
        guard sent != 0 else {
            throw lostConnection(getError(from: conn), on: conn, sent: false)
        }
        guard LibPQRowMode.enter(conn, chunked: bound.byteLimit == nil) else {
            _ = cancelAndDrain(conn, suppressCancel: suppressCancel)
            recordTransactionState(of: conn)
            throw LibPQPluginError(message: "Failed to enter row-by-row mode", sqlState: nil, detail: nil)
        }

        var read = BoundedRead()
        read.rows.reserveCapacity(min(bound.rowCap, 10_000))
        var bytes = 0
        var stopped = false
        var failedStatement: LibPQPluginError?
        var pendingError: Error?

        while let result = PQgetResult(conn) {
            let status = PQresultStatus(result)
            if read.firstRowTime == nil { read.firstRowTime = Date().timeIntervalSince(sentAt) }
            if read.metadata == nil, Self.carriesRowDescription(status) {
                read.metadata = readColumnMetadata(from: result)
                read.columnSources = PostgreSQLColumnOrigins.sources(of: result)
            }

            if LibPQRowMode.carriesRows(status) {
                let oids = read.metadata?.columnOids ?? []
                for rowIndex in 0..<PQntuples(result) where !stopped {
                    let row = Self.row(rowIndex, of: result, oids: oids)
                    bytes += LibPQReadBound.byteCount(of: row)
                    read.rows.append(row)
                    stopped = bound.isReached(rows: read.rows.count, bytes: bytes)
                }
                PQclear(result)

                if cancellationGate.isCancelled(generation) {
                    _ = cancelAndDrain(conn, suppressCancel: suppressCancel)
                    recordTransactionState(of: conn)
                    throw CancellationError()
                }
                if stopped { break }
                continue
            }

            if status == PGRES_TUPLES_OK {
                PQclear(result)
                continue
            }

            if status == PGRES_COMMAND_OK {
                read.affectedRows = getAffectedRows(from: result)
                read.commandTag = getCommandTag(from: result)
                PQclear(result)
                continue
            }

            if let copy = LibPQCopyState.copy(of: result) {
                pendingError = Self.unsupportedCopyError(copy)
                PQclear(result)
                break
            }

            failedStatement = getResultError(from: result)
            PQclear(result)
            break
        }

        let outcome = stopped
            ? cancelAndDrain(conn, suppressCancel: suppressCancel)
            : finishPendingResults(conn, cancellingOutput: !suppressCancel)
        recordTransactionState(of: conn)

        if let failedStatement {
            if cancellationGate.isCancelled(generation) { throw CancellationError() }
            throw lostConnection(failedStatement, on: conn, sent: true)
        }
        if let pendingError {
            if cancellationGate.isCancelled(generation) { throw CancellationError() }
            throw pendingError
        }
        if cancellationGate.isCancelled(generation) { throw CancellationError() }
        if let abandoned = abandonedCopyError(outcome, generation: generation) { throw abandoned }

        read.isTruncated = stopped
        read.rows = bound.kept(read.rows)
        return read
    }

    // A server that takes no cancel (PGlite has one connection) would make `boundedReadSync` read every row after the
    // stop. There the statement goes through `LibPQBoundedCursor` and is fetched a batch at a time, so no row past the
    // stop is produced. A savepoint holds the DECLARE: a refused one is undone, and nil sends the statement the plain
    // way, which reports its own error in the user's text.
    private func cursorBoundedReadSync(
        _ query: String,
        parameters: [PluginCellValue],
        bound: LibPQReadBound,
        conn: OpaquePointer
    ) throws -> BoundedRead? {
        guard bound.rowCap < Int(Int32.max), let body = LibPQCappedCursorRead.cursorBody(of: query) else { return nil }
        let generation = try beginGeneration()
        defer { cancellationGate.endQuery(generation) }
        defer { refreshStandardConformingStrings(from: conn) }
        let sentAt = Date()

        try runReadOnlyControl(LibPQBoundedCursor.savepoint, on: conn)
        if cancellationGate.isCancelled(generation) { throw CancellationError() }
        let declaration = LibPQBoundedCursor.declaration(of: body)
        let declared: OpaquePointer? = try LibPQParameterBuffers.with(parameters) { values, lengths, formats in
            declaration.withCString { PQexecParams(conn, $0, Int32(parameters.count), nil, values, lengths, formats, 0) }
        }
        guard let declared else { throw lostConnection(getError(from: conn), on: conn, sent: true) }
        let refused = PQresultStatus(declared) == PGRES_COMMAND_OK ? nil : getResultError(from: declared)
        PQclear(declared)
        recordTransactionState(of: conn)
        if let refused {
            guard PQstatus(conn) == CONNECTION_OK else { throw lostConnection(refused, on: conn, sent: true) }
            try runReadOnlyControl(LibPQBoundedCursor.savepointRollback, on: conn)
            if cancellationGate.isCancelled(generation) { throw CancellationError() }
            return nil
        }

        var read = BoundedRead()
        var bytes = 0
        while true {
            let count = bound.nextFetchCount(rows: read.rows.count, bytes: bytes)
            let batch = try fetchCursorBatch(
                count: count, bound: bound, read: &read, bytes: &bytes, sentAt: sentAt, generation: generation, conn: conn
            )
            if cancellationGate.isCancelled(generation) { throw CancellationError() }
            if batch.stopped {
                read.isTruncated = true
                break
            }
            if batch.received < count { break }
        }
        read.rows = bound.kept(read.rows)
        return read
    }

    // One FETCH read row by row. A stop inside it drains only the rest of this batch, since the server takes no
    // cancel; the cursor keeps everything after it unproduced.
    private func fetchCursorBatch(
        count: Int,
        bound: LibPQReadBound,
        read: inout BoundedRead,
        bytes: inout Int,
        sentAt: Date,
        generation: Int,
        conn: OpaquePointer
    ) throws -> (received: Int, stopped: Bool) {
        let sendOk = LibPQBoundedCursor.fetch(count).withCString { PQsendQuery(conn, $0) }
        guard sendOk != 0 else { throw lostConnection(getError(from: conn), on: conn, sent: false) }
        guard LibPQRowMode.enter(conn, chunked: bound.byteLimit == nil) else {
            _ = finishPendingResults(conn, cancellingOutput: false)
            recordTransactionState(of: conn)
            throw LibPQPluginError(message: "Failed to enter row-by-row mode", sqlState: nil, detail: nil)
        }

        var received = 0
        var stopped = false
        var failure: LibPQPluginError?
        while let result = PQgetResult(conn) {
            let status = PQresultStatus(result)
            if read.firstRowTime == nil { read.firstRowTime = Date().timeIntervalSince(sentAt) }
            if read.metadata == nil, Self.carriesRowDescription(status) {
                read.metadata = readColumnMetadata(from: result)
                read.columnSources = PostgreSQLColumnOrigins.sources(of: result)
            }
            if LibPQRowMode.carriesRows(status) {
                let oids = read.metadata?.columnOids ?? []
                for rowIndex in 0..<PQntuples(result) where !stopped {
                    let row = Self.row(rowIndex, of: result, oids: oids)
                    received += 1
                    bytes += LibPQReadBound.byteCount(of: row)
                    read.rows.append(row)
                    stopped = bound.isReached(rows: read.rows.count, bytes: bytes)
                }
                PQclear(result)
                if stopped || cancellationGate.isCancelled(generation) { break }
                continue
            }
            if status != PGRES_TUPLES_OK, status != PGRES_COMMAND_OK { failure = getResultError(from: result) }
            PQclear(result)
            if failure != nil { break }
        }
        _ = finishPendingResults(conn, cancellingOutput: false)
        recordTransactionState(of: conn)
        if let failure { throw lostConnection(failure, on: conn, sent: true) }
        return (received, stopped)
    }
}

// MARK: - Row-By-Row Read

// Outside the class body, which is at its length limit. libpq hands the rows over a chunk at a time, so an uncapped result
// is never held twice, once in libpq's buffer and once decoded.
extension LibPQPluginConnection {
    private struct RowByRowRead {
        var metadata: ColumnMetadata?
        var columnSources: [PostgreSQLColumnOrigins.Source?] = []
        var rows: [[PluginCellValue]] = []
        var rowCount = 0
        var affectedRows = 0
        var commandTag: String?
        var firstRowTime: TimeInterval?
    }

    // Every row counts toward the affected rows, and the ones past `keeping` are read and dropped without decoding: a
    // cancel would stop an `INSERT ... RETURNING` part way.
    fileprivate func rowByRowReadSync(
        _ query: String,
        parameters: [PluginCellValue],
        keeping: Int = PluginRowLimits.emergencyMax,
        probesBeforeBlock: Bool = false
    ) throws -> LibPQPluginQueryResult {
        guard !isShuttingDown, let conn = connectionHandle else { throw LibPQPluginError.notConnected }

        let generation = try beginGeneration()
        defer { cancellationGate.endQuery(generation) }
        defer { refreshStandardConformingStrings(from: conn) }

        let sentAt = Date()
        let cancelsOutput = cancelsAbandonedOutput(conn)
        finishAbandonedResults(conn, cancellingOutput: cancelsOutput)
        if probesBeforeBlock { try probeSavepointsBeforeBlock(opening: query, conn: conn, generation: generation) }
        let sent: Int32 = try LibPQParameterBuffers.with(parameters) { values, lengths, formats in
            if let ended = sessionEndedBeforeSending(conn) { throw ended }
            return query.withCString { queryPtr in
                PQsendQueryParams(conn, queryPtr, Int32(parameters.count), nil, values, lengths, formats, 0)
            }
        }
        guard sent != 0 else { throw lostConnection(getError(from: conn), on: conn, sent: false) }
        guard LibPQRowMode.enter(conn) else {
            _ = cancelAndDrain(conn, suppressCancel: !cancelsOutput)
            recordTransactionState(of: conn)
            throw LibPQPluginError(message: "Failed to enter row-by-row mode", sqlState: nil, detail: nil)
        }

        var read = RowByRowRead()
        let maxRows = max(keeping, 0)
        var failure: LibPQPluginError?

        while let result = PQgetResult(conn) {
            let status = PQresultStatus(result)
            if read.firstRowTime == nil { read.firstRowTime = Date().timeIntervalSince(sentAt) }
            if read.metadata == nil, Self.carriesRowDescription(status) {
                read.metadata = readColumnMetadata(from: result)
                read.columnSources = PostgreSQLColumnOrigins.sources(of: result)
            }

            if LibPQRowMode.carriesRows(status) {
                let oids = read.metadata?.columnOids ?? []
                for rowIndex in 0..<PQntuples(result) {
                    read.rowCount += 1
                    if read.rowCount <= maxRows { read.rows.append(Self.row(rowIndex, of: result, oids: oids)) }
                }
                PQclear(result)
                // Stop already sent the server its cancel, and a second one could land on the next statement.
                if cancellationGate.isCancelled(generation) {
                    _ = finishPendingResults(conn, cancellingOutput: false)
                    recordTransactionState(of: conn)
                    throw CancellationError()
                }
            } else if status == PGRES_TUPLES_OK {
                read.commandTag = getCommandTag(from: result)
                PQclear(result)
            } else if status == PGRES_COMMAND_OK {
                read.affectedRows = getAffectedRows(from: result)
                read.commandTag = getCommandTag(from: result)
                PQclear(result)
            } else if let copy = LibPQCopyState.copy(of: result) {
                PQclear(result)
                let error = abandonedCopyError(copy, conn: conn, cancellingOutput: cancelsOutput, generation: generation)
                recordTransactionState(of: conn)
                throw error
            } else {
                failure = getResultError(from: result)
                PQclear(result)
                break
            }
        }

        _ = finishPendingResults(conn, cancellingOutput: cancelsOutput)
        recordTransactionState(of: conn)
        if let failure {
            if cancellationGate.isCancelled(generation) { throw CancellationError() }
            throw lostConnection(failure, on: conn, sent: true)
        }
        // A Stop that arrived after the server finished changes nothing: the write it answered is committed.
        return finishedRead(read, maxRows: maxRows, conn: conn)
    }

    private func finishedRead(_ read: RowByRowRead, maxRows: Int, conn: OpaquePointer) -> LibPQPluginQueryResult {
        guard let rawMetadata = read.metadata else {
            noteCommandTag(read.commandTag, conn: conn)
            return LibPQPluginQueryResult(
                columns: [],
                columnOids: [],
                columnTypeNames: [],
                rows: [],
                affectedRows: read.affectedRows,
                commandTag: read.commandTag,
                isTruncated: false,
                firstRowTime: read.firstRowTime
            )
        }
        if read.rowCount > maxRows, maxRows == PluginRowLimits.emergencyMax {
            Self.logger.warning("Result set truncated at \(maxRows) rows")
        }
        let metadata = resolvingUnknownTypes(rawMetadata, conn: conn)
        var rendered = PostGISTypes.rendering(
            LibPQPluginQueryResult(
                columns: metadata.columns,
                columnOids: metadata.columnOids,
                columnTypeNames: metadata.columnTypeNames,
                rows: read.rows,
                affectedRows: read.rowCount,
                commandTag: read.commandTag,
                isTruncated: read.rowCount > maxRows,
                firstRowTime: read.firstRowTime
            ),
            types: typeNames.postgisTypes
        )
        rendered.columnSources = read.columnSources
        return rendered
    }
}

// MARK: - Statement Batches

extension LibPQPluginConnection {
    fileprivate func executeStatementsSync(_ statements: String) throws -> [Result<LibPQPluginQueryResult, Error>] {
        guard !isShuttingDown, let conn = connectionHandle else { throw LibPQPluginError.notConnected }

        let generation = try beginGeneration()
        defer { cancellationGate.endQuery(generation) }
        defer { refreshStandardConformingStrings(from: conn) }

        let cancelsOutput = cancelsAbandonedOutput(conn)
        finishAbandonedResults(conn, cancellingOutput: cancelsOutput)
        if let ended = sessionEndedBeforeSending(conn) { throw ended }
        guard statements.withCString({ PQsendQuery(conn, $0) }) != 0 else {
            throw lostConnection(getError(from: conn), on: conn, sent: false)
        }

        var results: [OpaquePointer] = []
        while let result = PQgetResult(conn) { results.append(result) }
        recordTransactionState(of: conn)
        guard !results.isEmpty else { throw lostConnection(getError(from: conn), on: conn, sent: true) }
        if cancellationGate.isCancelled(generation) {
            results.forEach { PQclear($0) }
            throw CancellationError()
        }
        return results.map { result in
            Result {
                try queryResult(
                    from: result,
                    connection: conn,
                    generation: generation,
                    cancelsOutput: cancelsOutput,
                    allowsSideQueries: false
                )
            }
        }
    }

    // Inside the user's block a savepoint keeps the `SET LOCAL` and any failure to this batch. A failed read ends the
    // Query, so the rollback goes in one of its own.
    fileprivate func executeStatementsInUserBlockSync(
        _ statements: String
    ) throws -> [Result<LibPQPluginQueryResult, Error>] {
        let results: [Result<LibPQPluginQueryResult, Error>]
        do {
            results = try executeStatementsSync(Self.scopedReadSavepoint + "\n;\n" + statements)
        } catch {
            _ = try? executeQuerySync(Self.scopedReadRollback)
            throw error
        }
        _ = try executeQuerySync(Self.scopedReadRollback)
        return Array(results.dropFirst())
    }
}

// MARK: - Statement Pipelines

extension LibPQPluginConnection {
    private static let pipelineWaitMicroseconds: Int64 = 100_000

    // Inside a transaction block only: there an error aborts every statement after it until the Sync, as a caller
    // stopping at the failure would. Outside one the pipeline is one implicit transaction, and a failure would roll
    // back statements that, sent alone, commit. Nil also when libpq will not enter pipeline mode.
    func executePipeline(
        _ statements: [LibPQPipelineStatement],
        ticket: PluginStatementTickets.Ticket? = nil
    ) async throws -> [PluginBatchStatementOutcome]? {
        try await pluginDispatchAsync(on: queue) { [self] () throws -> [PluginBatchStatementOutcome]? in
            guard !isShuttingDown, let conn = connectionHandle else { throw LibPQPluginError.notConnected }
            guard activeConnectDeadline == nil, !statements.isEmpty, transactionStateOnQueue() == .inTransaction else {
                return nil
            }
            return try admitting(ticket) { try pipelineSync(statements, conn: conn) }
        }
    }

    fileprivate func pipelineSync(
        _ statements: [LibPQPipelineStatement],
        conn: OpaquePointer
    ) throws -> [PluginBatchStatementOutcome]? {
        let generation = try beginGeneration()
        defer { cancellationGate.endQuery(generation) }
        defer { refreshStandardConformingStrings(from: conn) }

        finishAbandonedResults(conn, cancellingOutput: cancelsAbandonedOutput(conn))
        if let ended = sessionEndedBeforeSending(conn) { return [.failed(ended)] }
        guard PQenterPipelineMode(conn) == 1 else { return nil }
        // Non-blocking sends, with replies read between them: a server whose output nobody reads stops reading.
        guard PQsetnonblocking(conn, 1) == 0 else {
            _ = PQexitPipelineMode(conn)
            return nil
        }

        var tally = LibPQPipelineTally(total: statements.count, startedAt: Date())
        var cutShort: (any Error)?
        var sending = true
        for statement in statements where sending {
            // Stop holds back what is not sent yet; the statement it lands on fails with the cancel.
            if cancellationGate.isCancelled(generation) {
                cutShort = CancellationError()
                break
            }
            let sent: Int32
            do {
                sent = try LibPQParameterBuffers.with(statement.parameters) { values, lengths, formats in
                    statement.query.withCString { queryPtr in
                        PQsendQueryParams(conn, queryPtr, Int32(statement.parameters.count), nil, values, lengths, formats, 0)
                    }
                }
            } catch {
                // The pipeline is already open, so it still gets its Sync.
                cutShort = error
                break
            }
            guard sent != 0 else {
                cutShort = getError(from: conn)
                break
            }
            tally.sent += 1
            readsRowByRow(conn)
            sending = flushPipeline(conn, tally: &tally, generation: generation)
        }
        // Without its Sync the server holds every reply, so a read would wait for ever.
        let synced = sending && PQsendPipelineSync(conn) == 1 && flushPipeline(conn, tally: &tally, generation: generation)
        if synced, PQsetnonblocking(conn, 0) == 0 {
            while PQstatus(conn) == CONNECTION_OK, !tally.isComplete {
                guard let result = PQgetResult(conn) else {
                    guard tally.endStatement() else { break }
                    readsRowByRow(conn)
                    continue
                }
                take(result, into: &tally, conn: conn, generation: generation)
            }
        }
        recordTransactionState(of: conn)

        if PQstatus(conn) != CONNECTION_OK || !tally.isComplete {
            let reason = (cutShort as? LibPQPluginError) ?? getError(from: conn)
            if PQstatus(conn) == CONNECTION_OK {
                // Its replies can no longer be told apart, so the session is not used again.
                Self.logger.fault("A statement pipeline ended before its Sync; dropping the connection")
                let loss = LibPQConnectionLoss(sent: true, recordedState: lastTransactionState)
                stateLock.withLock {
                    _lastTransactionState = .unknown
                    _hasLostConnection = true
                }
                disconnect()
                cutShort = LibPQConnectionLostError(loss: loss, underlying: reason)
            } else {
                cutShort = lostConnection(reason, on: conn, sent: true)
            }
        } else if PQexitPipelineMode(conn) != 1 {
            Self.logger.fault("libpq stayed in pipeline mode; dropping the connection")
            stateLock.withLock { _hasLostConnection = true }
            disconnect()
        } else {
            for tag in Set(tally.commandTags) { noteCommandTag(tag, conn: conn) }
        }
        return tally.outcomes(cutShort: cutShort)
    }

    // False once the connection fails. Each wait also reads, so the server's replies never back up behind ours.
    private func flushPipeline(_ conn: OpaquePointer, tally: inout LibPQPipelineTally, generation: Int) -> Bool {
        while true {
            let flushed = PQflush(conn)
            if flushed == 0 { return true }
            guard flushed == 1, !isShuttingDown else { return false }
            let socket = PQsocket(conn)
            guard socket >= 0 else { return false }
            let deadline = pg_usec_time_t(Int64(PQgetCurrentTimeUSec()) + Self.pipelineWaitMicroseconds)
            guard PQsocketPoll(socket, 1, 1, deadline) >= 0 || errno == EINTR else { return false }
            guard PQconsumeInput(conn) == 1 else { return false }
            while tally.awaitsStatement, PQisBusy(conn) == 0 {
                guard let result = PQgetResult(conn) else {
                    guard tally.endStatement() else { return false }
                    readsRowByRow(conn)
                    continue
                }
                take(result, into: &tally, conn: conn, generation: generation)
            }
        }
    }

    // For the statement whose replies come next, before any of them is read; libpq refuses once one has been, and an
    // aborted statement has none to read.
    private func readsRowByRow(_ conn: OpaquePointer) {
        _ = LibPQRowMode.enter(conn)
    }

    private func take(_ result: OpaquePointer, into tally: inout LibPQPipelineTally, conn: OpaquePointer, generation: Int) {
        defer { PQclear(result) }
        let status = PQresultStatus(result)
        switch status {
        case PGRES_SINGLE_TUPLE, PGRES_TUPLES_CHUNK:
            tally.takeRows(Int(PQntuples(result)))
        case PGRES_PIPELINE_SYNC:
            tally.takeSync()
        case PGRES_PIPELINE_ABORTED:
            tally.take(.aborted)
        case PGRES_COMMAND_OK:
            tally.take(.completed(rowsAffected: getAffectedRows(from: result), commandTag: getCommandTag(from: result)))
        case PGRES_TUPLES_OK:
            tally.take(.completed(rowsAffected: Int(PQntuples(result)), commandTag: getCommandTag(from: result)))
        default:
            let error = getResultError(from: result)
            if cancellationGate.isCancelled(generation) {
                tally.take(.failed(CancellationError()))
            } else {
                tally.take(.failed(lostConnection(error, on: conn, sent: true)))
            }
        }
    }
}

// MARK: - Column-Batch Sink Read

// The sink twin of the row-by-row read (#4523): each user SELECT's cells go straight from libpq's buffer into the core
// store, with no `[[PluginCellValue]]`. Row-mode, cap, cancellation and PostGIS rendering match `rowByRowReadSync`.
extension LibPQPluginConnection {
    func executeSingleStatement(
        _ query: String,
        keeping: Int = PluginRowLimits.emergencyMax,
        probesBeforeBlock: Bool = false,
        ticket: PluginStatementTickets.Ticket? = nil,
        into sink: PluginColumnBatchSink
    ) async throws -> LibPQSinkedReadOutcome {
        let queryToRun = String(query)

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw LibPQPluginError.notConnected }
            return try admitting(ticket) {
                try rowByRowReadSync(
                    queryToRun, parameters: [], keeping: keeping, probesBeforeBlock: probesBeforeBlock, into: sink
                )
            }
        }
    }

    func executeParameterizedQuery(
        _ query: String,
        parameters: [PluginCellValue],
        keeping: Int = PluginRowLimits.emergencyMax,
        ticket: PluginStatementTickets.Ticket? = nil,
        into sink: PluginColumnBatchSink
    ) async throws -> LibPQSinkedReadOutcome {
        let queryToRun = String(query)
        let params = parameters

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else { throw LibPQPluginError.notConnected }
            return try admitting(ticket) {
                try rowByRowReadSync(queryToRun, parameters: params, keeping: keeping, into: sink)
            }
        }
    }

    // Read-only has no byte or row bound here: a bounded read-only read goes through the cursor, which the sink path does
    // not twin. No params reads with an empty bind list, as `executeQuerySync(singleStatement:)` does.
    func executeReadOnlyStatement(
        _ statement: String,
        parameters: [PluginCellValue]?,
        scope: LibPQReadOnlyTransaction.Scope,
        ticket: PluginStatementTickets.Ticket? = nil,
        into sink: PluginColumnBatchSink
    ) async throws -> LibPQSinkedReadOutcome {
        let statementToRun = String(statement)
        let params = parameters

        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown, let conn = connectionHandle else { throw LibPQPluginError.notConnected }
            if let ended = sessionEndedBeforeSending(conn) { throw ended }
            return try admitting(ticket) {
                try LibPQReadOnlyTransaction.run(
                    state: transactionStateOnQueue().sessionTransactionState,
                    scope: scope,
                    send: { try runReadOnlyControl($0, on: conn) }
                ) {
                    try rowByRowReadSync(statementToRun, parameters: params ?? [], into: sink)
                }
            }
        }
    }

    private struct SinkRead {
        var metadata: ColumnMetadata?
        var columnSources: [PostgreSQLColumnOrigins.Source?] = []
        var geometry: [Int: String] = [:]
        var began = false
        var rowCount = 0
        var affectedRows = 0
        var commandTag: String?
        var firstRowTime: TimeInterval?
    }

    // The sink twin of `rowByRowReadSync`: the same send, row-mode, cap and Stop, each cell written into the sink from
    // libpq's buffer. The driver owns truncation, so `endRow` / `endBatch` returns are ignored.
    fileprivate func rowByRowReadSync(
        _ query: String,
        parameters: [PluginCellValue],
        keeping: Int = PluginRowLimits.emergencyMax,
        probesBeforeBlock: Bool = false,
        into sink: PluginColumnBatchSink
    ) throws -> LibPQSinkedReadOutcome {
        guard !isShuttingDown, let conn = connectionHandle else { throw LibPQPluginError.notConnected }

        let generation = try beginGeneration()
        defer { cancellationGate.endQuery(generation) }
        defer { refreshStandardConformingStrings(from: conn) }

        let sentAt = Date()
        let cancelsOutput = cancelsAbandonedOutput(conn)
        finishAbandonedResults(conn, cancellingOutput: cancelsOutput)
        if probesBeforeBlock { try probeSavepointsBeforeBlock(opening: query, conn: conn, generation: generation) }
        let sent: Int32 = try LibPQParameterBuffers.with(parameters) { values, lengths, formats in
            if let ended = sessionEndedBeforeSending(conn) { throw ended }
            return query.withCString { queryPtr in
                PQsendQueryParams(conn, queryPtr, Int32(parameters.count), nil, values, lengths, formats, 0)
            }
        }
        guard sent != 0 else { throw lostConnection(getError(from: conn), on: conn, sent: false) }
        guard LibPQRowMode.enter(conn) else {
            _ = cancelAndDrain(conn, suppressCancel: !cancelsOutput)
            recordTransactionState(of: conn)
            throw LibPQPluginError(message: "Failed to enter row-by-row mode", sqlState: nil, detail: nil)
        }

        var state = SinkRead()
        let maxRows = max(keeping, 0)
        var failure: LibPQPluginError?

        while let result = PQgetResult(conn) {
            let status = PQresultStatus(result)
            if state.firstRowTime == nil { state.firstRowTime = Date().timeIntervalSince(sentAt) }
            if state.metadata == nil, Self.carriesRowDescription(status) {
                let metadata = readColumnMetadata(from: result)
                state.metadata = metadata
                state.columnSources = PostgreSQLColumnOrigins.sources(of: result)
                state.geometry = geometryColumns(oids: metadata.columnOids)
                // Begin with the raw type names geometry-adjusted; unknown oids are resolved only after the drain, so a
                // type created since connect shows its begin-time name in the store header. Cells stay byte-identical.
                sink.begin(
                    columns: metadata.columns,
                    columnTypeNames: Self.geometryAdjusted(metadata.columnTypeNames, geometry: state.geometry),
                    columnKinds: nil
                )
                state.began = true
            }

            if LibPQRowMode.carriesRows(status) {
                let oids = state.metadata?.columnOids ?? []
                for rowIndex in 0..<PQntuples(result) {
                    state.rowCount += 1
                    if state.rowCount <= maxRows {
                        Self.writeRow(rowIndex, of: result, oids: oids, geometry: state.geometry, into: sink)
                        _ = sink.endRow()
                    }
                }
                PQclear(result)
                if cancellationGate.isCancelled(generation) {
                    _ = finishPendingResults(conn, cancellingOutput: false)
                    recordTransactionState(of: conn)
                    throw CancellationError()
                }
            } else if status == PGRES_TUPLES_OK {
                state.commandTag = getCommandTag(from: result)
                PQclear(result)
            } else if status == PGRES_COMMAND_OK {
                state.affectedRows = getAffectedRows(from: result)
                state.commandTag = getCommandTag(from: result)
                PQclear(result)
            } else if let copy = LibPQCopyState.copy(of: result) {
                PQclear(result)
                let error = abandonedCopyError(copy, conn: conn, cancellingOutput: cancelsOutput, generation: generation)
                recordTransactionState(of: conn)
                throw error
            } else {
                failure = getResultError(from: result)
                PQclear(result)
                break
            }
        }

        _ = finishPendingResults(conn, cancellingOutput: cancelsOutput)
        recordTransactionState(of: conn)
        if let failure {
            if cancellationGate.isCancelled(generation) { throw CancellationError() }
            throw lostConnection(failure, on: conn, sent: true)
        }
        return finishedSinkedRead(state, maxRows: maxRows, conn: conn, into: sink)
    }

    private func finishedSinkedRead(
        _ state: SinkRead,
        maxRows: Int,
        conn: OpaquePointer,
        into sink: PluginColumnBatchSink
    ) -> LibPQSinkedReadOutcome {
        guard let rawMetadata = state.metadata else {
            if !state.began { sink.begin(columns: [], columnTypeNames: [], columnKinds: nil) }
            _ = sink.endBatch()
            noteCommandTag(state.commandTag, conn: conn)
            return LibPQSinkedReadOutcome(
                columns: [],
                columnTypeNames: [],
                affectedRows: state.affectedRows,
                isTruncated: false,
                firstRowTime: state.firstRowTime,
                columnSources: []
            )
        }
        _ = sink.endBatch()
        if state.rowCount > maxRows, maxRows == PluginRowLimits.emergencyMax {
            Self.logger.warning("Result set truncated at \(maxRows) rows")
        }
        // Resolving an unknown oid changes only its type name, never its oid, so the geometry columns are the same set.
        let metadata = resolvingUnknownTypes(rawMetadata, conn: conn)
        return LibPQSinkedReadOutcome(
            columns: metadata.columns,
            columnTypeNames: Self.geometryAdjusted(metadata.columnTypeNames, geometry: state.geometry),
            affectedRows: state.rowCount,
            isTruncated: state.rowCount > maxRows,
            firstRowTime: state.firstRowTime,
            columnSources: state.columnSources
        )
    }

    // The columns whose oid is a postgis geometry/geography base type, each mapped to the type name to show, as
    // `PostGISTypes.rendering` reads them. Empty when the session saw no postgis types.
    private func geometryColumns(oids: [UInt32]) -> [Int: String] {
        let types = typeNames.postgisTypes
        guard !types.isEmpty else { return [:] }
        var map: [Int: String] = [:]
        for (index, oid) in oids.enumerated() where types[oid] != nil { map[index] = types[oid] }
        return map
    }

    // The type names with the geometry columns' entry set to the postgis type name, as `PostGISTypes.rendering` sets it.
    private static func geometryAdjusted(_ names: [String], geometry: [Int: String]) -> [String] {
        guard !geometry.isEmpty else { return names }
        var adjusted = names
        for (index, name) in geometry where index < adjusted.count { adjusted[index] = name }
        return adjusted
    }

    // One row's cells, each written from libpq's buffer: null first, then per `LibPQCellDecoding`, with geometry hex
    // rewritten to EWKT inline, as `PostGISTypes.rendering` does over materialized rows. A geometry value that does not
    // read as EWKB keeps its hex.
    private static func writeRow(
        _ index: Int32,
        of result: OpaquePointer,
        oids: [UInt32],
        geometry: [Int: String],
        into sink: PluginColumnBatchSink
    ) {
        for column in oids.indices {
            let col = Int32(column)
            guard PQgetisnull(result, index, col) != 1, let valuePtr = PQgetvalue(result, index, col) else {
                sink.appendNull(column: column)
                continue
            }
            let bytes = UnsafeRawBufferPointer(start: valuePtr, count: Int(PQgetlength(result, index, col)))
            if geometry[column] != nil {
                let hex = LibPQCellDecoding.text(from: bytes)
                if let ewkt = EWKTWriter.string(fromHex: hex) {
                    sink.appendText(column: column, utf8: ewkt)
                } else {
                    sink.appendText(column: column, bytes)
                }
            } else {
                LibPQCellDecoding.write(bytes, oid: oids[column], column: column, into: sink)
            }
        }
    }
}
