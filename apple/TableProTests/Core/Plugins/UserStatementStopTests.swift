//
//  UserStatementStopTests.swift
//  TableProTests
//

import Foundation
import os
@testable import TablePro
import TableProPluginKit
import Testing

// A script's statements that return no rows and the cleanup the host runs after a Stop share `execute(query:)`. The
// statement says which it is, so a Stop holds back the user's and never the cleanup.
@MainActor
struct UserStatementStopTests {
    private func makeAdapter(_ driver: ContextRecordingDriver) -> PluginDriverAdapter {
        PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .mysql), pluginDriver: driver)
    }

    @Test("A user statement sent through execute(query:context:) from a stopped task never reaches the driver")
    func stoppedUserStatementIsNotDispatched() async {
        let driver = ContextRecordingDriver()
        let adapter = makeAdapter(driver)
        let task = Task { @MainActor in
            withUnsafeCurrentTask { $0?.cancel() }
            return try await adapter.execute(query: "UPDATE t SET a = 1", context: PluginStatementContext().asUserStatement)
        }

        await #expect(throws: CancellationError.self) { try await task.value }
        #expect(driver.contexts().isEmpty)
    }

    @Test("Cleanup sent through execute(query:) still reaches the driver from a stopped task")
    func stoppedTaskStillRunsCleanup() async throws {
        let driver = ContextRecordingDriver()
        let adapter = makeAdapter(driver)
        let task = Task { @MainActor in
            withUnsafeCurrentTask { $0?.cancel() }
            _ = try await adapter.execute(query: "SET FOREIGN_KEY_CHECKS = 1")
            _ = try await adapter.execute(query: "ROLLBACK", context: PluginStatementContext())
        }

        try await task.value
        #expect(driver.contexts().map(\.isUserStatement) == [false, false])
    }

    @Test("The adapter hands a driver each statement the user wrote marked as the user's")
    func userEntriesMarkTheStatement() async throws {
        let driver = ContextRecordingDriver()
        let adapter = makeAdapter(driver)

        _ = try await adapter.executeUserQuery(query: "SELECT 1", rowCap: nil, parameters: nil)
        _ = try await adapter.executeParameterized(query: "SELECT ?", parameters: [1])
        _ = try await adapter.executeBoundedQuery(query: "SELECT 1", rowCap: 5, context: PluginStatementContext())

        #expect(driver.contexts().map(\.isUserStatement) == [true, true, true])
    }

    @Test("A script's statement that returns no rows reaches the driver marked as the user's")
    func scriptStatementIsMarked() async throws {
        let fixture = CoordinatorFixture(connection: TestFixtures.makeConnection(type: .mysql))
        let driver = ContextRecordingDriver()
        let adapter = makeAdapter(driver)
        let runner = fixture.coordinator.queryExecutionCoordinator!

        _ = try await runner.executeStatement(rowCap: nil, originalSQL: "UPDATE t SET a = 1", driver: adapter)
        _ = try await runner.executeStatement(
            rowCap: nil, originalSQL: "UPDATE t SET a = 2", driver: adapter, context: PluginStatementContext()
        )

        #expect(driver.contexts().map(\.isUserStatement) == [true, true])
    }
}

private final class ContextRecordingDriver: PluginDriverStub, @unchecked Sendable {
    private let recorded = OSAllocatedUnfairLock<[PluginStatementContext]>(initialState: [])

    func contexts() -> [PluginStatementContext] {
        recorded.withLock { $0 }
    }

    private func answer(_ context: PluginStatementContext) -> PluginQueryResult {
        recorded.withLock { $0.append(context) }
        return .empty
    }

    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult {
        answer(context)
    }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        answer(context)
    }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        answer(context)
    }

    func executeBoundedQuery(
        query: String,
        rowCap: Int,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult? {
        answer(context)
    }
}
