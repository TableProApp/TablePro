// handleRefresh is the entry point behind the Refresh toolbar button and Cmd+R. A refresh issued
// while a query was in flight was silently dropped, because the in-flight cancellation cleared
// isExecuting asynchronously.

import Combine
import Foundation
import TableProTestSupport
import Testing

@testable import TablePro

@MainActor
struct MainContentCoordinatorRefreshTests {
    private let fixtures = CoordinatorFixtures()

    private func makeCoordinator() -> (MainContentCoordinator, QueryTabManager) {
        makeCoordinator(connection: TestFixtures.makeConnection())
    }

    private func makeCoordinator(
        connection: DatabaseConnection
    ) -> (MainContentCoordinator, QueryTabManager) {
        let fixture = fixtures.make(connection: connection)
        let tabManager = fixture.tabManager
        let coordinator = fixture.coordinator
        return (coordinator, tabManager)
    }

    private func withInjectedDriver(
        _ body: (DatabaseConnection, MockDatabaseDriver) -> Void
    ) {
        let connection = TestFixtures.makeConnection()
        let driver = MockDatabaseDriver(connection: connection)
        DatabaseManager.shared.injectSession(
            ConnectionSession(connection: connection, driver: driver),
            for: connection.id
        )
        defer { DatabaseManager.shared.removeSession(for: connection.id) }
        body(connection, driver)
    }

    private func addTableTab(
        to tabManager: QueryTabManager,
        tableName: String = "users",
        query: String = "SELECT * FROM users"
    ) -> UUID {
        var tab = QueryTab(
            title: tableName,
            query: query,
            tabType: .table,
            tableName: tableName
        )
        tab.tableContext.isEditable = true
        tabManager.tabs.append(tab)
        tabManager.selectedTabId = tab.id
        return tab.id
    }

    private func addQueryTab(
        to tabManager: QueryTabManager,
        title: String = "Query 1",
        query: String = "SELECT 1"
    ) -> UUID {
        let tab = QueryTab(title: title, query: query, tabType: .query)
        tabManager.tabs.append(tab)
        tabManager.selectedTabId = tab.id
        return tab.id
    }

    @discardableResult
    private func simulateInFlightQuery(
        _ coordinator: MainContentCoordinator,
        _ tabManager: QueryTabManager,
        at index: Int,
        lease: DriverLeaseOwner = DriverLeaseOwner()
    ) -> Task<Void, Never> {
        let inFlight = Task<Void, Never> { _ = try? await Task.sleep(for: .seconds(60)) }
        let tabId = tabManager.tabs[index].id
        let claim = coordinator.tabExecution.claim(tabId)
        coordinator.installQueryTask(inFlight, owner: .claim(claim), lease: lease)
        tabManager.tabs[index].execution.lastExecutedAt = Date()
        return inFlight
    }

    /// A tab whose lease is registered with the injected driver, which is what makes a driver cancel
    /// observable at all: without it `cancelRunningQuery` finds nothing for that owner.
    private func seedLease(
        _ driver: DatabaseDriver,
        lease: DriverLeaseOwner,
        for connectionId: UUID
    ) {
        DatabaseManager.shared.runningDrivers[connectionId, default: [:]][UUID()] =
            RunningDriver(driver: driver, policy: .cancellableRead(lease))
    }

    @Test("Refresh while a query is in flight cancels it and starts a new execution")
    func refreshWithInFlightQueryStartsNewExecution() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = addTableTab(to: tabManager)
        guard let idx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else {
            Issue.record("expected tab to exist")
            return
        }
        let staleTask = simulateInFlightQuery(coordinator, tabManager, at: idx)
        let initialEpoch = coordinator.tabExecution.contentEpoch(for: tabId)

        coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})
        defer { coordinator.cancelAllQueryTasks() }

        #expect(staleTask.isCancelled == true)
        #expect(coordinator.tabExecution.contentEpoch(for: tabId) != initialEpoch)
        #expect(coordinator.queryTasks.hasTask(for: tabId))
        #expect(coordinator.tabExecution.isExecuting(tabId) == true)
    }

    @Test("Refresh on an idle table tab starts an execution")
    func refreshOnIdleTabStartsExecution() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = addTableTab(to: tabManager)
        guard let idx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else {
            Issue.record("expected tab to exist")
            return
        }
        tabManager.tabs[idx].execution.lastExecutedAt = Date()
        let initialEpoch = coordinator.tabExecution.contentEpoch(for: tabId)

        coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})
        defer { coordinator.cancelAllQueryTasks() }

        #expect(coordinator.tabExecution.contentEpoch(for: tabId) != initialEpoch)
        #expect(coordinator.queryTasks.hasTask(for: tabId))
        #expect(coordinator.tabExecution.isExecuting(tabId) == true)
    }

    @Test("Refresh rebuilds the table query from current state before executing")
    func refreshRebuildsQuery() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = addTableTab(to: tabManager, query: "SELECT outdated FROM users")
        guard let idx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else {
            Issue.record("expected tab to exist")
            return
        }
        tabManager.tabs[idx].execution.lastExecutedAt = Date()

        coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})
        defer { coordinator.cancelAllQueryTasks() }

        #expect(tabManager.tabs[idx].content.query != "SELECT outdated FROM users")
        #expect(tabManager.tabs[idx].content.query.contains("users"))
    }

    @Test(
        "Refresh keeps a large row total as an estimate",
        .appSettings { $0.dataGrid.countRowsIfEstimateLessThan = 100_000 }
    )
    func refreshKeepsLargeRowCount() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = addTableTab(to: tabManager)
        guard let idx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else {
            Issue.record("expected tab to exist")
            return
        }
        tabManager.tabs[idx].pagination.totalRowCount = 5_000_000
        tabManager.tabs[idx].pagination.isApproximateRowCount = true

        coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})
        defer { coordinator.cancelAllQueryTasks() }

        #expect(tabManager.tabs[idx].pagination.totalRowCount == 5_000_000)
        #expect(tabManager.tabs[idx].pagination.isApproximateRowCount)
    }

    @Test(
        "Refresh keeps a large exact total as an estimate",
        .appSettings { $0.dataGrid.countRowsIfEstimateLessThan = 100_000 }
    )
    func refreshKeepsLargeExactRowCount() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = addTableTab(to: tabManager)
        guard let idx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else {
            Issue.record("expected tab to exist")
            return
        }
        tabManager.tabs[idx].pagination.totalRowCount = 5_000_000
        tabManager.tabs[idx].pagination.isApproximateRowCount = false

        coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})
        defer { coordinator.cancelAllQueryTasks() }

        #expect(tabManager.tabs[idx].pagination.totalRowCount == 5_000_000)
        #expect(tabManager.tabs[idx].pagination.isApproximateRowCount)
    }

    @Test(
        "Refresh retires a small row total so the count reads again",
        .appSettings { $0.dataGrid.countRowsIfEstimateLessThan = 100_000 }
    )
    func refreshRetiresSmallRowCount() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = addTableTab(to: tabManager)
        guard let idx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else {
            Issue.record("expected tab to exist")
            return
        }
        tabManager.tabs[idx].pagination.totalRowCount = 900
        tabManager.tabs[idx].pagination.isApproximateRowCount = true

        coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})
        defer { coordinator.cancelAllQueryTasks() }

        #expect(tabManager.tabs[idx].pagination.totalRowCount == nil)
        #expect(tabManager.tabs[idx].pagination.isApproximateRowCount == false)
    }

    @Test("Refresh on a query tab does not execute or cancel anything")
    func refreshOnQueryTabIsNoOp() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = addQueryTab(to: tabManager)
        guard let idx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else {
            Issue.record("expected tab to exist")
            return
        }
        let inFlight = simulateInFlightQuery(coordinator, tabManager, at: idx)
        defer { inFlight.cancel() }
        let initialEpoch = coordinator.tabExecution.contentEpoch(for: tabId)

        coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})

        #expect(inFlight.isCancelled == false)
        #expect(coordinator.tabExecution.contentEpoch(for: tabId) == initialEpoch)
        #expect(coordinator.tabExecution.isExecuting(tabId) == true)
    }

    @Test("Refresh in structure view leaves execution state untouched")
    func refreshInStructureViewIsNoOp() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = addTableTab(to: tabManager)
        guard let idx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else {
            Issue.record("expected tab to exist")
            return
        }
        tabManager.tabs[idx].display.resultsViewMode = .structure
        let staleTask = simulateInFlightQuery(coordinator, tabManager, at: idx)
        defer { staleTask.cancel() }
        let initialEpoch = coordinator.tabExecution.contentEpoch(for: tabId)

        coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})

        #expect(staleTask.isCancelled == false)
        #expect(coordinator.tabExecution.contentEpoch(for: tabId) == initialEpoch)
        #expect(coordinator.tabExecution.isExecuting(tabId) == true)
    }

    @Test("cancelCurrentQuery leaves the driver alone when no query is in flight")
    func cancelWithoutInFlightDoesNotTouchDriver() {
        withInjectedDriver { connection, driver in
            let (coordinator, _) = makeCoordinator(connection: connection)

            coordinator.cancelCurrentQuery()

            #expect(driver.cancelQueryCallCount == 0)
        }
    }

    @Test("A finished row count leaves no handle that fakes an in-flight query")
    func cancelWithStaleRowCountHandleDoesNotTouchDriver() {
        withInjectedDriver { connection, driver in
            let (coordinator, tabManager) = makeCoordinator(connection: connection)
            let tabId = addTableTab(to: tabManager)
            coordinator.setRowCountTask(Task<Void, Never> {}, token: UUID(), for: tabId)

            coordinator.cancelCurrentQuery()

            #expect(driver.cancelQueryCallCount == 0)
            #expect(coordinator.rowCountTasks.isEmpty)
        }
    }

    @Test("Refreshing an idle table tab twice never issues a stray driver cancel")
    func repeatedIdleRefreshNeverCancelsDriver() {
        withInjectedDriver { connection, driver in
            let (coordinator, tabManager) = makeCoordinator(connection: connection)
            let tabId = addTableTab(to: tabManager)
            guard let idx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else {
                Issue.record("expected tab to exist")
                return
            }
            tabManager.tabs[idx].execution.lastExecutedAt = Date()

            for _ in 0..<4 {
                coordinator.setRowCountTask(Task<Void, Never> {}, token: UUID(), for: tabId)
                coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})
                coordinator.cancelAllQueryTasks()
            }

            #expect(driver.cancelQueryCallCount == 0)
        }
    }

    @Test("cancelCurrentQuery cancels the driver when the selected tab has a query in flight")
    func cancelWithInFlightCancelsDriver() {
        withInjectedDriver { connection, driver in
            let (coordinator, tabManager) = makeCoordinator(connection: connection)
            let tabId = addTableTab(to: tabManager)
            guard let idx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else {
                Issue.record("expected tab to exist")
                return
            }
            let lease = DriverLeaseOwner()
            seedLease(driver, lease: lease, for: connection.id)
            let inFlight = simulateInFlightQuery(coordinator, tabManager, at: idx, lease: lease)
            defer { inFlight.cancel() }

            coordinator.cancelCurrentQuery()

            #expect(driver.cancelQueryCallCount == 1)
            #expect(inFlight.isCancelled)
        }
    }

    /// Stop acts on the selected tab, so a background tab's query is not its business. Before the
    /// per-tab change this cancelled the driver of whatever the window happened to hold.
    @Test("cancelCurrentQuery leaves a background tab's query running")
    func cancelLeavesABackgroundTabAlone() {
        withInjectedDriver { connection, driver in
            let (coordinator, tabManager) = makeCoordinator(connection: connection)
            let background = addTableTab(to: tabManager, tableName: "orders")
            let selected = addQueryTab(to: tabManager)
            guard let idx = tabManager.tabs.firstIndex(where: { $0.id == background }) else {
                Issue.record("expected tab to exist")
                return
            }
            let lease = DriverLeaseOwner()
            seedLease(driver, lease: lease, for: connection.id)
            let inFlight = simulateInFlightQuery(coordinator, tabManager, at: idx, lease: lease)
            defer { inFlight.cancel() }
            tabManager.selectedTabId = selected

            coordinator.cancelCurrentQuery()

            #expect(driver.cancelQueryCallCount == 0)
            #expect(inFlight.isCancelled == false)
            #expect(coordinator.tabExecution.isExecuting(background))
        }
    }

    @Test("Refresh on an idle table tab does not issue a stray driver cancel")
    func idleRefreshDoesNotCancelDriver() {
        withInjectedDriver { connection, driver in
            let (coordinator, tabManager) = makeCoordinator(connection: connection)
            let tabId = addTableTab(to: tabManager)
            guard let idx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else {
                Issue.record("expected tab to exist")
                return
            }
            tabManager.tabs[idx].execution.lastExecutedAt = Date()

            coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})
            defer { coordinator.cancelAllQueryTasks() }

            #expect(driver.cancelQueryCallCount == 0)
        }
    }

    @Test("Refresh in structure view reloads the tab's structure session, not its rows")
    func refreshInStructureViewReloadsTheSession() async throws {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = addTableTab(to: tabManager)
        let idx = try #require(tabManager.tabs.firstIndex(where: { $0.id == tabId }))
        tabManager.tabs[idx].display.resultsViewMode = .structure
        let session = TestFixtures.makeStructureSession()
        coordinator.structureSessions[tabId] = session

        let initialEpoch = coordinator.tabExecution.contentEpoch(for: tabId)
        coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})

        #expect(coordinator.tabExecution.contentEpoch(for: tabId) == initialEpoch)
        #expect(coordinator.queryTasks.hasTask(for: tabId) == false)
        try await waitUntil { session.partsReloadToken == 1 }
    }

    @Test("requestRefresh fires immediately and coalesces a rapid second call")
    func requestRefreshCoalescesRapidCalls() {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = addTableTab(to: tabManager)
        guard let idx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else {
            Issue.record("expected tab to exist")
            return
        }
        tabManager.tabs[idx].execution.lastExecutedAt = Date()
        defer {
            coordinator.refreshCoalesceTask?.cancel()
            coordinator.cancelAllQueryTasks()
        }
        let initialEpoch = coordinator.tabExecution.contentEpoch(for: tabId)

        coordinator.requestRefresh(hasPendingTableOps: false, onDiscard: {})
        let epochAfterLeading = coordinator.tabExecution.contentEpoch(for: tabId)
        coordinator.requestRefresh(hasPendingTableOps: false, onDiscard: {})
        let epochAfterSecond = coordinator.tabExecution.contentEpoch(for: tabId)

        #expect(epochAfterLeading != initialEpoch)
        #expect(epochAfterSecond == epochAfterLeading)
        #expect(coordinator.refreshPendingTrailing == true)
        #expect(coordinator.refreshCoalesceTask != nil)
    }

    @Test("A single requestRefresh fires once and schedules no trailing refresh")
    func singleRequestRefreshHasNoTrailing() async throws {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = addTableTab(to: tabManager)
        guard let idx = tabManager.tabs.firstIndex(where: { $0.id == tabId }) else {
            Issue.record("expected tab to exist")
            return
        }
        tabManager.tabs[idx].execution.lastExecutedAt = Date()
        defer { coordinator.cancelAllQueryTasks() }

        coordinator.requestRefresh(hasPendingTableOps: false, onDiscard: {})
        let epochAfterLeading = coordinator.tabExecution.contentEpoch(for: tabId)

        let coalesceWindow = try #require(coordinator.refreshCoalesceTask)
        await coalesceWindow.value

        #expect(coordinator.tabExecution.contentEpoch(for: tabId) == epochAfterLeading)
        #expect(coordinator.refreshPendingTrailing == false)
        #expect(coordinator.refreshCoalesceTask == nil)
    }

    @Test("Refresh on a history tab asks that tab to reload its versions")
    func refreshOnHistoryTabReloadsHistory() {
        let (coordinator, tabManager) = makeCoordinator()
        tabManager.addVersionHistoryTab(subject: .savedQuery(id: UUID()), title: "History: Revenue")
        let tabId = tabManager.selectedTabId
        var requested: [UUID] = []
        let subscription = AppEvents.shared.tabRefreshRequested.sink { requested.append($0) }
        defer { subscription.cancel() }

        coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})

        #expect(requested == [tabId].compactMap { $0 })
    }

    @Test("Refresh on a tab that loads its own content asks that tab to reload")
    func refreshOnSelfLoadingTabsAsksThem() {
        let (coordinator, tabManager) = makeCoordinator()
        var requested: [UUID] = []
        let subscription = AppEvents.shared.tabRefreshRequested.sink { requested.append($0) }
        defer { subscription.cancel() }

        var expected: [UUID] = []
        for tabType in [TabType.serverDashboard, .insights] {
            tabManager.addSingletonTab(tabType)
            expected += [tabManager.selectedTabId].compactMap { $0 }
            coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})
        }
        tabManager.addObjectSourceTab(objectRef: DatabaseObjectRef(kind: .view, name: "active_orders", database: "shop"))
        expected += [tabManager.selectedTabId].compactMap { $0 }
        coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})

        #expect(requested == expected)
    }

    @Test("Refresh on a Table Health tab refreshes its model on the tab's own database, with no broadcast")
    func refreshOnTableHealthRefreshesItsModel() async throws {
        let (coordinator, tabManager) = makeCoordinator()
        var requested: [UUID] = []
        let subscription = AppEvents.shared.tabRefreshRequested.sink { requested.append($0) }
        defer { subscription.cancel() }
        let tabId = try #require(tabManager.addTableHealthTab(databaseName: "shop"))
        let metadata = RefreshLeaseRecorder()
        coordinator.tableHealthModels[tabId] = TableHealthViewModel(
            connectionId: coordinator.connectionId,
            provider: TableHealthProviderFactory.provider(for: .postgresql),
            history: RefreshUnusedHistory(),
            lease: .metadata(metadata),
            database: { "shop" }
        )

        coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})

        try await waitUntil { metadata.databases == ["shop"] }
        #expect(requested.isEmpty)
    }

    @Test("Closing a Table Health tab drops its model")
    func closingTableHealthDropsItsModel() throws {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = try #require(tabManager.addTableHealthTab(databaseName: "shop"))
        coordinator.tableHealthModel(for: tabId)

        coordinator.cleanupTabCaches(openTabIds: [])

        #expect(coordinator.tableHealthModels[tabId] == nil)
    }

    @Test("A database rename reloads a Table Health tab's history from the new name")
    func renameReloadsTableHealthHistory() throws {
        let (coordinator, tabManager) = makeCoordinator()
        let tabId = try #require(tabManager.addTableHealthTab(databaseName: "shop"))
        let logs = TableHealthFindingID(kind: .missingPrimaryKey, schema: "public", table: "logs", object: nil)
        let history = RenamedHistory(database: "shop_v2", ledger: TableHealthLedger().ignoring([logs], at: Date()))
        let model = TableHealthViewModel(
            connectionId: coordinator.connectionId,
            provider: TableHealthProviderFactory.provider(for: .postgresql),
            history: history,
            lease: .metadata(RefreshLeaseRecorder()),
            database: { tabManager.tabs.first { $0.id == tabId }?.tableContext.databaseName ?? "" }
        )
        coordinator.tableHealthModels[tabId] = model

        coordinator.retargetTabs(database: "shop", schema: nil, toDatabase: "shop_v2", toSchema: nil)

        #expect(model.databaseName == "shop_v2")
        #expect(model.ledger.isIgnored(logs))
    }

    @Test("A table rename refreshes the Table Health tabs on its database and no other")
    func tableRenameRefreshesTableHealth() async throws {
        let (coordinator, tabManager) = makeCoordinator()
        let shop = RefreshLeaseRecorder()
        let archive = RefreshLeaseRecorder()
        let shopModel = try makeTableHealthTab("shop", metadata: shop, coordinator: coordinator, tabManager: tabManager)
        let archiveModel = try makeTableHealthTab("archive", metadata: archive, coordinator: coordinator, tabManager: tabManager)
        await shopModel.refresh()
        await archiveModel.refresh()

        coordinator.applyObjectChange(DatabaseObjectChange(
            connectionId: coordinator.connectionId,
            scope: DatabaseScope(connectionId: coordinator.connectionId, database: "shop", schema: "public"),
            name: "orders",
            kind: .renamed(to: "orders_v2")
        ))

        try await waitUntil { shop.databases.count == 2 }
        #expect(archive.databases == ["archive"])
    }

    @Test("A schema rename refreshes the Table Health tabs on its database")
    func schemaRenameRefreshesTableHealth() async throws {
        let (coordinator, tabManager) = makeCoordinator()
        let shop = RefreshLeaseRecorder()
        let model = try makeTableHealthTab("shop", metadata: shop, coordinator: coordinator, tabManager: tabManager)
        await model.refresh()

        coordinator.applyContainerChange(DatabaseContainerChange(
            connectionId: coordinator.connectionId,
            container: .schema(database: "shop", schema: "billing"),
            kind: .renamed(to: "finance")
        ))

        try await waitUntil { shop.databases.count == 2 }
    }

    @Test("A table drop refreshes the Table Health tabs on its database and no other")
    func tableDropRefreshesTableHealth() async throws {
        let (coordinator, tabManager) = makeCoordinator()
        let shop = RefreshLeaseRecorder()
        let archive = RefreshLeaseRecorder()
        let shopModel = try makeTableHealthTab("shop", metadata: shop, coordinator: coordinator, tabManager: tabManager)
        let archiveModel = try makeTableHealthTab("archive", metadata: archive, coordinator: coordinator, tabManager: tabManager)
        await shopModel.refresh()
        await archiveModel.refresh()

        coordinator.applyObjectChange(DatabaseObjectChange(
            connectionId: coordinator.connectionId,
            scope: DatabaseScope(connectionId: coordinator.connectionId, database: "shop", schema: "public"),
            name: "orders",
            kind: .dropped
        ))

        try await waitUntil { shop.databases.count == 2 }
        #expect(archive.databases == ["archive"])
    }

    @Test("A schema drop refreshes the Table Health tabs on its database")
    func schemaDropRefreshesTableHealth() async throws {
        let (coordinator, tabManager) = makeCoordinator()
        let shop = RefreshLeaseRecorder()
        let model = try makeTableHealthTab("shop", metadata: shop, coordinator: coordinator, tabManager: tabManager)
        await model.refresh()

        coordinator.applyContainerChange(DatabaseContainerChange(
            connectionId: coordinator.connectionId,
            container: .schema(database: "shop", schema: "billing"),
            kind: .dropped
        ))

        try await waitUntil { shop.databases.count == 2 }
    }

    private func makeTableHealthTab(
        _ database: String,
        metadata: RefreshLeaseRecorder,
        coordinator: MainContentCoordinator,
        tabManager: QueryTabManager
    ) throws -> TableHealthViewModel {
        let tabId = try #require(tabManager.addTableHealthTab(databaseName: database))
        let model = TableHealthViewModel(
            connectionId: coordinator.connectionId,
            provider: TableHealthProviderFactory.provider(for: .postgresql),
            history: RefreshUnusedHistory(),
            lease: .metadata(metadata),
            database: { database }
        )
        coordinator.tableHealthModels[tabId] = model
        return model
    }

    @Test("Refresh on Users & Roles reloads the principals through the tab's own handler")
    func refreshOnUsersRolesReloads() {
        let (coordinator, tabManager) = makeCoordinator()
        tabManager.addSingletonTab(.usersRoles)
        let actions = UsersRolesActionHandler()
        var reloads = 0
        actions.refresh = { reloads += 1 }
        coordinator.usersRolesActions = actions

        coordinator.handleRefresh(hasPendingTableOps: false, onDiscard: {})

        #expect(reloads == 1)
    }
}

private struct RefreshLeaseRefused: Error {}

@MainActor
private final class RefreshLeaseRecorder: ScopedMetadataProviding {
    private(set) var databases: [String] = []

    func withMetadataDriver<T: Sendable>(
        scope: DatabaseScope,
        workload: MetadataConnectionPool.Workload,
        _ body: @Sendable @escaping (DatabaseDriver) async throws -> T
    ) async throws -> T {
        databases.append(scope.database)
        throw RefreshLeaseRefused()
    }

    func browseScope(for connectionId: UUID) -> DatabaseScope? {
        nil
    }
}

@MainActor
private final class RefreshUnusedHistory: TableHealthHistoryStoring {
    func ledger(connectionId: UUID, database: String) throws -> TableHealthLedger {
        TableHealthLedger()
    }

    func generation(connectionId: UUID, database: String) -> Int {
        0
    }

    func record(
        _ report: TableHealthReport,
        connectionId: UUID,
        database: String,
        generation: Int,
        at date: Date
    ) throws -> TableHealthLedger {
        TableHealthLedger()
    }

    func setIgnored(
        _ ids: Set<TableHealthFindingID>,
        ignored: Bool,
        connectionId: UUID,
        database: String,
        at date: Date
    ) throws -> TableHealthLedger {
        TableHealthLedger()
    }

    func clearResolved(connectionId: UUID, database: String) throws -> TableHealthLedger {
        TableHealthLedger()
    }
}

// Holds one database's ledger, the way the store holds a ledger moved by a database rename.
@MainActor
private final class RenamedHistory: TableHealthHistoryStoring {
    private let database: String
    private let stored: TableHealthLedger

    init(database: String, ledger: TableHealthLedger) {
        self.database = database
        stored = ledger
    }

    func ledger(connectionId: UUID, database: String) throws -> TableHealthLedger {
        database == self.database ? stored : TableHealthLedger()
    }

    func generation(connectionId: UUID, database: String) -> Int {
        0
    }

    func record(
        _ report: TableHealthReport,
        connectionId: UUID,
        database: String,
        generation: Int,
        at date: Date
    ) throws -> TableHealthLedger {
        try ledger(connectionId: connectionId, database: database)
    }

    func setIgnored(
        _ ids: Set<TableHealthFindingID>,
        ignored: Bool,
        connectionId: UUID,
        database: String,
        at date: Date
    ) throws -> TableHealthLedger {
        try ledger(connectionId: connectionId, database: database)
    }

    func clearResolved(connectionId: UUID, database: String) throws -> TableHealthLedger {
        try ledger(connectionId: connectionId, database: database)
    }
}
