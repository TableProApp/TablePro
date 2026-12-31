import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class SessionDriver: PluginDriverStub, @unchecked Sendable {
    let state: PluginSessionTransactionState
    private(set) var statements: [String] = []

    init(state: PluginSessionTransactionState) {
        self.state = state
    }

    func sessionTransactionState() async -> PluginSessionTransactionState { state }

    func execute(query: String) async throws -> PluginQueryResult {
        statements.append(query)
        return .empty
    }
}

struct ExportDataSourceAdapterTransactionTests {
    private static let snapshot = ["START TRANSACTION WITH CONSISTENT SNAPSHOT", "SELECT 1", "COMMIT"]

    private func statementsSent(whileSessionIs state: PluginSessionTransactionState) async throws -> [String] {
        let driver = SessionDriver(state: state)
        let source = ExportDataSourceAdapter(
            driver: PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .mysql), pluginDriver: driver),
            databaseType: .mysql
        )
        for statement in Self.snapshot {
            _ = try await source.execute(query: statement)
        }
        return driver.statements
    }

    @Test(
        "A snapshot is not opened or committed over the user's own transaction or locks",
        arguments: [PluginSessionTransactionState.inTransaction, .abortedTransaction, .holdsSessionLocks]
    )
    func leavesTheUserTransactionOpen(_ state: PluginSessionTransactionState) async throws {
        #expect(try await statementsSent(whileSessionIs: state) == ["SELECT 1"])
    }

    @Test("An idle session holds the export's snapshot", arguments: [PluginSessionTransactionState.idle, .unknown])
    func opensItsOwnSnapshot(_ state: PluginSessionTransactionState) async throws {
        #expect(try await statementsSent(whileSessionIs: state) == Self.snapshot)
    }
}
