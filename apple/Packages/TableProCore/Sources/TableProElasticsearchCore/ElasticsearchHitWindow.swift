// The part of PluginKit's read budget a window needs, so this module stays free of PluginKit.
public protocol ElasticsearchReadBudget: Sendable {
    var isSpent: Bool { get }
    mutating func keep(rowOfBytes size: Int)
    func nextPageSize(maximum: Int) -> Int
}

// A search read under a byte limit, a page at a time, up to the hit that crosses the limit. It keeps no more hits than
// the search asked for, and one past the cap, which tells a cut result from one that ended at the cap. The hits before
// `skipping` are read for their sort values alone, as `ElasticsearchDeepPageWalk` reads them.
public struct ElasticsearchHitWindow<Hit, Budget: ElasticsearchReadBudget> {
    public private(set) var hits: [Hit] = []
    public private(set) var isFinished: Bool
    private var hitsLeftToSkip: Int
    private let wanted: Int
    private let pageCeiling: Int
    private var budget: Budget

    public init(skipping: Int, size: Int, rowCap: Int?, pageCeiling: Int, budget: Budget) {
        hitsLeftToSkip = max(0, skipping)
        let cap = rowCap.flatMap { $0 > 0 ? $0 : nil }
        let pastCap = cap.map { $0 == .max ? $0 : $0 + 1 } ?? .max
        wanted = min(max(0, size), pastCap)
        self.pageCeiling = max(1, pageCeiling)
        self.budget = budget
        isFinished = wanted == 0
    }

    public var reachedByteLimit: Bool { budget.isSpent }

    public var nextPageNeedsDocuments: Bool { hitsLeftToSkip == 0 }

    public var nextPageSize: Int {
        if hitsLeftToSkip > 0 { return min(pageCeiling, hitsLeftToSkip) }
        return budget.nextPageSize(maximum: min(pageCeiling, max(1, wanted - hits.count)))
    }

    // `bytes` measures a hit as the grid shows it. `asked` is the size the request named, so a short page ends the read.
    public mutating func absorb(_ page: [Hit], asked: Int, bytes: (Hit) -> Int) {
        guard !isFinished else { return }
        if hitsLeftToSkip > 0 {
            hitsLeftToSkip -= min(hitsLeftToSkip, page.count)
            isFinished = page.count < asked
            return
        }
        for hit in page {
            guard hits.count < wanted, !budget.isSpent else { break }
            hits.append(hit)
            budget.keep(rowOfBytes: bytes(hit))
        }
        isFinished = budget.isSpent || hits.count >= wanted || page.count < asked
    }

    // For a page that names no next one, such as a last hit without sort values.
    public mutating func finish() {
        isFinished = true
    }
}
