//
//  RunDenialTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import TableProTestSupport
import Testing

@testable import TablePro

@MainActor
struct RunDenialTests {
    private static let statement = "DELETE FROM orders WHERE id = 1"

    private func run(through gate: any ExecutionGate) async throws -> (CoordinatorFixture, TabExecutionState?) {
        let fixture = CoordinatorFixture()
        fixture.coordinator.executionGate = gate
        let tab = fixture.addTab(QueryTab(title: "Query", query: Self.statement, tabType: .query))
        #expect(fixture.coordinator.runStatement(Self.statement, onTab: fixture.coordinator.commandTabId))
        try await waitUntil { !fixture.coordinator.isShowingSafeModePrompt }
        return (fixture, fixture.tabManager.tabs.first { $0.id == tab.id }?.execution)
    }

    @Test("Cancel in the confirmation leaves the tab as it was")
    func cancelReportsNothing() async throws {
        let (_, execution) = try await run(through: AlwaysDenyGate.cancelling)

        #expect(execution?.errorMessage == nil)
        #expect(execution?.readOnlyRefusal == nil)
    }

    @Test("A Read-Only refusal keeps the statement for the notice instead of an error")
    func readOnlyRefusalIsANotice() async throws {
        let gate = AlwaysDenyGate(reason: DefaultExecutionGate.readOnlyWriteRefusal, cause: .readOnly)
        let (_, execution) = try await run(through: gate)

        #expect(execution?.errorMessage == nil)
        #expect(execution?.readOnlyRefusal?.statement == Self.statement)
        #expect(execution?.readOnlyRefusal?.detail == nil)
    }

    @Test("Any other refusal stays an error on the tab")
    func policyRefusalIsAnError() async throws {
        let (_, execution) = try await run(through: AlwaysDenyGate(reason: "Refused by the test"))

        #expect(execution?.errorMessage == "Refused by the test")
        #expect(execution?.readOnlyRefusal == nil)
    }

    @Test("The next run takes the notice down")
    func nextRunClearsTheNotice() async throws {
        let gate = AlwaysDenyGate(reason: DefaultExecutionGate.readOnlyWriteRefusal, cause: .readOnly)
        let (fixture, first) = try await run(through: gate)
        #expect(first?.readOnlyRefusal != nil)

        fixture.coordinator.executionGate = AlwaysAllowGate()
        #expect(fixture.coordinator.runStatement(Self.statement, onTab: fixture.coordinator.commandTabId))
        try await waitUntil { !fixture.coordinator.isShowingSafeModePrompt }

        #expect(fixture.tabManager.selectedTab?.execution.readOnlyRefusal == nil)
    }

    @Test("A function refused at Read-Only says why under the notice")
    func functionRefusalKeepsItsReason() {
        let plain = ReadOnlyRefusal(statement: "DELETE FROM t", reason: DefaultExecutionGate.readOnlyWriteRefusal)
        let function = ReadOnlyRefusal(statement: "SELECT purge()", reason: "It calls a function that can change data.")

        #expect(plain.detail == nil)
        #expect(function.detail == "It calls a function that can change data.")
        #expect(ReadOnlyRefusal.message(connectionName: "Production") == "Production is read-only. The statement was not run.")
    }
}
