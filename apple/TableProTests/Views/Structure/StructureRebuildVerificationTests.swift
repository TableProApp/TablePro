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
    private var found: [[String]?]
    private let checkError: String
    private let statementError: String?

    init(found: [[String]?], checkError: String, statementError: String?) {
        self.found = found
        self.checkError = checkError
        self.statementError = statementError
    }

    var supportsTransactions: Bool { true }

    func execute(query: String) async throws -> PluginQueryResult {
        if query == "REBUILD", let statementError { throw Refusal(errorDescription: statementError) }
        let answer = lock.withLock { query == "CHECK" ? found.removeFirst() : [] }
        guard let rows = answer else { throw Refusal(errorDescription: checkError) }
        return PluginQueryResult(
            columns: ["table"],
            columnTypeNames: ["TEXT"],
            rows: rows.map { [.text($0)] },
            rowsAffected: 0,
            executionTime: 0
        )
    }

    func switchDatabase(to database: String) async throws {}

    private struct Refusal: LocalizedError {
        let errorDescription: String?
    }
}

@MainActor
struct StructureRebuildVerificationTests {
    private func failure(
        _ found: [[String]?],
        changesKeys: Bool = false,
        checkError: String = "foreign key mismatch - \"k\" referencing \"other\"",
        statementError: String? = nil
    ) async -> String? {
        let connection = TestFixtures.makeConnection(database: "app")
        let driver = CheckedDriver(found: found, checkError: checkError, statementError: statementError)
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
                    changesKeys: changesKeys,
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
        #expect(await failure([["1", "2"], ["1", "2"]]) == nil)
        #expect(await failure([["1", "2"], ["2"]]) == nil)
        #expect(await failure([["1", "1"], ["1", "1", "1", "3"]])?.contains("2 broken") == true)
        #expect(await failure([["1"], ["2"]])?.contains("1 broken") == true)
    }

    @Test("A check that already fails before the change doesn't refuse it, and one that fails after it does")
    func checkThatCantRun() async {
        #expect(await failure([nil, nil]) == nil)
        #expect(await failure([[], nil]) != nil)
    }

    @Test("A check that fails before the change for any other reason stops it")
    func checkThatIsRefused() async {
        #expect(await failure([nil, []], checkError: "database is locked")?.contains("database is locked") == true)
    }

    @Test("A value that can't be an INTEGER primary key is named, rather than only SQLite's words")
    func valueThatCantBeTheRowid() async {
        #expect(await failure([[]], statementError: "datatype mismatch")?.contains("NULL") == true)
    }

    @Test("A row that broke the old key doesn't excuse one that breaks the key in its place")
    func changedKeysCountEveryRow() async {
        #expect(await failure([["1"]], changesKeys: true)?.contains("1 broken") == true)
        #expect(await failure([[]], changesKeys: true) == nil)
        #expect(await failure([nil], changesKeys: true) != nil)
    }
}
