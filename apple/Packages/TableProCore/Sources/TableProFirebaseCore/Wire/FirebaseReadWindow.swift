import Foundation

// The part of PluginKit's read budget a window needs, so this module stays free of PluginKit.
public protocol FirebaseReadBudget: Sendable {
    var isSpent: Bool { get }
    mutating func keep(rowOfBytes size: Int)
    func nextPageSize(maximum: Int) -> Int
}

// A read under a byte limit, a page at a time, up to the row that crosses the limit. It keeps no more rows than the
// read asked for, and one past the cap, which tells a cut result from one that ended at the cap.
public struct FirebaseReadWindow<Item, Budget: FirebaseReadBudget> {
    public private(set) var items: [Item] = []
    public private(set) var isFinished: Bool
    private let wanted: Int
    private let pageCeiling: Int
    private var budget: Budget

    // `limit` is the read's own, nil when it names none.
    public init(limit: Int?, rowCap: Int?, pageCeiling: Int, budget: Budget) {
        let cap = rowCap.flatMap { $0 > 0 ? $0 : nil }
        let pastCap = cap.map { $0 == .max ? $0 : $0 + 1 } ?? .max
        wanted = min(max(0, limit ?? .max), pastCap)
        self.pageCeiling = max(1, pageCeiling)
        self.budget = budget
        isFinished = wanted == 0
    }

    public var reachedByteLimit: Bool { budget.isSpent }

    public var nextPageSize: Int {
        budget.nextPageSize(maximum: min(pageCeiling, max(1, wanted - items.count)))
    }

    // `bytes` measures a row as the grid shows it. `asked` is the limit the request named, so a short page ends the
    // read.
    public mutating func absorb(_ page: [Item], asked: Int, bytes: (Item) -> Int) {
        guard !isFinished else { return }
        for item in page {
            guard items.count < wanted, !budget.isSpent else { break }
            items.append(item)
            budget.keep(rowOfBytes: bytes(item))
        }
        isFinished = budget.isSpent || items.count >= wanted || page.count < asked
    }

    public mutating func finish() {
        isFinished = true
    }

    // Pages of `read(offset, limit)` from `start`, for a server that applies an offset to each request.
    public mutating func fill(
        from start: Int,
        read: (_ offset: Int, _ limit: Int) async throws -> [Item],
        bytes: (Item) -> Int
    ) async throws {
        while !isFinished {
            try Task.checkCancellation()
            let asked = nextPageSize
            let page = try await read(start + items.count, asked)
            absorb(page, asked: asked, bytes: bytes)
        }
    }
}
