//
//  RunRoutineCommandTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProEditorKit
import TableProPluginKit
import TableProTestSupport
import Testing

private final class RoutineDriver: PluginDriverStub, PluginRoutineRunning, @unchecked Sendable {
    struct Sent: Equatable {
        let sql: String
        let parameters: [PluginCellValue]
    }

    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { true }
    var currentSchema: String? { nil }
    var serverVersion: String? { nil }

    private let lock = NSLock()
    private var recorded: [Sent] = []

    var sent: [Sent] { lock.withLock { recorded } }

    private func record(_ sql: String, _ parameters: [PluginCellValue]) -> PluginQueryResult {
        lock.withLock { recorded.append(Sent(sql: sql, parameters: parameters)) }
        return PluginQueryResult(
            columns: ["n"], columnTypeNames: ["INT"], rows: [[.text("2")], [.text("1")]], rowsAffected: 0, executionTime: 0
        )
    }

    func switchDatabase(to database: String) async throws {}

    func execute(query: String) async throws -> PluginQueryResult { record(query, []) }

    func execute(query: String, context: PluginStatementContext) async throws -> PluginQueryResult { record(query, []) }

    func executeParameterized(
        query: String,
        parameters: [PluginCellValue],
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        record(query, parameters)
    }

    func executeUserQuery(
        query: String,
        rowCap: Int?,
        parameters: [PluginCellValue]?,
        context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        record(query, parameters ?? [])
    }

    func canRunRoutine(_ routine: PluginRoutineInfo) -> Bool { routine.name != "on_insert" }

    func routineCallForm(for routine: PluginRoutineInfo) async throws -> PluginRoutineCallForm {
        PluginRoutineCallForm(
            parameters: [PluginRoutineParameter(name: "days", typeName: "int")], isRepeatable: false
        ) { markers in "CALL \(routine.name)(\(markers.map { ":" + ($0 ?? "") }.joined()))" }
    }
}

extension GlobalStateSuites {
    // Off for every case: a run from the form binds its values whatever the editor's setting says.
    @Suite(.appSettings { $0.editor.queryParametersEnabled = false })
    @MainActor
    struct RunRoutineCommandTests {
        private let purge = RoutineInfo(name: "purge_orders", kind: .procedure, schema: nil, argumentSignature: "(days int)")

        private func makeFixture(
            _ level: SafeModeLevel = .silent,
            gate: (any ExecutionGate)? = nil
        ) -> (CoordinatorFixture, RoutineDriver) {
            let driver = RoutineDriver()
            let connection = DatabaseConnection(name: "Shop", database: "app", type: .mysql, safeModeLevel: level)
            let fixture = CoordinatorFixture(
                connection: connection,
                driver: PluginDriverAdapter(connection: connection, pluginDriver: driver)
            )
            fixture.coordinator.toolbarState.safeModeLevel = level
            if let gate { fixture.coordinator.executionGate = gate }
            return (fixture, driver)
        }

        private func target(in fixture: CoordinatorFixture) -> RoutineRunTarget {
            RoutineRunTarget(
                routine: purge,
                scope: DatabaseScope(connectionId: fixture.connection.id, database: "app", schema: nil)
            )
        }

        private func call(_ sql: String, isRepeatable: Bool = false) -> RoutineRunCall {
            RoutineRunCall(
                sql: sql,
                parameters: [QueryParameter(name: "days", value: "30", type: .integer)],
                isRepeatable: isRepeatable
            )
        }

        @Test("The form opens for a routine the driver can call, and not for one it can't")
        func sheetNeedsACallableRoutine() throws {
            let (fixture, _) = makeFixture()
            let trigger = RoutineInfo(name: "on_insert", kind: .function)
            fixture.coordinator.showRunRoutineSheet(trigger, database: "app", schema: nil)
            #expect(fixture.coordinator.activeSheet == nil)

            fixture.coordinator.showRunRoutineSheet(purge, database: "app", schema: nil)
            guard case .runRoutine(let target) = fixture.coordinator.activeSheet else {
                Issue.record("The form did not open")
                return
            }
            #expect(target.routine == purge)
            #expect(target.scope.database == "app")
        }

        @Test("The menu bar command follows the one routine selected in the sidebar")
        func menuBarFollowsTheSelection() {
            let state = WindowSidebarState()
            let ref = DatabaseTreeRoutineRef(database: "app", schema: nil, routine: purge)
            state.pick(tables: [], rowCount: 1, routine: ref)
            #expect(state.pickedRoutine == ref)
            state.pick(tables: [], rowCount: 2, routine: ref)
            #expect(state.pickedRoutine == nil)
            state.pick(tables: [], rowCount: 1, routine: ref)
            state.selectTables([])
            #expect(state.pickedRoutine == nil)
        }

        @Test("Run opens a query tab with the call and its values, and sends them bound")
        func runBindsTheValues() async throws {
            let (fixture, driver) = makeFixture(gate: AlwaysAllowGate())
            defer { fixture.coordinator.cancelAllQueryTasks() }

            fixture.coordinator.runRoutine(call("CALL purge_orders(:days);"), for: target(in: fixture))
            try await waitUntil { driver.sent.contains { $0.sql.contains("purge_orders") } }

            let tab = try #require(fixture.tabManager.selectedTab)
            #expect(tab.title == "purge_orders")
            #expect(tab.content.query == "CALL purge_orders(:days);")
            #expect(tab.content.isParameterPanelVisible)
            #expect(tab.tableContext.databaseName == "app")
            let sent = try #require(driver.sent.first { $0.sql.contains("purge_orders") })
            #expect(sent.sql.contains("?"))
            #expect(sent.parameters == [.text("30")])
        }

        // The caret starts at 0, on a `SET` that is only the first of the call's three statements.
        @Test("Run in the parameter fields sends the whole call again, and keeps every value")
        func runFromTheFieldsSendsTheWholeCall() async throws {
            let (fixture, driver) = makeFixture(gate: AlwaysAllowGate())
            defer { fixture.coordinator.cancelAllQueryTasks() }
            let tabId = try await runSplitCall(in: fixture, driver)
            let before = driver.sent.count

            fixture.tabManager.mutate(tabId: tabId) { $0.content.queryParameters[0].value = "8" }
            fixture.coordinator.cursorPositions = [CursorPosition(range: NSRange(location: 0, length: 0))]
            fixture.coordinator.runFromParameterFields(onTab: tabId)
            try await waitUntil { driver.sent.dropFirst(before).contains { $0.sql.hasPrefix("SELECT @b") } }

            let sent = driver.sent.dropFirst(before).filter { $0.sql.contains("@b") }
            #expect(sent.map { String($0.sql.prefix(4)) } == ["SET ", "CALL", "SELE"])
            #expect(sent.map(\.parameters) == [[.text("8")], [.text("30")], []])
            #expect(fixture.tabManager.selectedTab?.content.queryParameters.map(\.value) == ["8", "30"])
        }

        @Test("Running one statement keeps the values the others in the tab name, and drops one nothing names")
        func oneStatementKeepsTheOthersValues() async throws {
            let (fixture, driver) = makeFixture(gate: AlwaysAllowGate())
            defer { fixture.coordinator.cancelAllQueryTasks() }
            let tabId = try await runSplitCall(in: fixture, driver)
            let before = driver.sent.count

            fixture.tabManager.mutate(tabId: tabId) {
                $0.content.queryParameters.append(QueryParameter(name: "gone", value: "1", type: .integer))
            }
            fixture.coordinator.cursorPositions = [CursorPosition(range: NSRange(location: 0, length: 0))]
            fixture.coordinator.runQuery(onTab: tabId, viewport: .keepPlace)
            try await waitUntil {
                driver.sent.count > before && !fixture.coordinator.tabExecution.isExecuting(tabId)
            }

            let sent = driver.sent.dropFirst(before).filter { $0.sql.contains("@b") }
            #expect(sent.map(\.parameters) == [[.text("7")]])
            let kept = try #require(fixture.tabManager.selectedTab?.content.queryParameters)
            #expect(kept.map(\.name) == ["b", "a"])
            #expect(kept.map(\.value) == ["7", "30"])
        }

        @Test("Once the call is edited, the fields run the statement at the caret as in any tab")
        func fieldsFollowAnEditedCall() async throws {
            let (fixture, driver) = makeFixture(gate: AlwaysAllowGate())
            defer { fixture.coordinator.cancelAllQueryTasks() }
            let tabId = try await runSplitCall(in: fixture, driver)
            let before = driver.sent.count

            fixture.tabManager.mutate(tabId: tabId) { $0.content.query += "\nDELETE FROM audit;" }
            fixture.coordinator.cursorPositions = [CursorPosition(range: NSRange(location: 0, length: 0))]
            fixture.coordinator.runFromParameterFields(onTab: tabId)
            try await waitUntil {
                driver.sent.count > before && !fixture.coordinator.tabExecution.isExecuting(tabId)
            }
            #expect(driver.sent.dropFirst(before).filter { $0.sql.contains("@b") }.count == 1)
            #expect(!driver.sent.contains { $0.sql.contains("audit") })
        }

        private func runSplitCall(in fixture: CoordinatorFixture, _ driver: RoutineDriver) async throws -> UUID {
            let call = RoutineRunCall(
                sql: "SET @b = :b;\nCALL purge_orders(:a, @b);\nSELECT @b AS `b`;",
                parameters: [
                    QueryParameter(name: "b", value: "7", type: .integer),
                    QueryParameter(name: "a", value: "30", type: .integer)
                ],
                isRepeatable: false
            )
            fixture.coordinator.runRoutine(call, for: target(in: fixture))
            let tabId = try #require(fixture.tabManager.selectedTabId)
            try await waitUntil {
                driver.sent.contains { $0.sql.hasPrefix("SELECT @b") }
                    && !fixture.coordinator.tabExecution.isExecuting(tabId)
            }
            return tabId
        }

        @Test("A read-only connection refuses a procedure and says so on the tab")
        func readOnlyRefusesTheCall() async throws {
            let (fixture, driver) = makeFixture(.readOnly)
            defer { fixture.coordinator.cancelAllQueryTasks() }

            fixture.coordinator.runRoutine(call("CALL purge_orders(:days);"), for: target(in: fixture))
            try await waitUntil { fixture.tabManager.selectedTab?.execution.readOnlyRefusal != nil }

            #expect(fixture.tabManager.selectedTab?.execution.readOnlyRefusal?.statement.contains("purge_orders") == true)
            #expect(!driver.sent.contains { $0.sql.contains("purge_orders") })
        }

        @Test("An export runs a cut result's statement again only when it is a plain read", arguments: [
            ("SELECT * FROM orders", nil, true),
            ("SELECT * FROM orders WHERE id = ?", [TypedParameterValue(text: "1", kind: nil)], false),
            ("CALL purge_orders(30)", nil, false),
            ("SELECT purge_orders()", nil, false)
        ] as [(String, [TypedParameterValue?]?, Bool)])
        func exportOfACutResult(sql: String, values: [TypedParameterValue?]?, runsAgain: Bool) {
            let (fixture, _) = makeFixture()
            var tab = QueryTab(title: "Query", query: sql, tabType: .query)
            tab.content.unrepeatableCall = "SELECT purge_orders();"
            tab.pagination.followRead(isTruncated: true)
            tab.pagination.setBaseQueryForMore(sql, parameterValues: values)
            #expect(fixture.coordinator.exportsByRunningAgain(tab) == runsAgain)
            tab.pagination.followRead(isTruncated: false)
            #expect(!fixture.coordinator.exportsByRunningAgain(tab))
        }

        @Test("Sorting the rows of a call that may change data sorts them here and sends nothing", arguments: [true, false])
        func sortNeverRepeatsTheCall(isRepeatable: Bool) async throws {
            let (fixture, driver) = makeFixture(gate: AlwaysAllowGate())
            defer { fixture.coordinator.cancelAllQueryTasks() }
            let sql = "SELECT * FROM purge_orders(:days);"
            fixture.coordinator.runRoutine(call(sql, isRepeatable: isRepeatable), for: target(in: fixture))
            let tabId = try #require(fixture.tabManager.selectedTabId)
            try await waitUntil {
                fixture.tabManager.selectedTab?.display.activeResultSet != nil
                    && !fixture.coordinator.tabExecution.isExecuting(tabId)
            }
            let before = driver.sent.count { $0.sql.contains("purge_orders") }

            // The alert before Fetch All says so.
            let tab = try #require(fixture.tabManager.selectedTab)
            #expect(fixture.coordinator.repeatingMayChangeData(resultOf: tab) == !isRepeatable)

            var state = SortState()
            state.columns = [SortColumn(columnIndex: 0, direction: .ascending)]
            fixture.coordinator.sortQueryResult(by: state, tabId: tabId)
            if isRepeatable {
                try await waitUntil { driver.sent.count { $0.sql.contains("purge_orders") } == before + 1 }
            } else {
                #expect(!fixture.coordinator.tabExecution.isExecuting(tabId))
                #expect(!fixture.coordinator.isShowingSafeModePrompt)
                #expect(fixture.tabManager.selectedTab?.sortState.columns.count == 1)
                #expect(driver.sent.count { $0.sql.contains("purge_orders") } == before)
            }
        }
    }
}
