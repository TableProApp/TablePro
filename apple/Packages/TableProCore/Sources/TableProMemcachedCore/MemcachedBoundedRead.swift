// The part of PluginKit's read budget a bounded read needs, so this module stays free of PluginKit.
public protocol MemcachedReadBudget: Sendable {
    var isSpent: Bool { get }
    mutating func keep(rowOfBytes size: Int)
    func nextPageSize(maximum: Int) -> Int
}

// A `get` of many keys is answered whole, so a read under a byte limit asks for the values a few keys at a time.
public enum MemcachedBoundedRead {
    // Asks `read` for the rows of `items` a batch at a time, each batch as many items as `budget` asks for, and stops
    // at the row that spends it or after `limit` rows. `read` answers one batch in its order and skips a key that is
    // gone, so a batch can give fewer rows than it has items.
    public static func rows<Item, Row, Budget: MemcachedReadBudget>(
        of items: [Item],
        limit: Int,
        budget: inout Budget,
        size: (Row) -> Int,
        read: (ArraySlice<Item>) async throws -> [Row]
    ) async throws -> [Row] {
        var rows: [Row] = []
        var start = items.startIndex
        while start < items.endIndex, rows.count < limit {
            try Task.checkCancellation()
            let count = budget.nextPageSize(maximum: min(MemcachedValueBatches.maximumKeys, limit - rows.count))
            let end = items.index(start, offsetBy: count, limitedBy: items.endIndex) ?? items.endIndex
            for row in try await read(items[start ..< end]) {
                rows.append(row)
                budget.keep(rowOfBytes: size(row))
                if budget.isSpent || rows.count >= limit { return rows }
            }
            start = end
        }
        return rows
    }
}
