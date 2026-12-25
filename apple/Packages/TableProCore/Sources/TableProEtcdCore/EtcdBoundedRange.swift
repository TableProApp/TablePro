import Foundation

// The part of PluginKit's read budget a bounded read needs, so this module stays free of PluginKit.
public protocol EtcdReadBudget: Sendable {
    var isSpent: Bool { get }
    mutating func keep(rowOfBytes size: Int)
    func nextPageSize(maximum: Int) -> Int
}

public extension EtcdRangeScan {
    // Reads `range` in key order, a page per request sized by `budget`, and stops at the item that spends it, after
    // `limit` items, or at the end of the range. A descending page sorts by key and the next one goes on below its last
    // key. Every page reads at `revision`, or at the first reply's revision when none is given.
    static func bounded<Item, Budget: EtcdReadBudget>(
        _ range: EtcdKeyRange,
        descending: Bool,
        limit: Int,
        maximumPage: Int,
        revision: Int64? = nil,
        budget: inout Budget,
        key: (Item) -> Data,
        size: (Item) -> Int,
        fetch: (_ range: EtcdKeyRange, _ limit: Int64, _ revision: Int64?) async throws -> EtcdRangeBatch<Item>
    ) async throws -> [Item] {
        var items: [Item] = []
        var current = range
        var revision = revision
        while items.count < limit {
            try Task.checkCancellation()
            let pageSize = budget.nextPageSize(maximum: min(max(1, maximumPage), limit - items.count))
            let batch = try await fetch(current, Int64(pageSize), revision)
            revision = revision ?? batch.revision
            for item in batch.items {
                items.append(item)
                budget.keep(rowOfBytes: size(item))
                if budget.isSpent || items.count >= limit { return items }
            }
            guard batch.more, let last = batch.items.last else { return items }
            current = descending ? Self.range(before: key(last), in: range) : Self.range(after: key(last), in: range)
        }
        return items
    }
}
