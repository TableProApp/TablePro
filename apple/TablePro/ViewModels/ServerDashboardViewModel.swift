import Combine
import Foundation
import os
import TableProPluginKit

@MainActor
final class ServerDashboardViewModel: ObservableObject {
    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "ServerDashboard")

    // MARK: - Configuration

    let connectionId: UUID
    let databaseType: DatabaseType
    @Published private(set) var provider: ServerDashboardQueryProvider?

    // MARK: - Data

    @Published var board = DashboardBoard() {
        didSet { dropEndedSessionsFromSelection() }
    }

    // Held apart so the spinner and the clock redraw the toolbar alone, not every pane.
    let refreshStatus = DashboardRefreshStatus()

    // MARK: - Refresh State

    @Published var refreshInterval: DashboardRefreshInterval = .fiveSeconds {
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

    // MARK: - Kill / Cancel Confirmation

    @Published var showKillConfirmation: Bool = false
    @Published var pendingKillSession: DashboardSession?
    @Published var showCancelConfirmation: Bool = false
    @Published var pendingCancelSession: DashboardSession?
    @Published var actionError: String?

    // MARK: - Selection

    /// Kept here, not in the sessions pane, so the refresh that stops listing a session also drops it.
    let sessionSelection = StructureListSelection<String>()

    // MARK: - Saved Query Tiles

    let tileBoard: DashboardTileBoard

    // MARK: - Private

    nonisolated(unsafe) private var refreshTask: Task<Void, Never>?
    // What Refresh Now, Terminate or Cancel Query asked for and has not run, forcing the tiles when any of them did.
    private var requestedRefresh: Bool?
    // Held for the whole pass. The spinner is not the lock: stopAutoRefresh clears it while a pass may still be finishing.
    private var isPassRunning = false
    private var passWaiters: [CheckedContinuation<Void, Never>] = []
    private var isOnScreen = false
    private var isWindowVisible = true
    private let services: AppServices
    private var providerServerVersion: String?
    private var hasAdoptedServerVersion = false
    private var hasPublishedBoard = false

    // MARK: - Computed Properties

    var supportedPanels: Set<DashboardPanel> {
        provider?.supportedPanels ?? []
    }

    var isSupported: Bool {
        provider != nil
    }

    func canKill(_ session: DashboardSession) -> Bool {
        provider?.canKill(session) ?? false
    }

    func canCancel(_ session: DashboardSession) -> Bool {
        provider?.canCancel(session) ?? false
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
        tileEnvironment: DashboardTileBoard.Environment? = nil
    ) {
        self.connectionId = connectionId
        self.databaseType = databaseType
        self.provider = ServerDashboardQueryProviderFactory.provider(for: databaseType)
        self.services = services
        self.tileBoard = DashboardTileBoard(
            connectionId: connectionId,
            databaseType: databaseType,
            environment: tileEnvironment ?? .live(services: services),
            execute: Self.tileExecutor(connectionId: connectionId, services: services)
        )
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

    private static func readExecutor(
        connectionId: UUID,
        services: AppServices
    ) -> @MainActor (String) async throws -> QueryResult {
        { [connectionId, services] query in
            try await liveDriver(connectionId: connectionId, services: services).executeCatalogRead(query: query)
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

    private static func liveDriver(connectionId: UUID, services: AppServices) throws -> DatabaseDriver {
        guard let driver = services.databaseManager.driver(for: connectionId) else {
            throw DatabaseError.connectionFailed(String(localized: "No active connection"))
        }
        return driver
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

        isPassRunning = true
        refreshStatus.isRefreshing = true
        defer {
            isPassRunning = false
            refreshStatus.isRefreshing = false
            let waiters = passWaiters
            passWaiters = []
            waiters.forEach { $0.resume() }
        }

        let execute = Self.readExecutor(connectionId: connectionId, services: services)

        // The first load shows each panel as it arrives. Later refreshes publish once, so the panes redraw once.
        let publishesEarly = !hasPublishedBoard
        var next = board
        next.panelErrors = [:]

        if provider.supportedPanels.contains(.activeSessions) {
            do {
                var fetched = try await provider.fetchSessions(execute: execute)
                fetched.sort(using: sessionSortOrder)
                next.sessions = fetched
            } catch {
                Self.logger.warning("Failed to fetch sessions: \(error.localizedDescription)")
                next.panelErrors[.activeSessions] = error.localizedDescription
            }
            if publishesEarly { publish(next) }
        }

        if provider.supportedPanels.contains(.serverMetrics) {
            do {
                next.metrics = try await provider.fetchMetrics(execute: execute)
            } catch {
                Self.logger.warning("Failed to fetch metrics: \(error.localizedDescription)")
                next.panelErrors[.serverMetrics] = error.localizedDescription
            }
            if publishesEarly { publish(next) }
        }

        if provider.supportedPanels.contains(.slowQueries) {
            do {
                next.slowQueries = try await provider.fetchSlowQueries(execute: execute)
            } catch {
                Self.logger.warning("Failed to fetch slow queries: \(error.localizedDescription)")
                next.panelErrors[.slowQueries] = error.localizedDescription
            }
        }

        publish(next)
        hasPublishedBoard = true
        await tileBoard.refresh(force: forcingTiles)
        refreshStatus.lastRefreshDate = Date()
    }

    private func publish(_ next: DashboardBoard) {
        guard !next.hasSameContent(as: board) else { return }
        board = next
    }

    // MARK: - Kill Session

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

        guard let sql = provider?.killSessionSQL(processId: processId) else { return }

        do {
            guard let driver = services.databaseManager.driver(for: connectionId) else {
                throw DatabaseError.connectionFailed(
                    String(localized: "No active connection")
                )
            }
            _ = try await driver.execute(query: sql)
            Self.logger.info("Killed session \(processId)")
            await requestRefresh(forcingTiles: false)
        } catch {
            Self.logger.error("Failed to kill session \(processId): \(error.localizedDescription)")
            actionError = error.localizedDescription
        }
    }

    // MARK: - Cancel Query

    func confirmCancelQuery(_ session: DashboardSession) {
        pendingCancelSession = session
        showCancelConfirmation = true
    }

    static func cancelConfirmationMessage(for session: DashboardSession) -> String {
        guard !session.user.isEmpty else {
            return String(format: String(localized: "Cancel the running query for session %@?"), session.id)
        }
        return String(
            format: String(localized: "Cancel the running query for session %1$@ (user %2$@)?"),
            session.id,
            session.user
        )
    }

    func executeCancelQuery() async {
        guard let processId = pendingCancelSession?.id else { return }
        pendingCancelSession = nil
        showCancelConfirmation = false

        guard let sql = provider?.cancelQuerySQL(processId: processId) else { return }

        do {
            guard let driver = services.databaseManager.driver(for: connectionId) else {
                throw DatabaseError.connectionFailed(
                    String(localized: "No active connection")
                )
            }
            _ = try await driver.execute(query: sql)
            Self.logger.info("Cancelled query for process \(processId)")
            await requestRefresh(forcingTiles: false)
        } catch {
            Self.logger.error("Failed to cancel query for process \(processId): \(error.localizedDescription)")
            actionError = error.localizedDescription
        }
    }
}
