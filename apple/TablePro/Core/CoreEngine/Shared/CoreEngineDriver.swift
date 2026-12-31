import Foundation
import os
import TableProFFI
import TableProPluginKit

// The engine-agnostic fields every core-backed driver keeps. One lock holds them.
nonisolated struct CoreEngineState {
    var session: EngineSession?
    var server: ServerIdentity?
    var holdsTransaction = false
    var stops: [UUID: @Sendable () -> Void] = [:]
}

// Shared scaffolding for a database engine that runs on the Rust core through TableProFFI's EngineSession.
// A subclass fills the hooks and keeps its own locked state for engine-specific fields; the session, cancellation,
// error wrapping and transaction plumbing stay here. OracleEngineDriver is the first engine on it.
nonisolated class CoreEngineDriver: @unchecked Sendable {
    let config: DriverConnectionConfig
    let coreState = OSAllocatedUnfairLock(uncheckedState: CoreEngineState())

    init(config: DriverConnectionConfig) {
        self.config = config
    }

    static let clientVersion =
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""

    // MARK: - Per-engine hooks

    // The core options this engine connects with, mapped from the connection config.
    func connectOptions() throws -> EngineOptions {
        preconditionFailure("CoreEngineDriver subclass must override connectOptions()")
    }

    // The product name shown in the server identity.
    var serverProductName: String {
        preconditionFailure("CoreEngineDriver subclass must override serverProductName")
    }

    // Maps a core error raised during the login handshake. Built eagerly from the options.
    func loginErrorMap(options: EngineOptions) -> (any Error) -> any Error {
        preconditionFailure("CoreEngineDriver subclass must override loginErrorMap(options:)")
    }

    // Maps a core error raised while a statement runs. Built eagerly, so it captures the transaction state at call start.
    func statementErrorMap() -> (any Error) -> any Error {
        preconditionFailure("CoreEngineDriver subclass must override statementErrorMap()")
    }

    // Runs once a login succeeds, before the session is installed. The engine stores its own post-login state here.
    func establishLogin(on session: EngineSession) async throws {}

    // Clears the engine's own state on disconnect.
    func clearEngineState() {}

    // A guard the engine runs before a call that reads the objects the catalog listed.
    func prepareListedCall() async throws {}

    // A last chance to remap the error a transaction settle raised.
    func mapSettleError(_ error: any Error) -> any Error { error }

    // The error thrown when a call runs without a session.
    func notConnectedError() -> any Error { CoreEngineError.notConnected }

    // MARK: - State a subclass reads

    var engine: EngineSession? { coreState.withLockUnchecked { $0.session } }

    func openEngine() throws -> EngineSession {
        guard let engine else { throw notConnectedError() }
        return engine
    }

    var holdsTransaction: Bool { coreState.withLockUnchecked { $0.holdsTransaction } }

    var connectedServer: ServerIdentity? { coreState.withLockUnchecked { $0.server } }

    // The engine records what a run said about its transaction. The caller's value stands where the server says nothing.
    func noteTransactionState(_ tag: TransactionStateTag, previous: Bool) {
        coreState.withLockUnchecked { state in
            switch tag {
            case .idle: state.holdsTransaction = false
            case .inTransaction, .failed: state.holdsTransaction = true
            case .unknown: state.holdsTransaction = previous
            }
        }
    }

    // MARK: - Calls

    // A call that reads the objects the catalog listed; the engine's guard runs first.
    func call<Value: Sendable>(_ body: (EngineSession, CancelToken) async throws -> Value) async throws -> Value {
        try await prepareListedCall()
        return try await callSession(body)
    }

    func callSession<Value: Sendable>(
        _ body: (EngineSession, CancelToken) async throws -> Value
    ) async throws -> Value {
        let engine = try openEngine()
        return try await CoreEngineCall.run(mapError: statementErrorMap()) { cancel in
            try await stoppable(by: { cancel.cancel() }) { try await body(engine, cancel) }
        }
    }

    func stoppable<Value>(
        by stop: @escaping @Sendable () -> Void,
        _ body: () async throws -> Value
    ) async rethrows -> Value {
        let id = UUID()
        coreState.withLockUnchecked { $0.stops[id] = stop }
        defer { coreState.withLockUnchecked { $0.stops[id] = nil } }
        return try await body()
    }

    // For a host that stops the driver rather than the task that waits on it.
    func cancelQuery() throws {
        let stops = coreState.withLockUnchecked { $0.stops }
        for stop in stops.values { stop() }
    }

    // MARK: - Connection

    func connect() async throws {
        let options = try connectOptions()
        let mapError = loginErrorMap(options: options)
        let forwarder = config.openForward.map(CoreEngineForwarder.init)
        let session = try await CoreEngineCall.run(mapError: mapError) { cancel in
            try await connectEngine(options: options, password: config.password, forwarder: forwarder, cancel: cancel)
        }
        do {
            try await establishLogin(on: session)
            coreState.withLockUnchecked { $0 = CoreEngineState(session: session, server: session.server()) }
        } catch {
            try? await session.close()
            throw error
        }
    }

    func disconnect() {
        let session = coreState.withLockUnchecked { state -> EngineSession? in
            defer { state = CoreEngineState() }
            return state.session
        }
        clearEngineState()
        guard let session else { return }
        Task { try? await session.close() }
    }

    func ping() async throws {
        try await callSession { try await $0.ping(cancel: $1) }
    }

    func applyQueryTimeout(_ seconds: Int) async throws {
        engine?.setStatementTimeout(timeoutMs: seconds > 0 ? UInt64(seconds) * 1_000 : nil)
    }

    var hasLostConnection: Bool { engine?.isLost() ?? false }

    var serverVersion: String? {
        coreState.withLockUnchecked { $0.server.flatMap { $0.report ?? $0.version } }
    }

    var serverIdentity: PluginServerIdentity? {
        let product = serverProductName
        return coreState.withLockUnchecked { state in
            state.server.map { PluginServerIdentity(product: product, version: $0.version, report: $0.report) }
        }
    }

    // MARK: - Transactions

    func beginTransaction() async throws {
        try await callSession { try await $0.begin(cancel: $1) }
        coreState.withLockUnchecked { $0.holdsTransaction = true }
    }

    func commitTransaction() async throws {
        try await settleTransaction { try await $0.commit(cancel: $1) }
        coreState.withLockUnchecked { $0.holdsTransaction = false }
    }

    func rollbackTransaction() async throws {
        try await settleTransaction { try await $0.rollBack(cancel: $1) }
        coreState.withLockUnchecked { $0.holdsTransaction = false }
    }

    // A stop meant for a statement must not leave its transaction half settled.
    private func settleTransaction(_ body: (EngineSession, CancelToken) async throws -> Void) async throws {
        let engine = try openEngine()
        do {
            try await CoreEngineCall.run(mapError: statementErrorMap()) { try await body(engine, $0) }
        } catch {
            throw mapSettleError(error)
        }
    }

    func sessionTransactionState() async -> PluginSessionTransactionState {
        guard let engine, let tag = try? await engine.transactionState(cancel: nil) else { return .unknown }
        return Self.transactionState(tag)
    }

    static func transactionState(_ tag: TransactionStateTag) -> PluginSessionTransactionState {
        switch tag {
        case .idle: .idle
        case .inTransaction: .inTransaction
        case .failed: .abortedTransaction
        case .unknown: .unknown
        }
    }
}
