import Foundation
import Logging
import NIOCore
import NIOSSL
import OracleNIO
import OSLog

private let osLogger = Logger(subsystem: "com.TablePro", category: "OracleCoreConnection")

/// Whether the caller now owns the channel, or how long somebody else has held it.
internal enum QueryGateTurn: Sendable, Equatable {
    case acquired
    case busy(for: Duration)
}

// What a health check does with its turn: probe an idle channel, call a busy one alive, or call it wedged once a
// statement has held it past the staleness limit.
internal enum OraclePingDecision: Sendable, Equatable {
    case probe
    case reportAlive
    case reportWedged

    // No limit for a debug session: its statement is a routine paused at a breakpoint for as long as a person reads it.
    static func of(_ turn: QueryGateTurn, wedgedAfter: Duration?) -> OraclePingDecision {
        switch turn {
        case .acquired:
            return .probe
        case .busy(let held):
            guard let wedgedAfter else { return .reportAlive }
            return held > wedgedAfter ? .reportWedged : .reportAlive
        }
    }
}

/// OracleNIO does not support concurrent queries on a single connection.
/// Sending a second statement while the first stream is active corrupts the
/// state machine. This actor serializes all executeQuery calls.
///
/// Holding the gate is what gives a task the right to close the channel, so the gate also
/// records when the channel last went from idle to busy. A probe that cannot take a turn can
/// then tell "somebody is using this, which answers the question better than I could" from
/// "somebody has been stuck on this for longer than any statement is allowed to run".
internal actor QueryGate {
    private var heldSince: ContinuousClock.Instant?
    private var waiters: [CheckedContinuation<Void, Never>] = []

    func acquire() async {
        if heldSince == nil {
            heldSince = .now
            return
        }
        await withCheckedContinuation { waiters.append($0) }
    }

    func takeTurnIfFree() -> QueryGateTurn {
        guard let heldSince else {
            self.heldSince = .now
            return .acquired
        }
        return .busy(for: .now - heldSince)
    }

    func release() {
        if !waiters.isEmpty {
            heldSince = .now
            waiters.removeFirst().resume()
        } else {
            heldSince = nil
        }
    }
}

private actor UnsupportedTypeWarner {
    private var seen: Set<String> = []

    func warnIfNew(_ typeName: String) -> Bool {
        guard !seen.contains(typeName) else { return false }
        seen.insert(typeName)
        return true
    }
}

public final class OracleCoreConnection: @unchecked Sendable {
    private static let connectionCounter = OSAllocatedUnfairLock(initialState: 0)
    private static let pingTimeoutSeconds: Double = 10
    /// How far behind the driver's own login deadline the app's backstop sits. The
    /// driver ends a stalled handshake itself and names the phase it stalled in, so
    /// the backstop only has to catch a driver that never returns at all.
    private static let loginTimeoutGraceSeconds: Double = 5

    private let options: OracleConnectionOptions
    private let queryGate = QueryGate()
    private let unsupportedWarner = UnsupportedTypeWarner()
    private let nioLogger = Logging.Logger(label: "com.TablePro.oracle-nio")

    /// Restoring a replaced session's settings writes nothing, so it neither commits nor joins a transaction.
    private static let sessionSetupOptions = StatementOptions(autoCommit: false)

    private struct LockedState: Sendable {
        var isConnected = false
        var hasEverConnected = false
        var nioConnection: OracleNIO.OracleConnection?
        var sessionID = 0
        var transaction = OracleSessionTransaction()
        var queryTimeoutSeconds = 0
        // Restored by a reconnect. Nil until a statement moves the session off its login schema.
        var sessionSchema: String?
        var schemaObserver: (@Sendable (String?) -> Void)?
        var capturesServerOutput = false
        var pendingServerOutput = OracleServerOutputPending()
        var close = OracleCloseRecord()
        var serverRelease: OracleServerRelease?
        var serverReleaseNumber: String?
        var loginWarning: String?
        // Read before a session's first statement and again after one that can change them, never mid-stream.
        var sessionZones: OracleSessionTimeZones?
        // The server's time zone file fixes these, so only a new session clears them.
        var timeZoneRegions: OracleTimeZoneRegions?
        var isReservedForDebugging = false
        var hold = OracleSessionHold()
    }

    private let state = OSAllocatedUnfairLock(initialState: LockedState())

    public var isConnected: Bool {
        state.withLock { $0.isConnected }
    }

    // The statement on the wire when the channel went may or may not have run. The next one redials only a session
    // that held nothing a redial loses; any other stays lost, so the host reconnects and reports what went.
    public var hasLostConnection: Bool {
        state.withLock {
            $0.close.reportsLostSession(
                hasConnected: $0.hasEverConnected,
                isConnected: $0.isConnected,
                sessionHeld: !$0.hold.allowsUnnoticedRedial
            )
        }
    }

    /// Whether a statement may have written rows of a temporary table that keeps them for the session.
    public var holdsSessionRows: Bool {
        state.withLock { $0.hold.holdsTemporaryRows }
    }

    /// The host ran its startup commands, which it runs again on every session it opens.
    public func startupCommandsFinished() {
        state.withLock { $0.hold.startupCommandsFinished() }
    }

    /// The release the server reported in its login reply, or nil before the first login. It outlives a dropped
    /// channel, because the redial that replaces the channel reaches the same server.
    public var serverRelease: OracleServerRelease? {
        state.withLock { $0.serverRelease }
    }

    // The full release from the same reply, "19.22.0.0.0". V$VERSION's BANNER says 19.0.0.0.0 on every 19c update.
    public var serverReleaseNumber: String? {
        state.withLock { $0.serverReleaseNumber }
    }

    /// The warning the server attached to the last login that succeeded, such as ORA-28002 for a password in
    /// its grace period, in the server's own words. The session is usable; the warning is for the user to read.
    public var loginWarning: String? {
        state.withLock { $0.loginWarning }
    }

    public init(options: OracleConnectionOptions) {
        self.options = options
    }

    // MARK: - Connection

    static func configuration(
        for options: OracleConnectionOptions
    ) throws -> OracleNIO.OracleConnection.Configuration {
        let identifier = options.identifier
        let service: OracleServiceMethod = options.identifierMode == .sid
            ? .sid(identifier)
            : .serviceName(identifier)
        var configuration = OracleNIO.OracleConnection.Configuration(
            host: options.host,
            port: options.port,
            service: service,
            username: options.user,
            password: options.password,
            tls: try OracleTLSMapper.tls(for: options.tls)
        )
        configuration.mode = authenticationMode(for: options.role)
        configuration.nativeNetworkEncryption = encryptionLevel(for: options.networkEncryption)
        switch options.listenerRedirects {
        case .dialTarget:
            configuration.followsListenerRedirects = true
        case .forwardThroughTunnel(let open):
            configuration.followsListenerRedirects = true
            configuration.redirectDialAddress = OracleRedirectForward.dialAddress(open, tls: options.tls)
        case .notFollowed:
            configuration.followsListenerRedirects = false
        }
        // The driver owns the channel, so it is the only thing that can end a login the
        // server has stopped answering, and it names the handshake phase when it does.
        // The wrapper in connect() stays a grace period behind it as a backstop for a driver
        // that never returns at all.
        configuration.options.loginTimeout = .milliseconds(
            max(1, Int64((options.loginTimeoutSeconds * 1_000).rounded(.up)))
        )
        configuration.options.tlsServerName = OracleTLSMapper.serverName(for: options.tls)
        return configuration
    }

    public func connect() async throws {
        let connectConfig = try Self.configuration(for: options)
        let connectLogger = nioLogger

        let connectionId = Self.connectionCounter.withLock { counter -> Int in
            counter += 1
            return counter
        }

        do {
            // The driver's connect does not observe task cancellation, so a login the caller
            // cancelled, or the backstop gave up on, still completes. Nothing downstream will
            // ever see that handle, so it closes its own session rather than leaving one open
            // on the server per abandoned attempt. Closing logs off and waits for the server's
            // answer, so it runs on its own, like every other close here.
            let connection = try await withOracleTimeout(
                seconds: options.loginTimeoutSeconds + Self.loginTimeoutGraceSeconds,
                onTimeout: {},
                onAbandoned: { connection in
                    Task {
                        try? await connection.close()
                        osLogger.notice(
                            "Closed the Oracle connection: \(OracleDisconnectReason.abandonedLoginAttempt.logDescription, privacy: .public)"
                        )
                    }
                }
            ) {
                try await OracleNIO.OracleConnection.connect(
                    configuration: connectConfig,
                    id: connectionId,
                    logger: connectLogger
                )
            }

            let release = OracleServerRelease(
                major: connection.serverVersion.majorDatabaseReleaseNumber,
                update: connection.serverVersion.databaseMaintenanceReleaseNumber
            )

            /// A dial the app gave up on while it was in flight has nowhere to land: the plugin
            /// dropped this connection and built another, so installing the handle here would
            /// leave a session open on the server that nothing can reach or close.
            let adopted = state.withLock { current -> Bool in
                guard current.close.allowsReconnect else { return false }
                current.nioConnection = connection
                current.sessionID = connectionId
                current.isConnected = true
                current.hasEverConnected = true
                current.serverRelease = release
                current.serverReleaseNumber = connection.serverVersion.description
                current.loginWarning = connection.loginWarning?.message
                current.sessionZones = nil
                current.timeZoneRegions = nil
                current.hold = OracleSessionHold()
                current.close.clearOnConnect()
                return true
            }

            guard adopted else {
                try? await connection.close()
                osLogger.notice("Closed an Oracle connection that finished dialing after the app let it go")
                throw OracleCoreError.notConnected
            }

            osLogger.debug("Connected to Oracle \(self.options.host, privacy: .private(mask: .hash)):\(self.options.port, privacy: .public)")
        } catch is OracleTimeoutError {
            osLogger.error("Oracle login handshake timed out after \(self.options.loginTimeoutSeconds, privacy: .public)s")
            throw OracleCoreError.loginTimedOut
        } catch let cancellation as CancellationError {
            throw cancellation
        } catch let sqlError as OracleSQLError {
            throw connectError(from: sqlError)
        } catch let nioSslError as NIOSSLError {
            let detail = String(describing: nioSslError)
            let kind = OracleSSLClassifier.classifyTLSFailure(detail) ?? .unknown
            osLogger.error("Oracle TLS error: \(String(describing: kind), privacy: .public) \(detail, privacy: .private)")
            throw OracleCoreError.tlsHandshakeFailed(kind: kind, serverMessage: detail)
        } catch let coreError as OracleCoreError {
            throw coreError
        } catch {
            let detail = String(describing: error)
            osLogger.error("Oracle connection failed: \(String(describing: type(of: error)), privacy: .public) \(detail, privacy: .private)")
            if let tls = OracleConnectFailureMapping.tlsText(error), let kind = OracleSSLClassifier.classifyTLSFailure(tls) {
                throw OracleCoreError.tlsHandshakeFailed(kind: kind, serverMessage: tls)
            }
            throw OracleConnectFailureMapping.transportError(error)
        }
    }

    /// Runs one post-login setup step inside the same absolute deadline that began before login.
    /// Closing the channel is required because OracleNIO statements do not necessarily unwind when
    /// their Swift task is cancelled.
    public func withConnectDeadline<T: Sendable>(
        _ deadline: OracleConnectDeadline,
        operation: @escaping @Sendable () async throws -> T
    ) async throws -> T {
        try await withConnectDeadline(deadline, now: .now, operation: operation)
    }

    func withConnectDeadline<T: Sendable>(
        _ deadline: OracleConnectDeadline,
        now: ContinuousClock.Instant,
        operation: @escaping @Sendable () async throws -> T
    ) async throws -> T {
        let remaining = deadline.remainingSeconds(at: now)
        guard remaining > 0 else {
            disconnect(reason: .connectTimedOut)
            throw OracleCoreError.connectTimedOut
        }

        let didTimeOut = OSAllocatedUnfairLock(initialState: false)
        return try await withTaskCancellationHandler {
            do {
                return try await withOracleTimeout(
                    seconds: remaining,
                    onTimeout: { [self] in
                        didTimeOut.withLock { $0 = true }
                        disconnect(reason: .connectTimedOut)
                    },
                    operation: operation
                )
            } catch {
                if didTimeOut.withLock({ $0 }) {
                    throw OracleCoreError.connectTimedOut
                }
                if Task.isCancelled {
                    throw CancellationError()
                }
                throw error
            }
        } onCancel: { [self] in
            disconnect(reason: .connectCancelled)
        }
    }

    /// The last boundary before the plugin publishes this connection. A deadline that expires
    /// between the final probe reply and adoption still closes the native session.
    public func finishConnecting(before deadline: OracleConnectDeadline) throws {
        if Task.isCancelled {
            disconnect(reason: .connectCancelled)
            throw CancellationError()
        }
        guard deadline.remainingSeconds() > 0 else {
            disconnect(reason: .connectTimedOut)
            throw OracleCoreError.connectTimedOut
        }
    }

    static func authenticationMode(for role: OracleConnectionOptions.Role) -> OracleNIO.AuthenticationMode {
        switch role {
        case .normal: return .default
        case .sysdba: return .sysDBA
        case .sysoper: return .sysOPER
        }
    }

    static func encryptionLevel(
        for level: OracleConnectionOptions.NetworkEncryption
    ) -> OracleNIO.NativeNetworkEncryptionLevel {
        switch level {
        case .rejected: return .rejected
        case .accepted: return .accepted
        case .requested: return .requested
        case .required: return .required
        }
    }

    private func connectError(from sqlError: OracleSQLError) -> OracleCoreError {
        let phase = sqlError.handshakePhase
        let code = sqlError.code.description
        let underlying = sqlError.underlying.map { String(describing: $0) } ?? ""
        osLogger.error(
            "Oracle connection failed at phase \(phase ?? "unknown", privacy: .public) (\(code, privacy: .public)): \(underlying, privacy: .private)"
        )
        return OracleConnectFailureMapping.connectError(
            code: code,
            underlying: sqlError.underlying,
            serverMessage: sqlError.serverInfo?.message,
            phase: phase,
            nativeNetworkEncryptionEnabled: options.networkEncryption != .rejected
        )
    }

    public func disconnect(reason: OracleDisconnectReason = .userRequested) {
        let connection = state.withLock { current -> OracleNIO.OracleConnection? in
            current.close.record(reason)
            guard current.isConnected else { return nil }
            current.isConnected = false
            let connection = current.nioConnection
            current.nioConnection = nil
            return connection
        }

        guard let connection else { return }

        Task {
            try? await connection.close()
            osLogger.notice("Closed the Oracle connection: \(reason.logDescription, privacy: .public)")
        }
    }

    /// OracleNIO has no out-of-band cancel, so closing the channel is the only
    /// way to abort an in-flight statement. The next query redials and restores
    /// the session schema, which is the same recovery a query timeout uses.
    public func cancelCurrentQuery() {
        disconnect(reason: .queryCancelled)
    }

    public func applyQueryTimeout(_ seconds: Int) {
        state.withLock { current in
            guard !current.isReservedForDebugging else { return }
            current.queryTimeoutSeconds = OracleQueryTimeout.boundedSeconds(seconds)
        }
    }

    public var queryTimeoutSeconds: Int {
        state.withLock { $0.queryTimeoutSeconds }
    }

    // A debug session's statement is a routine that waits at a breakpoint for a person: no query timeout, no
    // staleness limit on the health check, and no silent redial, since a new session would not be the one debugged.
    public func reserveForDebugging() {
        state.withLock { current in
            current.isReservedForDebugging = true
            current.queryTimeoutSeconds = 0
        }
    }

    public var isReservedForDebugging: Bool {
        state.withLock { $0.isReservedForDebugging }
    }

    // Told the session's schema after each statement that can move it, before the next statement runs. Nil when it could
    // not be read.
    public func observeSchema(_ observer: @escaping @Sendable (String?) -> Void) {
        state.withLock { $0.schemaObserver = observer }
    }

    // The app's own `max(queryTimeout, 300)` staleness rule, read from the timeout it gave the driver so the two
    // cannot drift. Nil for a debug session.
    var wedgedStatementLimit: Duration? {
        state.withLock { current in
            current.isReservedForDebugging ? nil : .seconds(max(Double(current.queryTimeoutSeconds), 300))
        }
    }

    // A probe closes the channel only while it owns it (#3053). A busy channel reads as alive until
    // `wedgedStatementLimit`; OracleNIO is asked directly, so a dead connection is never replaced by a redial.
    public func ping() async throws {
        let turn = await queryGate.takeTurnIfFree()
        switch OraclePingDecision.of(turn, wedgedAfter: wedgedStatementLimit) {
        case .reportAlive:
            return
        case .reportWedged:
            osLogger.error(
                "An Oracle statement has held the connection past the staleness limit; treating it as wedged"
            )
            disconnect(reason: .wedgedStatement)
            throw OracleCoreError.connectionClosed
        case .probe:
            break
        }

        /// Read after the turn is taken, so the handle pinged is the one the channel holds now
        /// rather than one a reconnect replaced while this was deciding.
        guard let connection = state.withLock({ $0.isConnected ? $0.nioConnection : nil }) else {
            await queryGate.release()
            throw OracleCoreError.notConnected
        }
        guard !connection.isClosed else {
            markConnectionDead(reason: .channelAlreadyClosed)
            await queryGate.release()
            throw OracleCoreError.connectionClosed
        }

        do {
            try await withOracleTimeout(
                seconds: Self.pingTimeoutSeconds,
                onTimeout: { [self] in disconnect(reason: .pingTimedOut) },
                operation: { try await connection.ping() }
            )
            await queryGate.release()
        } catch is OracleTimeoutError {
            await queryGate.release()
            throw OracleCoreError.connectionClosed
        } catch {
            let mapped = mapExecutionError(error)
            await queryGate.release()
            throw mapped
        }
    }

    // MARK: - Query Execution

    private func requireConnection() throws -> OracleNIO.OracleConnection {
        try state.withLock { current in
            guard let connection = current.nioConnection, current.isConnected else {
                throw OracleCoreError.notConnected
            }
            return connection
        }
    }

    /// Dropping the reference does not close the socket, and `disconnect()` refuses to act once the
    /// connection is marked dead, so a channel abandoned here would stay open on the server for the life
    /// of the process. Extracted in the same single `withLock` `disconnect()` uses, so two racing closers
    /// cannot both reach `close()`.
    private func markConnectionDead(reason: OracleDisconnectReason) {
        let connection = state.withLock { current -> OracleNIO.OracleConnection? in
            current.isConnected = false
            current.close.record(reason)
            let connection = current.nioConnection
            current.nioConnection = nil
            return connection
        }

        guard let connection else { return }

        Task {
            try? await connection.close()
            osLogger.notice(
                "Closed the Oracle connection after it was marked dead: \(reason.logDescription, privacy: .public)"
            )
        }
    }

    /// Serialized behind the query gate, so at most one reconnect runs at a time.
    /// Reconnecting restores the session schema and `DBMS_OUTPUT`, which is all a session that ran
    /// only plain reads had. A session that held more is not replaced here: the statement fails and
    /// the connection stays lost, so the host reconnects and says what the old session had.
    private func reconnectedConnection() async throws -> OracleNIO.OracleConnection {
        if let connection = state.withLock({ $0.isConnected ? $0.nioConnection : nil }) {
            return connection
        }
        /// A statement that was queued behind the gate when the app disconnected must find this
        /// connection finished. Without this it redials instead, and the socket it opens belongs to
        /// nobody: the plugin has already dropped this connection and the app has removed the
        /// session, so nothing will ever close it.
        guard state.withLock({ $0.hasEverConnected && $0.close.allowsReconnect }) else {
            throw OracleCoreError.notConnected
        }
        if state.withLock({ $0.isReservedForDebugging }) {
            throw OracleCoreError.connectionClosed
        }
        guard state.withLock({ $0.hold.allowsUnnoticedRedial }) else {
            osLogger.notice("Not redialing Oracle: the closed session held what a new one would not have")
            throw OracleCoreError.connectionClosed
        }

        osLogger.notice("Reconnecting to Oracle after the previous connection was closed")
        try await connect()
        let connection = try requireConnection()
        if let schema = state.withLock({ $0.sessionSchema }) {
            _ = try await withQueryDeadline { [self] in
                try await collectRows(
                    OracleSchemaQueries.setCurrentSchema(schema),
                    options: Self.sessionSetupOptions,
                    on: connection
                )
            }
        }
        if state.withLock({ $0.capturesServerOutput }) {
            _ = try await withQueryDeadline { [self] in
                try await collectRows(
                    OracleServerOutput.enableStatement,
                    options: Self.sessionSetupOptions,
                    on: connection
                )
            }
        }
        return connection
    }

    // MARK: - Transactions

    /// Whether a transaction is open on this session, from ``beginTransaction()`` or from a statement that opens one,
    /// until a `COMMIT` or `ROLLBACK` ends it.
    public var holdsTransaction: Bool {
        state.withLock { $0.transaction.isOpen }
    }

    /// Holds every statement that follows in one transaction, until a `COMMIT` or `ROLLBACK` runs on the session.
    ///
    /// Oracle has no statement that opens a transaction the way `BEGIN` does elsewhere: the first write opens one. So
    /// this sends nothing, and the statements after it simply stop committing as they run.
    public func beginTransaction() {
        state.withLock { $0.transaction.open() }
    }

    /// The options a statement in `role` runs with, and the connection it runs on. Read under the query gate and after
    /// any reconnect, so the connection a transaction is bound to is the one the statement runs on.
    private func admit(_ role: OracleTransactionRole) throws -> (options: StatementOptions, session: Int) {
        try state.withLock { current in
            let autoCommit = try current.transaction.admit(role, on: current.sessionID)
            return (StatementOptions(autoCommit: autoCommit), current.sessionID)
        }
    }

    private func recordSuccess(of role: OracleTransactionRole, on session: Int) async {
        var answer: Bool?
        if role == .dataDefinition || role == .procedural, holdsTransaction {
            answer = await serverHoldsTransaction()
        }
        let serverHoldsTransaction = answer
        state.withLock {
            $0.transaction.statementSucceeded(role, on: session, serverHoldsTransaction: serverHoldsTransaction)
        }
    }

    /// Called under the query gate, so the answer about the transaction comes from the connection the refused
    /// statement ran on.
    private func recordFailure(of role: OracleTransactionRole) async {
        guard role.mayEndTransactionWhenRefused, holdsTransaction else { return }
        let serverHoldsTransaction = await serverHoldsTransaction()
        state.withLock { $0.transaction.statementFailed(role, serverHoldsTransaction: serverHoldsTransaction) }
    }

    private func serverHoldsTransaction() async -> Bool? {
        guard let connection = state.withLock({ $0.isConnected ? $0.nioConnection : nil }) else { return nil }
        let answer = try? await withQueryDeadline { [self] in
            try await collectRows(
                OracleSessionTransaction.serverTransactionQuery,
                options: Self.sessionSetupOptions,
                on: connection
            )
        }
        guard let answer else { return nil }
        return answer.rows.first?.first.map { $0 != .null } ?? false
    }

    // MARK: - Debugging

    // Runs one statement as given: no transaction bookkeeping, session zone read or redial, all of which would send
    // PL/SQL of their own, and a session in DBMS_DEBUG mode stops at the first PL/SQL it runs. A statement that opens
    // `:rows` returns that cursor's first column.
    public func executeDirect(
        _ sql: String,
        binds: [OracleBindValue] = [],
        autoCommit: Bool = false,
        readsRows: Bool = false
    ) async throws -> [String?] {
        await queryGate.acquire()
        do {
            let connection = try requireConnection()
            noteStatement()
            let rows = try await withQueryDeadline { [self] in
                try await runDirect(sql, binds: binds, autoCommit: autoCommit, readsRows: readsRows, on: connection)
            }
            await queryGate.release()
            return rows
        } catch {
            let mapped = mapExecutionError(error)
            await queryGate.release()
            throw mapped
        }
    }

    private func runDirect(
        _ sql: String,
        binds: [OracleBindValue],
        autoCommit: Bool,
        readsRows: Bool,
        on connection: OracleNIO.OracleConnection
    ) async throws -> [String?] {
        var bindings = OracleBindValue.bindings(for: binds)
        let options = StatementOptions(autoCommit: autoCommit)
        guard readsRows else {
            try await discardRows(OracleStatement(unsafeSQL: sql, binds: bindings), options: options, on: connection)
            return []
        }
        let cursorRef = OracleRef(dataType: .cursor)
        bindings.append(cursorRef, bindName: OracleDebugPayload.cursorBindName, isReturning: false)
        try await connection.execute(OracleStatement(unsafeSQL: sql, binds: bindings), options: options, logger: nioLogger)
        let cursor = try cursorRef.decode(as: Cursor.self)
        var rows: [String?] = []
        for try await row in try await cursor.execute(on: connection, logger: nioLogger) {
            rows.append(try row.decode(String?.self))
        }
        return rows
    }

    // MARK: - Server Output

    /// Turns `DBMS_OUTPUT` on for this session, and for every session a reconnect replaces it with, since the setting
    /// belongs to the session and a new one starts with it off.
    public func captureServerOutput() async throws {
        state.withLock { $0.capturesServerOutput = true }
        _ = try await executeSessionSetup(OracleServerOutput.enableStatement)
    }

    /// Reads and consumes the lines the session has written since the last read, at most `maxLines` of them.
    ///
    /// One round trip: the block reads the lines with `GET_LINE`, splits them into pieces, and opens a cursor over them,
    /// which the caller rejoins. It reads `DBMS_OUTPUT` only through `EXECUTE IMMEDIATE` of a `CALL`, so a package named
    /// `SYS` in a schema the session has switched into cannot capture the drain, which the block form was measured to
    /// allow. The split has to happen in PL/SQL: a line can be 32767 bytes, and measured on Oracle 23ai with
    /// `MAX_STRING_SIZE=STANDARD` any SQL over a longer-than-4000-byte element fails with ORA-00910 on the cursor's
    /// first fetch, so one long line would turn the whole read into an error and lose every other line.
    ///
    /// A session that is closed has lost its buffer with it, so it reads as no output rather than paying for a
    /// reconnect: a query timeout or a dropped transport closes the connection, and the statement's error would
    /// otherwise wait on a whole login before it could be shown.
    public func drainServerOutput(maxLines: Int) async throws -> OracleServerOutput {
        guard state.withLock({ $0.capturesServerOutput }), maxLines > 0 else { return .empty }
        await queryGate.acquire()

        let connection = state.withLock { current -> OracleNIO.OracleConnection? in
            guard current.isConnected, current.pendingServerOutput.needsRead else { return nil }
            return current.nioConnection
        }
        guard let connection else {
            await queryGate.release()
            return .empty
        }
        do {
            let output = try await withQueryDeadline { [self] in
                try await readServerOutput(on: connection, maxLines: maxLines)
            }
            state.withLock { $0.pendingServerOutput.noteRead() }
            await queryGate.release()
            return output
        } catch {
            let mapped = mapExecutionError(error)
            await queryGate.release()
            throw mapped
        }
    }

    private func noteStatement() {
        state.withLock { $0.pendingServerOutput.noteStatement() }
    }

    // Before the statement runs: one the channel drops under may have applied all the same.
    private func noteRan(_ role: OracleTransactionRole, reach: OracleStatementReach) {
        state.withLock { $0.hold.statementRan(role, reach: reach) }
    }

    private func readServerOutput(
        on connection: OracleNIO.OracleConnection,
        maxLines: Int
    ) async throws -> OracleServerOutput {
        let countRef = OracleRef(dataType: .number)
        let pieceCountRef = OracleRef(dataType: .number)
        let cursorRef = OracleRef(dataType: .cursor)
        var binds = OracleBindings()
        binds.append(countRef, bindName: OracleServerOutput.lineCountBindName, isReturning: false)
        binds.append(pieceCountRef, bindName: OracleServerOutput.pieceCountBindName, isReturning: false)
        binds.append(cursorRef, bindName: OracleServerOutput.piecesBindName, isReturning: false)
        let statement = OracleStatement(unsafeSQL: OracleServerOutput.drainBlock(maxLines: maxLines), binds: binds)
        try await connection.execute(statement, logger: nioLogger)
        let count: Int = try countRef.decode()
        let cursor = try cursorRef.decode(as: Cursor.self)
        var pieces: [String?] = []
        for try await row in try await cursor.execute(on: connection, logger: nioLogger) {
            pieces.append(try row.decode(String?.self))
        }
        return OracleServerOutput.read(pieces: pieces, reportedCount: count, cap: maxLines)
    }

    /// Races the operation against the configured query timeout. On timeout the
    /// connection is closed first, which fails the in-flight OracleNIO call even
    /// if it ignores task cancellation, so the race can always unwind.
    private func withQueryDeadline<T: Sendable>(
        _ operation: @escaping @Sendable () async throws -> T
    ) async throws -> T {
        let timeoutSeconds = state.withLock { $0.queryTimeoutSeconds }
        guard timeoutSeconds > 0 else { return try await operation() }

        return try await withOracleTimeout(
            seconds: Double(timeoutSeconds),
            onTimeout: { [self] in disconnect(reason: .queryTimedOut) },
            operation: operation
        )
    }

    /// `OracleSQLError.description` never reaches the user. OracleNIO's own documentation says these
    /// errors "should not be forwareded to the end user, as they may leak sensitive information",
    /// and forwarding one is how a closed channel came out as
    /// `OracleSQLError(code: clientClosedConnection, ...)` in an alert (#3053). The server's own
    /// message is the one worth showing; without it the code's name says more than its struct dump,
    /// and the full description goes to the log instead.
    private func mapQueryError(_ sqlError: OracleSQLError) -> OracleCoreError {
        let code = sqlError.code.description
        guard OracleChannelFatalCode.isChannelFatal(
            code, serverErrorNumber: sqlError.serverInfo.map { Int($0.number) }
        ) else {
            guard let serverMessage = sqlError.serverInfo?.message else {
                osLogger.error("Oracle statement failed with \(code, privacy: .public): \(String(describing: sqlError), privacy: .private)")
                return .queryFailed(String(format: OracleCoreError.driverErrorFormat, code))
            }
            return .queryFailed(serverMessage)
        }

        switch OracleChannelFatalCode.closureKind(code) {
        case .clientClose:
            markConnectionDead(reason: .channelAlreadyClosed)
            osLogger.error("Oracle statement failed because this side had closed the channel: \(code, privacy: .public)")
            return .connectionClosed
        case .transportLoss:
            markConnectionDead(reason: .transportError)
            osLogger.error("Oracle connection lost during a statement: \(code, privacy: .public)")
            return .connectionClosed
        case .protocolFailure:
            markConnectionDead(reason: .fatalProtocolError)
            osLogger.error("Oracle connection reset after a fatal error: \(code, privacy: .public)")
            /// ORA-00028 and ORA-00600 end the session, and the server says why better than any
            /// wording here could. Everything else that reaches this point is the protocol failing.
            guard let serverMessage = sqlError.serverInfo?.message else { return .protocolError }
            return .queryFailed(serverMessage)
        }
    }

    /// A socket the system reclaimed while the app was suspended surfaces as a
    /// transport failure, never as an OracleSQLError, so it can never reach the
    /// channel-fatal classifier. Treating any unrecognized failure as fatal is
    /// what lets the next call redial instead of reusing a dead connection.
    private func mapExecutionError(_ error: Error) -> Error {
        switch error {
        case let timeout as OracleTimeoutError:
            osLogger.error("Oracle query timed out after \(Int(timeout.seconds), privacy: .public)s; the connection was closed to recover")
            return OracleCoreError.queryTimedOut
        case let sqlError as OracleSQLError:
            return mapQueryError(sqlError)
        case let coreError as OracleCoreError:
            return coreError
        case is CancellationError:
            return error
        default:
            markConnectionDead(reason: .transportError)
            let detail = String(describing: error)
            osLogger.error("Oracle connection reset after a transport error: \(String(describing: type(of: error)), privacy: .public) \(detail, privacy: .private)")
            return OracleCoreError.queryFailed(detail)
        }
    }

    public func executeQuery(_ query: String) async throws -> OracleRawResult {
        try await executeQuery(query, reach: .none)
    }

    /// `reach` is what the caller found the statement may do beyond its text: a statement that may move the schema has
    /// it read back whatever its text says, and one that may fill a session temporary table marks the session as
    /// holding rows.
    public func executeQuery(_ query: String, reach: OracleStatementReach) async throws -> OracleRawResult {
        try await execute(OracleStatement(unsafeSQL: query), sql: query, reach: reach)
    }

    /// Runs `query` with `binds` bound to `:1` through `:n` in order, through the same gate, transaction role and
    /// error mapping as ``executeQuery(_:)``.
    public func executeQuery(_ query: String, binds: [OracleBindValue]) async throws -> OracleRawResult {
        try await executeQuery(query, binds: binds, reach: .none)
    }

    public func executeQuery(
        _ query: String,
        binds: [OracleBindValue],
        reach: OracleStatementReach
    ) async throws -> OracleRawResult {
        try await execute(
            OracleStatement(unsafeSQL: query, binds: OracleBindValue.bindings(for: binds)),
            sql: query,
            reach: reach
        )
    }

    // `isSessionSetup` is the driver's own setup, which every redial runs again, so it leaves no hold.
    private func execute(
        _ statement: OracleStatement,
        sql query: String,
        movingSchemaTo schema: String? = nil,
        reach: OracleStatementReach = .none,
        isSessionSetup: Bool = false
    ) async throws -> OracleRawResult {
        let role = OracleTransactionRole(of: query)
        let followingSchema = reach.followsSchema
        await queryGate.acquire()

        do {
            let connection = try await reconnectedConnection()
            noteStatement()
            let admitted = try admit(role)
            if !isSessionSetup { noteRan(role, reach: reach) }
            let result = try await withQueryDeadline { [self] in
                let zones = await sessionZones(on: connection)
                let regions = await timeZoneRegions(on: connection)
                return try await collectRows(
                    statement,
                    options: OracleRowLimits.fetching(admitted.options),
                    zones: zones,
                    regions: regions,
                    on: connection
                )
            }
            await recordSuccess(of: role, on: admitted.session)
            forgetSessionZonesIfChanged(by: query)
            if let schema {
                noteSchema(schema)
            } else {
                await followSchema(after: query, regardless: followingSchema)
            }
            await queryGate.release()
            return result
        } catch {
            /// Classified before the gate is released, because releasing it resumes a queued caller that
            /// can redial and install a new connection. Marking the failure dead after that would tear
            /// down the connection the next query is already running on.
            let mapped = mapExecutionError(error)
            forgetSessionZonesIfChanged(by: query)
            await recordFailure(of: role)
            await followSchema(after: query, regardless: followingSchema)
            await queryGate.release()
            throw mapped
        }
    }

    // One gate turn for both, so no ping or other caller's statement becomes the session's previous statement.
    public func executeDiscardingRows(
        _ statement: String,
        thenQuery followUp: String,
        reach: OracleStatementReach = .none
    ) async throws -> OracleRawResult {
        let role = OracleTransactionRole(of: statement)
        let followingSchema = reach.followsSchema
        await queryGate.acquire()

        let connection: OracleNIO.OracleConnection
        let admitted: (options: StatementOptions, session: Int)
        do {
            connection = try await reconnectedConnection()
            noteStatement()
            admitted = try admit(role)
            noteRan(role, reach: reach)
            try await withQueryDeadline { [self] in
                try await discardRows(OracleStatement(unsafeSQL: statement), options: admitted.options, on: connection)
            }
        } catch {
            let mapped = mapExecutionError(error)
            forgetSessionZonesIfChanged(by: statement)
            await recordFailure(of: role)
            await followSchema(after: statement, regardless: followingSchema)
            await queryGate.release()
            throw mapped
        }

        // Before recordSuccess: recording a DDL queries the server, and that query would become the previous statement.
        let answer: Result<OracleRawResult, Error>
        do {
            answer = .success(try await withQueryDeadline { [self] in
                try await collectRows(followUp, options: Self.sessionSetupOptions, on: connection)
            })
        } catch {
            answer = .failure(mapExecutionError(error))
        }
        await recordSuccess(of: role, on: admitted.session)
        forgetSessionZonesIfChanged(by: statement)
        await followSchema(after: statement, regardless: followingSchema)
        await queryGate.release()
        return try answer.get()
    }

    private func discardRows(
        _ statement: OracleStatement,
        options: StatementOptions,
        on connection: OracleNIO.OracleConnection
    ) async throws {
        let stream = try await connection.execute(statement, options: options, logger: nioLogger)
        for try await _ in stream {
            try Task.checkCancellation()
        }
    }

    /// Runs a statement that only configures the session, retrying it once across a channel this
    /// side closed.
    ///
    /// Replaying an arbitrary statement across a reconnect is never safe, because the new session
    /// holds none of the old one's state. A session-setup statement is the exception by
    /// construction: it is one of the statements ``reconnectedConnection()`` already replays for
    /// itself on every reconnect, so running it again is what the connection would have done
    /// anyway. The retry redials through that same path, and a transaction bound to the closed
    /// session still fails at ``OracleSessionTransaction/admit(_:on:)`` rather than carrying on in
    /// a session that holds none of its work.
    public func executeSessionSetup(_ query: String, movingSchemaTo schema: String? = nil) async throws -> OracleRawResult {
        do {
            return try await execute(
                OracleStatement(unsafeSQL: query), sql: query, movingSchemaTo: schema, isSessionSetup: true
            )
        } catch OracleCoreError.connectionClosed {
            guard state.withLock({ $0.close.allowsSessionSetupReplay }) else {
                throw OracleCoreError.connectionClosed
            }
            osLogger.notice("Retrying an Oracle session setup statement on a fresh connection")
            return try await execute(
                OracleStatement(unsafeSQL: query), sql: query, movingSchemaTo: schema, isSessionSetup: true
            )
        }
    }

    // The app's own session statements, none of which reads a zoned timestamp.
    private func collectRows(
        _ query: String,
        options: StatementOptions,
        on connection: OracleNIO.OracleConnection
    ) async throws -> OracleRawResult {
        try await collectRows(
            OracleStatement(unsafeSQL: query),
            options: options,
            zones: .driverDefault,
            regions: OracleTimeZoneRegions.none,
            on: connection
        )
    }

    private func collectRows(
        _ statement: OracleStatement,
        options: StatementOptions,
        zones: OracleSessionTimeZones,
        regions: OracleTimeZoneRegions,
        on connection: OracleNIO.OracleConnection
    ) async throws -> OracleRawResult {
        let stream = try await connection.execute(statement, options: options, logger: nioLogger)

        let columns = stream.columns.map(OracleResultColumn.init)
        var decoder = CellDecoder(columns: columns, zones: zones, regions: regions)
        var allRows: [[OracleRawCell]] = []
        var truncated = false

        for try await row in stream {
            allRows.append(decoder.decode(row))
            if allRows.count >= OracleRowLimits.emergencyMax {
                truncated = true
                break
            }
        }
        await warnOnce(about: decoder.unsupportedTypeNames)

        // A statement that returns no rows still wrote some, and the stream carries that count once
        // it has completed. Reporting the rows read instead answered 0 for every INSERT, UPDATE and
        // DELETE, so nothing downstream could tell a write that changed nothing from one that did
        // what it meant to. A truncated read never completed, so its count is not available.
        var affectedRows = allRows.count
        if allRows.isEmpty, !truncated {
            affectedRows = (try? await stream.affectedRows) ?? 0
        }

        return OracleRawResult(
            columns: columns.map(\.descriptor),
            rows: allRows,
            affectedRows: affectedRows,
            isTruncated: truncated
        )
    }

    // MARK: - Streaming

    public func streamQuery(
        _ query: String,
        batching: OracleRowBatcher,
        continuation: AsyncThrowingStream<OracleStreamElement, Error>.Continuation
    ) async throws {
        try await streamQuery(query, batching: batching, onElement: { continuation.yield($0) })
        continuation.finish()
    }

    public func streamQuery(
        _ query: String,
        batching: OracleRowBatcher,
        onElement: @escaping @Sendable (OracleStreamElement) async -> Void
    ) async throws {
        try await streamQuery(query, binds: [], batching: batching, onElement: onElement)
    }

    // The next row is read only once `onElement` returns, so a caller that waits in it holds the statement open.
    public func streamQuery(
        _ query: String,
        binds: [OracleBindValue],
        batching: OracleRowBatcher,
        reach: OracleStatementReach = .none,
        onElement: @escaping @Sendable (OracleStreamElement) async -> Void
    ) async throws {
        let statement = OracleStatement(unsafeSQL: query, binds: OracleBindValue.bindings(for: binds))
        let role = OracleTransactionRole(of: query)
        let followingSchema = reach.followsSchema
        await queryGate.acquire()

        do {
            let connection = try await reconnectedConnection()
            noteStatement()
            let admitted = try admit(role)
            noteRan(role, reach: reach)
            try await withQueryDeadline { [self] in
                let zones = await sessionZones(on: connection)
                let regions = await timeZoneRegions(on: connection)
                try await streamRows(
                    statement,
                    options: OracleRowLimits.fetching(admitted.options, rowBudget: batching.expectedRows),
                    zones: zones,
                    regions: regions,
                    batching: batching,
                    on: connection,
                    onElement: onElement
                )
            }
            await recordSuccess(of: role, on: admitted.session)
            forgetSessionZonesIfChanged(by: query)
            await followSchema(after: query, regardless: followingSchema)
            await queryGate.release()
        } catch {
            let mapped = mapExecutionError(error)
            forgetSessionZonesIfChanged(by: query)
            await recordFailure(of: role)
            await followSchema(after: query, regardless: followingSchema)
            await queryGate.release()
            throw mapped
        }
    }

    private func streamRows(
        _ statement: OracleStatement,
        options: StatementOptions,
        zones: OracleSessionTimeZones,
        regions: OracleTimeZoneRegions,
        batching: OracleRowBatcher,
        on connection: OracleNIO.OracleConnection,
        onElement: @escaping @Sendable (OracleStreamElement) async -> Void
    ) async throws {
        let stream = try await connection.execute(statement, options: options, logger: nioLogger)

        let columns = stream.columns.map(OracleResultColumn.init)
        var decoder = CellDecoder(columns: columns, zones: zones, regions: regions)
        await onElement(.header(columns: columns.map(\.descriptor)))

        var batcher = batching
        do {
            for try await row in stream {
                try Task.checkCancellation()
                if let batch = batcher.append(decoder.decode(row)) {
                    await onElement(.rows(batch))
                }
                if batcher.isSpent { break }
            }
        } catch {
            // The rows read before a failure still reach the reader ahead of the error, as they did one by one.
            if let batch = batcher.remainder() { await onElement(.rows(batch)) }
            throw error
        }
        if let batch = batcher.remainder() { await onElement(.rows(batch)) }
        await warnOnce(about: decoder.unsupportedTypeNames)

        guard columns.isEmpty else { return }
        await onElement(.affectedRows(try await stream.affectedRows))
    }

    // MARK: - Session Time Zones

    /// The zones a `TIMESTAMP WITH LOCAL TIME ZONE` is read in, resolved on the statement's own connection before
    /// the statement runs: a result decodes its rows as they arrive, and the channel carries one statement at a time.
    ///
    /// Read once per session, through the session-setup path rather than ``executeQuery(_:)``, which takes the gate
    /// this already holds. A failed read keeps the driver's own zones for the session, a database zone of UTC and the
    /// session zone the driver set at login, rather than retrying before every statement.
    private func sessionZones(on connection: OracleNIO.OracleConnection) async -> OracleSessionTimeZones {
        if let zones = state.withLock({ $0.sessionZones }) {
            return zones
        }
        let zones = await readSessionZones(on: connection) ?? .driverDefault
        state.withLock { $0.sessionZones = zones }
        return zones
    }

    private func readSessionZones(on connection: OracleNIO.OracleConnection) async -> OracleSessionTimeZones? {
        do {
            let answer = try await collectRows(
                OracleSessionTimeZones.query,
                options: Self.sessionSetupOptions,
                on: connection
            )
            guard let zones = answer.rows.first.flatMap(OracleSessionTimeZones.init(row:)) else {
                osLogger.error("Oracle reported session time zones that could not be read")
                return nil
            }
            return zones
        } catch {
            osLogger.error(
                "Reading the Oracle session time zones failed: \(String(describing: type(of: error)), privacy: .public)"
            )
            return nil
        }
    }

    private func forgetSessionZonesIfChanged(by query: String) {
        guard OracleSessionTimeZones.mayChange(after: query) else { return }
        state.withLock { $0.sessionZones = nil }
    }

    // MARK: - Session Schema

    // Called under the query gate, so the answer is the one this statement left. A statement that failed can have moved
    // the schema before it did.
    private func followSchema(after query: String, regardless: Bool = false) async {
        guard regardless || OracleSessionSchema.mayMove(after: query),
              let connection = state.withLock({ $0.schemaObserver != nil && $0.isConnected ? $0.nioConnection : nil })
        else { return }
        noteSchema(await readSchema(on: connection))
    }

    // Apart from the caller's task: a capped read cancels its stream at the cap, and a Stop cancels the statement, yet
    // both leave the schema wherever the statement's code moved it. A Stop closes the channel, so the read fails fast.
    private func readSchema(on connection: OracleNIO.OracleConnection) async -> String? {
        let answer = await Task { [self] in
            try? await withQueryDeadline { [self] in
                try await collectRows(
                    OracleSchemaQueries.currentSchema, options: Self.sessionSetupOptions, on: connection
                )
            }
        }.value
        return answer?.rows.first?.first?.stringValue
    }

    // Nil is a schema that could not be read. The last one read stays what a redial would restore, but the session no
    // longer counts as one a redial can replace unnoticed.
    private func noteSchema(_ schema: String?) {
        let observer = state.withLock { current in
            current.sessionSchema = schema ?? current.sessionSchema
            current.hold.schemaRead(schema)
            return current.schemaObserver
        }
        observer?(schema)
    }

    // MARK: - Time Zone Regions

    // A failed read keeps an empty map for the session, so a region value reads as its UTC wall clock and the
    // read is not retried before every statement.
    private func timeZoneRegions(on connection: OracleNIO.OracleConnection) async -> OracleTimeZoneRegions {
        if let regions = state.withLock({ $0.timeZoneRegions }) {
            return regions
        }
        do {
            let regions = try await readTimeZoneRegions(on: connection)
            state.withLock { $0.timeZoneRegions = regions }
            return regions
        } catch is CancellationError {
            return OracleTimeZoneRegions.none
        } catch {
            osLogger.error(
                "Reading the Oracle time zone regions failed: \(String(describing: type(of: error)), privacy: .public)"
            )
            state.withLock { $0.timeZoneRegions = OracleTimeZoneRegions.none }
            return OracleTimeZoneRegions.none
        }
    }

    // Read straight from the stream: the cell decode would turn the region column back into the UTC fallback.
    private func readTimeZoneRegions(on connection: OracleNIO.OracleConnection) async throws -> OracleTimeZoneRegions {
        let stream = try await connection.execute(
            OracleStatement(unsafeSQL: OracleTimeZoneRegions.query),
            options: OracleRowLimits.fetching(Self.sessionSetupOptions),
            logger: nioLogger
        )
        var rows: [(name: String, wire: [UInt8])] = []
        for try await row in stream {
            let cells = Array(row)
            guard cells.count == 2, let name = try? cells[0].decode(String.self), let wire = cells[1].bytes else {
                continue
            }
            rows.append((name: name, wire: Array(wire.readableBytesView)))
        }
        let regions = OracleTimeZoneRegions(rows: rows)
        let repeated = regions.duplicateIDs
        let unknown = regions.unknownNames
        if repeated > 0 || unknown > 0 {
            osLogger.notice(
                "Oracle time zone regions: \(regions.count, privacy: .public), repeated ids \(repeated, privacy: .public), unknown names \(unknown, privacy: .public)"
            )
        }
        return regions
    }

    // MARK: - Cell Decoding

    // Collects the names of the types it had to render as placeholders, so each is logged once.
    private struct CellDecoder {
        let columns: [OracleResultColumn]
        let zones: OracleSessionTimeZones
        let regions: OracleTimeZoneRegions
        private(set) var unsupportedTypeNames: Set<String> = []

        init(columns: [OracleResultColumn], zones: OracleSessionTimeZones, regions: OracleTimeZoneRegions) {
            self.columns = columns
            self.zones = zones
            self.regions = regions
        }

        mutating func decode(_ cells: some Sequence<OracleCell>) -> [OracleRawCell] {
            var values: [OracleRawCell] = []
            values.reserveCapacity(columns.count)
            for (index, cell) in cells.enumerated() {
                let column = columns.indices.contains(index)
                    ? columns[index]
                    : OracleResultColumn(name: cell.columnName, dataType: cell.dataType, scale: 9)
                values.append(OracleCellDecoding.decode(cell, column: column, zones: zones, regions: regions) { name in
                    unsupportedTypeNames.insert(name)
                })
            }
            return values
        }
    }

    private func warnOnce(about typeNames: Set<String>) async {
        for name in typeNames where await unsupportedWarner.warnIfNew(name) {
            osLogger.warning("Oracle column type '\(name, privacy: .public)' is not supported; rendering as placeholder")
        }
    }
}
