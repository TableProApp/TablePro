//
//  WritePolicyFixture.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProMCP
import TableProPluginKit

enum WritePrompt: String, Sendable, CustomStringConvertible {
    // The MCP connection approval, or the assistant's Allow AI Access.
    case connectionAccess
    case toolCard
    case confirmation
    case authentication

    var description: String { rawValue }
}

enum WriteOutcome: Equatable, Sendable, CustomStringConvertible {
    case refused
    case runs(after: [WritePrompt])

    var description: String {
        switch self {
        case .refused:
            return "refused"
        case .runs(let prompts) where prompts.isEmpty:
            return "runs"
        case .runs(let prompts):
            return "runs after \(prompts.map(\.rawValue).joined(separator: ", "))"
        }
    }
}

final class WritePolicyPrompts: @unchecked Sendable {
    enum Answer {
        case approveAll
        case refuseAll
    }

    private let lock = NSLock()
    private let answer: Answer
    private var asked: [WritePrompt] = []

    init(_ answer: Answer) {
        self.answer = answer
    }

    var prompts: [WritePrompt] {
        lock.withLock { asked }
    }

    func ask(_ prompt: WritePrompt) -> Bool {
        lock.withLock {
            asked.append(prompt)
            return answer == .approveAll
        }
    }
}

struct WritePolicyPresenter: MCPApprovalPresenting {
    let prompts: WritePolicyPrompts

    func requestApproval(_ request: MCPApprovalRequest) async -> Bool {
        prompts.ask(.connectionAccess)
    }
}

struct WritePolicyConfirming: OperationConfirming {
    let prompts: WritePolicyPrompts

    @MainActor
    func confirm(_ request: OperationConfirmationRequest) async -> Bool {
        prompts.ask(.confirmation)
    }
}

struct WritePolicyAuthenticating: OperationAuthenticating {
    let prompts: WritePolicyPrompts

    func authenticate(reason: String) async -> Bool {
        prompts.ask(.authentication)
    }
}

struct WritePolicyAuditLog: ExecutionAuditLogging {
    func record(request: OperationRequest, decision: OperationDecision) async {}
    func entries() async -> [ExecutionAuditRecord] { [] }
    func verify() async -> ExecutionAuditVerification { .intact(count: 0) }
}

struct WritePolicyHistory: QueryHistoryRecording {
    func record(_ request: QueryHistoryRecordRequest) async -> Bool { true }
}

final class WritePolicyDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var log: [String] = []
    private var bound: [[PluginCellValue]] = []

    var received: [String] {
        lock.withLock { log }
    }

    // The values each parameterized statement was sent with, in order.
    var receivedParameters: [[PluginCellValue]] {
        lock.withLock { bound }
    }

    // Columns `fetchColumns` answers with, for a tool that reads a table's shape first.
    var columns: [PluginColumnInfo] = []

    private func record(_ entry: String) -> PluginQueryResult {
        lock.withLock { log.append(entry) }
        return PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 1, executionTime: 0)
    }

    func execute(query: String) async throws -> PluginQueryResult {
        record(query)
    }

    // Idle, so the disconnect cells reach the session: an MCP disconnect refuses a session that cannot say.
    func sessionTransactionState() async -> PluginSessionTransactionState { .idle }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        lock.withLock { bound.append(parameters) }
        return record(query)
    }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        columns
    }

    func createDatabase(_ request: PluginCreateDatabaseRequest) async throws {
        _ = record("CREATE DATABASE \(request.name)")
    }

    func dropDatabase(name: String) async throws {
        _ = record("DROP DATABASE \(name)")
    }

    func dropSchema(name: String) async throws {
        _ = record("DROP SCHEMA \(name)")
    }

    func switchDatabase(to database: String) async throws {}

    func supportedMaintenanceOperations() -> [String]? {
        ["VACUUM"]
    }

    func maintenanceStatements(
        operation: String,
        table: String?,
        schema: String?,
        options: [String: String]
    ) -> [String]? {
        [operation]
    }
}

@MainActor
final class WritePolicyRig {
    let connection: DatabaseConnection
    let driver = WritePolicyDriver()
    let prompts: WritePolicyPrompts
    let authPolicy: MCPAuthPolicy
    private let live: Bool
    private let savedBefore: [DatabaseConnection]?

    // Not live: only the auth policy knows the connection, so a call the gates pass stops at the tool's lookup.
    // `executionGate` replaces the recording Safe Mode gate when a test reads what the gate was asked.
    // `sessionDriver` replaces the plugin driver, for a test that runs SQL Server scripts.
    init(
        connection: DatabaseConnection,
        prompts: WritePolicyPrompts,
        live: Bool,
        executionGate: (any ExecutionGate)? = nil,
        sessionDriver: (any DatabaseDriver)? = nil
    ) {
        self.connection = connection
        self.prompts = prompts
        self.live = live

        let snapshotSource = [connection]
        authPolicy = MCPAuthPolicy(
            connectionResolver: { id in
                MCPAuthPolicy.snapshot(for: id, saved: snapshotSource, defaultPolicy: .askEachTime)
            },
            connectionIdsProvider: { Set(snapshotSource.map(\.id)) },
            approvalLedger: MCPApprovalLedger(store: MCPInMemoryApprovalStore()),
            historyRecorder: WritePolicyHistory(),
            approvalSetting: MCPFixedApprovalReader(.everyTime),
            presenter: WritePolicyPresenter(prompts: prompts),
            executionGate: executionGate ?? DefaultExecutionGate(
                confirming: WritePolicyConfirming(prompts: prompts),
                authenticating: WritePolicyAuthenticating(prompts: prompts),
                safeModeLevelResolver: { id in
                    await MainActor.run {
                        DatabaseManager.shared.session(for: id)?.safeModeLevel ?? connection.safeModeLevel
                    }
                },
                forcesWriteResolver: { _ in false },
                auditLog: WritePolicyAuditLog()
            )
        )

        guard live else {
            savedBefore = nil
            return
        }
        let saved = ConnectionStorage.shared.loadConnections()
        if saved.contains(where: { $0.id == connection.id }) {
            savedBefore = nil
        } else {
            savedBefore = saved
            ConnectionStorage.shared.saveConnections(saved + [connection])
        }
        let session = ConnectionSession(
            connection: connection,
            driver: sessionDriver ?? PluginDriverAdapter(connection: connection, pluginDriver: driver)
        )
        DatabaseManager.shared.injectSession(session, for: connection.id)
    }

    func tearDown() {
        guard live else { return }
        DatabaseManager.shared.removeSession(for: connection.id)
        if let savedBefore {
            ConnectionStorage.shared.saveConnections(savedBefore)
        }
    }

    // A matrix saves its connections in one write: a library write takes about 40 ms on a hosted runner, and a rig
    // that saves its own writes twice.
    static func saving<T>(_ connections: [DatabaseConnection], during body: @MainActor () async -> T) async -> T {
        guard !connections.isEmpty else { return await body() }
        let saved = ConnectionStorage.shared.loadConnections()
        ConnectionStorage.shared.saveConnections(saved + connections)
        let result = await body()
        ConnectionStorage.shared.saveConnections(saved)
        return result
    }

    static func connection(
        type: DatabaseType,
        externalAccess: ExternalAccessLevel,
        aiPolicy: AIConnectionPolicy,
        safeMode: SafeModeLevel,
        alwaysAllowedTools: Set<String> = []
    ) -> DatabaseConnection {
        var connection = DatabaseConnection(name: "Write policy matrix", database: "matrix", type: type)
        connection.externalAccess = externalAccess
        connection.aiPolicy = aiPolicy
        connection.safeModeLevel = safeMode
        connection.aiAlwaysAllowedTools = alwaysAllowedTools
        return connection
    }
}
