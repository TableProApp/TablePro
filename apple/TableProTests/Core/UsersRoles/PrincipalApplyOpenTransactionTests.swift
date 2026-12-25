// MySQL and Oracle commit the session's open transaction before a GRANT or CREATE USER runs, and PostgreSQL and
// SQL Server would leave the apply in it for the user's ROLLBACK to take back. The apply is refused instead.

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

private final class TransactionHoldingPrincipalDriver: PluginDriverStub, PluginPrincipalManagement, @unchecked Sendable {
    private let lock = NSLock()
    private var executed: [String] = []
    private let rollsBack: Bool
    private let state: PluginSessionTransactionState
    let reportsSessionTransactionState: Bool

    init(rollsBack: Bool, state: PluginSessionTransactionState = .inTransaction, reportsState: Bool = true) {
        self.rollsBack = rollsBack
        self.state = state
        reportsSessionTransactionState = reportsState
    }

    var executedQueries: [String] { lock.withLock { executed } }

    var supportsTransactions: Bool { true }
    var rollsBackPrincipalStatements: Bool { rollsBack }

    func sessionTransactionState() async -> PluginSessionTransactionState { state }

    func execute(query: String) async throws -> PluginQueryResult {
        lock.withLock { executed.append(query) }
        return .empty
    }

    func fetchPrincipals() async throws -> [PluginPrincipalInfo] { [] }
    func fetchPrivilegeCatalog() async throws -> PluginPrivilegeCatalog { PluginPrivilegeCatalog() }
    func fetchGrants(for principal: PluginPrincipalRef) async throws -> [PluginGrantInfo] { [] }
    func generateCreatePrincipalSQL(definition: PluginPrincipalDefinition) -> [String]? { ["CREATE USER X"] }
    func generateAlterPrincipalSQL(old: PluginPrincipalDefinition, new: PluginPrincipalDefinition) -> [String]? { [] }
    func generateSetPasswordSQL(principal: PluginPrincipalRef, password: String) -> [String]? { [] }
    func generateDropPrincipalSQL(principal: PluginPrincipalRef, options: PluginPrincipalDropOptions) -> [String]? { [] }
    func generateGrantSQL(changeSet: PluginPrincipalChangeSet) -> [String]? { [] }
    func generateRevokeSQL(changeSet: PluginPrincipalChangeSet) -> [String]? { [] }
}

@MainActor
struct PrincipalApplyOpenTransactionTests {
    private func apply(_ driver: TransactionHoldingPrincipalDriver, type: DatabaseType) async throws -> (any Error)? {
        let connection = TestFixtures.makeConnection(type: type)
        DatabaseManager.shared.injectSession(
            ConnectionSession(connection: connection, driver: PluginDriverAdapter(connection: connection, pluginDriver: driver)),
            for: connection.id
        )
        defer { DatabaseManager.shared.removeSession(for: connection.id) }

        let change = PrincipalChange.create(PluginPrincipalDefinition(ref: PluginPrincipalRef(name: "X"), password: "p"))
        let review = try PrincipalStatementGenerator(driver: driver).review(changes: [change], baseline: .empty)
        do {
            try await DatabaseManager.shared.executePrincipalChanges(
                review,
                databaseType: type,
                connectionId: connection.id,
                gate: AlwaysAllowGate()
            )
            return nil
        } catch {
            return error
        }
    }

    @Test("An apply that would commit the open transaction runs nothing")
    func refusedWhileTransactionIsOpen() async throws {
        let driver = TransactionHoldingPrincipalDriver(rollsBack: false)
        #expect(try await apply(driver, type: .oracle) is DatabaseError)
        #expect(driver.executedQueries.isEmpty)
    }

    @Test("An apply that would join the open transaction runs nothing")
    func refusedInsteadOfJoining() async throws {
        let driver = TransactionHoldingPrincipalDriver(rollsBack: true)
        #expect(try await apply(driver, type: .postgresql) is DatabaseError)
        #expect(driver.executedQueries.isEmpty)
    }

    @Test("A transaction probe that fails counts as an open transaction where the driver can answer")
    func unknownStateIsRefused() async throws {
        let driver = TransactionHoldingPrincipalDriver(rollsBack: true, state: .unknown)
        #expect(try await apply(driver, type: .postgresql) is DatabaseError)
        #expect(driver.executedQueries.isEmpty)
    }

    @Test("An apply on a session holding table locks runs nothing")
    func refusedWhileLocksAreHeld() async throws {
        let driver = TransactionHoldingPrincipalDriver(rollsBack: false, state: .holdsSessionLocks)
        #expect(try await apply(driver, type: .mysql) is DatabaseError)
        #expect(driver.executedQueries.isEmpty)
    }

    @Test("What ran in a transaction the server would not roll back counts as run, since it can still be committed")
    func leftOpenWorkCountsAsRun() {
        let ran = PrincipalApplyError(
            disposition: .leftOpen, reason: "deadlock", ran: ["ALTER USER U"], failed: "DROP USER V",
            failedMayHaveRun: false, notRun: []
        )
        #expect(ran.mayHaveChangedServer)
        #expect(ran.report(listReadAgain: true).contains("still open on this connection"))

        let nothingRan = PrincipalApplyError(
            disposition: .leftOpen, reason: "deadlock", ran: [], failed: "ALTER USER U", failedMayHaveRun: false, notRun: []
        )
        #expect(!nothingRan.mayHaveChangedServer)
        #expect(nothingRan.report(listReadAgain: false).hasPrefix("deadlock\n"))
    }

    @Test("A driver that cannot report its transactions saves as before")
    func unreportedStateRuns() async throws {
        let driver = TransactionHoldingPrincipalDriver(rollsBack: false, state: .unknown, reportsState: false)
        #expect(try await apply(driver, type: .mysql) == nil)
        #expect(driver.executedQueries == ["CREATE USER X"])
    }
}

// The review sheet showed a Cancel at the gate as a failed apply.
@MainActor
struct PrincipalApplyGateDenialTests {
    private func apply(gate: any ExecutionGate) async throws -> (failure: GatedOperationFailure?, executed: [String]) {
        let driver = TransactionHoldingPrincipalDriver(rollsBack: true, state: .idle)
        let connection = TestFixtures.makeConnection(type: .postgresql)
        DatabaseManager.shared.injectSession(
            ConnectionSession(connection: connection, driver: PluginDriverAdapter(connection: connection, pluginDriver: driver)),
            for: connection.id
        )
        defer { DatabaseManager.shared.removeSession(for: connection.id) }

        let change = PrincipalChange.create(PluginPrincipalDefinition(ref: PluginPrincipalRef(name: "X"), password: "p"))
        let review = try PrincipalStatementGenerator(driver: driver).review(changes: [change], baseline: .empty)
        do {
            try await DatabaseManager.shared.executePrincipalChanges(
                review,
                databaseType: .postgresql,
                connectionId: connection.id,
                gate: gate
            )
            return (nil, driver.executedQueries)
        } catch {
            return (GatedOperationFailure(error), driver.executedQueries)
        }
    }

    @Test("A Cancel at the gate ends the apply quietly, with nothing run")
    func cancelIsQuiet() async throws {
        let result = try await apply(gate: AlwaysDenyGate.cancelling)

        #expect(result.failure == .cancelledByUser)
        #expect(result.failure?.message == nil)
        #expect(result.executed.isEmpty)
    }

    @Test("A refused apply says why and is not a failed statement")
    func refusalExplainsItself() async throws {
        let result = try await apply(gate: AlwaysDenyGate(reason: "Safe Mode is read-only"))

        #expect(result.failure == .refused("Safe Mode is read-only"))
        #expect(result.executed.isEmpty)
    }
}
