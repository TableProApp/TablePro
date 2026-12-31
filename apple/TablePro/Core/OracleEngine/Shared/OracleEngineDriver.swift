import Foundation
import os
import TableProFFI
import TableProPluginKit

// Oracle on the shared core, built on CoreEngineDriver. This side maps settings, values and errors; every statement is
// written by the core.
nonisolated final class OracleEngineDriver: CoreEngineDriver, PluginDatabaseDriver, @unchecked Sendable {
    struct State {
        // The one the login started in.
        var schema: String?
        var output = OracleServerOutputBuffer()
        var privilegeCatalog: PluginPrivilegeCatalog?
        // The host names a role and a user alike, and the core spells their statements apart.
        var roles: Set<String> = []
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

    let state = OSAllocatedUnfairLock(uncheckedState: State())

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

    // The core refuses a statement it can't send before it reaches the server, so the caller's transaction is what says
    // whether a lost link lost work.
    var statementStage: OracleEngineErrorMapping.Stage {
        .statement(heldTransaction: holdsTransaction)
    }

    var serverRelease: OracleServerRelease? {
        OracleServerRelease(version: connectedServer?.version)
    }

    // MARK: - Core engine hooks

    override func connectOptions() throws -> EngineOptions {
        try OracleEngineSettings.options(for: config, clientVersion: Self.clientVersion)
    }

    override var serverProductName: String { "Oracle Database" }

    override func loginErrorMap(options: EngineOptions) -> (any Error) -> any Error {
        let namesSID = options.oracle?.namesSid ?? false
        return { OracleEngineErrorMapping(stage: .login(namesSID: namesSID)).error(for: $0) }
    }

    override func statementErrorMap() -> (any Error) -> any Error {
        let stage = statementStage
        return { OracleEngineErrorMapping(stage: stage).error(for: $0) }
    }

    override func establishLogin(on session: EngineSession) async throws {
        let schema = try await loginSchema(on: session)
        state.withLockUnchecked { $0 = State(schema: schema) }
    }

    override func clearEngineState() {
        state.withLockUnchecked { $0 = State() }
    }

    override func prepareListedCall() async throws {
        try await requireOneContainer()
    }

    override func mapSettleError(_ error: any Error) -> any Error {
        // The server can have committed and only the answer be missing.
        guard let oracle = error as? OracleEngineError, oracle.failure == .queryTimedOut else { return error }
        return OracleEngineError(.queryTimedOutUnconfirmed)
    }

    override func notConnectedError() -> any Error { OracleEngineError(.notConnected) }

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
}
