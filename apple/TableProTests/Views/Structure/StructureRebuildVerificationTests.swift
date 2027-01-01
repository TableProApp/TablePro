//
//  StructureRebuildVerificationTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class CheckedDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var found: [[String]]

    init(found: [[String]]) {
        self.found = found
    }

    var supportsTransactions: Bool { true }

    func execute(query: String) async throws -> PluginQueryResult {
        let rows = lock.withLock { query == "CHECK" ? found.removeFirst() : [] }
        return PluginQueryResult(
            columns: ["table"],
            columnTypeNames: ["TEXT"],
            rows: rows.map { [.text($0)] },
            rowsAffected: 0,
            executionTime: 0
        )
    }

    func switchDatabase(to database: String) async throws {}
}

@MainActor
struct StructureRebuildVerificationTests {
    private func failure(before: [String], after: [String]) async -> String? {
        let connection = TestFixtures.makeConnection(database: "app")
        let driver = CheckedDriver(found: [before, after])
        var session = ConnectionSession(
            connection: connection, driver: PluginDriverAdapter(connection: connection, pluginDriver: driver)
        )
        session.status = .connected
        session.browseDatabase = "app"
        DatabaseManager.shared.injectSession(session, for: connection.id)
        defer { DatabaseManager.shared.removeSession(for: connection.id) }
        let plan = PluginColumnReorderPlan(
            statements: ["REBUILD"],
            isTransactional: true,
            cost: .tableRebuild,
            verifications: [PluginPlanVerification(sql: "CHECK", failureMessageFormat: "%lld broken")]
        )
        do {
            try await StructureRebuildPlanRunner.execute(
                StructureRebuildPlanRunner.Prepared(
                    plan: plan,
                    fingerprint: nil,
                    scope: DatabaseScope(connectionId: connection.id, database: "app", schema: nil),
                    tableName: "orders"
                ),
                databaseType: connection.type,
                operationDescription: "Apply Schema Changes",
                isConfirmationPreCleared: true,
                gate: AlwaysAllowGate()
            )
            return nil
        } catch {
            return error.localizedDescription
        }
    }

    @Test("A problem that was there before doesn't refuse the change, and the new ones are counted")
    func countsOnlyWhatTheChangeBroke() async {
        #expect(await failure(before: ["1", "2"], after: ["1", "2"]) == nil)
        #expect(await failure(before: ["1", "2"], after: ["2"]) == nil)
        #expect(await failure(before: ["1", "1"], after: ["1", "1", "1", "3"])?.contains("2 broken") == true)
        #expect(await failure(before: ["1"], after: ["2"])?.contains("1 broken") == true)
    }
}
