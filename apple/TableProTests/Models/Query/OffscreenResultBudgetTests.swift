import Foundation
import TableProPluginKit
import TableProTestSupport
import Testing

@testable import TablePro

@MainActor
struct OffscreenResultBudgetTests {
    private let fixtures = CoordinatorFixtures()

    @Test("Under budget spills nothing")
    func underBudget() {
        let ids = OffscreenResultBudget.spillOrder(
            candidates: [(UUID(), 100), (UUID(), 100)],
            budget: 1_000,
            lastShown: [:]
        )
        #expect(ids.isEmpty)
    }

    @Test("Over budget spills the least-recently-shown first until under")
    func leastRecentFirst() {
        let old = UUID(), mid = UUID(), fresh = UUID()
        let base = Date(timeIntervalSince1970: 1_000)
        let ids = OffscreenResultBudget.spillOrder(
            candidates: [(fresh, 400), (old, 400), (mid, 400)],
            budget: 500,
            lastShown: [old: base, mid: base.addingTimeInterval(10), fresh: base.addingTimeInterval(20)]
        )
        // 1200 held, budget 500: spill old (down to 800), then mid (down to 400 <= 500); fresh stays.
        #expect(ids == [old, mid])
    }

    @Test("A never-shown result spills before a shown one")
    func unshownIsOldest() {
        let shown = UUID(), neverShown = UUID()
        let ids = OffscreenResultBudget.spillOrder(
            candidates: [(shown, 400), (neverShown, 400)],
            budget: 500,
            lastShown: [shown: Date(timeIntervalSince1970: 1)]
        )
        #expect(ids == [neverShown])
    }

    @Test("A lone result over budget spills")
    func loneOverBudget() {
        let big = UUID()
        let ids = OffscreenResultBudget.spillOrder(candidates: [(big, 10_000)], budget: 1_000, lastShown: [:])
        #expect(ids == [big])
    }

    // The committed result's store is sealed on the production path (registry -> markComplete), so the budget can spill
    // it; the rows read back from the file with no query. Guards against the Finding-1 regression where the store was
    // left unfinished and the spill was a no-op.
    @Test("A result committed through the registry seals its store, spills, and reads back with no query")
    func committedResultSpillsAndReadsBack() throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("spill-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let registry = TabSessionRegistry()
        let session = TabSession()
        registry.register(session)
        let rows = TableRows.from(
            queryRows: (0..<2_000).map { [PluginCellValue.text("\($0)"), .text("row \($0)")] },
            columns: ["id", "name"],
            columnTypes: [.integer(rawType: nil), .text(rawType: nil)]
        )
        registry.setTableRows(rows, for: session.id)
        let store = try #require(registry.tableRows(for: session.id).store)

        #expect(store.isFinished, "the registry commit seals the store")
        #expect(store.heldBytes > 0)
        #expect(store.spill(toCacheDir: dir.path), "a sealed off-screen result spills")
        #expect(store.heldBytes == 0, "a spilled store holds nothing on the heap")

        #expect(store.cellText(row: 0, column: 1) == "row 0")
        #expect(store.cellText(row: 1_999, column: 1) == "row 1999")
        #expect(!store.isSpilled, "reading back unspilled the store with no query")
    }

    // reconcile walks a window's results and spills the off-screen ones over budget off the main actor. Drives it end to
    // end through a real coordinator: two sealed off-screen results over a one-result budget, so one must spill and the
    // off-screen total has to fall to the budget. The on-screen result is never a candidate.
    @Test("reconcile spills off-screen results until their held bytes fit the budget")
    func reconcileBoundsOffScreenHeldBytes() async throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("spill-reconcile-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        func sealedResult(_ label: String) -> ResultSet {
            let rows = TableRows.from(
                queryRows: (0..<2_000).map { [PluginCellValue.text("\($0)"), .text("row \($0)")] },
                columns: ["id", "name"],
                columnTypes: [.integer(rawType: nil), .text(rawType: nil)]
            )
            rows.store?.markComplete()
            return ResultSet(label: label, tableRows: rows)
        }

        let fixture = fixtures.make()
        let tabManager = fixture.tabManager
        let coordinator = fixture.coordinator
        tabManager.addTab(databaseName: "db")
        let tabIndex = try #require(tabManager.selectedTabIndex)

        let onScreen = sealedResult("on")
        let offA = sealedResult("a")
        let offB = sealedResult("b")
        tabManager.mutate(at: tabIndex) { tab in
            tab.display.resultSets = [onScreen, offA, offB]
            tab.display.activeResultSetId = onScreen.id
        }

        let storeOn = try #require(onScreen.tableRows.store)
        let storeA = try #require(offA.tableRows.store)
        let storeB = try #require(offB.tableRows.store)
        let perResult = storeA.heldBytes
        #expect(perResult > 0)
        // Fits one off-screen result, so the other has to spill.
        let budget = perResult

        let sut = OffscreenResultBudget(
            budget: budget,
            cacheDirectory: dir,
            coordinators: { [coordinator] in [coordinator] }
        )
        sut.reconcile()

        try await waitUntil { storeA.heldBytes + storeB.heldBytes <= budget }
        #expect(storeA.heldBytes + storeB.heldBytes <= budget, "reconcile bounds the off-screen total to the budget")
        #expect(storeOn.heldBytes > 0, "the on-screen result is never a spill candidate")
    }
}
