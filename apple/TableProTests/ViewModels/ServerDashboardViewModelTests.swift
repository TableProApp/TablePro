//
//  ServerDashboardViewModelTests.swift
//  TableProTests
//

import Combine
import Foundation
@testable import TablePro
import TableProMCP
import TableProPluginKit
import TableProTestSupport
import Testing

@MainActor
struct ServerDashboardViewModelTests {
    private static let clickHouseQueryId = "3f2b8c1e-5d4a-4b6f-9a1e-2c7d8e9f0a1b"

    private func makeViewModel(databaseType: DatabaseType) -> ServerDashboardViewModel {
        ServerDashboardViewModel(connectionId: UUID(), databaseType: databaseType, services: .live)
    }

    private func session(
        from viewModel: ServerDashboardViewModel,
        columns: [String],
        row: [String]
    ) async throws -> DashboardSession {
        let provider = try #require(viewModel.provider)
        let sessions = try await provider.fetchSessions { _ in
            QueryResult(
                columns: columns,
                columnTypes: [],
                rows: [row.map { PluginCellValue.text($0) }],
                rowsAffected: 0,
                executionTime: 0,
                error: nil
            )
        }
        return try #require(sessions.first)
    }

    private func mySQLSession(_ viewModel: ServerDashboardViewModel) async throws -> DashboardSession {
        try await session(
            from: viewModel,
            columns: ["ID", "USER", "DB", "COMMAND", "TIME", "STATE", "INFO"],
            row: ["42", "app", "shop", "Query", "3", "executing", "SELECT SLEEP(3)"]
        )
    }

    private func mssqlSession(_ viewModel: ServerDashboardViewModel) async throws -> DashboardSession {
        try await session(
            from: viewModel,
            columns: ["session_id", "login_name", "db_name", "status", "duration_ms", "command", "query_text"],
            row: ["57", "sa", "master", "running", "1200", "SELECT", "WAITFOR DELAY '00:00:03'"]
        )
    }

    private func clickHouseSession(
        _ viewModel: ServerDashboardViewModel,
        queryId: String = clickHouseQueryId
    ) async throws -> DashboardSession {
        try await session(
            from: viewModel,
            columns: ["query_id", "user", "current_database", "elapsed", "read_rows", "memory_usage", "query"],
            row: [queryId, "default", "default", "2.5", "100", "2048", "SELECT sleep(3)"]
        )
    }

    private func postgresSession(_ viewModel: ServerDashboardViewModel) async throws -> DashboardSession {
        try await session(
            from: viewModel,
            columns: ["pid", "usename", "datname", "state", "duration_secs", "query"],
            row: ["1733", "postgres", "app", "active", "3", "SELECT pg_sleep(3)"]
        )
    }

    @Test("MySQL dashboard exposes sessions, metrics, and slow queries")
    func mySQLSupportedPanels() {
        let vm = makeViewModel(databaseType: .mysql)
        #expect(vm.supportedPanels == [.activeSessions, .serverMetrics, .slowQueries])
        #expect(vm.isSupported)
    }

    @Test("PostgreSQL dashboard exposes sessions, metrics, and slow queries")
    func postgresSupportedPanels() {
        let vm = makeViewModel(databaseType: .postgresql)
        #expect(vm.supportedPanels == [.activeSessions, .serverMetrics, .slowQueries])
    }

    @Test("SQLite and DuckDB return no provider and an empty dashboard", arguments: [DatabaseType.sqlite, .duckdb])
    func fileEnginesHaveNoDashboard(_ databaseType: DatabaseType) {
        let vm = makeViewModel(databaseType: databaseType)
        #expect(vm.supportedPanels.isEmpty)
        #expect(!vm.isSupported)
    }

    @Test("Oracle, MongoDB and Redis show sessions, metrics, and slow queries", arguments: [
        DatabaseType.oracle, .mongodb, .redis,
    ])
    func documentAndKeyValueEnginesHaveADashboard(_ databaseType: DatabaseType) {
        let vm = makeViewModel(databaseType: databaseType)
        #expect(vm.supportedPanels == [.activeSessions, .serverMetrics, .slowQueries])
        #expect(vm.isSupported)
    }

    @Test("Redis terminates any client and cancels only a blocked one", arguments: [("N", false), ("b", true)])
    func redisCancelsOnlyABlockedClient(flags: String, cancellable: Bool) async throws {
        let vm = makeViewModel(databaseType: .redis)
        let session = try await session(
            from: vm,
            columns: ["result"],
            row: ["id=21 addr=10.0.0.4:51022 idle=4 flags=\(flags) db=0 cmd=blpop user=default"]
        )
        #expect(vm.canKill(session))
        #expect(vm.canCancel(session) == cancellable)
    }

    @Test("MongoDB cancels a running operation and has no connection to terminate")
    func mongoCancelsOnly() async throws {
        let vm = makeViewModel(databaseType: .mongodb)
        let session = try await session(
            from: vm,
            columns: ["active", "connection", "opid", "secs"],
            row: ["true", "conn12", "31745", "3"]
        )
        #expect(!vm.canKill(session))
        #expect(vm.canCancel(session))
    }

    @Test("Oracle terminates and cancels a session named by SID and serial number")
    func oracleKillsAndCancels() async throws {
        let vm = makeViewModel(databaseType: .oracle)
        let session = try await session(
            from: vm,
            columns: ["SESSION_ID", "USERNAME", "SCHEMANAME", "STATUS", "LAST_CALL_ET", "SQL_TEXT"],
            row: ["55,59756", "APP", "APP", "ACTIVE", "3", "SELECT 1 FROM DUAL"]
        )
        #expect(vm.canKill(session))
        #expect(vm.canCancel(session))
    }

    @Test("MySQL supports both kill session and cancel query")
    func mySQLKillAndCancelCapabilities() async throws {
        let vm = makeViewModel(databaseType: .mysql)
        let session = try await mySQLSession(vm)
        #expect(vm.canKill(session))
        #expect(vm.canCancel(session))
    }

    @Test("MSSQL supports kill session but not cancel query")
    func mssqlKillButNoCancel() async throws {
        let vm = makeViewModel(databaseType: .mssql)
        let session = try await mssqlSession(vm)
        #expect(vm.canKill(session))
        #expect(!vm.canCancel(session))
    }

    @Test("ClickHouse terminates a running query by its query id, and has no separate cancel")
    func clickHouseKillsByQueryId() async throws {
        let vm = makeViewModel(databaseType: .clickhouse)
        let session = try await clickHouseSession(vm)
        #expect(vm.canKill(session))
        #expect(!vm.canCancel(session))
    }

    @Test("ClickHouse offers no Terminate for a query id it cannot quote safely")
    func clickHouseRefusesAnUnsafeQueryId() async throws {
        let vm = makeViewModel(databaseType: .clickhouse)
        let session = try await clickHouseSession(vm, queryId: "etl'; DROP TABLE t; --")
        #expect(!vm.canKill(session))
    }

    @Test(
        "The dashboard and MCP give the same kill and cancel answer for a session",
        arguments: [DatabaseType.mysql, .mssql, .clickhouse, .postgresql]
    )
    func dashboardAndMCPAgree(databaseType: DatabaseType) async throws {
        let vm = makeViewModel(databaseType: databaseType)
        let provider = try #require(vm.provider)
        let session: DashboardSession
        switch databaseType {
        case .mysql:
            session = try await mySQLSession(vm)
        case .mssql:
            session = try await mssqlSession(vm)
        case .clickhouse:
            session = try await clickHouseSession(vm)
        default:
            session = try await postgresSession(vm)
        }
        let payload = MCPConnectionBridge.sessionPayload(session, provider: provider)
        #expect(payload["can_kill"]?.boolValue == vm.canKill(session))
        #expect(payload["can_cancel"]?.boolValue == vm.canCancel(session))
    }

    private func listed(_ id: String, user: String = "app") -> DashboardSession {
        DashboardSession(
            id: id, user: user, database: "shop", state: "active", durationSeconds: 1, duration: "1s", query: "SELECT 1"
        )
    }

    @Test("confirmKillSession stores the session and shows confirmation")
    func confirmKillSessionUpdatesState() {
        let vm = makeViewModel(databaseType: .mysql)
        vm.confirmKillSession(listed("42"))
        #expect(vm.pendingKillSession?.id == "42")
        #expect(vm.showKillConfirmation)
    }

    @Test("confirmCancelQuery stores the session and shows confirmation")
    func confirmCancelQueryUpdatesState() {
        let vm = makeViewModel(databaseType: .mysql)
        vm.confirmCancelQuery(listed("99"))
        #expect(vm.pendingCancelSession?.id == "99")
        #expect(vm.showCancelConfirmation)
    }

    @Test("The Terminate and Cancel confirmations name the session's PID and user")
    func confirmationsNameTheSession() {
        let session = listed("57", user: "sa")
        #expect(ServerDashboardViewModel.killConfirmationMessage(for: session)
            == "Terminate session 57 (user sa)? Any running queries will be aborted.")
        #expect(ServerDashboardViewModel.cancelConfirmationMessage(for: session)
            == "Cancel the running query for session 57 (user sa)?")
    }

    @Test("A session the server lists with no user is named by its PID alone")
    func confirmationsWithoutAUser() {
        let session = listed("1733", user: "")
        #expect(ServerDashboardViewModel.killConfirmationMessage(for: session)
            == "Terminate session 1733? Any running queries will be aborted.")
        #expect(ServerDashboardViewModel.cancelConfirmationMessage(for: session)
            == "Cancel the running query for session 1733?")
    }

    @Test("A selected session that ends leaves the selection, and a new session reusing its id starts unselected")
    func endedSessionLeavesTheSelection() {
        let vm = makeViewModel(databaseType: .mssql)
        vm.board.sessions = [listed("57"), listed("60")]
        vm.sessionSelection.ids = ["57"]

        vm.board.sessions = [listed("60")]
        #expect(vm.sessionSelection.ids.isEmpty)

        vm.board.sessions = [listed("60"), listed("57", user: "other")]
        #expect(vm.sessionSelection.ids.isEmpty)
        #expect(SessionGridColumns.actionTarget(vm.sessionSelection.ids, in: vm.board.sessions) == nil)
    }

    @Test("A refresh that still lists the selected session keeps it selected")
    func listedSessionKeepsItsSelection() {
        let vm = makeViewModel(databaseType: .postgresql)
        vm.board.sessions = [listed("10"), listed("7")]
        vm.sessionSelection.ids = ["10", "7"]

        vm.board.sessions = [listed("7"), listed("10"), listed("12")]
        #expect(vm.sessionSelection.ids == ["10", "7"])

        vm.board.sessions = [listed("10")]
        #expect(vm.sessionSelection.ids == ["10"])
    }

    @Test("A hidden, minimized or covered window stops the polling, and showing it again resumes")
    func hiddenWindowStopsPolling() {
        let vm = makeViewModel(databaseType: .mysql)
        vm.startAutoRefresh()
        #expect(vm.isPolling)
        #expect(vm.tileBoard.isActive)

        vm.windowVisibilityChanged(false)
        #expect(!vm.isPolling)
        #expect(!vm.tileBoard.isActive)

        vm.windowVisibilityChanged(true)
        #expect(vm.isPolling)
        #expect(vm.tileBoard.isActive)
        vm.stopAutoRefresh()
        #expect(!vm.isPolling)
    }

    @Test("A window hidden before the dashboard appears keeps it from polling")
    func hiddenBeforeAppearStaysIdle() {
        let vm = makeViewModel(databaseType: .mysql)
        vm.windowVisibilityChanged(false)
        vm.startAutoRefresh()
        #expect(!vm.isPolling)
        #expect(!vm.tileBoard.isActive)
        vm.stopAutoRefresh()
    }

    @Test("Changing the interval while the dashboard is off screen starts no polling")
    func intervalChangeOffScreenStaysIdle() {
        let vm = makeViewModel(databaseType: .mysql)
        vm.refreshInterval = .tenSeconds
        #expect(!vm.isPolling)
    }

    @Test("Refresh Now during a refresh runs once that one ends, every tile included")
    func refreshNowDuringARefreshRuns() async throws {
        let fixture = try ServerDashboardFixture(interval: .oneHour)
        defer { fixture.tearDown() }
        let held = AsyncGate()
        fixture.driver.executeGate = held

        fixture.viewModel.startAutoRefresh()
        try await waitUntil { !fixture.driver.executedQueries.isEmpty }
        let request = Task { await fixture.viewModel.refreshNow() }
        await held.open()
        await request.value

        #expect(fixture.tileRuns == 2)
    }

    @Test("Changing the interval during a refresh starts the new cycle once that refresh ends")
    func intervalChangeDuringARefreshRunsAtOnce() async throws {
        let fixture = try ServerDashboardFixture(interval: .oneHour)
        defer { fixture.tearDown() }
        let held = AsyncGate()
        fixture.driver.executeGate = held

        fixture.viewModel.startAutoRefresh()
        try await waitUntil { !fixture.driver.executedQueries.isEmpty }
        fixture.viewModel.refreshInterval = .thirtySeconds
        await held.open()

        try await waitUntil { fixture.tileRuns == 1 }
    }

    @Test("Refresh Now while the pass of a cycle just turned Off finishes runs once that pass ends")
    func refreshNowAfterTurningOffRuns() async throws {
        let fixture = try ServerDashboardFixture(interval: .oneHour)
        defer { fixture.tearDown() }
        let held = AsyncGate()
        fixture.driver.executeGate = held

        fixture.viewModel.startAutoRefresh()
        try await waitUntil { !fixture.driver.executedQueries.isEmpty }
        fixture.viewModel.refreshInterval = .off
        let request = Task { await fixture.viewModel.refreshNow() }
        await held.open()
        await request.value

        #expect(fixture.tileRuns == 1)
    }

    // One cycle pass ran the tile, then Refresh Now came twice during a held pass, and the window hid before the second
    // could run.
    private func leaveARequestWhileHidden(_ fixture: ServerDashboardFixture, paused: Bool = false) async throws {
        let viewModel = fixture.viewModel
        viewModel.refreshInterval = .thirtySeconds
        viewModel.startAutoRefresh()
        try await waitUntil { viewModel.refreshStatus.lastRefreshDate != nil && !viewModel.refreshStatus.isRefreshing }
        viewModel.isPaused = paused

        let held = AsyncGate()
        fixture.driver.executeGate = held
        let ran = fixture.driver.executedQueries.count
        let manual = Task { await viewModel.refreshNow() }
        try await waitUntil { fixture.driver.executedQueries.count > ran }
        let waiting = Task { await viewModel.refreshNow() }
        viewModel.windowVisibilityChanged(false)
        await held.open()
        await manual.value
        await waiting.value
    }

    @Test(
        "A refresh asked for during one waits while the window is hidden, and runs when it shows again, paused or not",
        arguments: [false, true]
    )
    func owedRefreshWaitsForTheWindow(paused: Bool) async throws {
        let fixture = try ServerDashboardFixture(interval: .oneHour)
        defer { fixture.tearDown() }
        try await leaveARequestWhileHidden(fixture, paused: paused)
        #expect(fixture.tileRuns == 2)

        fixture.viewModel.windowVisibilityChanged(true)
        try await waitUntil { fixture.tileRuns == 3 }
    }

    @Test("Leaving the dashboard as soon as it shows again drops a request left while it was hidden")
    func owedRefreshEndsWithTheDashboard() async throws {
        let fixture = try ServerDashboardFixture(interval: .oneHour)
        defer { fixture.tearDown() }
        let viewModel = fixture.viewModel
        try await leaveARequestWhileHidden(fixture)

        viewModel.windowVisibilityChanged(true)
        viewModel.stopAutoRefresh()
        let before = viewModel.refreshStatus.lastRefreshDate
        viewModel.startAutoRefresh()
        try await waitUntil { viewModel.refreshStatus.lastRefreshDate != before && !viewModel.refreshStatus.isRefreshing }

        #expect(fixture.tileRuns == 2)
    }

    @Test("A cycle restarted while Refresh Now still runs waits for it, and a request made meanwhile runs after")
    func restartedCycleWaitsForARequest() async throws {
        let fixture = try ServerDashboardFixture(interval: .oneHour)
        defer { fixture.tearDown() }
        let viewModel = fixture.viewModel
        viewModel.refreshInterval = .thirtySeconds
        viewModel.startAutoRefresh()
        try await waitUntil { viewModel.refreshStatus.lastRefreshDate != nil && !viewModel.refreshStatus.isRefreshing }

        let held = AsyncGate()
        fixture.driver.executeGate = held
        let ran = fixture.driver.executedQueries.count
        let manual = Task { await viewModel.refreshNow() }
        try await waitUntil { fixture.driver.executedQueries.count > ran }
        viewModel.stopAutoRefresh()
        viewModel.startAutoRefresh()
        let again = Task { await viewModel.refreshNow() }
        await held.open()
        await manual.value
        await again.value

        #expect(fixture.tileRuns == 3)
    }

    @Test("stopAutoRefresh clears the refreshing flag")
    func stopAutoRefreshClearsRefreshingFlag() {
        let vm = makeViewModel(databaseType: .mysql)
        vm.refreshStatus.isRefreshing = true
        vm.stopAutoRefresh()
        #expect(!vm.refreshStatus.isRefreshing)
    }

    @Test("The spinner and the clock do not publish through the model")
    func refreshStatusStaysOffTheModel() {
        let vm = makeViewModel(databaseType: .mysql)
        var publishes = 0
        let token = vm.objectWillChange.sink { publishes += 1 }
        vm.refreshStatus.isRefreshing = true
        vm.refreshStatus.lastRefreshDate = Date()
        #expect(publishes == 0)
        token.cancel()
    }

    @Test("A board of freshly fetched slow queries has the same content")
    func boardContentIgnoresRowIdentity() {
        var first = DashboardBoard()
        first.slowQueries = [DashboardSlowQuery(duration: "4s", query: "SELECT 1", user: "app", database: "shop")]
        var second = first
        second.slowQueries = [DashboardSlowQuery(duration: "4s", query: "SELECT 1", user: "app", database: "shop")]
        #expect(first.hasSameContent(as: second))

        second.panelErrors[.slowQueries] = "denied"
        #expect(!first.hasSameContent(as: second))
    }

    @Test("Setting the board publishes once")
    func boardPublishesOnce() {
        let vm = makeViewModel(databaseType: .postgresql)
        var publishes = 0
        let token = vm.objectWillChange.sink { publishes += 1 }
        var board = DashboardBoard()
        board.sessions = [listed("1")]
        board.metrics = [DashboardMetric(id: "uptime", label: "Uptime", value: "3", unit: "days", icon: "clock")]
        vm.board = board
        #expect(publishes == 1)
        token.cancel()
    }
}
