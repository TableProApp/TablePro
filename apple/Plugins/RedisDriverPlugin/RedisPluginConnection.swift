//
//  RedisPluginConnection.swift
//  RedisDriverPlugin
//
//  Swift wrapper around hiredis (Redis C client library)
//  Provides thread-safe, async-friendly Redis connections.
//  Adapted from TablePro's RedisConnection for the plugin architecture.
//

#if canImport(CRedis)
import CRedis
#endif
import Darwin
import Foundation
import os
import OSLog
import TableProPluginKit
import TableProRedisCore

private let logger = Logger(subsystem: "com.TablePro.RedisDriver", category: "RedisPluginConnection")

// MARK: - Connection Class

final class RedisPluginConnection: RedisCommandChannel, @unchecked Sendable {
    // MARK: - Properties

    #if canImport(CRedis)
    private static let initOnce: Void = {
        let result = redisInitOpenSSL()
        if result != REDIS_OK {
            logger.warning("redisInitOpenSSL failed with code \(result)")
        }
    }()
    private static let connectWatchdogQueue = DispatchQueue(
        label: "com.TablePro.redis.plugin.connect-watchdog",
        qos: .userInitiated,
        attributes: .concurrent
    )

    private var context: UnsafeMutablePointer<redisContext>?
    #endif

    private let queue = DispatchQueue(label: "com.TablePro.redis.plugin", qos: .userInitiated)
    let host: String
    let port: Int

    var address: RedisNodeAddress { RedisNodeAddress(host: host, port: port) }
    private let username: String?
    private let password: String?
    private let database: Int
    private let sslConfig: SSLConfiguration
    private let tlsServerName: String?
    private let connectTimeout: RedisConnectTimeout

    private let routingLock = NSLock()
    private var _routing = RedisCommandRouting()

    /// Which commands may be replayed after a lost connection. Defaults to the curated table and is
    /// replaced with the server's own COMMAND answer once a cluster channel has fetched it.
    var routing: RedisCommandRouting {
        routingLock.lock()
        defer { routingLock.unlock() }
        return _routing
    }

    func adoptRouting(_ newRouting: RedisCommandRouting) {
        routingLock.lock()
        _routing = newRouting
        routingLock.unlock()
    }

    func adoptHomeDatabase(_ index: Int) {
        stateLock.lock()
        _database.rehomed(index)
        stateLock.unlock()
    }

    private let stateLock = NSLock()
    private let cancellationGate = PluginQueryCancellationGate()
    private var _isConnected: Bool = false
    private var _isShuttingDown: Bool = false
    private var _cachedServerRelease: RedisServerRelease?
    private var _connectServerInfo: String?
    private var _database: RedisSessionDatabase
    private var _footprint = RedisSessionFootprint()
    private var connectWatchdogGeneration = 0
    /// Queue-confined until `finishConnecting`; every bootstrap command reapplies its remainder.
    private var activeConnectDeadline: RedisConnectDeadline?
    private var connectTransportFailed = false

    var isConnected: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _isConnected
    }

    var holdsOpenBlock: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _footprint.hasOpenBlock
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

    // MARK: - Initialization

    init(
        host: String,
        port: Int,
        username: String? = nil,
        password: String?,
        database: Int = 0,
        sslConfig: SSLConfiguration = SSLConfiguration(),
        tlsServerName: String? = nil,
        connectTimeoutMilliseconds: Int = RedisConnectTimeout.defaultMilliseconds
    ) {
        self.host = host
        self.port = port
        self.username = username
        self.password = password
        self.database = database
        self.sslConfig = sslConfig
        self.tlsServerName = tlsServerName
        self.connectTimeout = RedisConnectTimeout(milliseconds: connectTimeoutMilliseconds)
        self._database = RedisSessionDatabase(database)
    }

    deinit {
        #if canImport(CRedis)
        stateLock.lock()
        let handle = context
        context = nil
        connectWatchdogGeneration &+= 1
        stateLock.unlock()

        // Dispatch cleanup to the serial queue to ensure in-flight commands complete first
        if let handle {
            queue.async { redisFree(handle) }
        }
        #endif
    }

    // MARK: - Connection Management

    func connect(reportingStage report: @escaping ConnectionStageReporter = { _ in }) async throws {
        #if canImport(CRedis)
        _ = Self.initOnce
        try await pluginDispatchAsync(on: queue) { [self] in
            logger.debug("Connecting to Redis at \(self.host):\(self.port)")
            let deadline = RedisConnectDeadline(timeout: connectTimeout)
            do {
                let serverInfo = try openContextSync(
                    selectDatabase: database,
                    deadline: deadline,
                    reportingStage: report,
                    readsServerInfo: true
                )
                let release = serverInfo.map(RedisServerInfo.release(from:))

                stateLock.lock()
                _cachedServerRelease = release
                _connectServerInfo = serverInfo
                _isConnected = true
                _database = RedisSessionDatabase(database)
                stateLock.unlock()

                logger.info(
                    "Provisionally connected to \(release?.product ?? "Redis") \(release?.version ?? "unknown")"
                )
            } catch {
                freeContextSync()
                throw error
            }
        }
        #else
        throw RedisPluginError.hiredisUnavailable
        #endif
    }

    func finishConnecting() async throws {
        #if canImport(CRedis)
        try await pluginDispatchAsync(on: queue) { [self] in
            try finishConnectingSync()
        }
        #else
        throw RedisPluginError.hiredisUnavailable
        #endif
    }

    func disconnect() {
        isShuttingDown = true

        stateLock.lock()
        #if canImport(CRedis)
        let handle = context
        context = nil
        connectWatchdogGeneration &+= 1
        #endif
        _isConnected = false
        _cachedServerRelease = nil
        _connectServerInfo = nil
        _database = RedisSessionDatabase(database)
        _footprint = RedisSessionFootprint()
        stateLock.unlock()

        #if canImport(CRedis)
        if let handle {
            queue.async { [self] in
                activeConnectDeadline = nil
                redisFree(handle)
            }
        } else {
            queue.async { [self] in activeConnectDeadline = nil }
        }
        #endif
    }

    // MARK: - Cancellation

    func cancelCurrentQuery() {
        cancellationGate.cancel()
    }

    // After the database move, so a Stop that lands while the move's SELECT is out holds the command back.
    private func beginGeneration(admitting admission: RedisUserCommand.Admission?) throws -> Int {
        guard let admission else { return cancellationGate.beginQuery() }
        return try admission.tickets.admit(admission.ticket) { cancellationGate.beginQuery() }
    }

    private func throwIfCancelled(_ generation: Int) throws {
        guard cancellationGate.isCancelled(generation) else { return }
        throw CancellationError()
    }

    // MARK: - Server Information

    func serverRelease() -> RedisServerRelease? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _cachedServerRelease
    }

    var connectServerInfo: String? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _connectServerInfo
    }

    func currentDatabase() -> Int {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _database.current
    }

    func databaseForNextCommand() -> Int {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _footprint.pendingDatabase ?? _database.current
    }

    func homeDatabase() -> Int {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _database.home
    }

    // MARK: - Command Execution

    /// The session's held state is read on the serial queue, right before the send, so a `MULTI`
    /// already queued ahead of this command is what it is checked against.
    func executeCommand(_ args: [Data], scope: RedisCommandScope) async throws -> RedisReply {
        #if canImport(CRedis)
        let visiting = RedisDatabaseVisit.database
        let admission = scope == .session ? RedisUserCommand.admission : nil
        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else {
                throw RedisPluginError.notConnected
            }
            stateLock.lock()
            guard context != nil else {
                stateLock.unlock()
                throw RedisPluginError.notConnected
            }
            stateLock.unlock()
            try admit(scope, command: args.first)
            try moveToCommandDatabase(visiting: visiting, command: args.first)
            let generation = try beginGeneration(admitting: admission)
            defer { cancellationGate.endQuery(generation) }
            let result = try executeCommandSyncRetrying(args, scope: scope, admitting: admission)
            try throwIfCancelled(generation)
            return result
        }
        #else
        throw RedisPluginError.hiredisUnavailable
        #endif
    }

    func executePipeline(_ commands: [[Data]], scope: RedisCommandScope) async throws -> [RedisReply] {
        #if canImport(CRedis)
        let visiting = RedisDatabaseVisit.database
        let admission = scope == .session ? RedisUserCommand.admission : nil
        return try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else {
                throw RedisPluginError.notConnected
            }
            stateLock.lock()
            guard context != nil else {
                stateLock.unlock()
                throw RedisPluginError.notConnected
            }
            stateLock.unlock()
            try admit(scope, command: commands.first?.first)
            try moveToCommandDatabase(visiting: visiting, command: commands.first?.first)
            let generation = try beginGeneration(admitting: admission)
            defer { cancellationGate.endQuery(generation) }
            let results = try executePipelineSyncRetrying(commands, scope: scope, admitting: admission)
            try throwIfCancelled(generation)
            return results
        }
        #else
        throw RedisPluginError.hiredisUnavailable
        #endif
    }

    /// Hands a lost block or `WATCH` to the connection that replaces this one, so a Sentinel
    /// failover that re-points mid-block still reports it.
    func sessionStateForHandOver() -> RedisHeldState? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _footprint.pendingLoss ?? _footprint.heldState
    }

    func adoptLostSessionState(_ held: RedisHeldState?) {
        stateLock.lock()
        _footprint.adoptLoss(held)
        stateLock.unlock()
    }

    /// Runs on the serial queue right before the send, so no other command can land between the
    /// move and the command it is for. A cluster node is visited per command rather than by a
    /// `SELECT` of its own, so this is where a visit inside an open block is refused.
    private func moveToCommandDatabase(visiting: Int?, command: Data?) throws {
        stateLock.lock()
        let move = _database.move(beforeCommandVisiting: visiting, blockOpen: _footprint.hasOpenBlock)
        stateLock.unlock()
        let target: Int
        switch move {
        case .stay:
            return
        case .refuse:
            let name = command.flatMap { String(data: $0, encoding: .utf8) } ?? ""
            throw RedisHeldBackCommand(command: name, held: .openBlock)
        case .select(let index):
            target = index
        }
        try select(target, scope: .outsideBlock, admitting: nil)
        stateLock.lock()
        _database.visited(target)
        stateLock.unlock()
    }

    private func select(
        _ index: Int,
        scope: RedisCommandScope,
        admitting admission: RedisUserCommand.Admission?
    ) throws {
        let reply = try executeCommandSyncRetrying(
            ["SELECT", String(index)].map { Data($0.utf8) }, scope: scope, admitting: admission
        )
        if case .error(let msg) = reply {
            throw RedisPluginError(code: 2, message: "SELECT \(index) failed: \(msg)")
        }
        guard reply.isQueued else { return }
        stateLock.lock()
        _footprint.queueDatabase(index)
        stateLock.unlock()
        throw RedisQueuedCommand(command: "SELECT")
    }

    private func admit(_ scope: RedisCommandScope, command: Data?) throws {
        let name = command.flatMap { String(data: $0, encoding: .utf8) } ?? ""
        stateLock.lock()
        defer { stateLock.unlock() }
        if scope == .session, let lost = _footprint.takePendingLoss() {
            throw RedisSessionStateLost(held: lost, outcomeUnknown: false)
        }
        if let held = _footprint.heldBack(scope) {
            throw RedisHeldBackCommand(command: name, held: held)
        }
    }

    // MARK: - Database Selection

    /// A `SELECT` the server queued into an open `MULTI` block has not moved the session, so the
    /// index is held aside until the block resolves rather than recorded now, and the caller hears
    /// it was queued. Recording it now is right only if `EXEC` follows: after a `DISCARD` the
    /// session is still on the old database, and a `FLUSHDB` staged against the row the app
    /// believed it was on would empty that one.
    // A user's SELECT whatever the scope, since a cluster sends it to its primary outside the user's block.
    func selectDatabase(_ index: Int, scope: RedisCommandScope) async throws {
        try await moveSession(to: index, scope: scope, admitting: RedisUserCommand.admission) { $0.selected(index) }
    }

    func visitDatabase(_ index: Int) async throws {
        try await moveSession(to: index, scope: .outsideBlock, admitting: nil) { $0.visited(index) }
    }

    private func moveSession(
        to index: Int,
        scope: RedisCommandScope,
        admitting admission: RedisUserCommand.Admission?,
        recording move: @escaping @Sendable (inout RedisSessionDatabase) -> Void
    ) async throws {
        #if canImport(CRedis)
        try await pluginDispatchAsync(on: queue) { [self] in
            guard !isShuttingDown else {
                throw RedisPluginError.notConnected
            }
            stateLock.lock()
            guard context != nil else {
                stateLock.unlock()
                throw RedisPluginError.notConnected
            }
            stateLock.unlock()
            try admit(scope, command: Data("SELECT".utf8))
            let generation = try beginGeneration(admitting: admission)
            defer { cancellationGate.endQuery(generation) }
            try select(index, scope: scope, admitting: admission)
            stateLock.lock()
            move(&_database)
            stateLock.unlock()
        }
        #else
        throw RedisPluginError.hiredisUnavailable
        #endif
    }
}

extension RedisPluginConnection: RedisClusterNodeConnection {}

// MARK: - Pub/Sub

extension RedisPluginConnection {
    func pubSubConnection() -> RedisPluginConnection? { self }

    /// Sends without reading: a subscribed connection answers with one confirmation per channel,
    /// which `nextPushReplies` reads with the messages.
    func sendSubscription(_ args: [Data]) async throws {
        try await pluginDispatchAsync(on: queue) { [self] in
            #if canImport(CRedis)
            let ctx = try subscribedContext()
            let argc = Int32(args.count)
            try RedisCommandArgv.withPointers(args) { argv, argvlen in
                guard redisAppendCommandArgv(ctx, argc, argv, argvlen) == REDIS_OK else {
                    throw transportFailure(ctx, delivered: false)
                }
            }
            var done: Int32 = 0
            while done == 0 {
                guard redisBufferWrite(ctx, &done) == REDIS_OK else {
                    throw transportFailure(ctx, delivered: false)
                }
            }
            #else
            throw RedisPluginError.notConnected
            #endif
        }
    }

    /// Waits at most `waitMilliseconds` for the socket, never in hiredis, whose read timeout would
    /// leave the context unusable.
    func nextPushReplies(waitMilliseconds: Int32) async throws -> [RedisReply] {
        try await pluginDispatchAsync(on: queue) { [self] in
            #if canImport(CRedis)
            let ctx = try subscribedContext()
            var replies = try bufferedReplies(ctx)
            guard replies.isEmpty else { return replies }
            var descriptor = pollfd(fd: ctx.pointee.fd, events: Int16(POLLIN), revents: 0)
            let ready = poll(&descriptor, 1, waitMilliseconds)
            guard ready >= 0 || errno == EINTR else { throw transportFailure(ctx, delivered: true) }
            guard ready > 0 else { return [] }
            guard redisBufferRead(ctx) == REDIS_OK else { throw transportFailure(ctx, delivered: true) }
            replies = try bufferedReplies(ctx)
            return replies
            #else
            throw RedisPluginError.notConnected
            #endif
        }
    }

    #if canImport(CRedis)
    private func subscribedContext() throws -> UnsafeMutablePointer<redisContext> {
        guard !isShuttingDown else { throw RedisPluginError.notConnected }
        stateLock.lock()
        defer { stateLock.unlock() }
        guard let ctx = context else { throw RedisPluginError.notConnected }
        return ctx
    }

    private func bufferedReplies(_ ctx: UnsafeMutablePointer<redisContext>) throws -> [RedisReply] {
        var replies: [RedisReply] = []
        while true {
            var rawReply: UnsafeMutableRawPointer?
            guard redisGetReplyFromReader(ctx, &rawReply) == REDIS_OK else {
                throw transportFailure(ctx, delivered: true)
            }
            guard let reply = rawReply else { return replies }
            replies.append(HiredisReply.value(of: reply.assumingMemoryBound(to: redisReply.self)))
            HiredisReply.release(reply)
        }
    }
    #endif
}

// MARK: - Synchronous Helpers (must be called on the serial queue)

#if canImport(CRedis)
private extension RedisPluginConnection {
    func connectSSL(_ ctx: UnsafeMutablePointer<redisContext>, options: RedisTLSOptions) throws {
        do throws(RedisTLSFailure) {
            try RedisTLSSession.initiate(on: ctx, options: options)
        } catch {
            throw error.connectError
        }
        logger.debug("SSL connection established")
    }

    static func contextErrorMessage(_ ctx: UnsafeMutablePointer<redisContext>) -> String {
        withUnsafePointer(to: &ctx.pointee.errstr) { ptr in
            ptr.withMemoryRebound(to: CChar.self, capacity: 128) { String(cString: $0) }
        }
    }

    // Answers the `INFO server` text when asked for it: it goes out with the `SELECT`, after `AUTH` has answered, so
    // a refused sign-in still stops everything after it and the rest costs one round trip, not two.
    @discardableResult
    func openContextSync(
        selectDatabase dbIndex: Int,
        deadline: RedisConnectDeadline,
        reportingStage report: ConnectionStageReporter = { _ in },
        readsServerInfo: Bool = false
    ) throws -> String? {
        activeConnectDeadline = deadline
        connectTransportFailed = false
        let budget: timeval
        do {
            budget = try remainingConnectTimeval(deadline)
        } catch {
            activeConnectDeadline = nil
            throw error
        }
        guard let ctx = redisConnectWithTimeout(host, Int32(port), budget) else {
            activeConnectDeadline = nil
            logger.error("Failed to create Redis context")
            throw RedisPluginError.connectionFailed
        }
        HiredisReply.installIterativeFree(on: ctx)

        if ctx.pointee.err != 0 {
            let errMsg = Self.contextErrorMessage(ctx)
            logger.error("Redis connection error: \(errMsg)")
            let errCode = Int(ctx.pointee.err)
            redisFree(ctx)
            activeConnectDeadline = nil
            throw RedisPluginError(code: errCode, message: errMsg)
        }

        stateLock.lock()
        self.context = ctx
        stateLock.unlock()

        do {
            try armConnectWatchdog(deadline: deadline)
            try applyConnectDeadline(deadline, to: ctx)
            redisEnableKeepAliveWithInterval(ctx, 60)
            if let tlsOptions = RedisTLSOptions.make(sslConfig: sslConfig, host: host, serverName: tlsServerName) {
                report(.negotiatingEncryption)
                try applyConnectDeadline(deadline, to: ctx)
                try connectSSL(ctx, options: tlsOptions)
            }
            try applyConnectDeadline(deadline, to: ctx)
            if !(try authenticateSync(reportingStage: report)) {
                report(.preparingSession)
                try applyConnectDeadline(deadline, to: ctx)
                try probeSessionSync()
            }
            var commands: [[Data]] = []
            if dbIndex != 0 {
                commands.append([Data("SELECT".utf8), Data(String(dbIndex).utf8)])
            }
            if readsServerInfo {
                commands.append([Data("INFO".utf8), Data("server".utf8)])
            }
            guard !commands.isEmpty else { return nil }
            try applyConnectDeadline(deadline, to: ctx)
            let replies = try executePipelineSync(commands)
            if dbIndex != 0, case .error(let msg) = replies.first {
                throw RedisPluginError(code: 2, message: "SELECT \(dbIndex) failed: \(msg)")
            }
            guard readsServerInfo, case .string(let info) = replies.last else { return nil }
            return info
        } catch {
            freeContextSync()
            throw error
        }
    }

    func finishConnectingSync() throws {
        stateLock.lock()
        guard let context else {
            stateLock.unlock()
            throw RedisPluginError.notConnected
        }
        stateLock.unlock()
        guard let deadline = activeConnectDeadline else { return }
        try applyConnectDeadline(deadline, to: context)
        disarmConnectWatchdog()
        guard deadline.remainingMilliseconds() != nil else {
            throw RedisPluginError(code: 0, message: String(localized: "Timed out while connecting to the server"))
        }
        guard !connectTransportFailed else { throw RedisPluginError.connectionFailed }
        guard redisSetTimeout(context, timeval(tv_sec: 30, tv_usec: 0)) == REDIS_OK else {
            throw transportFailure(context, delivered: false)
        }
        activeConnectDeadline = nil
        logger.info("Redis bootstrap probes completed; session timeout is active")
    }

    private func applyConnectDeadline(
        _ deadline: RedisConnectDeadline,
        to context: UnsafeMutablePointer<redisContext>
    ) throws {
        guard redisSetTimeout(context, try remainingConnectTimeval(deadline)) == REDIS_OK else {
            throw transportFailure(context, delivered: false)
        }
    }

    private func remainingConnectTimeval(_ deadline: RedisConnectDeadline) throws -> timeval {
        guard let timeout = deadline.socketTimeout() else {
            throw RedisPluginError(code: 0, message: String(localized: "Timed out while connecting to the server"))
        }
        return timeval(tv_sec: timeout.seconds, tv_usec: Int32(timeout.microseconds))
    }

    /// SO_RCVTIMEO is a per-read timeout. A server that drips one byte before each read timeout can
    /// therefore keep hiredis inside one INFO reply forever unless the absolute deadline also owns
    /// a watchdog. `shutdown` interrupts the blocking read without freeing the context concurrently;
    /// cleanup remains serialized on `queue`.
    private func armConnectWatchdog(deadline: RedisConnectDeadline) throws {
        guard let remainingMilliseconds = deadline.remainingMilliseconds() else {
            throw RedisPluginError(code: 0, message: String(localized: "Timed out while connecting to the server"))
        }
        stateLock.lock()
        connectWatchdogGeneration &+= 1
        let generation = connectWatchdogGeneration
        stateLock.unlock()

        Self.connectWatchdogQueue.asyncAfter(deadline: .now() + .milliseconds(remainingMilliseconds)) { [weak self] in
            guard let self else { return }
            stateLock.lock()
            defer { stateLock.unlock() }
            guard connectWatchdogGeneration == generation, let context = self.context else { return }
            _ = Darwin.shutdown(context.pointee.fd, SHUT_RDWR)
        }
    }

    private func disarmConnectWatchdog() {
        stateLock.lock()
        connectWatchdogGeneration &+= 1
        stateLock.unlock()
    }

    /// Reports whether credentials were sent, which decides whether the session still needs
    /// proving. A `+OK` to AUTH is the server naming the identity it bound and answering a round
    /// trip in the same breath, so nothing more is needed. Sending nothing proves nothing, and
    /// only a reply separates an open server from one that will refuse every command.
    @discardableResult
    func authenticateSync(reportingStage report: ConnectionStageReporter = { _ in }) throws -> Bool {
        guard let authArgs = RedisAuthCommand.arguments(username: username, password: password) else { return false }
        report(.authenticating)
        let reply = try executeCommandSync(authArgs)
        guard case .error(let msg) = reply else { return true }
        let failure = RedisAuthCommand.failure(
            serverError: msg,
            hadUsername: !(username ?? "").isEmpty,
            hadPassword: !(password ?? "").isEmpty
        )
        throw RedisPluginError(
            code: 1,
            message: String(format: String(localized: "AUTH failed: %@"), msg),
            detail: RedisAuthCommand.hint(for: failure),
            refusedByServer: true
        )
    }

    /// Asks the server whether this connection holds any identity, for the case where nothing was
    /// sent to give it one. Runs on every path that makes a connection usable, `reconnectSync`
    /// included, so an unauthenticated session is never declared live.
    func probeSessionSync() throws {
        let reply = try executeCommandSync(RedisConnectProbe.command)
        let outcome = RedisConnectProbe.outcome(errorMessage: reply.errorMessage)
        guard let message = outcome.failureMessage else { return }
        throw RedisPluginError(
            code: 3,
            message: message,
            detail: outcome.failureHint,
            refusedByServer: true
        )
    }

    /// Freeing the context is what makes the connection unusable, so the flag that reports it
    /// usable goes with it. A reconnect that frees the old context and then fails to open a new
    /// one used to leave `isConnected` true over a nil context, and the cluster channel went on
    /// handing that object out until the health monitor replaced it.
    func freeContextSync() {
        stateLock.lock()
        let handle = context
        context = nil
        connectWatchdogGeneration &+= 1
        _isConnected = false
        _footprint.sessionEnded()
        stateLock.unlock()
        activeConnectDeadline = nil
        if let handle { redisFree(handle) }
    }

    func reconnectSync() throws {
        guard !isShuttingDown else { throw RedisPluginError.notConnected }
        let targetDatabase = currentDatabase()
        logger.warning("Redis connection lost; reconnecting to \(self.host):\(self.port), database \(targetDatabase)")
        freeContextSync()
        // The server is read again: a failover can land on another build.
        let serverInfo = try openContextSync(
            selectDatabase: targetDatabase,
            deadline: RedisConnectDeadline(timeout: connectTimeout),
            readsServerInfo: true
        )
        try finishConnectingSync()
        stateLock.lock()
        _isConnected = true
        if let serverInfo {
            _cachedServerRelease = RedisServerInfo.release(from: serverInfo)
        }
        stateLock.unlock()
    }

    func executeCommandSync(_ args: [String]) throws -> RedisReply {
        try executeCommandSync(args.map { Data($0.utf8) })
    }

    /// A lost connection is only safe to replay over when the command provably never ran.
    ///
    /// hiredis reports a read timeout as REDIS_ERR_IO, exactly like a failed write, so the old
    /// "reconnect and send it again" retried commands the server had already executed: a stalled
    /// server made one INCR count twice. The write and the read are split so the failure knows
    /// which side it happened on. An incomplete RESP command is never executed, so a failed write
    /// is always replayable; once the command is on the wire only a read-only command is.
    func executeCommandSyncRetrying(
        _ args: [Data],
        scope: RedisCommandScope,
        admitting admission: RedisUserCommand.Admission?
    ) throws -> RedisReply {
        let reply = try sendAllowingReplay(args, scope: scope, admitting: admission)
        observe(command: args.first, reply: reply)
        return reply
    }

    private func sendAllowingReplay(
        _ args: [Data],
        scope: RedisCommandScope,
        admitting admission: RedisUserCommand.Admission?
    ) throws -> RedisReply {
        do {
            return try executeCommandSync(args)
        } catch let failure as RedisTransportFailure where !isShuttingDown {
            // A bootstrap retry would create a fresh deadline and turn one connect attempt into
            // an unbounded series. The owner tears the provisional channel down instead.
            guard activeConnectDeadline == nil else { throw failure }
            try reportLostSessionState(for: args.first, scope: scope, after: failure)
            guard canReplay(args, after: failure) else { throw failure }
            try reconnectSync()
            try readmit(admission)
            return try executeCommandSync(args)
        }
    }

    // A Stop that lands while the connection reopens finds nothing running, and the replay would send the command
    // after it. So the user's command is admitted again; the app's own commands carry no admission.
    private func readmit(_ admission: RedisUserCommand.Admission?) throws {
        guard let admission else { return }
        try admission.tickets.admit(admission.ticket) {}
    }

    /// The user's own command was meant for a block or a `WATCH` the dropped session held, so
    /// sending it again on a new session would run it outside the transaction it belongs to. It
    /// reports the loss instead, and the connection is reopened so the next command works. A read
    /// the app makes replays as before and leaves the loss for the user's next command.
    private func reportLostSessionState(
        for command: Data?,
        scope: RedisCommandScope,
        after failure: RedisTransportFailure
    ) throws {
        guard scope == .session, let held = heldOrLostState() else { return }
        let isExec = command.flatMap { String(data: $0, encoding: .utf8) }?.uppercased() == "EXEC"
        do {
            try reconnectSync()
        } catch {
            logger.warning("Reconnect after a lost \(String(describing: held), privacy: .public) failed")
        }
        stateLock.lock()
        _ = _footprint.takePendingLoss()
        stateLock.unlock()
        throw RedisSessionStateLost(held: held, outcomeUnknown: isExec && failure.wasDelivered)
    }

    /// A pipeline that fails has already let go of its context, which latched what it held.
    private func heldOrLostState() -> RedisHeldState? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return _footprint.heldState ?? _footprint.pendingLoss
    }

    /// Every reply tells the footprint what the session holds now. The block a queued `SELECT` was
    /// held in may have resolved, so the session's database follows the server's own answer.
    /// `reconnectSync` frees the context, which drops any pending index, so a replay never promotes
    /// one the lost session had queued.
    private func observe(command: Data?, reply: RedisReply) {
        let name = command.flatMap { String(data: $0, encoding: .utf8) }
        stateLock.lock()
        if let selected = _footprint.observe(command: name, reply: reply) {
            _database.selected(selected)
        }
        stateLock.unlock()
    }

    /// A pipeline puts several commands in one buffer, so a read failure part-way through cannot
    /// say which of them ran. Replaying is only safe when none of them writes.
    func executePipelineSyncRetrying(
        _ commands: [[Data]],
        scope: RedisCommandScope,
        admitting admission: RedisUserCommand.Admission?
    ) throws -> [RedisReply] {
        let replies: [RedisReply]
        do {
            replies = try executePipelineSync(commands)
        } catch let failure as RedisTransportFailure where !isShuttingDown {
            guard activeConnectDeadline == nil else { throw failure }
            try reportLostSessionState(for: commands.first?.first, scope: scope, after: failure)
            guard !failure.wasDelivered || commands.allSatisfy({ routing.isReadOnly($0) }) else { throw failure }
            try reconnectSync()
            try readmit(admission)
            replies = try executePipelineSync(commands)
        }
        for (command, reply) in zip(commands, replies) {
            observe(command: command.first, reply: reply)
        }
        return replies
    }

    func canReplay(_ args: [Data], after failure: RedisTransportFailure) -> Bool {
        !failure.wasDelivered || routing.isReadOnly(args)
    }

    // redisCommandArgv's append, flush and read, split so a failure can say whether the command reached the server.
    func executeCommandSync(_ args: [Data]) throws -> RedisReply {
        stateLock.lock()
        guard let ctx = context else {
            stateLock.unlock()
            throw RedisPluginError.notConnected
        }
        stateLock.unlock()
        if let deadline = activeConnectDeadline {
            try applyConnectDeadline(deadline, to: ctx)
        }

        let argc = Int32(args.count)

        try RedisCommandArgv.withPointers(args) { argv, argvlen in
            guard redisAppendCommandArgv(ctx, argc, argv, argvlen) == REDIS_OK else {
                throw transportFailure(ctx, delivered: false)
            }
        }

        var done: Int32 = 0
        while done == 0 {
            guard redisBufferWrite(ctx, &done) == REDIS_OK else {
                throw transportFailure(ctx, delivered: false)
            }
        }

        var rawReply: UnsafeMutableRawPointer?
        guard redisGetReply(ctx, &rawReply) == REDIS_OK, let reply = rawReply else {
            throw transportFailure(ctx, delivered: true)
        }

        let parsed = HiredisReply.value(of: reply.assumingMemoryBound(to: redisReply.self))
        HiredisReply.release(reply)
        return parsed
    }

    func transportFailure(_ ctx: UnsafeMutablePointer<redisContext>, delivered: Bool) -> RedisTransportFailure {
        if activeConnectDeadline != nil { connectTransportFailed = true }
        let code = Int(ctx.pointee.err)
        let message = code == 0 ? "No reply from Redis" : Self.contextErrorMessage(ctx)
        return RedisTransportFailure(code: code == 0 ? -1 : code, message: message, wasDelivered: delivered)
    }

    func executePipelineSync(_ commands: [[Data]]) throws -> [RedisReply] {
        stateLock.lock()
        guard let ctx = context else {
            stateLock.unlock()
            throw RedisPluginError.notConnected
        }
        stateLock.unlock()
        if let deadline = activeConnectDeadline {
            try applyConnectDeadline(deadline, to: ctx)
        }
        guard !commands.isEmpty else { return [] }

        var appendedCount = 0
        for args in commands {
            let argc = Int32(args.count)
            try RedisCommandArgv.withPointers(args) { argv, argvlen in
                let status = redisAppendCommandArgv(ctx, argc, argv, argvlen)
                if status != REDIS_OK {
                    for _ in 0 ..< appendedCount {
                        var discard: UnsafeMutableRawPointer?
                        if redisGetReply(ctx, &discard) != REDIS_OK { break }
                        if let d = discard { HiredisReply.release(d) }
                    }
                    let failure = transportFailure(ctx, delivered: false)
                    markDisconnected()
                    throw failure
                }
            }
            appendedCount += 1
        }

        var replies: [RedisReply] = []
        replies.reserveCapacity(commands.count)
        for i in 0 ..< commands.count {
            var rawReply: UnsafeMutableRawPointer?
            let status = redisGetReply(ctx, &rawReply)
            guard status == REDIS_OK, let reply = rawReply else {
                let failure = transportFailure(ctx, delivered: true)
                for _ in (i + 1) ..< commands.count {
                    var discard: UnsafeMutableRawPointer?
                    if redisGetReply(ctx, &discard) == REDIS_OK, let d = discard {
                        HiredisReply.release(d)
                    }
                }
                markDisconnected()
                throw failure
            }
            let parsed = HiredisReply.value(of: reply.assumingMemoryBound(to: redisReply.self))
            HiredisReply.release(reply)
            replies.append(parsed)
        }
        return replies
    }

    func markDisconnected() {
        stateLock.lock()
        let handle = context
        context = nil
        _isConnected = false
        _footprint.sessionEnded()
        stateLock.unlock()
        #if canImport(CRedis)
        if let handle {
            let cleanupQueue = queue
            cleanupQueue.async {
                redisFree(handle)
            }
        }
        #endif
    }
}
#endif

#if canImport(CRedis)
// A server decides how deep a reply nests, a few bytes a level.
enum HiredisReply {
    // Deeper than any command or module replies. Past it a reply is not built, so nothing that walks one later
    // runs out of stack.
    static let maximumDepth = 128

    static func value(of reply: UnsafeMutablePointer<redisReply>, depth: Int = 0) -> RedisReply {
        switch reply.pointee.type {
        case REDIS_REPLY_STRING, REDIS_REPLY_BIGNUM, REDIS_REPLY_VERB:
            guard let data = bytes(of: reply) else { return .null }
            return RedisWireText.decode(data).map(RedisReply.string) ?? .data(data)

        case REDIS_REPLY_INTEGER, REDIS_REPLY_BOOL:
            return .integer(reply.pointee.integer)

        case REDIS_REPLY_ARRAY, REDIS_REPLY_MAP, REDIS_REPLY_SET, REDIS_REPLY_PUSH:
            guard depth < maximumDepth else {
                return .error(String(localized: "Reply nested too deeply to show"))
            }
            let count = reply.pointee.elements
            guard count > 0, let elements = reply.pointee.element else {
                return .array([])
            }
            var items: [RedisReply] = []
            items.reserveCapacity(count)
            for index in 0 ..< count {
                items.append(elements[index].map { value(of: $0, depth: depth + 1) } ?? .null)
            }
            return .array(items)

        case REDIS_REPLY_NIL:
            return .null

        case REDIS_REPLY_STATUS:
            return .status(bytes(of: reply).flatMap(RedisWireText.decode) ?? "")

        case REDIS_REPLY_ERROR:
            return .error(bytes(of: reply).flatMap(RedisWireText.decode) ?? "Unknown error")

        case REDIS_REPLY_DOUBLE:
            return .string(bytes(of: reply).flatMap { String(data: $0, encoding: .utf8) } ?? String(reply.pointee.dval))

        default:
            logger.warning("Unknown Redis reply type: \(reply.pointee.type)")
            return .null
        }
    }

    // freeReplyObject recurses once per level, which a deeply nested reply overflows. Detaching each node's
    // children first leaves every call one node to free.
    static func release(_ reply: UnsafeMutableRawPointer) {
        var pending = [reply.assumingMemoryBound(to: redisReply.self)]
        while let node = pending.popLast() {
            if let elements = node.pointee.element {
                for index in 0 ..< node.pointee.elements {
                    guard let child = elements[index] else { continue }
                    pending.append(child)
                    elements[index] = nil
                }
            }
            freeReplyObject(node)
        }
    }

    // hiredis frees a reply it has not handed over (cut short by a protocol error or a freed context) and every
    // RESP3 push it drops with freeReplyObject. Both go through release instead.
    static func installIterativeFree(on context: UnsafeMutablePointer<redisContext>) {
        if let functions, let reader = context.pointee.reader {
            reader.pointee.fn = functions
        }
        redisSetPushCallback(context) { _, reply in
            if let reply { HiredisReply.release(reply) }
        }
    }

    // A reader keeps this pointer for its whole life, so the table is built once and never written again.
    nonisolated(unsafe) private static let functions: UnsafeMutablePointer<redisReplyObjectFunctions>? = {
        guard let reader = redisReaderCreate() else { return nil }
        defer { redisReaderFree(reader) }
        guard let defaults = reader.pointee.fn else { return nil }
        let table = UnsafeMutablePointer<redisReplyObjectFunctions>.allocate(capacity: 1)
        table.initialize(to: defaults.pointee)
        table.pointee.freeObject = { reply in
            if let reply { HiredisReply.release(reply) }
        }
        return table
    }()

    private static func bytes(of reply: UnsafeMutablePointer<redisReply>) -> Data? {
        guard let str = reply.pointee.str else { return nil }
        return Data(bytes: str, count: reply.pointee.len)
    }
}
#endif
