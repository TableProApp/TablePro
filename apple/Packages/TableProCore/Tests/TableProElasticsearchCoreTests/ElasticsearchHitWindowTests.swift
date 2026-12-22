import TableProElasticsearchCore
import Testing

private struct CountingBudget: ElasticsearchReadBudget {
    let limit: Int
    var page = 4
    var bytes = 0

    var isSpent: Bool { bytes > limit }

    mutating func keep(rowOfBytes size: Int) {
        bytes += size
    }

    func nextPageSize(maximum: Int) -> Int {
        min(page, maximum)
    }
}

private struct WindowRead {
    let hits: [Int]
    let requests: [(size: Int, documents: Bool)]
    let reachedByteLimit: Bool
}

// An index of `total` hits, each `hitBytes` long, read the way the driver reads it. A hit read without documents is
// -1, so a window that kept one shows it.
private func read(
    total: Int,
    skipping: Int = 0,
    size: Int,
    rowCap: Int? = nil,
    limit: Int = 1_000_000,
    hitBytes: Int = 10
) -> WindowRead {
    var window = ElasticsearchHitWindow<Int, CountingBudget>(
        skipping: skipping, size: size, rowCap: rowCap, pageCeiling: 1_000, budget: CountingBudget(limit: limit)
    )
    var position = 0
    var requests: [(size: Int, documents: Bool)] = []
    while !window.isFinished {
        let asked = window.nextPageSize
        let documents = window.nextPageNeedsDocuments
        requests.append((asked, documents))
        let end = min(position + asked, total)
        window.absorb((position ..< end).map { documents ? $0 : -1 }, asked: asked) { _ in hitBytes }
        position = end
    }
    return WindowRead(hits: window.hits, requests: requests, reachedByteLimit: window.reachedByteLimit)
}

struct ElasticsearchHitWindowTests {
    @Test("The hit whose bytes pass the limit is the last one read")
    func byteLimitKeepsTheCrossingHit() {
        let outcome = read(total: 100, size: 100, limit: 25)
        #expect(outcome.hits == [0, 1, 2])
        #expect(outcome.reachedByteLimit)
        #expect(outcome.requests.map { $0.size } == [4])
    }

    @Test("Pages are sized by the budget and never ask past the search's own size")
    func pagesStayInsideTheSize() {
        let outcome = read(total: 100, size: 10)
        #expect(outcome.hits == Array(0 ..< 10))
        #expect(outcome.requests.map { $0.size } == [4, 4, 2])
        #expect(!outcome.reachedByteLimit)
    }

    @Test("A cap reads one hit past it and no more")
    func capReadsOnePast() {
        let outcome = read(total: 100, size: 100, rowCap: 5)
        #expect(outcome.hits == Array(0 ..< 6))
        #expect(outcome.requests.map { $0.size } == [4, 2])
    }

    @Test("A short page ends the read")
    func shortPageEnds() {
        let outcome = read(total: 6, size: 100)
        #expect(outcome.hits == Array(0 ..< 6))
        #expect(outcome.requests.map { $0.size } == [4, 4])
    }

    @Test("Hits before the window are read without documents, then pages start at the window")
    func skippedHitsCarryNoDocuments() {
        let outcome = read(total: 5_000, skipping: 2_500, size: 3)
        #expect(outcome.hits == [2_500, 2_501, 2_502])
        #expect(outcome.requests.map { $0.documents } == [false, false, false, true])
        #expect(outcome.requests.map { $0.size } == [1_000, 1_000, 500, 3])
    }

    @Test("An index that ends before the window gives no hits")
    func indexEndingBeforeTheWindow() {
        let outcome = read(total: 1_500, skipping: 2_000, size: 10)
        #expect(outcome.hits.isEmpty)
        #expect(outcome.requests.count == 2)
    }

    @Test("A size of zero reads nothing")
    func emptySizeReadsNothing() {
        #expect(read(total: 100, size: 0).requests.isEmpty)
    }

    @Test("Finishing stops a window that would read on")
    func finishStops() {
        var window = ElasticsearchHitWindow<Int, CountingBudget>(
            skipping: 0, size: 10, rowCap: nil, pageCeiling: 100, budget: CountingBudget(limit: 1_000)
        )
        window.absorb([1, 2, 3, 4], asked: 4) { _ in 1 }
        #expect(!window.isFinished)
        window.finish()
        #expect(window.isFinished)
    }
}
