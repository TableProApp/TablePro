//
//  CompareSyncExecutorSettleTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private struct Refused: LocalizedError {
    var errorDescription: String? { "The server refused the statement." }
}

private final class SettingDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var log: [String] = []
    private var state: PluginSessionTransactionState
    private var refusedCloses: Int
    private let closing: String
    private let failing: String?
    private let cancelling: String?
    // Set before the run starts. Called once the server has taken the opening SET, before its answer is read.
    var stopWhileOpening: (@Sendable () -> Void)?

    init(
        closing: String = "",
        refusedCloses: Int = 0,
        state: PluginSessionTransactionState = .idle,
        failing: String? = nil,
        cancelling: String? = nil
    ) {
        self.closing = closing
        self.refusedCloses = refusedCloses
        self.state = state
        self.failing = failing
        self.cancelling = cancelling
    }

    var events: [String] { lock.withLock { log } }
    var supportsTransactions: Bool { true }
    var supportsTransactionalDDL: Bool { true }

    // SQL Server answers with a query, which a stopped task does not send.
    func sessionTransactionState() async -> PluginSessionTransactionState {
        Task.isCancelled ? .unknown : lock.withLock { state }
    }

    func execute(query: String) async throws -> PluginQueryResult {
        let isRefused = lock.withLock { () -> Bool in
            log.append(query)
            guard query == closing, refusedCloses > 0 else { return query == failing }
            refusedCloses -= 1
            return true
        }
        if query == cancelling { withUnsafeCurrentTask { $0?.cancel() } }
        if isRefused { throw Refused() }
        if query.hasSuffix(" ON"), let stopWhileOpening {
            stopWhileOpening()
            if Task.isCancelled { throw CancellationError() }
        }
        return PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 1, executionTime: 0)
    }

    func beginTransaction() async throws { record("BEGIN", leaving: .inTransaction) }
    func commitTransaction() async throws { record("COMMIT", leaving: .idle) }
    func rollbackTransaction() async throws { record("ROLLBACK", leaving: .idle) }

    func disconnect() { lock.withLock { log.append("disconnect") } }

    private func record(_ event: String, leaving next: PluginSessionTransactionState) {
        lock.withLock {
            log.append(event)
            state = next
        }
    }
}

struct CompareSyncExecutorSettleTests {
    private static let on = "SET IDENTITY_INSERT [orders] ON"
    private static let off = "SET IDENTITY_INSERT [orders] OFF"
    private static let insert = "INSERT INTO [orders] ([id]) VALUES (7)"

    private let target = DatabaseEndpoint(
        scope: DatabaseScope(connectionId: UUID(), database: "shop", schema: "dbo"),
        connectionName: "staging",
        databaseType: .mssql,
        safeModeLevel: .silent,
        color: .blue
    )

    private func script(open: String = on, close: String = off) -> [SyncStatement] {
        [
            SyncStatement(
                sql: open, objectName: "orders", summary: "open", sessionEffect: .opens(scope: "s", closingSQL: close)
            ),
            SyncStatement(sql: Self.insert, objectName: "orders", summary: "insert"),
            SyncStatement(sql: close, objectName: "orders", summary: "close", sessionEffect: .closes(scope: "s"))
        ]
    }

    private func host(_ driver: SettingDriver) async throws -> PluginDriverAdapter {
        let adapter = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .mssql), pluginDriver: driver)
        try await adapter.connect()
        return adapter
    }

    private func apply(
        _ statements: [SyncStatement],
        on driver: SettingDriver,
        host: PluginDriverAdapter,
        errorHandling: ImportErrorHandling = .stopAndRollback
    ) async throws -> CompareSyncRunResult {
        var settings = CompareSyncExecutionSettings()
        settings.errorHandling = errorHandling
        return try await CompareSyncExecutor(gate: AlwaysAllowGate()).apply(
            statements: statements,
            mode: .data,
            settings: settings,
            target: target,
            driver: driver,
            host: host,
            progress: Progress()
        )
    }

    @Test("A close refused inside the run's transaction goes through after it, and the session stays open")
    func refusedCloseIsRetriedAfterTheTransaction() async throws {
        let driver = SettingDriver(closing: Self.off, refusedCloses: 1, failing: Self.insert)
        let host = try await host(driver)

        let result = try await apply(script(), on: driver, host: host)

        #expect(driver.events == ["BEGIN", Self.on, Self.insert, Self.off, "ROLLBACK", Self.off])
        #expect(host.status == .connected)
        #expect(result.rolledBack)
        #expect(result.commitFailure == nil)
    }

    @Test("A session that keeps a setting is closed after the transaction, whatever the setting is", arguments: [
        [Self.on, Self.off], ["SET SESSION sql_mode = 'ANSI'", "SET SESSION sql_mode = ''"]
    ])
    func sessionThatKeepsASettingIsClosed(setting: [String]) async throws {
        let driver = SettingDriver(closing: setting[1], refusedCloses: .max, failing: Self.insert)
        let host = try await host(driver)

        let result = try await apply(script(open: setting[0], close: setting[1]), on: driver, host: host)

        #expect(driver.events == [
            "BEGIN", setting[0], Self.insert, setting[1], "ROLLBACK", setting[1], "disconnect"
        ])
        #expect(host.status == .disconnected)
        #expect(result.rolledBack)
        #expect(result.executedCount == 1)
        #expect(result.failedCount == 1)
        #expect(result.commitFailure == nil)
    }

    @MainActor @Test("A Stop that lands while the server turns the setting on still turns it off")
    func stopDuringTheOpeningStatement() async throws {
        let driver = SettingDriver(closing: Self.off, refusedCloses: 0)
        let host = try await host(driver)
        let statements = script()

        let running = Task { @MainActor in
            let result = try await apply(statements, on: driver, host: host)
            return [result.cancelled, result.rolledBack]
        }
        driver.stopWhileOpening = { running.cancel() }

        #expect(try await running.value == [true, true])
        #expect(driver.events == ["BEGIN", Self.on, Self.off, "ROLLBACK"])
        #expect(host.status == .connected)
    }

    @Test("Rows kept outside a transaction are reported as they ran when the session is closed")
    func keptRowsAreReportedAsTheyRan() async throws {
        let driver = SettingDriver(closing: Self.off, refusedCloses: .max)
        let host = try await host(driver)

        let result = try await apply(script(), on: driver, host: host, errorHandling: .skipAndContinue)

        #expect(host.status == .disconnected)
        #expect(result.outcomes.map(\.error) == [nil, nil, "The server refused the statement."])
        #expect(result.commitFailure == nil)
        #expect(!result.rolledBack)
    }

    @Test("Closing a session that held a transaction keeps the outcomes and says its rows are gone")
    func lostTransactionIsReported() async throws {
        let driver = SettingDriver(closing: Self.off, refusedCloses: .max, state: .inTransaction)
        let host = try await host(driver)

        let result = try await apply(script(), on: driver, host: host)

        #expect(host.status == .disconnected)
        #expect(result.outcomes.count == 3)
        #expect(result.commitFailure == IdentityInsertSessionClosedError().localizedDescription)
        #expect(result.joinedSessionTransaction == nil)
    }

    @Test("A stopped run still learns that the session it closed held a transaction")
    func stoppedRunReportsTheLostTransaction() async throws {
        let driver = SettingDriver(
            closing: Self.off, refusedCloses: .max, state: .inTransaction, cancelling: Self.insert
        )
        let host = try await host(driver)
        let statements = script()

        let (commitFailure, outcome, written) = try await Task {
            let result = try await apply(statements, on: driver, host: host)
            return (result.commitFailure, result.transactionOutcome, result.writtenStatementCount)
        }.value

        #expect(commitFailure == IdentityInsertSessionClosedError().localizedDescription)
        #expect(driver.events == [Self.on, Self.insert, Self.off, Self.off, "disconnect"])
        #expect(outcome == .rolledBack)
        #expect(written == 0)
    }
}
