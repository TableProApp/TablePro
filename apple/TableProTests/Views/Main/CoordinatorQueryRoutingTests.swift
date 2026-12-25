import Foundation
import Testing

@testable import TablePro

struct CoordinatorQueryRoutingTests {
    @MainActor
    private func makeCoordinator() -> (MainContentCoordinator, QueryTabManager) {
        let connection = TestFixtures.makeConnection(database: "testdb")
        let tabManager = QueryTabManager()
        let coordinator = MainContentCoordinator(
            connection: connection,
            tabManager: tabManager,
            toolbarState: ConnectionToolbarState()
        )
        coordinator.openTabInNewWindow = { _ in }
        coordinator.connectionExists = { _ in true }
        return (coordinator, tabManager)
    }

    @Test("Open in New Tab leaves a front tab that has text alone and opens a second one")
    @MainActor
    func keepsTheFrontTabsText() {
        let (coordinator, tabManager) = makeCoordinator()
        defer { coordinator.teardown() }

        tabManager.addTab(initialQuery: "SELECT 1", databaseName: "testdb")

        coordinator.openQuery(
            "SELECT * FROM Genre",
            on: coordinator.connectionId,
            databaseName: "testdb",
            intent: .openInNewTab
        )

        #expect(tabManager.tabs.map { $0.content.query } == ["SELECT 1", "SELECT * FROM Genre"])
        #expect(tabManager.pendingFocusTabId == tabManager.tabs.last?.id)
        #expect(!coordinator.isSelectedTabBusy)
    }

    @Test("Open in New Tab opens the first tab when none is open")
    @MainActor
    func opensTheFirstTab() {
        let (coordinator, tabManager) = makeCoordinator()
        defer { coordinator.teardown() }

        coordinator.openQuery(
            "SELECT * FROM Genre",
            on: coordinator.connectionId,
            databaseName: "testdb",
            intent: .openInNewTab
        )

        #expect(tabManager.tabs.count == 1)
        #expect(tabManager.tabs.first?.content.query == "SELECT * FROM Genre")
        #expect(tabManager.pendingFocusTabId == tabManager.tabs.first?.id)
    }

    @Test("Open in New Tab fills an empty query tab in front and claims its focus")
    @MainActor
    func fillsAnEmptyFrontTab() {
        let (coordinator, tabManager) = makeCoordinator()
        defer { coordinator.teardown() }

        tabManager.addTab(initialQuery: " \n", databaseName: "testdb")

        coordinator.openQuery(
            "SELECT * FROM Genre",
            on: coordinator.connectionId,
            databaseName: "testdb",
            intent: .openInNewTab
        )

        #expect(tabManager.tabs.count == 1)
        #expect(tabManager.tabs[0].content.query == "SELECT * FROM Genre")
        #expect(tabManager.pendingFocusTabId == tabManager.tabs[0].id)
    }

    @Test("Open in New Tab never writes into an empty linked file")
    @MainActor
    func leavesAnEmptyLinkedFileAlone() {
        let (coordinator, tabManager) = makeCoordinator()
        defer { coordinator.teardown() }

        tabManager.addTab(
            initialQuery: "",
            databaseName: "testdb",
            sourceFileURL: URL(fileURLWithPath: "/tmp/\(UUID().uuidString).sql")
        )

        coordinator.openQuery(
            "SELECT * FROM Genre",
            on: coordinator.connectionId,
            databaseName: "testdb",
            intent: .openInNewTab
        )

        #expect(tabManager.tabs.map { $0.content.query } == ["", "SELECT * FROM Genre"])
        #expect(tabManager.tabs.last?.content.sourceFileURL == nil)
    }

    @Test("Forcing a new tab leaves the front tab alone and carries the entry's database")
    @MainActor
    func opensASecondTab() {
        let (coordinator, tabManager) = makeCoordinator()
        defer { coordinator.teardown() }

        tabManager.addTab(initialQuery: "SELECT 1", databaseName: "testdb")

        coordinator.openQuery(
            "SELECT * FROM Genre",
            on: coordinator.connectionId,
            databaseName: "analytics",
            intent: .runInNewTab
        )

        #expect(tabManager.tabs.count == 2)
        #expect(tabManager.tabs[0].content.query == "SELECT 1")
        #expect(tabManager.tabs[1].content.query == "SELECT * FROM Genre")
        #expect(tabManager.tabs[1].tableContext.databaseName == "analytics")
        #expect(tabManager.pendingFocusTabId == tabManager.tabs[1].id)
    }

    // Refuses the first request, so the run stops at the gate with no driver behind it.
    private actor RunRecordingGate: ExecutionGate {
        private var requests: [OperationRequest] = []
        private var waiters: [CheckedContinuation<OperationRequest, Never>] = []

        func authorize(_ request: OperationRequest) async -> OperationDecision {
            requests.append(request)
            let waiting = waiters
            waiters = []
            waiting.forEach { $0.resume(returning: request) }
            return .denied(reason: "Recorded")
        }

        func firstRequest() async -> OperationRequest {
            if let first = requests.first { return first }
            return await withCheckedContinuation { waiters.append($0) }
        }
    }

    @Test("Run in New Tab sends the query it opened to be run, not just loaded", .timeLimit(.minutes(1)))
    @MainActor
    func runInNewTabStartsTheRun() async {
        let (coordinator, tabManager) = makeCoordinator()
        defer { coordinator.teardown() }
        let gate = RunRecordingGate()
        coordinator.executionGate = gate
        tabManager.addTab(initialQuery: "SELECT 1", databaseName: "testdb")

        coordinator.openQuery(
            "SELECT * FROM Genre",
            on: coordinator.connectionId,
            databaseName: "testdb",
            intent: .runInNewTab
        )

        #expect(tabManager.tabs.count == 2)
        #expect(tabManager.selectedTab?.content.query == "SELECT * FROM Genre")
        let request = await gate.firstRequest()
        #expect(request.sql == "SELECT * FROM Genre")
        #expect(request.connectionId == coordinator.connectionId)
    }

    // Running another connection's query against the tab in front is worse than a dead click.
    @Test("A saved query's Run in New Tab runs it in a second tab and leaves the front tab alone", .timeLimit(.minutes(1)))
    @MainActor
    func savedQueryRunInNewTabRuns() async {
        let (coordinator, tabManager) = makeCoordinator()
        defer { coordinator.teardown() }
        let gate = RunRecordingGate()
        coordinator.executionGate = gate
        tabManager.addTab(initialQuery: "SELECT 1", databaseName: "testdb")

        coordinator.runFavoriteInNewTab(SQLFavorite(name: "Genres", query: "SELECT * FROM Genre"))

        #expect(tabManager.tabs.count == 2)
        #expect(tabManager.tabs[0].content.query == "SELECT 1")
        #expect(tabManager.selectedTab?.content.query == "SELECT * FROM Genre")
        let request = await gate.firstRequest()
        #expect(request.sql == "SELECT * FROM Genre")
    }

    @Test("Opening a saved query fills an empty query tab and runs nothing")
    @MainActor
    func openingASavedQueryNeverRuns() {
        let (coordinator, tabManager) = makeCoordinator()
        defer { coordinator.teardown() }
        tabManager.addTab(initialQuery: "", databaseName: "testdb")

        coordinator.openFavoriteInNewTab(SQLFavorite(name: "Genres", query: "SELECT * FROM Genre"))

        #expect(tabManager.tabs.count == 1)
        #expect(tabManager.tabs[0].content.query == "SELECT * FROM Genre")
        #expect(!coordinator.isSelectedTabBusy)
    }

    @Test("A query from another connection goes to that connection, never into this tab list")
    @MainActor
    func routesAForeignQueryToItsOwnConnection() {
        let (coordinator, tabManager) = makeCoordinator()
        defer { coordinator.teardown() }
        var opened: EditorTabPayload?
        coordinator.openTabInNewWindow = { opened = $0 }

        tabManager.addTab(initialQuery: "SELECT 1", databaseName: "testdb")
        let otherConnectionId = UUID()

        coordinator.openQuery(
            "SELECT * FROM Genre",
            on: otherConnectionId,
            databaseName: "warehouse",
            intent: .openInNewTab
        )

        #expect(tabManager.tabs.count == 1)
        #expect(tabManager.tabs[0].content.query == "SELECT 1")
        #expect(opened?.connectionId == otherConnectionId)
        #expect(opened?.databaseName == "warehouse")
        #expect(opened?.initialQuery == "SELECT * FROM Genre")
        #expect(opened?.tabType == .query)
    }

    // A connection opened without a default database records its queries against "", which no tab browses.
    @Test("An entry recorded with no database still fills an empty tab in front")
    @MainActor
    func treatsAnEmptyDatabaseAsUnset() {
        let (coordinator, tabManager) = makeCoordinator()
        defer { coordinator.teardown() }
        var opened: EditorTabPayload?
        coordinator.openTabInNewWindow = { opened = $0 }

        tabManager.addTab(initialQuery: "", databaseName: "app")

        coordinator.openQuery(
            "SELECT * FROM Genre",
            on: coordinator.connectionId,
            databaseName: "",
            intent: .openInNewTab
        )

        #expect(tabManager.tabs.count == 1)
        #expect(tabManager.tabs[0].content.query == "SELECT * FROM Genre")
        #expect(opened == nil)
    }

    // The gate drops a dispatch while a confirmation is up, so a tab opened first would hold a query that never ran.
    @Test("Run in New Tab opens no tab while a confirmation is already up")
    @MainActor
    func opensNoTabWhileAPromptIsUp() {
        let (coordinator, tabManager) = makeCoordinator()
        defer { coordinator.teardown() }
        coordinator.isShowingSafeModePrompt = true

        coordinator.openQuery(
            "DELETE FROM Genre WHERE GenreId = 1",
            on: coordinator.connectionId,
            databaseName: "testdb",
            intent: .runInNewTab
        )

        #expect(tabManager.tabs.isEmpty)
    }

    @Test("A query whose connection no longer exists opens no window")
    @MainActor
    func refusesAQueryFromADeletedConnection() {
        let (coordinator, _) = makeCoordinator()
        defer { coordinator.teardown() }
        var opened: EditorTabPayload?
        coordinator.openTabInNewWindow = { opened = $0 }
        coordinator.connectionExists = { _ in false }
        var reportedErrors = 0
        coordinator.presentError = { _, _ in reportedErrors += 1 }

        coordinator.openQuery(
            "SELECT * FROM Genre",
            on: UUID(),
            databaseName: "warehouse",
            intent: .openInNewTab
        )

        #expect(opened == nil)
        #expect(reportedErrors == 1)
    }

    @Test("A blank query opens nothing at all")
    @MainActor
    func ignoresABlankQuery() {
        let (coordinator, tabManager) = makeCoordinator()
        defer { coordinator.teardown() }
        var opened: EditorTabPayload?
        coordinator.openTabInNewWindow = { opened = $0 }

        coordinator.openQuery(
            "   \n\t ",
            on: coordinator.connectionId,
            databaseName: "testdb",
            intent: .runInNewTab
        )

        #expect(tabManager.tabs.isEmpty)
        #expect(opened == nil)
    }

    @Test("A query for a database no tab is browsing opens its own tab instead of filling one from another database")
    @MainActor
    func doesNotFillATabFromAnotherDatabase() {
        let (coordinator, tabManager) = makeCoordinator()
        defer { coordinator.teardown() }
        tabManager.addTab(initialQuery: "", databaseName: "primary")

        coordinator.openQuery(
            "SELECT public_data",
            on: coordinator.connectionId,
            databaseName: "analytics",
            intent: .openInNewTab
        )

        #expect(tabManager.tabs.map { $0.content.query } == ["", "SELECT public_data"])
        #expect(tabManager.tabs.last?.tableContext.databaseName == "analytics")
    }
}
