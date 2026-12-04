//
//  MainViewInvalidationTests.swift
//  TableProTests
//

import Combine
import Foundation
@testable import TablePro
import TableProTestSupport
import Testing

@MainActor
struct MainViewInvalidationTests {
    private final class PublishCounter {
        private(set) var count = 0
        private var subscription: AnyCancellable?

        init(_ publisher: some Publisher<Void, Never>) {
            subscription = publisher.sink { [weak self] _ in self?.count += 1 }
        }
    }

    private static func manager(with tabs: [QueryTab]) -> QueryTabManager {
        let manager = QueryTabManager()
        manager.tabs = tabs
        manager.selectedTabId = tabs.first?.id
        return manager
    }

    @Test("Typing into the editor stores the text without publishing the tab list")
    func keystrokeDoesNotPublishTabs() {
        let tab = QueryTab(title: "Query 1", query: "SELECT 1", tabType: .query)
        let manager = Self.manager(with: [tab, QueryTab(title: "Query 2", tabType: .query)])
        _ = manager.visibleTabs
        let counter = PublishCounter(manager.objectWillChange.map { _ in () })

        #expect(manager.setEditorText("SELECT 12", ofTab: tab.id))
        #expect(manager.setEditorText("SELECT 123", ofTab: tab.id))

        #expect(counter.count == 0)
        #expect(manager.tabs.first?.content.query == "SELECT 123")
        #expect(manager.visibleTabs.first?.content.query == "SELECT 123")
        #expect(manager.selectedTab?.content.query == "SELECT 123")
    }

    @Test("A keystroke that empties or fills the editor still publishes, so Run and the unsaved dot follow it")
    func emptinessFlipPublishes() {
        let tab = QueryTab(title: "Query 1", query: "", tabType: .query)
        let manager = Self.manager(with: [tab])
        let counter = PublishCounter(manager.objectWillChange.map { _ in () })

        manager.setEditorText("S", ofTab: tab.id)
        #expect(counter.count == 1)
        manager.setEditorText("SE", ofTab: tab.id)
        #expect(counter.count == 1)
        manager.setEditorText("", ofTab: tab.id)
        #expect(counter.count == 2)
        #expect(manager.tabs.first?.content.query == "")
    }

    @Test("Text for a tab the manager does not hold is refused")
    func unknownTabIsRefused() {
        let manager = Self.manager(with: [QueryTab(title: "Query 1", tabType: .query)])
        #expect(!manager.setEditorText("SELECT 1", ofTab: UUID()))
    }

    private final class Box { var count = 0 }

    @Test("A burst of changes in one turn wakes an onMainActorChange subscriber once, then re-arms")
    func onMainActorChangeCoalescesBurst() async throws {
        let manager = Self.manager(with: [QueryTab(title: "Query 1", tabType: .query)])
        let box = Box()
        let token = manager.onMainActorChange { box.count += 1 }

        for _ in 0 ..< 10 { manager.objectWillChange.send() }
        #expect(box.count == 0) // deferred, not per send
        try await waitUntil { box.count == 1 }

        // A change in a later turn arms a fresh delivery.
        manager.objectWillChange.send()
        try await waitUntil { box.count == 2 }
        _ = token
    }

    @Test("A delivery queued this turn drops when its token is cancelled before it runs")
    func cancelledTokenDropsQueuedDelivery() async {
        let manager = Self.manager(with: [QueryTab(title: "Query 1", tabType: .query)])
        let box = Box()
        var token: AnyCancellable? = manager.onMainActorChange { box.count += 1 }

        manager.objectWillChange.send() // queues the main-actor delivery for this turn
        token?.cancel()
        token = nil

        // A barrier queued after the delivery runs behind it on the main actor's serial executor;
        // by the time it resolves the delivery has had its turn and, cancelled, skipped the body.
        await Task { @MainActor in }.value
        #expect(box.count == 0)
    }

    @Test("A mutate that leaves the container quiet skips the rail reload; one that moves it fires it")
    func containerMoveDrivesRailReload() {
        let tab = QueryTab(title: "Query 1", tabType: .query)
        let manager = Self.manager(with: [tab])
        let counter = PublishCounter(AppEvents.shared.workspaceTabsChanged.map { _ in () })

        manager.mutate(tabId: tab.id) { $0.execution.statusMessage = "done" }
        #expect(counter.count == 0)

        manager.mutate(tabId: tab.id) { $0.tableContext.databaseName = "shop" }
        #expect(counter.count == 1)
    }

    @Test("Mutating one tab publishes without rebuilding the id map it did not invalidate")
    func mutateKeepsIndexMapValid() {
        let tabs = (0 ..< 5).map { QueryTab(title: "Query \($0)", tabType: .query) }
        let manager = Self.manager(with: tabs)
        let target = tabs[3].id
        // Warm the id map, then mutate: the lookup must still resolve the same tab.
        #expect(manager.selectedTabIndex != nil)
        #expect(manager.mutate(tabId: target) { $0.execution.statusMessage = "x" })
        #expect(manager.tabs[3].execution.statusMessage == "x")
        #expect(manager.tabs.count == 5)
    }

    @Test("Mutate cost does not grow with the number of open tabs")
    func mutateIsFlatAcrossTabCounts() {
        func perWriteNanos(tabCount: Int) -> Double {
            let manager = QueryTabManager()
            manager.tabs = (0 ..< tabCount).map { QueryTab(title: "Query \($0)", tabType: .query) }
            let target = manager.tabs[tabCount / 2].id
            _ = manager.visibleTabs
            let iterations = 5000
            // Warm-up, so the first allocation does not land in the measured window.
            for i in 0 ..< 500 { manager.mutate(tabId: target) { $0.metadataVersion = i } }
            let elapsed = ContinuousClock().measure {
                for i in 0 ..< iterations { manager.mutate(tabId: target) { $0.metadataVersion = i } }
            }
            let seconds = Double(elapsed.components.seconds)
                + Double(elapsed.components.attoseconds) / 1e18
            return seconds / Double(iterations) * 1e9
        }

        let at1 = perWriteNanos(tabCount: 1)
        let at200 = perWriteNanos(tabCount: 200)
        // In place the write is O(1); the old computed-setter copied the whole [QueryTab] on every
        // write, so 200 tabs cost ~200x. The bound is generous so machine load never flakes it, but
        // a reintroduced whole-buffer copy would blow straight past it.
        #expect(at200 < at1 * 12)
    }

    // The snapshot reads the services a run loop turn after they publish; this waits out that turn.
    private static func drainMainRunLoop() async {
        await withCheckedContinuation { continuation in
            RunLoop.main.perform { continuation.resume() }
        }
    }

    @Test("Another connection's catalog load leaves this connection's snapshot quiet")
    func otherConnectionLoadIsSilent() async throws {
        let mine = TestFixtures.makeConnection(name: "Mine")
        let other = TestFixtures.makeConnection(name: "Other")
        let schemaService = SchemaService()
        let snapshot = ConnectionCatalogSnapshot(
            connectionId: mine.id,
            schemaService: schemaService,
            treeService: DatabaseTreeMetadataService.shared
        )
        let counter = PublishCounter(snapshot.objectWillChange.map { _ in () })

        let otherDriver = MockDatabaseDriver(connection: other)
        otherDriver.tablesToReturn = [TestFixtures.makeTableInfo(name: "events", type: .table)]
        await schemaService.reload(connectionId: other.id, driver: otherDriver, connection: other)
        await Self.drainMainRunLoop()
        #expect(schemaService.tables(for: other.id).map(\.name) == ["events"])
        #expect(counter.count == 0)

        let mineDriver = MockDatabaseDriver(connection: mine)
        mineDriver.tablesToReturn = [TestFixtures.makeTableInfo(name: "orders", type: .table)]
        await schemaService.reload(connectionId: mine.id, driver: mineDriver, connection: mine)
        try await waitUntil { snapshot.tables.map(\.name) == ["orders"] }
        #expect(counter.count >= 1)
    }
}
