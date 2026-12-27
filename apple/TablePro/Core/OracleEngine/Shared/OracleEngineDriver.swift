import Foundation
import os
import TableProFFI
import TableProPluginKit

// Oracle on the shared core. This side maps settings, values and errors; every statement is written by the core.
nonisolated final class OracleEngineDriver: PluginDatabaseDriver, @unchecked Sendable {
    struct State {
        var session: EngineSession?
        var server: ServerIdentity?
        // The one the login started in.
        var schema: String?
        var holdsTransaction = false
        var output = OracleServerOutputBuffer()
        var privilegeCatalog: PluginPrivilegeCatalog?
        // The host names a role and a user alike, and the core spells their statements apart.
        var roles: Set<String> = []
        var stops: [UUID: @Sendable () -> Void] = [:]
        var heldRows = OracleHeldRows()
        // The debugger's own sessions run these too.
        var startupCommands: [String] = []
        // iOS runs no startup commands.
        #if os(iOS)
        var isStarting = false
        #else
        var isStarting = true
        #endif
        // The editor's session starts in the container the catalog's is in.
        var containers = OracleContainers.same
    }

    let config: DriverConnectionConfig
    let state = OSAllocatedUnfairLock(uncheckedState: State())

    init(config: DriverConnectionConfig) {
        self.config = config
    }

    var capabilities: PluginCapabilities {
        [
            .transactions,
            .alterTableDDL,
            .multiSchema,
            .schemaCompare,
            .dataCompare,
            .cellExpressions,
            .uuidCellText,
            .userManagement,
            .columnDefaultMarks,
        ]
    }

    var supportsSchemas: Bool { true }
    var supportsTransactions: Bool { true }

    // MARK: - Session

    var engine: EngineSession? { state.withLockUnchecked { $0.session } }

    func openEngine() throws -> EngineSession {
        guard let engine else { throw OracleEngineError(.notConnected) }
        return engine
    }

    // The core refuses a statement it can't send before it reaches the server, so the caller's transaction is what says
    // whether a lost link lost work.
    var statementStage: OracleEngineErrorMapping.Stage {
        .statement(heldTransaction: state.withLockUnchecked { $0.holdsTransaction })
    }

    // For what the catalog's session says about objects, which the person then changes on their own.
    func call<Value: Sendable>(_ body: (EngineSession, CancelToken) async throws -> Value) async throws -> Value {
        try await requireOneContainer()
        return try await callSession(body)
    }

    func callSession<Value: Sendable>(
        _ body: (EngineSession, CancelToken) async throws -> Value
    ) async throws -> Value {
        let engine = try openEngine()
        return try await OracleEngineCall.run(statementStage) { cancel in
            try await stoppable(by: { cancel.cancel() }) { try await body(engine, cancel) }
        }
    }

    func stoppable<Value>(
        by stop: @escaping @Sendable () -> Void,
        _ body: () async throws -> Value
    ) async rethrows -> Value {
        let id = UUID()
        state.withLockUnchecked { $0.stops[id] = stop }
        defer { state.withLockUnchecked { $0.stops[id] = nil } }
        return try await body()
    }

    // For a host that stops the driver rather than the task that waits on it.
    func cancelQuery() throws {
        let stops = state.withLockUnchecked { $0.stops }
        for stop in stops.values { stop() }
    }

    // MARK: - Connection

    func connect() async throws {
        let options = try OracleEngineSettings.options(for: config, clientVersion: Self.clientVersion)
        let namesSID = options.oracle?.namesSid ?? false
        let forwarder = config.openForward.map(OracleEngineForwarder.init)
        let session = try await OracleEngineCall.run(.login(namesSID: namesSID)) { cancel in
            try await connectEngine(
                options: options, password: config.password, forwarder: forwarder, cancel: cancel
            )
        }
        do {
            let schema = try await loginSchema(on: session)
            state.withLockUnchecked {
                $0 = State(session: session, server: session.server(), schema: schema)
            }
        } catch {
            try? await session.close()
            throw error
        }
    }

    // Only what an unqualified name means depends on it, so an account that can't list users still signs in.
    private func loginSchema(on session: EngineSession) async throws -> String {
        do {
            let schemas = try await OracleEngineCall.run { try await session.schemas(cancel: $0) }
            if let schema = schemas.first(where: \.isDefault) { return schema.name }
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            guard !session.isLost() else { throw error }
        }
        return config.username.uppercased()
    }

    func disconnect() {
        let session = state.withLockUnchecked { state in
            defer { state = State() }
            return state.session
        }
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
        state.withLockUnchecked { $0.server.flatMap { $0.report ?? $0.version } }
    }

    var serverIdentity: PluginServerIdentity? {
        state.withLockUnchecked { state in
            state.server.map { PluginServerIdentity(product: "Oracle Database", version: $0.version, report: $0.report) }
        }
    }

    var serverRelease: OracleServerRelease? {
        OracleServerRelease(version: state.withLockUnchecked { $0.server?.version })
    }

    private static let clientVersion =
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""

    // MARK: - Transactions

    func beginTransaction() async throws {
        try await callSession { try await $0.begin(cancel: $1) }
        state.withLockUnchecked { $0.holdsTransaction = true }
    }

    func commitTransaction() async throws {
        try await settleTransaction { try await $0.commit(cancel: $1) }
        state.withLockUnchecked { $0.holdsTransaction = false }
    }

    func rollbackTransaction() async throws {
        try await settleTransaction { try await $0.rollBack(cancel: $1) }
        state.withLockUnchecked { $0.holdsTransaction = false }
    }

    // A stop meant for a statement must not leave its transaction half settled.
    private func settleTransaction(_ body: (EngineSession, CancelToken) async throws -> Void) async throws {
        let engine = try openEngine()
        do {
            try await OracleEngineCall.run(statementStage) { try await body(engine, $0) }
        } catch let error as OracleEngineError where error.failure == .queryTimedOut {
            // The server can have committed and only the answer be missing.
            throw OracleEngineError(.queryTimedOutUnconfirmed)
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
