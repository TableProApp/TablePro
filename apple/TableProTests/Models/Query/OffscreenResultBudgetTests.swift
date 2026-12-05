import Foundation
import Testing

@testable import TablePro

@MainActor
struct OffscreenResultBudgetTests {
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
}
