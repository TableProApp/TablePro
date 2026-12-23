import Combine
import Foundation
import os
import TableProPluginKit
import TableProUIModels

@MainActor
final class ServerDashboardViewModel: ObservableObject {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "ServerDashboard")

    // MARK: - Configuration

    let connectionId: UUID
    let databaseType: DatabaseType
    @Published private(set) var provider: ServerDashboardQueryProvider?
    // Terminate and Stop Query change the server, so Read-Only turns both off.
    @Published private(set) var isReadOnly = false

    // MARK: - Data

    @Published var board = DashboardBoard() {
        didSet { dropEndedSessionsFromSelection() }
    }

    // Held apart so the spinner and the clock redraw the toolbar alone, not every pane.
    let refreshStatus = DashboardRefreshStatus()

    // MARK: - Refresh State

    @Published var refreshInterval: ToolAutoRefreshInterval = .fiveSeconds {
        didSet {
            guard oldValue != refreshInterval else { return }
            restartRefreshLoop()
        }
    }

    @Published var isPaused: Bool = false {
        didSet { updateTileActivity() }
    }

    // MARK: - Sort State

    @Published var sessionSortOrder: [KeyPathComparator<DashboardSession>] = [
        KeyPathComparator(\DashboardSession.durationSeconds, order: .reverse),
    ]

    // MARK: - Terminate / Stop Confirmation

    @Published var showKillConfirmation: Bool = false
    @Published var pendingKillSession: DashboardSession?
    @Published var showCancelConfirmation: Bool = false
    @Published var pendingCancelSession: DashboardSession?
    @Published var actionError: ErrorPresentation?

    // MARK: - Selection

    /// Kept here, not in the sessions pane, so the refresh that stops listing a session also drops it.
    let sessionSelection = StructureListSelection<String>()

    // MARK: - Saved Query Tiles

    let tileBoard: DashboardTileBoard

    // MARK: - Private

    nonisolated(unsafe) private var refreshTask: Task<Void, Never>?
    // What Refresh Now, Terminate or Stop Query asked for and has not run, forcing the tiles when any of them did.
    private var requestedRefresh: Bool?
    // Held for the whole pass. The spinner is not the lock: stopAutoRefresh clears it while a pass may still be finishing.
    private var isPassRunning = false
    private var passWaiters: [CheckedContinuation<Void, Never>] = []
    private var isOnScreen = false
    private var isWindowVisible = true
    private let services: AppServices
    private let gate: any ExecutionGate
    private var providerServerVersion: String?
    private var hasAdoptedServerVersion = false
    // Carried between refreshes for the provider: which combined reads the server refused and when the size was last read.
    private var fetchPlan = DashboardFetchPlan()
    // Opens a connection no other work shares, for Terminate and Cancel on a pooled scope. Injected in tests.
    private let openDedicatedDriver: @MainActor (DatabaseScope) async throws -> DatabaseDriver

    // MARK: - Computed Properties

    var supportedPanels: Set<DashboardPanel> {
        provider?.supportedPanels ?? []
    }

    var isSupported: Bool {
        provider != nil
    }

    func canKill(_ session: DashboardSession) -> Bool {
        !isReadOnly && provider?.canKill(session) ?? false
    }

    func canCancel(_ session: DashboardSession) -> Bool {
        !isReadOnly && provider?.canCancel(session) ?? false
    }

    // A server hands a freed session id to its next connection, so a kept id would select that one.
    private func dropEndedSessionsFromSelection() {
        let kept = sessionSelection.ids.intersection(board.sessions.map(\.id))
        guard kept != sessionSelection.ids else { return }
        sessionSelection.ids = kept
    }

    // MARK: - Initialization

    init(
        connectionId: UUID,
        databaseType: DatabaseType,
        services: AppServices = .live,
        gate: any ExecutionGate = ExecutionGateProvider.shared,
        tileEnvironment: DashboardTileBoard.Environment? = nil,
        openDedicatedDriver: (@MainActor (DatabaseScope) async throws -> DatabaseDriver)? = nil
    ) {
        self.connectionId = connectionId
        self.databaseType = databaseType
        self.provider = ServerDashboardQueryProviderFactory.provider(for: databaseType)
        self.services = services
        self.gate = gate
        self.openDedicatedDriver = openDedicatedDriver ?? { scope in
            try await MetadataConnectionPool.openServerDriver(for: scope, purpose: .session)
        }
        self.tileBoard = DashboardTileBoard(
            connectionId: connectionId,
            databaseType: databaseType,
            environment: tileEnvironment ?? .live(services: services),
            execute: Self.tileExecutor(connectionId: connectionId, services: services)
        )
        ExecutionGateProvider.readOnlyUpdates(for: connectionId, services: services).assign(to: &$isReadOnly)
    }

    deinit {
        refreshTask?.cancel()
    }

    // MARK: - Auto Refresh

    func startAutoRefresh() {
        isOnScreen = true
        restartRefreshLoop()
    }

    func stopAutoRefresh() {
        isOnScreen = false
        requestedRefresh = nil
        restartRefreshLoop()
        refreshStatus.isRefreshing = false
    }

    // A hidden, minimized or fully covered window shows nothing, so the server is not asked; coming back refreshes at once.
    func windowVisibilityChanged(_ isVisible: Bool) {
        guard isWindowVisible != isVisible else { return }
        isWindowVisible = isVisible
        restartRefreshLoop()
    }

    private func restartRefreshLoop() {
        refreshTask?.cancel()
        refreshTask = nil
        updateTileActivity()
        guard isOnScreen, isWindowVisible else { return }

        // What was asked for while the window was hidden runs now, in a task of its own like any request.
        if requestedRefresh != nil {
            Task { [weak self] in await self?.runRequestedRefresh() }
        }
        guard refreshInterval != .off else { return }
        refreshTask = Task { [weak self] in
            // A pass still finishing from before the restart would otherwise drop this cycle's first tick.
            await self?.waitForRunningPass()
            while !Task.isCancelled {
                guard let self else { return }
                if !self.isPaused {
                    await self.refresh(forcingTiles: false)
                }
                let interval = self.refreshInterval.rawValue
                guard interval > 0 else { break }
                try? await Task.sleep(for: .seconds(interval))
            }
        }
    }

    var isPolling: Bool {
        refreshTask != nil
    }

    private func updateTileActivity() {
        tileBoard.isActive = isOnScreen && isWindowVisible && !isPaused && refreshInterval != .off
    }

    // MARK: - Data Fetching

    /// The provider is built once per server version, because it also answers `supportedPanels`
    /// and whether each listed session can be terminated or cancelled between refreshes.
    private func adoptProvider(forServerVersion serverVersion: String?) {
        guard serverVersion != providerServerVersion || !hasAdoptedServerVersion else { return }
        providerServerVersion = serverVersion
        hasAdoptedServerVersion = true
        guard let resolved = ServerDashboardQueryProviderFactory.provider(
            for: databaseType, serverVersion: serverVersion
        ) else { return }
        provider = resolved
        fetchPlan = DashboardFetchPlan()
    }

    func refreshNow() async {
        await requestRefresh(forcingTiles: true)
    }

    // A request runs in its caller's task once the running pass ends, never inside the cycle's task, which an interval
    // change or a hidden window cancels. Requests made during one pass share the next. A cycle's own tick that finds a
    // pass running is dropped instead: that pass is as fresh.
    private func requestRefresh(forcingTiles: Bool) async {
        requestedRefresh = (requestedRefresh ?? false) || forcingTiles
        await runRequestedRefresh()
    }

    private func runRequestedRefresh() async {
        await waitForRunningPass()
        guard isOnScreen, isWindowVisible, let forcing = requestedRefresh else { return }
        requestedRefresh = nil
        await refresh(forcingTiles: forcing)
    }

    private func waitForRunningPass() async {
        while isPassRunning {
            await withCheckedContinuation { passWaiters.append($0) }
        }
    }

    // Off the user's session, as every metadata read is: a pooled engine reads on a pooled connection or an
    // idle-session lend, never moving an open transaction's revision; a server scope or an embedded engine stays
    // on the session driver but read-only, so the revision an open Commit or Rollback confirmation holds is left
    // alone. One scope for the whole refresh, so a database switch mid-refresh never mixes two databases' numbers.
    private static func readExecutor(
        scope: DatabaseScope,
        services: AppServices
    ) -> @MainActor (String) async throws -> QueryResult {
        { [scope, services] query in
            try await services.databaseManager.withMetadataRead(scope: scope) { driver in
                try await driver.executeCatalogRead(query: query)
            }
        }
    }

    // A saved query can return a whole table, so a tile stops at the rows it can draw. A driver with no bounded fetch
    // gets `executeRead`, which is also where a scripting engine refuses writes. At Read-Only, a driver that can runs
    // the saved query in the engine's read-only mode. It runs in the session's turn, pinned to the scope the gate was
    // asked about, as a query tab's run is, so no tab moves the session's schema between the check and the run.
    private static func tileExecutor(connectionId: UUID, services: AppServices) -> DashboardTileBoard.Execute {
        { [connectionId, services] query, runsIn in
            let manager = services.databaseManager
            guard let scope = runsIn ?? manager.browseScope(for: connectionId) else {
                throw DatabaseError.connectionFailed(String(localized: "No active connection"))
            }
            let policy = manager.session(for: connectionId)?.connection.maskingPolicy ?? .none
            let rowCap = DashboardTileTable.rowCap
            let isReadOnly = ExecutionGateProvider.runsAtReadOnly(connectionId, in: manager)
            return try await manager.withCancellableRead(
                scope: scope,
                route: manager.executionRoute(for: scope),
                sessionWork: .independent,
                readsOnly: true
            ) { driver in
                if let context = driver.readOnlyRunContext(safeModeIsReadOnly: isReadOnly) {
                    if let bounded = try await driver.executeBoundedQuery(query: query, rowCap: rowCap, context: context) {
                        return bounded.masked(by: policy)
                    }
                    return try await driver.executeUserQuery(query: query, rowCap: rowCap, parameters: nil, context: context)
                        .masked(by: policy)
                }
                if let bounded = try await driver.executeBoundedQuery(query: query, rowCap: rowCap) {
                    return bounded.masked(by: policy)
                }
                return try await driver.executeRead(query: query).masked(by: policy)
            }
        }
    }

    private func refresh(forcingTiles: Bool) async {
        guard !isPassRunning else { return }
        guard provider != nil else {
            Self.logger.warning("No query provider available for \(self.databaseType.rawValue)")
            return
        }

        guard let liveDriver = services.databaseManager.driver(for: connectionId) else { return }
        adoptProvider(forServerVersion: liveDriver.serverVersion)
        guard let provider else { return }
        guard let scope = services.databaseManager.browseScope(for: connectionId) else { return }

        isPassRunning = true
        refreshStatus.isRefreshing = true
        defer {
            isPassRunning = false
            refreshStatus.isRefreshing = false
            let waiters = passWaiters
            passWaiters = []
            waiters.forEach { $0.resume() }
        }

        let execute = Self.readExecutor(scope: scope, services: services)
        var plan = fetchPlan
        plan.readsIn(database: scope.database)
        let snapshot = await provider.fetchSnapshot(
            plan: &plan,
            now: ContinuousClock.now,
            readsEveryMetric: forcingTiles,
            execute: execute
        )
        fetchPlan = plan

        var next = board
        next.panelErrors = [:]
        apply(snapshot, to: &next)
        publish(next)
        await tileBoard.refresh(force: forcingTiles)
        refreshStatus.lastRefreshDate = Date()
    }

    // A panel that failed keeps what it last showed; only a success replaces it.
    private func apply(_ snapshot: DashboardSnapshot, to board: inout DashboardBoard) {
        switch snapshot.sessions {
        case .success(var fetched):
            fetched.sort(using: sessionSortOrder)
            board.sessions = fetched
            board.loadedPanels.insert(.activeSessions)
        case .failure(let error):
            Self.logger.warning("Failed to fetch sessions: \(error.localizedDescription)")
            board.panelErrors[.activeSessions] = error.localizedDescription
        case nil:
            break
        }
        switch snapshot.metrics {
        case .success(let fetched):
            board.metrics = fetched
            board.loadedPanels.insert(.serverMetrics)
        case .failure(let error):
            Self.logger.warning("Failed to fetch metrics: \(error.localizedDescription)")
            board.panelErrors[.serverMetrics] = error.localizedDescription
        case nil:
            break
        }
        switch snapshot.slowQueries {
        case .success(let fetched):
            board.slowQueries = fetched
            board.loadedPanels.insert(.slowQueries)
        case .failure(let error):
            Self.logger.warning("Failed to fetch slow queries: \(error.localizedDescription)")
            board.panelErrors[.slowQueries] = error.localizedDescription
        case nil:
            break
        }
    }

    private func publish(_ next: DashboardBoard) {
        guard !next.hasSameContent(as: board) else { return }
        board = next
    }

    // MARK: - Kill Session

    // Terminate and Cancel aim at another backend's statement. On a pooled scope the session connection also
    // runs this connection's query tabs, so a busy session would make the action queue behind a tab's statement
    // and not stop it promptly; it takes a connection of its own then. An idle session runs it at once and needs
    // no new connection, which also matters at a reached connection limit, where Terminate is how a slot is
    // freed. A server scope or an embedded engine has only the session connection.
    private func runSessionAction(_ sql: String) async throws -> QueryResult {
        let manager = services.databaseManager
        if let scope = manager.browseScope(for: connectionId), manager.metadataRoute(for: scope).isPooled,
           !sessionIsIdle(manager) {
            let dedicated = try await openDedicatedDriver(scope)
            defer { dedicated.disconnect() }
            return try await dedicated.execute(query: sql)
        }
        guard let driver = manager.driver(for: connectionId) else {
            throw DatabaseError.connectionFailed(String(localized: "No active connection"))
        }
        return try await driver.execute(query: sql)
    }

    // The alert the person just answered named the session, so the gate asks no second question. Read-Only and Touch ID
    // still apply.
    private func authorizeSessionAction(_ sql: String, title: String) async throws {
        let decision = await gate.authorize(
            OperationRequest(
                connectionId: connectionId,
                databaseType: databaseType,
                sql: sql,
                kind: .maintenance,
                caller: .userInterface,
                capabilities: CallerCapabilities.interactiveUser.union(.confirmationPreCleared),
                operationDescription: title
            )
        )
        if let denial = decision.denialError { throw denial }
    }

    private func reportSessionGone(_ processId: String, title: String) {
        Self.logger.notice("Session \(processId) had ended before the action reached it")
        actionError = ErrorPresentation(
            title: title,
            message: String(
                format: String(localized: "Session %@ had already ended, so there was nothing to stop."),
                processId
            )
        )
    }

    private static var terminateFailureTitle: String { String(localized: "Couldn't Terminate the Session") }
    private static var stopFailureTitle: String { String(localized: "Couldn't Stop the Query") }

    // No turn held and no query in flight, so a statement submitted now reaches the connection before any the UI
    // starts next; the check and the submit run without an await between them, so no tab can slip in.
    private func sessionIsIdle(_ manager: DatabaseManager) -> Bool {
        (manager.queriesInFlight[connectionId] ?? 0) == 0
            && !manager.sessionDriverGate.isHeld(manager.browsedGateKey(for: connectionId))
    }

    func confirmKillSession(_ session: DashboardSession) {
        pendingKillSession = session
        showKillConfirmation = true
    }

    static func killConfirmationMessage(for session: DashboardSession) -> String {
        guard !session.user.isEmpty else {
            return String(format: String(localized: "Terminate session %@? Any running queries will be aborted."), session.id)
        }
        return String(
            format: String(localized: "Terminate session %1$@ (user %2$@)? Any running queries will be aborted."),
            session.id,
            session.user
        )
    }

    func executeKillSession() async {
        guard let processId = pendingKillSession?.id else { return }
        pendingKillSession = nil
        showKillConfirmation = false

        guard let provider, let sql = provider.killSessionSQL(processId: processId) else { return }

        do {
            try await authorizeSessionAction(sql, title: String(localized: "Terminate Session"))
            if provider.reachedSession(try await runSessionAction(sql)) {
                Self.logger.info("Killed session \(processId)")
            } else {
                reportSessionGone(processId, title: Self.terminateFailureTitle)
            }
            await requestRefresh(forcingTiles: false)
        } catch {
            Self.logger.error("Failed to kill session \(processId): \(error.localizedDescription)")
            actionError = ErrorPresentation(title: Self.terminateFailureTitle, message: error.localizedDescription)
        }
    }

    // MARK: - Stop Query

    func confirmCancelQuery(_ session: DashboardSession) {
        pendingCancelSession = session
        showCancelConfirmation = true
    }

    static func cancelConfirmationMessage(for session: DashboardSession) -> String {
        guard !session.user.isEmpty else {
            return String(format: String(localized: "Stop the running query for session %@?"), session.id)
        }
        return String(
            format: String(localized: "Stop the running query for session %1$@ (user %2$@)?"),
            session.id,
            session.user
        )
    }

    func executeCancelQuery() async {
        guard let confirmed = pendingCancelSession else { return }
        let processId = confirmed.id
        pendingCancelSession = nil
        showCancelConfirmation = false

        guard let provider, let sql = provider.cancelQuerySQL(processId: processId) else { return }

        do {
            try await authorizeSessionAction(sql, title: String(localized: "Stop Query"))
            // The server cancels whatever the session runs now, and the list kept refreshing while the alert and Touch ID
            // waited.
            guard board.sessions.first(where: { $0.id == processId })?.query ?? confirmed.query == confirmed.query else {
                actionError = ErrorPresentation(
                    title: Self.stopFailureTitle,
                    message: String(
                        format: String(localized: "Session %@ has moved on to another query, so nothing was stopped."),
                        processId
                    )
                )
                return
            }
            if provider.reachedSession(try await runSessionAction(sql)) {
                Self.logger.info("Cancelled query for process \(processId)")
            } else {
                reportSessionGone(processId, title: Self.stopFailureTitle)
            }
            await requestRefresh(forcingTiles: false)
        } catch {
            Self.logger.error("Failed to cancel query for process \(processId): \(error.localizedDescription)")
            actionError = ErrorPresentation(title: Self.stopFailureTitle, message: error.localizedDescription)
        }
    }
}
