//
//  FreeTDSConnection.swift
//  TablePro
//
//  Dual-ownership: compiled into BOTH the macOS MSSQLDriver plugin target
//  (Plugins/MSSQLDriverPlugin/ is its FileSystemSynchronizedRootGroup) AND the
//  iOS TableProMobile target (via the cross-project file reference at
//  TableProMobile/TableProMobile.xcodeproj path = ../Plugins/MSSQLDriverPlugin/...).
//  Edits here ship to both platforms, so keep the API neutral (no PluginKit deps).
//

import CFreeTDS
import Darwin
import Foundation
import os
import TableProCoreTypes
import TableProMSSQLCore
import TableProPluginKit

nonisolated private let freetdsLogger = Logger(subsystem: "com.TablePro", category: "FreeTDSConnection")

// What one connection's current request has said, collected by the process-wide handlers db-lib calls.
//
// Every server message is kept in arrival order, because a batch keeps going past most errors and the only place an
// error inside a `SELECT` shows up is the message handler. Both kinds are capped so a loop that prints or fails on
// every pass cannot grow this without bound; the first errors are the ones kept, because the first is what a run
// reports. It is always mutated in place: the handlers run under a process-wide lock, and copying the log out to
// append one message made a batch raising 50,000 errors spend 22 seconds in the handler.
nonisolated private struct FreeTDSDiagnostics {
    static let outputMessageLimit = 1_000
    static let errorMessageLimit = 1_000

    var messages: [MSSQLServerMessage] = []
    var outputMessageCount = 0
    var outputTruncated = false
    var outputTaken = false
    var errorMessageCount = 0
    var droppedErrorCount = 0
    var libraryError = ""
    var connectionEnded = false

    mutating func record(_ message: MSSQLServerMessage) {
        if message.isError {
            guard errorMessageCount < Self.errorMessageLimit || message.endsConnection else {
                droppedErrorCount += 1
                return
            }
            errorMessageCount += 1
            messages.append(message)
            return
        }
        guard outputMessageCount < Self.outputMessageLimit else {
            outputTruncated = true
            return
        }
        outputMessageCount += 1
        messages.append(message)
    }

    mutating func recordLibraryError(_ text: String, number: Int) {
        if libraryError.isEmpty { libraryError = text }
        if MSSQLLibraryError.endsConnection(number) { connectionEnded = true }
    }
}

nonisolated private struct FreeTDSErrorState {
    var perConnection: [UInt: FreeTDSDiagnostics] = [:]
    var global = ""
}

nonisolated private let freetdsErrors = OSAllocatedUnfairLock(initialState: FreeTDSErrorState())

nonisolated private func freetdsConnectionKey(_ dbproc: UnsafeMutablePointer<DBPROCESS>) -> UInt {
    UInt(bitPattern: UnsafeRawPointer(dbproc))
}

nonisolated private func freetdsGetError(for dbproc: UnsafeMutablePointer<DBPROCESS>?) -> String {
    let key = dbproc.map(freetdsConnectionKey)
    return freetdsErrors.withLock { state in
        guard let key, let diagnostics = state.perConnection[key] else { return state.global }
        if let error = diagnostics.messages.first(where: \.isError) {
            return error.text
        }
        return diagnostics.libraryError.isEmpty ? state.global : diagnostics.libraryError
    }
}

nonisolated private func freetdsClearError(for dbproc: UnsafeMutablePointer<DBPROCESS>?) {
    let key = dbproc.map(freetdsConnectionKey)
    freetdsErrors.withLock { state in
        guard let key else {
            state.global = ""
            return
        }
        state.perConnection[key] = FreeTDSDiagnostics()
    }
}

nonisolated private func freetdsDiagnostics(for dbproc: UnsafeMutablePointer<DBPROCESS>) -> FreeTDSDiagnostics {
    let key = freetdsConnectionKey(dbproc)
    return freetdsErrors.withLock { $0.perConnection[key] ?? FreeTDSDiagnostics() }
}

nonisolated private func freetdsRestoreDiagnostics(
    _ diagnostics: FreeTDSDiagnostics,
    for dbproc: UnsafeMutablePointer<DBPROCESS>
) {
    let key = freetdsConnectionKey(dbproc)
    freetdsErrors.withLock { $0.perConnection[key] = diagnostics }
}

// The output of the connection's latest request, handed over once.
nonisolated private func freetdsTakeOutput(
    for dbproc: UnsafeMutablePointer<DBPROCESS>
) -> (lines: [String], isTruncated: Bool) {
    let key = freetdsConnectionKey(dbproc)
    return freetdsErrors.withLock { state in
        guard state.perConnection[key]?.outputTaken == false else { return ([], false) }
        state.perConnection[key]?.outputTaken = true
        guard let diagnostics = state.perConnection[key] else { return ([], false) }
        return (diagnostics.messages.filter(\.isOutput).map(\.text), diagnostics.outputTruncated)
    }
}

// The messages the connection's current request received from `index` on, so a reader that asks after every result
// copies only what is new.
nonisolated private func freetdsMessages(
    for dbproc: UnsafeMutablePointer<DBPROCESS>,
    from index: Int
) -> (messages: [MSSQLServerMessage], droppedErrorCount: Int) {
    let key = freetdsConnectionKey(dbproc)
    return freetdsErrors.withLock { state in
        guard let diagnostics = state.perConnection[key] else { return ([], 0) }
        let arrived = diagnostics.messages.count > index ? Array(diagnostics.messages[index...]) : []
        return (arrived, diagnostics.droppedErrorCount)
    }
}

nonisolated private func freetdsRecordMessage(_ message: MSSQLServerMessage, for dbproc: UnsafeMutablePointer<DBPROCESS>?) {
    guard let dbproc else {
        guard message.isError else { return }
        freetdsErrors.withLock { $0.global = message.text }
        return
    }
    let key = freetdsConnectionKey(dbproc)
    // db-lib hands a login's messages the DBPROCESS it is still building, which has no gate until it is adopted and is
    // freed when the login fails, so the first refusal goes where a failed open reads its reason.
    let refusesLogin = message.isError && freetdsGate(forKey: key) == nil
    freetdsErrors.withLock { state in
        if refusesLogin, state.global.isEmpty {
            state.global = message.text
        }
        state.perConnection[key, default: FreeTDSDiagnostics()].record(message)
    }
}

nonisolated private func freetdsRecordLibraryError(
    _ text: String,
    number: Int,
    for dbproc: UnsafeMutablePointer<DBPROCESS>?
) {
    guard number != MSSQLLibraryError.serverMessageNotice else { return }
    guard let dbproc else {
        freetdsErrors.withLock { state in
            if state.global.isEmpty { state.global = text }
        }
        return
    }
    let key = freetdsConnectionKey(dbproc)
    freetdsErrors.withLock { state in
        state.perConnection[key, default: FreeTDSDiagnostics()].recordLibraryError(text, number: number)
    }
}

nonisolated private func freetdsUnregister(_ dbproc: UnsafeMutablePointer<DBPROCESS>) {
    let key = freetdsConnectionKey(dbproc)
    freetdsErrors.withLock { $0.perConnection[key] = nil }
    freetdsGates.withLock { $0[key] = nil }
}

nonisolated private let freetdsConfigFile = MSSQLFreeTDSConfigFile(
    path: (NSTemporaryDirectory() as NSString).appendingPathComponent("tablepro-freetds-\(UUID().uuidString).conf")
)

// Each open connection's gate, found by its DBPROCESS, because db-lib's interrupt and error handlers are C functions
// that receive nothing else. A gate stays registered until the queue closes its handle: a read that a Stop or a
// disconnect is ending finds the interrupt through it, and without it the read ran on until the server finished.
nonisolated private let freetdsGates = OSAllocatedUnfairLock(initialState: [UInt: MSSQLRequestGate]())

nonisolated private func freetdsRegister(_ gate: MSSQLRequestGate, for dbproc: UnsafeMutablePointer<DBPROCESS>) {
    let key = freetdsConnectionKey(dbproc)
    freetdsGates.withLock { $0[key] = gate }
}

nonisolated private func freetdsGate(forKey key: UInt) -> MSSQLRequestGate? {
    freetdsGates.withLock { $0[key] }
}

// db-lib's interrupt pair. The check runs once a second on the thread waiting on the socket; answering `INT_CANCEL`
// ends that wait as a timeout, which the error handler turns into an attention sent from the same thread.
nonisolated private let freetdsInterruptCheck: DB_DBCHKINTR_FUNC = { dbproc in
    guard let gate = freetdsGate(forKey: UInt(bitPattern: dbproc)), gate.isInterruptRaised else { return 0 }
    return 1
}

nonisolated private let freetdsInterruptHandler: DB_DBHNDLINTR_FUNC = { _ in INT_CANCEL }

nonisolated private let freetdsInitOnce: Void = {
    _ = dbinit()
    freetdsConfigFile.path.withCString { dbsetifile(UnsafeMutablePointer(mutating: $0)) }
    _ = dberrhandle { dbproc, _, dberr, _, dberrstr, oserrstr in
        if dberr == SYBETIME, let dbproc, freetdsGate(forKey: freetdsConnectionKey(dbproc))?.takeInterrupt() == true {
            freetdsLogger.debug("FreeTDS: a Stop interrupted the wait, sending the attention")
            return INT_TIMEOUT
        }
        var msg = "db-lib error \(dberr)"
        if let s = dberrstr { msg += ": \(String(cString: s))" }
        if let s = oserrstr, String(cString: s) != "Success" { msg += " (os: \(String(cString: s)))" }
        freetdsLogger.error("FreeTDS: \(msg)")
        freetdsRecordLibraryError(msg, number: Int(dberr), for: dbproc)
        return INT_CANCEL
    }
    _ = dbmsghandle { dbproc, msgno, msgstate, severity, msgtext, _, procname, line in
        guard let text = msgtext else { return 0 }
        let message = MSSQLServerMessage(
            number: Int(msgno),
            severity: Int(severity),
            state: Int(msgstate),
            line: Int(line),
            procedure: procname.map { String(cString: $0) } ?? "",
            text: String(cString: text)
        )
        if message.isError {
            freetdsLogger.error("FreeTDS msg \(msgno) sev \(severity): \(message.text)")
        } else {
            freetdsLogger.debug("FreeTDS msg \(msgno): \(message.text)")
        }
        freetdsRecordMessage(message, for: dbproc)
        return 0
    }
}()

nonisolated private func freetdsDispatchAsync<T: Sendable>(
    on queue: DispatchQueue,
    execute work: @escaping @Sendable () throws -> T
) async throws -> T {
    try await withCheckedThrowingContinuation { continuation in
        queue.async {
            do {
                let result = try work()
                continuation.resume(returning: result)
            } catch {
                continuation.resume(throwing: error)
            }
        }
    }
}

nonisolated private func freetdsDispatchAsync(
    on queue: DispatchQueue,
    execute work: @escaping @Sendable () throws -> Void
) async throws {
    try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
        queue.async {
            do {
                try work()
                continuation.resume()
            } catch {
                continuation.resume(throwing: error)
            }
        }
    }
}

// nonisolated so this file compiles cleanly under TableProMobile's
// SWIFT_DEFAULT_ACTOR_ISOLATION = MainActor build setting. The class manages its own
// thread safety via a private serial DispatchQueue and NSLock; no main-actor hop needed.
nonisolated final class FreeTDSConnection: @unchecked Sendable {
    private var dbproc: UnsafeMutablePointer<DBPROCESS>?
    private let queue: DispatchQueue
    private let options: MSSQLConnectionOptions
    private let connectTimeoutMilliseconds: Int
    private let lock = NSLock()
    private var _isConnected = false

    // Which calls a Stop reaches. A Stop and a disconnect are the only things here that run off the queue, so they
    // stop a call through this gate and never through db-lib.
    private let requestGate = MSSQLRequestGate()

    private static let loginStartLock = NSLock()
    private static let deadlineQueue = DispatchQueue(label: "com.TablePro.freetds.connect-deadline", qos: .userInitiated)

    var isConnected: Bool {
        lock.lock()
        defer { lock.unlock() }
        return _isConnected
    }

    init(options: MSSQLConnectionOptions, connectTimeoutMilliseconds: Int? = nil) {
        self.options = options
        let fallbackSeconds = max(1, min(options.loginTimeoutSeconds, Int(Int32.max)))
        self.connectTimeoutMilliseconds = connectTimeoutMilliseconds ?? fallbackSeconds * 1_000
        self.queue = DispatchQueue(label: "com.TablePro.freetds.\(options.host).\(options.port)", qos: .userInitiated)
        _ = freetdsInitOnce
    }

    func connect() async throws {
        let attempt = SingleResumeGate<Void>()
        let deadline = MSSQLConnectDeadline(timeoutMilliseconds: connectTimeoutMilliseconds)
        armDeadline(for: attempt, milliseconds: deadline.remainingMilliseconds)

        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
                attempt.install(continuation, alreadyCancelled: Task.isCancelled)
                queue.async { [self] in
                    do {
                        let proc = try openConnection(for: attempt, deadline: deadline)
                        if attempt.win(()) {
                            adopt(proc)
                        } else {
                            teardown(proc)
                        }
                    } catch {
                        attempt.fail(error)
                    }
                }
            }
        } onCancel: {
            attempt.fail(CancellationError())
            freetdsConfigFile.interruptWaits()
        }
    }

    private func openConnection(
        for attempt: SingleResumeGate<Void>,
        deadline: MSSQLConnectDeadline
    ) throws -> UnsafeMutablePointer<DBPROCESS> {
        defer { discardKerberosCache() }
        let entry: MSSQLFreeTDSServerEntry
        do {
            entry = try MSSQLFreeTDSServerEntry(options: options)
        } catch {
            throw MSSQLCoreError.connectionFailed(error.localizedDescription)
        }
        guard let login = dblogin() else {
            throw MSSQLCoreError.connectionFailed("Failed to create login")
        }
        defer { dbloginfree(login) }
        try configure(login)

        let opened: (proc: UnsafeMutablePointer<DBPROCESS>?, refusal: String)
        do {
            opened = try freetdsConfigFile.withEntry(
                entry,
                waitingAtMost: TimeInterval(deadline.remainingMilliseconds) / 1_000,
                givingUpWhen: { attempt.isSettled }
            ) {
                guard !attempt.isSettled else { throw CancellationError() }
                return try open(login, serverName: entry.name, deadline: deadline)
            }
        } catch MSSQLFreeTDSConfigError.nameInUse {
            throw MSSQLCoreError.connectionTimedOut(isKerberos: options.authMethod == .windows)
        } catch let error as MSSQLFreeTDSConfigError {
            throw MSSQLCoreError.connectionFailed(error.localizedDescription)
        }
        guard let proc = opened.proc else {
            throw openFailure(detail: opened.refusal)
        }
        return proc
    }

    private func armDeadline(for attempt: SingleResumeGate<Void>, milliseconds: Int) {
        let isKerberos = options.authMethod == .windows
        Self.deadlineQueue.asyncAfter(deadline: .now() + .milliseconds(milliseconds)) {
            if attempt.fail(MSSQLCoreError.connectionTimedOut(isKerberos: isKerberos)) {
                freetdsConfigFile.interruptWaits()
            }
        }
    }

    // A refused login's reason lands in process-wide state the next login clears, so it is read under the same lock.
    private func open(
        _ login: UnsafeMutablePointer<LOGINREC>,
        serverName: String,
        deadline: MSSQLConnectDeadline
    ) throws -> (proc: UnsafeMutablePointer<DBPROCESS>?, refusal: String) {
        Self.loginStartLock.lock()
        defer { Self.loginStartLock.unlock() }
        freetdsClearError(for: nil)
        let proc = try withKerberosEnvironmentIfNeeded(deadline: deadline) {
            let timeoutMilliseconds = deadline.remainingMilliseconds
            guard timeoutMilliseconds > 0 else {
                throw MSSQLCoreError.connectionTimedOut(isKerberos: options.authMethod == .windows)
            }
            let seconds = Int32(max(1, (timeoutMilliseconds + 999) / 1_000))
            _ = dbsetlogintime(seconds)
            return dbopen(login, serverName)
        }
        return (proc, proc == nil ? freetdsGetError(for: nil) : "")
    }

    private func discardKerberosCache() {
        guard let cachePath = options.kerberosCachePath else { return }
        try? FileManager.default.removeItem(atPath: cachePath)
    }

    private func configure(_ login: UnsafeMutablePointer<LOGINREC>) throws {
        for parameter in MSSQLLoginParameters.build(
            user: options.user,
            password: options.password,
            applicationName: options.applicationName,
            database: options.database
        ) {
            guard dbsetlname(login, parameter.value, parameter.field.dbsetName) == SUCCEED else {
                throw MSSQLCoreError.connectionFailed(parameter.field.refusal)
            }
        }
        guard dbsetlversion(login, UInt8(DBVERSION_74)) == SUCCEED else {
            throw MSSQLCoreError.connectionFailed(String(localized: "FreeTDS could not set up the login."))
        }
        // Entra ID replaces the user name and password with an access token in the LOGIN7
        // FEDAUTH feature extension. Not macOS-only: iOS links the same patched FreeTDS.
        if options.authMethod == .entra {
            guard let token = options.fedAuthToken, !token.isEmpty else {
                throw MSSQLCoreError.connectionFailed(
                    String(localized: "No Microsoft Entra ID access token was supplied.")
                )
            }
            guard dbsetlfedauthtoken(login, token) == SUCCEED else {
                throw MSSQLCoreError.connectionFailed(
                    String(localized: "The Microsoft Entra ID access token was rejected by the driver.")
                )
            }
        }
    }

    private func openFailure(detail: String) -> MSSQLCoreError {
        let msg = detail.isEmpty ? "Check host, port, credentials, and TLS settings" : detail
        if let kind = MSSQLTLSClassifier.classifySSLError(detail) {
            return .tlsHandshakeFailed(kind: kind, serverMessage: detail)
        }
        if options.authMethod == .windows, let kind = KerberosFailureClassifier.classify(detail) {
            return .kerberosAuthFailed(kind: kind, serverMessage: detail)
        }
        return .connectionFailed("Failed to connect to \(options.host):\(options.port): \(msg)")
    }

    private func withKerberosEnvironmentIfNeeded(
        deadline: MSSQLConnectDeadline,
        _ body: () throws -> UnsafeMutablePointer<DBPROCESS>?
    ) throws -> UnsafeMutablePointer<DBPROCESS>? {
        guard options.authMethod == .windows else { return try body() }
        do {
            return try KerberosCredentialCache.using(
                options.kerberosCachePath,
                until: Date(timeIntervalSinceNow: Double(deadline.remainingMilliseconds) / 1_000),
                body
            )
        } catch is KerberosCredentialCache.WaitTimedOut {
            throw MSSQLCoreError.connectionTimedOut(isKerberos: true)
        }
    }

    private func adopt(_ proc: UnsafeMutablePointer<DBPROCESS>) {
        lock.lock()
        dbproc = proc
        _isConnected = true
        lock.unlock()
        freetdsRegister(requestGate, for: proc)
        dbsetinterrupt(proc, freetdsInterruptCheck, freetdsInterruptHandler)
        establishSession(proc)
    }

    private func teardown(_ proc: UnsafeMutablePointer<DBPROCESS>) {
        freetdsUnregister(proc)
        _ = dbclose(proc)
    }

    // A server that refuses one of these still gets a working connection: db-lib's own defaults
    // are wrong rather than fatal, and failing the connect over them would take the database away
    // from a user who could otherwise work in it.
    private func establishSession(_ proc: UnsafeMutablePointer<DBPROCESS>) {
        for statement in MSSQLSessionOptions.establishment {
            guard dbcmd(proc, statement) != FAIL, dbsqlexec(proc) != FAIL else {
                freetdsLogger.error("Session option statement refused: \(statement, privacy: .private)")
                continue
            }
            drainResults(proc)
        }
    }

    private func drainResults(_ proc: UnsafeMutablePointer<DBPROCESS>) {
        while true {
            let resCode = dbresults(proc)
            if resCode == FAIL || resCode == Int32(NO_MORE_RESULTS) {
                break
            }
        }
    }

    // The host asks before every scoped statement, so a session already there is left alone: one round trip less. The
    // server announces each change of the session's database, a rename included, and db-lib keeps the last one, which
    // `apple/scripts/probes/check-mssql-round-trips.sh` compares with DB_NAME(). `USE` also resets the @@ROWCOUNT the
    // user's next batch reads.
    func switchDatabase(_ database: String) async throws {
        let call = requestGate.enqueue()
        try await freetdsDispatchAsync(on: queue) { [self] in
            guard let proc = self.dbproc else {
                throw MSSQLCoreError.notConnected
            }
            try self.requestGate.beginRequest(call)
            defer { self.requestGate.endRequest() }
            // By bytes: two names Swift's String equates can be two databases.
            guard strcmp(dbname(proc), database) != 0 else { return }
            guard dbuse(proc, MSSQLSchemaQueries.dbuseName(database)) != FAIL else {
                if self.requestGate.isCancelled(call) { throw CancellationError() }
                throw MSSQLCoreError.queryFailed("Cannot switch to database '\(database)'")
            }
        }
    }

    // Closing a connection ends what it is running, as it does for any SQL Server client: measured, a statement whose
    // client closed the socket wrote nothing. Only the queue may close the handle and the queue may be inside a read,
    // so the read is stopped the way a Stop stops it and the handle is closed behind it.
    func disconnect() {
        guard let handle = detachHandle() else { return }
        queue.async { [self] in
            teardown(handle)
        }
    }

    // The same close, returning once the handle is closed: SQL Server refuses to drop or restore a database while
    // this session is still in it.
    func disconnectAndWait() async {
        guard let handle = detachHandle() else { return }
        await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
            queue.async { [self] in
                teardown(handle)
                continuation.resume()
            }
        }
    }

    private func detachHandle() -> UnsafeMutablePointer<DBPROCESS>? {
        let handle = dbproc
        dbproc = nil

        lock.lock()
        _isConnected = false
        lock.unlock()

        requestGate.stop()
        return handle
    }

    // A Stop. Safe from any thread, because it only marks the calls: see ``MSSQLRequestGate``.
    func cancelCurrentQuery() {
        requestGate.stop()
    }

    func executeQuery(_ query: String) async throws -> MSSQLRawResult {
        try await read(query, plan: .singleResult).singleResult()
    }

    // A read the host has classified as a query, capped at `rowCap`. Reaching the cap ends the request on the server
    // the way ``MSSQLRequestEnding`` allows, so the statement does not stay behind holding its locks.
    func executeQuery(_ query: String, rowCap: Int, byteLimit: Int? = nil) async throws -> MSSQLRawResult {
        try await read(query, plan: .boundedQuery(rowCap: rowCap, byteLimit: byteLimit)).singleResult()
    }

    // Sends `batch` in one request and reads it to the end. A server error inside it is part of the answer, because
    // the server carries on past most of them.
    //
    // `countsToSkip` is how many statements the caller put in front of the batch, whose row counts are not the batch's.
    func executeBatch(
        _ batch: String,
        rowCap: Int?,
        countsToSkip: Int = 0,
        byteLimit: Int? = nil
    ) async throws -> MSSQLBatchReadout {
        try await read(batch, plan: .batch(rowCap: rowCap, countsToSkip: countsToSkip, byteLimit: byteLimit))
    }

    // One queue turn, so no other call runs while the setting is on.
    func executeShowplan(_ statement: String, showplan: MSSQLShowplan) async throws -> MSSQLBatchReadout {
        let queryToRun = String(statement)
        let call = requestGate.enqueue()
        return try await withTaskCancellationHandler {
            try await freetdsDispatchAsync(on: queue) { [self] in
                try self.showplanSync(queryToRun, showplan: showplan, call: call)
            }
        } onCancel: { [weak self] in
            self?.cancelCurrentQuery()
        }
    }

    private func showplanSync(_ statement: String, showplan: MSSQLShowplan, call: UInt64) throws -> MSSQLBatchReadout {
        let answer: Result<MSSQLBatchReadout, Error>
        do {
            // A Stop can land after the server applied ON, so a failed ON is reset like a failed statement.
            _ = try readSync(showplan.onStatement, call: call, plan: .singleResult, sink: .buffer, isAborted: nil)
                .singleResult()
            answer = .success(try readSync(
                statement,
                call: call,
                plan: .batch(rowCap: 1, countsToSkip: 0),
                sink: .buffer,
                isAborted: nil
            ))
        } catch {
            answer = .failure(error)
        }

        guard let proc = dbproc else { return try answer.get() }
        // The reset clears the session's messages, and the statement's PRINT output is what the next read takes.
        let statementDiagnostics = freetdsDiagnostics(for: proc)
        // Numbered after the statement, so a Stop that ended it does not skip the reset.
        let resetCall = requestGate.enqueue()
        do {
            _ = try readSync(showplan.offStatement, call: resetCall, plan: .singleResult, sink: .buffer, isAborted: nil)
                .singleResult()
        } catch {
            // A session left in showplan mode would plan every later statement instead of running it.
            freetdsLogger.error("Closing the connection: \(showplan.offStatement, privacy: .private) failed")
            disconnect()
            throw MSSQLCoreError.queryFailed(MSSQLShowplan.resetFailedMessage)
        }
        freetdsRestoreDiagnostics(statementDiagnostics, for: proc)
        return try answer.get()
    }

    // What the latest request printed, handed over once.
    func takeServerOutput() async throws -> (lines: [String], isTruncated: Bool) {
        try await freetdsDispatchAsync(on: queue) { [self] in
            guard let proc = self.dbproc else { return (lines: [], isTruncated: false) }
            return freetdsTakeOutput(for: proc)
        }
    }

    private func read(_ query: String, plan: FreeTDSReadPlan) async throws -> MSSQLBatchReadout {
        let queryToRun = String(query)
        let call = requestGate.enqueue()
        return try await withTaskCancellationHandler {
            try await freetdsDispatchAsync(on: queue) { [self] in
                try self.readSync(queryToRun, call: call, plan: plan, sink: .buffer, isAborted: nil)
            }
        } onCancel: { [weak self] in
            self?.cancelCurrentQuery()
        }
    }

    // Runs one call's request to its end. A read that may stop early asks the session first, in the same call so
    // nothing runs between the answer and the read, and a read that cannot costs no extra round trip.
    private func readSync(
        _ query: String,
        call: UInt64,
        plan: FreeTDSReadPlan,
        sink: FreeTDSRowSink,
        isAborted: (@Sendable () -> Bool)?
    ) throws -> MSSQLBatchReadout {
        guard let proc = dbproc else {
            throw MSSQLCoreError.notConnected
        }

        try requestGate.beginRequest(call)
        defer { requestGate.endRequest() }

        let mayStopEarly = plan.endsRequestAtLimit || isAborted != nil
        let ending = try mayStopEarly ? sessionRequestEnding(proc, call: call) : MSSQLRequestEnding.readRest

        freetdsClearError(for: proc)
        if dbcmd(proc, query) == FAIL {
            throw MSSQLCoreError.queryFailed("Failed to prepare query")
        }
        var reader = FreeTDSBatchReader(
            proc: proc,
            plan: plan,
            sink: sink,
            ending: ending,
            userCancelled: { [requestGate] in requestGate.isCancelled(call) },
            consumerStopped: isAborted ?? { false }
        )
        return try reader.read()
    }

    // Sink twin of executeQuery(_:rowCap:): the bounded read, each cell written straight into `sink` from db-lib's buffer.
    func executeBoundedQuery(_ query: String, rowCap: Int, into sink: PluginColumnBatchSink) async throws -> MSSQLSinkReadout {
        try await readIntoSink(query, plan: .boundedQuery(rowCap: rowCap), displayCap: nil, sink: sink)
    }

    // Sink twin of executeQuery(_:): reads the first result set to its end, writes the first `displayCap` rows into
    // `sink` and counts the rest, so the shown rows, the truncation flag and the row count match the row path's trim.
    func executeQuery(_ query: String, displayCap: Int?, into sink: PluginColumnBatchSink) async throws -> MSSQLSinkReadout {
        try await readIntoSink(query, plan: .singleResult, displayCap: displayCap, sink: sink)
    }

    private func readIntoSink(
        _ query: String,
        plan: FreeTDSReadPlan,
        displayCap: Int?,
        sink: PluginColumnBatchSink
    ) async throws -> MSSQLSinkReadout {
        let queryToRun = String(query)
        let call = requestGate.enqueue()
        return try await withTaskCancellationHandler {
            try await freetdsDispatchAsync(on: queue) { [self] in
                try self.readSyncIntoSink(queryToRun, call: call, plan: plan, displayCap: displayCap, sink: sink)
            }
        } onCancel: { [weak self] in
            self?.cancelCurrentQuery()
        }
    }

    // readSync's twin: the same request gate, session ending and command, reading into the column-batch sink. A server
    // error fails the call, as singleResult does, so the host never shows a partial sink.
    private func readSyncIntoSink(
        _ query: String,
        call: UInt64,
        plan: FreeTDSReadPlan,
        displayCap: Int?,
        sink: PluginColumnBatchSink
    ) throws -> MSSQLSinkReadout {
        guard let proc = dbproc else {
            throw MSSQLCoreError.notConnected
        }

        try requestGate.beginRequest(call)
        defer { requestGate.endRequest() }

        let mayStopEarly = plan.endsRequestAtLimit
        let ending = try mayStopEarly ? sessionRequestEnding(proc, call: call) : MSSQLRequestEnding.readRest

        freetdsClearError(for: proc)
        if dbcmd(proc, query) == FAIL {
            throw MSSQLCoreError.queryFailed("Failed to prepare query")
        }
        var reader = FreeTDSBatchReader(
            proc: proc,
            plan: plan,
            sink: .columnBatch(sink, displayCap: displayCap),
            ending: ending,
            userCancelled: { [requestGate] in requestGate.isCancelled(call) },
            consumerStopped: { false }
        )
        let readout = try reader.read()
        if let error = readout.errors.first {
            throw MSSQLCoreError.queryFailed(error.message.text)
        }
        return reader.sinkReadout(rowsAffected: readout.rowsAffected, resultSetsReadPast: readout.resultSetsReadPast)
    }

    // One round trip, about a millisecond against a local server, the same as `SELECT 1`. A server error in the answer
    // reads the rest rather than trusting it.
    private func sessionRequestEnding(
        _ proc: UnsafeMutablePointer<DBPROCESS>,
        call: UInt64
    ) throws -> MSSQLRequestEnding {
        freetdsClearError(for: proc)
        guard dbcmd(proc, MSSQLRequestEnding.sessionQuery) != FAIL else { return .readRest }
        var reader = FreeTDSBatchReader(
            proc: proc,
            plan: .singleResult,
            sink: .buffer,
            ending: .readRest,
            userCancelled: { [requestGate] in requestGate.isCancelled(call) },
            consumerStopped: { false }
        )
        let answer = try reader.read()
        return MSSQLRequestEnding(sessionAnswer: answer.errors.isEmpty ? answer.resultSets.first : nil)
    }

    // `isAborted` is how a consumer that stopped reaches this loop. It is a closure rather than a
    // PluginKit type because this file is compiled into the iOS app too and may not import
    // PluginKit. It is polled instead of `Task.isCancelled`, which is always false here: the body
    // runs inside a bare `queue.async` with no task context. A consumer that stops ends the request
    // the way a capped read does.
    //
    // `addsVariantTypes` ends each row with the base types of its sql_variant values.
    //
    // Only the request's first result set is streamed. A later one is read past, so the statements behind it still
    // run, and a server error anywhere in the request finishes the stream with that error.
    func streamQuery(
        _ query: String,
        addsVariantTypes: Bool = false,
        isAborted: (@Sendable () -> Bool)? = nil,
        continuation: AsyncThrowingStream<MSSQLStreamElement, Error>.Continuation
    ) async throws {
        let queryToRun = String(query)
        let call = requestGate.enqueue()
        try await withTaskCancellationHandler {
            try await freetdsDispatchAsync(on: queue) { [self] in
                do {
                    let readout = try self.readSync(
                        queryToRun,
                        call: call,
                        plan: .stream(addsVariantTypes: addsVariantTypes),
                        sink: .stream(continuation),
                        isAborted: isAborted
                    )
                    if let error = readout.errors.first {
                        continuation.finish(throwing: MSSQLCoreError.queryFailed(error.message.text))
                        return
                    }
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
        } onCancel: { [weak self] in
            self?.cancelCurrentQuery()
        }
    }

    static func columnType(fromFreeTDSToken token: Int32) -> MSSQLColumnType {
        switch token {
        case Int32(SYBCHAR): return .char
        case Int32(SYBVARCHAR): return .varchar
        case Int32(SYBTEXT): return .text
        case Int32(SYBNCHAR): return .nchar
        case Int32(SYBNVARCHAR): return .nvarchar
        case Int32(SYBNTEXT): return .ntext
        case Int32(SYBINT1): return .tinyInt
        case Int32(SYBINT2): return .smallInt
        case Int32(SYBINT4): return .int
        case Int32(SYBINT8): return .bigInt
        case Int32(SYBFLT8): return .float
        case Int32(SYBREAL): return .real
        case Int32(SYBDECIMAL), Int32(SYBNUMERIC): return .decimal
        case Int32(SYBMONEY): return .money
        case Int32(SYBMONEY4): return .smallMoney
        case Int32(SYBBIT): return .bit
        case Int32(SYBBINARY): return .binary
        case Int32(SYBVARBINARY): return .varbinary
        case Int32(SYBIMAGE): return .image
        case Int32(SYBDATETIME): return .dateTime
        case Int32(SYBDATETIME4): return .smallDateTime
        case Int32(SYBDATETIMN): return .dateTimeN
        case 40: return .date
        case 41: return .time
        case 42: return .dateTime2
        case 43: return .dateTimeOffset
        case Int32(SYBUNIQUE): return .uniqueIdentifier
        case 98: return .sqlVariant
        // db-lib has no conversion for a CLR type (geography, geometry, hierarchyid), whose value on the wire is the
        // type's serialized bytes.
        case 240: return .varbinary
        default: return .unknown(token)
        }
    }

    fileprivate static func columnValueAsString(
        proc: UnsafeMutablePointer<DBPROCESS>,
        ptr: UnsafePointer<BYTE>,
        srcToken: Int32,
        srcLen: DBINT,
        type: MSSQLColumnType,
        buffer: UnsafeMutableBufferPointer<BYTE>
    ) -> String? {
        if let native = MSSQLNativeCellText.text(UnsafeRawBufferPointer(start: ptr, count: Int(srcLen)), type: type) {
            return native
        }
        let converted = dbconvert(proc, srcToken, ptr, srcLen, Int32(SYBCHAR), buffer.baseAddress, DBINT(buffer.count))
        guard converted > 0,
              let raw = String(bytes: UnsafeBufferPointer(rebasing: buffer[..<Int(converted)]), encoding: .utf8)
        else { return nil }
        if type == .dateTimeOffset {
            var parts = DBDATEREC2()
            if dbanydatecrack(proc, &parts, srcToken, ptr) == SUCCEED,
               let value = MSSQLDatetimeFormatter.dateTimeOffset(raw, offsetMinutes: Int(parts.tzone)) {
                return value
            }
            freetdsLogger.warning("dbanydatecrack failed on a datetimeoffset, so the value reads without its offset")
        }
        if type.isDateOrTime {
            return MSSQLDatetimeFormatter.reformat(raw, type: type) ?? raw
        }
        return raw
    }
}

nonisolated private extension MSSQLLoginField {
    var dbsetName: Int32 {
        switch self {
        case .user: return Int32(DBSETUSER)
        case .password: return Int32(DBSETPWD)
        case .application: return Int32(DBSETAPP)
        case .nationalLanguage: return Int32(DBSETNATLANG)
        case .charset: return Int32(DBSETCHARSET)
        case .database: return Int32(DBSETDBNAME)
        }
    }

    var refusal: String {
        switch self {
        case .user:
            return String(localized: "The user name is longer than the 128 bytes FreeTDS takes.")
        case .password:
            return String(localized: "The password is longer than the 128 bytes FreeTDS takes.")
        case .database:
            return String(localized: "The database name is longer than the 128 bytes FreeTDS takes.")
        case .application, .nationalLanguage, .charset:
            return String(localized: "FreeTDS could not set up the login.")
        }
    }
}

// How much of a request one call keeps.
//
// A bounded read's row cap or byte limit ends the whole request (`endsRequestAtLimit`), the way
// ``MSSQLRequestEnding`` allows.
// Every other limit is one the request goes on past: the rest of that result set is read and dropped, and the read
// carries on with the next, because a batch's later statements still have to run.
nonisolated private struct FreeTDSReadPlan: Sendable {
    let keptResultSetLimit: Int
    let rowCap: Int?
    let endsRequestAtLimit: Bool
    let rowBudget: Int

    // Results without columns at the head of the request whose counts are not the request's own: a statement the
    // caller put in front of the batch, such as the declaration that binds its parameters.
    var leadingCountsToSkip = 0
    var byteLimit: Int?
    var addsVariantTypes = false

    static let singleResult = FreeTDSReadPlan(
        keptResultSetLimit: 1,
        rowCap: nil,
        endsRequestAtLimit: false,
        rowBudget: MSSQLRowLimits.emergencyMax
    )

    static func stream(addsVariantTypes: Bool) -> FreeTDSReadPlan {
        FreeTDSReadPlan(
            keptResultSetLimit: 1,
            rowCap: nil,
            endsRequestAtLimit: false,
            rowBudget: .max,
            addsVariantTypes: addsVariantTypes
        )
    }

    static func boundedQuery(rowCap: Int, byteLimit: Int? = nil) -> FreeTDSReadPlan {
        FreeTDSReadPlan(
            keptResultSetLimit: 1,
            rowCap: max(rowCap, 1),
            endsRequestAtLimit: true,
            rowBudget: MSSQLRowLimits.emergencyMax,
            byteLimit: byteLimit
        )
    }

    static func batch(rowCap: Int?, countsToSkip: Int, byteLimit: Int? = nil) -> FreeTDSReadPlan {
        FreeTDSReadPlan(
            keptResultSetLimit: MSSQLRowLimits.batchResultSetLimit,
            rowCap: rowCap.map { max($0, 1) },
            endsRequestAtLimit: false,
            rowBudget: MSSQLRowLimits.emergencyMax,
            leadingCountsToSkip: countsToSkip,
            byteLimit: byteLimit
        )
    }
}

nonisolated private enum FreeTDSRowSink {
    case buffer
    case stream(AsyncThrowingStream<MSSQLStreamElement, Error>.Continuation)
    // The #4523 column-batch sink: each cell goes straight into the core store, no `[[MSSQLRawCell]]`. `displayCap`
    // bounds the rows written for the row path's post-read trim; nil writes every row the read keeps.
    case columnBatch(PluginColumnBatchSink, displayCap: Int?)
}

// The shape and run of a sink-filled read, the rows already in the sink. The row count is the first result set's,
// before any trim, so it reads back as the row path's `rowsAffected`.
nonisolated struct MSSQLSinkReadout: Sendable {
    let columns: [MSSQLColumnDescriptor]
    let rowsAffected: Int
    let isTruncated: Bool
    let resultSetsNotShown: Int
    let variantTypes: [Int: [String?]]
}

// Reads one request to its end, or ends it early, so the connection is never left with results nobody will read.
//
// db-lib reports a failed statement as a `FAIL` from `dbresults` and then carries on to the next one, and it refuses
// `dbresults` while a result set still has rows unread, failing with 20019 for as long as nothing reads them. So every
// exit here reads on to `NO_MORE_RESULTS` or ends the request with an attention. None leaves the rest for the next
// call: a statement left unread stays suspended on the server holding its locks, and the next call has to read all of
// it before the server answers.
//
// This is the only thread that reads the connection, so it is the one that answers a Stop. It looks for one after
// every db-lib call and ends the request with `dbcancel`; a Stop that lands while db-lib waits on the socket reaches
// that wait through the interrupt handler, which sends the attention from here and ends the wait. Rows are skipped one
// at a time rather than with `dbcanquery`, which reads a whole result set without once waiting a second on the socket,
// so a Stop during it was never seen: measured over 30 million rows.
//
// A result set counts only when no server error arrived while it was read: `SELECT 1/0` sends its columns and then
// its error, and a conversion error cuts a scan short with `dbnextrow` answering `NO_MORE_ROWS`, so both would
// otherwise read as a successful result with too few rows.
nonisolated private struct FreeTDSBatchReader {
    // Wide enough for every type `dbconvert` still spells: a decimal of 38 digits, money, a float and a datetimeoffset.
    private static let conversionBufferSize = 256

    private enum ResultSetEnd {
        case readToEnd
        case stoppedEarly
    }

    private let proc: UnsafeMutablePointer<DBPROCESS>
    private let plan: FreeTDSReadPlan
    private let sink: FreeTDSRowSink
    private let ending: MSSQLRequestEnding
    private let userCancelled: () -> Bool
    private let consumerStopped: () -> Bool

    private var kept: [MSSQLRawResult] = []
    private var keptCount = 0
    private var readPastCount = 0
    private var rowsAffected = 0
    private var rowsKept = 0
    private var budget: MSSQLReadBudget
    private var streamBatch = MSSQLStreamBatchSize()
    private var errors: [MSSQLPlacedError] = []
    private var droppedErrorCount = 0
    private var absorbedMessageCount = 0
    private var headerStreamed = false
    private var countsSkipped = 0

    // Column-batch sink state. `sinkColumns` empty means no result set carried columns, so the readout reports the
    // request's affected-row count, as singleResult does for a result-less request.
    private var sinkColumns: [MSSQLColumnDescriptor] = []
    private var sinkRowsWritten = 0
    private var sinkRowCount = 0
    private var sinkTruncated = false
    private var sinkDidBegin = false
    private var sinkVariantTypes: [Int: [String?]] = [:]

    // Set when the read stopped keeping results early in a session that may not be sent an attention, so it reads
    // past the rest of the request instead.
    private var isReadingPastRest = false

    // Every error the request raised, the ones past the stored cap included. Whether a `FAIL` has a server error behind
    // it is read off this, not off the kept errors: once the cap was reached a failing statement added nothing to
    // those, and read as db-lib failing the whole request.
    private var errorTotal: Int {
        errors.count + droppedErrorCount
    }

    init(
        proc: UnsafeMutablePointer<DBPROCESS>,
        plan: FreeTDSReadPlan,
        sink: FreeTDSRowSink,
        ending: MSSQLRequestEnding,
        userCancelled: @escaping () -> Bool,
        consumerStopped: @escaping () -> Bool
    ) {
        self.proc = proc
        self.plan = plan
        self.sink = sink
        self.ending = ending
        self.userCancelled = userCancelled
        self.consumerStopped = consumerStopped
        budget = MSSQLReadBudget(byteLimit: plan.byteLimit)
    }

    mutating func read() throws -> MSSQLBatchReadout {
        let executed = dbsqlexec(proc)
        try cancelIfUserAsked()
        absorbMessages()
        if executed == FAIL, errorTotal == 0 {
            try failWithoutServerError()
        }

        while true {
            if !isReadingPastRest, consumerStopped() {
                guard try stopEarly() else { break }
            }
            let errorsBefore = errorTotal
            let code = dbresults(proc)
            try cancelIfUserAsked()
            absorbMessages()
            if code == Int32(NO_MORE_RESULTS) {
                break
            }
            if code == FAIL {
                if errorTotal == errorsBefore {
                    try failWithoutServerError()
                }
                continue
            }
            let columnCount = Int(dbnumcols(proc))
            guard columnCount > 0 else {
                recordCount()
                continue
            }
            guard keptCount < plan.keptResultSetLimit, !headerStreamed, !isReadingPastRest else {
                try readPast(errorsBefore: errorsBefore)
                continue
            }
            if try readResultSet(columnCount: columnCount, errorsBefore: errorsBefore) == .stoppedEarly {
                guard try stopEarly() else { break }
            }
        }

        finishColumnBatch()
        try failIfConnectionEnded()
        finishCountOnlyStream()
        return MSSQLBatchReadout(
            resultSets: kept,
            rowsAffected: rowsAffected,
            errors: errors,
            errorsNotKept: droppedErrorCount,
            resultSetsReadPast: readPastCount
        )
    }

    // Ends the sink once the request is read. A request with no result set (DML) never began it, so it begins an empty
    // one here, as the row path hands back an empty result.
    private mutating func finishColumnBatch() {
        guard case .columnBatch(let batchSink, _) = sink else { return }
        if !sinkDidBegin {
            batchSink.begin(columns: [], columnTypeNames: [], columnKinds: nil)
            sinkDidBegin = true
        }
        _ = batchSink.endBatch()
    }

    func sinkReadout(rowsAffected: Int, resultSetsReadPast: Int) -> MSSQLSinkReadout {
        MSSQLSinkReadout(
            columns: sinkColumns,
            rowsAffected: sinkColumns.isEmpty ? rowsAffected : sinkRowCount,
            isTruncated: sinkTruncated,
            resultSetsNotShown: sinkColumns.isEmpty ? 0 : resultSetsReadPast,
            variantTypes: sinkVariantTypes
        )
    }

    private mutating func readResultSet(columnCount: Int, errorsBefore: Int) throws -> ResultSetEnd {
        let described = (1...columnCount).map(describeColumn)
        let descriptors = described.map(\.descriptor)
        let tokens = described.map(\.token)
        let buffer = UnsafeMutableBufferPointer<BYTE>.allocate(capacity: Self.conversionBufferSize)
        defer { buffer.deallocate() }
        let variantColumns = descriptors.indices.filter { descriptors[$0].type == .sqlVariant }
        var variantTypes = MSSQLVariantTypeColumns(columns: variantColumns)
        let addsTypes = plan.addsVariantTypes && !variantColumns.isEmpty
        if case .stream(let continuation) = sink {
            let header = addsTypes
                ? variantTypes.header(addedTo: descriptors)
                : MSSQLStreamElement.header(columns: descriptors, variantTypes: [:])
            _ = PluginRowStream.deliverBlocking(header, to: continuation, stops: readerStopped)
            headerStreamed = true
        }
        if case .columnBatch(let batchSink, _) = sink, !sinkDidBegin {
            // Untyped columns (columnKinds nil): the store reads every cell back verbatim, so sort, filter and display
            // match the row path byte for byte.
            batchSink.begin(
                columns: descriptors.map(\.name),
                columnTypeNames: descriptors.map { $0.type.canonicalName },
                columnKinds: nil
            )
            sinkDidBegin = true
            sinkColumns = descriptors
        }

        var rows: [[MSSQLRawCell]] = []
        var rowCount = 0
        var isTruncated = false
        var end = ResultSetEnd.readToEnd

        while true {
            let rowCode = dbnextrow(proc)
            try cancelIfUserAsked()
            if rowCode == Int32(NO_MORE_ROWS) || rowCode == FAIL {
                break
            }
            if consumerStopped() {
                end = .stoppedEarly
                break
            }
            if let cap = plan.rowCap, rowCount >= cap {
                isTruncated = true
                guard plan.endsRequestAtLimit else {
                    try skipRows()
                    break
                }
                end = .stoppedEarly
                break
            }
            if rowsKept >= plan.rowBudget || budget.isSpent {
                isTruncated = true
                try skipRows()
                break
            }
            switch sink {
            case .columnBatch(let batchSink, let displayCap):
                // Rows past the display cap are counted but not written, so the readout reports the full count and the
                // sink holds only the shown rows, as the row path reads to the end then trims.
                if sinkRowsWritten < (displayCap ?? Int.max) {
                    writeRow(descriptors, tokens: tokens, buffer: buffer, into: batchSink)
                    variantTypes.append { heldVariantType($0) }
                    _ = batchSink.endRow()
                    sinkRowsWritten += 1
                }
            case .buffer:
                let row = readRow(descriptors, tokens: tokens, buffer: buffer)
                variantTypes.append { heldVariantType($0) }
                budget.keep(row)
                rows.append(row)
            case .stream:
                var row = readRow(descriptors, tokens: tokens, buffer: buffer)
                if addsTypes { row += variantColumns.map { heldVariantType($0).map(MSSQLRawCell.string) ?? .null } }
                budget.keep(row)
                rows.append(row)
            }
            rowCount += 1
            rowsKept += 1
            streamIfFull(&rows)
            if budget.isSpent {
                isTruncated = true
                guard plan.endsRequestAtLimit else {
                    try skipRows()
                    break
                }
                end = .stoppedEarly
                break
            }
        }
        streamRemaining(&rows)

        absorbMessages()
        guard errorTotal == errorsBefore else { return end }
        keptCount += 1
        if case .buffer = sink {
            kept.append(MSSQLRawResult(
                columns: descriptors, rows: rows, affectedRows: rows.count, isTruncated: isTruncated,
                variantTypes: variantTypes.byColumn
            ))
        }
        if case .columnBatch(_, let displayCap) = sink {
            sinkRowCount = rowCount
            sinkVariantTypes = variantTypes.byColumn
            sinkTruncated = isTruncated || (displayCap.map { rowCount > $0 } ?? false)
        }
        return end
    }

    // Stops keeping anything more of the request, and answers whether the read goes on. An attention ends the request
    // on the server now. Otherwise the rest of the current result set is skipped here and the loop reads past what
    // follows, so the request still ends inside this call.
    private mutating func stopEarly() throws -> Bool {
        switch ending {
        case .attention:
            _ = dbcancel(proc)
            return false
        case .readRest:
            try skipRows()
            isReadingPastRest = true
            return true
        }
    }

    private mutating func readPast(errorsBefore: Int) throws {
        try skipRows()
        absorbMessages()
        guard errorTotal == errorsBefore else { return }
        readPastCount += 1
    }

    private func skipRows() throws {
        while true {
            let code = dbnextrow(proc)
            try cancelIfUserAsked()
            if code == Int32(NO_MORE_ROWS) || code == FAIL { return }
        }
    }

    private mutating func recordCount() {
        guard countsSkipped >= plan.leadingCountsToSkip else {
            countsSkipped += 1
            return
        }
        let count = Int(dbcount(proc))
        guard count >= 0 else { return }
        rowsAffected += count
    }

    private func describeColumn(_ index: Int) -> (descriptor: MSSQLColumnDescriptor, token: Int32) {
        let column = Int32(index)
        let name = dbcolname(proc, column).map { String(cString: $0) } ?? "col\(index)"
        let token = dbcoltype(proc, column)
        return (MSSQLColumnDescriptor(name: name, type: FreeTDSConnection.columnType(fromFreeTDSToken: token)), token)
    }

    // The column types are the result set's, read once in `readResultSet`, and one conversion buffer serves every cell.
    private func readRow(
        _ descriptors: [MSSQLColumnDescriptor],
        tokens: [Int32],
        buffer: UnsafeMutableBufferPointer<BYTE>
    ) -> [MSSQLRawCell] {
        var row: [MSSQLRawCell] = []
        row.reserveCapacity(descriptors.count)
        for offset in descriptors.indices {
            row.append(readCell(offset, type: descriptors[offset].type, token: tokens[offset], buffer: buffer))
        }
        return row
    }

    nonisolated private struct Cell {
        let reading: MSSQLCellReading
        let pointer: UnsafeMutablePointer<BYTE>?
        let length: DBINT
        let type: MSSQLColumnType
        let token: Int32
    }

    // A sql_variant cell is read as a cell of the type its value has in this row.
    private func locateCell(_ offset: Int, type: MSSQLColumnType, token: Int32) -> Cell {
        let column = Int32(offset + 1)
        let pointer = dbdata(proc, column)
        let length = dbdatlen(proc, column)
        guard type == .sqlVariant else {
            let reading = MSSQLCellReading(type: type, hasData: pointer != nil, length: Int(length))
            return Cell(reading: reading, pointer: pointer, length: length, type: type, token: token)
        }
        let heldToken = dbvarianttype(proc, column)
        let held = heldToken < 0 ? nil : FreeTDSConnection.columnType(fromFreeTDSToken: heldToken)
        let reading = MSSQLCellReading(variantHolding: held, length: Int(length))
        return Cell(reading: reading, pointer: pointer, length: length, type: held ?? type, token: heldToken)
    }

    // The type a sql_variant cell's value has, as `SQL_VARIANT_PROPERTY` would describe it.
    private func heldVariantType(_ offset: Int) -> String? {
        let column = Int32(offset + 1)
        let token = dbvarianttype(proc, column)
        guard token >= 0, let pointer = dbdata(proc, column) else { return nil }
        return MSSQLVariantType.properties(
            of: FreeTDSConnection.columnType(fromFreeTDSToken: token),
            isNumeric: token == Int32(SYBNUMERIC),
            bytes: UnsafeRawBufferPointer(start: pointer, count: Int(dbdatlen(proc, column)))
        )
    }

    private func readCell(
        _ offset: Int,
        type: MSSQLColumnType,
        token: Int32,
        buffer: UnsafeMutableBufferPointer<BYTE>
    ) -> MSSQLRawCell {
        let cell = locateCell(offset, type: type, token: token)
        switch cell.reading {
        case .null:
            return .null
        case .emptyText:
            return .string("")
        case .bytes:
            guard let pointer = cell.pointer else { return .bytes(Data()) }
            return .bytes(Data(bytes: pointer, count: Int(cell.length)))
        case .text:
            guard let pointer = cell.pointer,
                  let text = FreeTDSConnection.columnValueAsString(
                      proc: proc,
                      ptr: pointer,
                      srcToken: cell.token,
                      srcLen: cell.length,
                      type: cell.type,
                      buffer: buffer
                  ) else { return .null }
            return .string(text)
        }
    }

    // writeRow/writeCell are readRow/readCell's sink twins: each cell goes straight into the sink with the bytes
    // `MSSQLRawCell` -> `asPluginCell` produces, with no cell held as an `MSSQLRawCell` or a `PluginCellValue`.
    private func writeRow(
        _ descriptors: [MSSQLColumnDescriptor],
        tokens: [Int32],
        buffer: UnsafeMutableBufferPointer<BYTE>,
        into sink: PluginColumnBatchSink
    ) {
        for offset in descriptors.indices {
            writeCell(offset, type: descriptors[offset].type, token: tokens[offset], buffer: buffer, into: sink)
        }
    }

    private func writeCell(
        _ offset: Int,
        type: MSSQLColumnType,
        token: Int32,
        buffer: UnsafeMutableBufferPointer<BYTE>,
        into sink: PluginColumnBatchSink
    ) {
        let cell = locateCell(offset, type: type, token: token)
        switch cell.reading {
        case .null:
            sink.appendNull(column: offset)
        case .emptyText:
            // `.string("")` -> `.text("")`.
            sink.appendText(column: offset, utf8: "")
        case .bytes:
            // `.bytes(Data(ptr, len))`; the same bytes, copied once from db-lib's buffer.
            let count = cell.pointer == nil ? 0 : Int(cell.length)
            sink.appendBytes(column: offset, UnsafeRawBufferPointer(start: cell.pointer, count: count))
        case .text:
            guard let pointer = cell.pointer,
                  let text = FreeTDSConnection.columnValueAsString(
                      proc: proc,
                      ptr: pointer,
                      srcToken: cell.token,
                      srcLen: cell.length,
                      type: cell.type,
                      buffer: buffer
                  ) else {
                sink.appendNull(column: offset)
                return
            }
            // `.string(text)` -> `.text(text)`; the decoded or formatted String's UTF-8, which `columnValueAsString` owns.
            sink.appendText(column: offset, utf8: text)
        }
    }

    // A reader that left or a Stop is handled at the top of the row loop.
    private mutating func streamIfFull(_ rows: inout [[MSSQLRawCell]]) {
        guard case .stream(let continuation) = sink, let last = rows.last else { return }
        streamBatch.add(last)
        guard streamBatch.isFull,
              PluginRowStream.deliverBlocking(.rows(rows), to: continuation, stops: readerStopped)
        else { return }
        rows.removeAll(keepingCapacity: true)
        streamBatch.reset()
    }

    private func streamRemaining(_ rows: inout [[MSSQLRawCell]]) {
        guard case .stream(let continuation) = sink, !rows.isEmpty else { return }
        _ = PluginRowStream.deliverBlocking(.rows(rows), to: continuation, stops: readerStopped)
        rows.removeAll()
    }

    private func finishCountOnlyStream() {
        guard case .stream(let continuation) = sink, !headerStreamed, errorTotal == 0 else { return }
        _ = PluginRowStream.deliverBlocking(.affectedRows(rowsAffected), to: continuation, stops: readerStopped)
    }

    private func readerStopped() -> Bool {
        userCancelled() || consumerStopped()
    }

    private mutating func absorbMessages() {
        let arrival = freetdsMessages(for: proc, from: absorbedMessageCount)
        droppedErrorCount = arrival.droppedErrorCount
        for message in arrival.messages where message.isError {
            errors.append(MSSQLPlacedError(message: message, precedingResultSetCount: keptCount))
        }
        absorbedMessageCount += arrival.messages.count
    }

    // A Stop the user asked for ends the request on the server, which is what they asked for, whatever the session
    // holds. When the interrupt handler already sent the attention, `dbcancel` finds the request over and returns at
    // once: measured, 0 ms.
    private func cancelIfUserAsked() throws {
        guard userCancelled() else { return }
        _ = dbcancel(proc)
        throw CancellationError()
    }

    // db-lib failed the request with no server error to explain it: the connection is gone, or db-lib refused the
    // call. Reading further would never end, so on a live connection an attention ends whatever the request left, and
    // the next call does not find it pending.
    private func failWithoutServerError() throws -> Never {
        let diagnostics = freetdsDiagnostics(for: proc)
        if diagnostics.connectionEnded {
            throw MSSQLCoreError.connectionFailed(diagnostics.libraryError)
        }
        _ = dbcancel(proc)
        let detail = diagnostics.libraryError.isEmpty ? "Query execution failed" : diagnostics.libraryError
        throw MSSQLCoreError.queryFailed(detail)
    }

    private func failIfConnectionEnded() throws {
        if let fatal = errors.first(where: { $0.message.endsConnection }) {
            throw MSSQLCoreError.connectionFailed(fatal.message.text)
        }
        let diagnostics = freetdsDiagnostics(for: proc)
        guard diagnostics.connectionEnded else { return }
        throw MSSQLCoreError.connectionFailed(diagnostics.libraryError)
    }
}
