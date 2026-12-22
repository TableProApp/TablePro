import Foundation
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

struct ElasticsearchSearchPagingTests {
    private func body(_ text: String) -> [String: Any] {
        (try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any]) ?? [:]
    }

    @Test("A search with no size takes the server's default window")
    func defaultWindow() throws {
        let paging = try #require(ElasticsearchSearchPaging(method: "GET", path: "/docs/_search", body: nil))
        #expect(paging.from == 0)
        #expect(paging.size == ElasticsearchSearchPaging.defaultSize)
        let sent = body(try #require(paging.request(size: 4)).body)
        #expect(sent["from"] as? Int == 0)
        #expect(sent["size"] as? Int == 4)
    }

    @Test("A run asks from the search's own from for its size and keeps the rest of the body")
    func runRequest() throws {
        let paging = try #require(ElasticsearchSearchPaging(
            method: "POST", path: "/docs/_search", body: #"{"query":{"match_all":{}},"from":5,"size":50}"#
        ))
        #expect(paging.from == 5)
        #expect(paging.size == 50)
        let run = try #require(paging.request(size: 16))
        #expect(run.path == "/docs/_search")
        let sent = body(run.body)
        #expect(sent["from"] as? Int == 5)
        #expect(sent["size"] as? Int == 16)
        #expect(sent["query"] is [String: Any])
    }

    @Test("A query string from and size win over the body and move into it")
    func queryStringWindow() throws {
        let paging = try #require(ElasticsearchSearchPaging(
            method: "GET", path: "/docs/_search?q=title:a&size=200&from=10", body: #"{"size":5}"#
        ))
        #expect(paging.from == 10)
        #expect(paging.size == 200)
        let run = try #require(paging.request(size: 16))
        #expect(run.path == "/docs/_search?q=title:a")
        let sent = body(run.body)
        #expect(sent["from"] as? Int == 10)
        #expect(sent["size"] as? Int == 16)
    }

    @Test("Every run of a search after starts at its own sort values and point in time")
    func searchAfterRuns() throws {
        let paging = try #require(ElasticsearchSearchPaging(
            method: "POST", path: "/_search",
            body: #"{"size":100,"pit":{"id":"a","keep_alive":"1m"},"sort":[{"n":"asc"}],"search_after":[3]}"#
        ))
        for size in [16, 64] {
            let sent = body(try #require(paging.request(size: size)).body)
            #expect(sent["search_after"] as? [Int] == [3])
            #expect((sent["pit"] as? [String: Any])?["id"] as? String == "a")
            #expect(sent["from"] == nil)
            #expect(sent["size"] as? Int == size)
        }
        // Each run is one search of its own, so a sort without a point in time cannot lose ties between runs.
        let unpinned = try #require(ElasticsearchSearchPaging(
            method: "POST", path: "/docs/_search", body: #"{"sort":[{"n":"asc"}],"search_after":[3]}"#
        ))
        #expect(body(try #require(unpinned.request(size: 16)).body)["search_after"] as? [Int] == [3])
    }

    @Test("A search the server answers in one reply is not paged", arguments: [
        ("GET", "/docs/_search", #"{"aggs":{"n":{"terms":{"field":"n"}}}}"#),
        ("GET", "/docs/_search", #"{"suggest":{}}"#),
        ("GET", "/docs/_search", #"{"knn":{"field":"v","query_vector":[1],"k":5}}"#),
        ("GET", "/docs/_search?scroll=1m", nil),
        ("GET", "/docs/_search", #"{"size":0}"#),
        ("GET", "/docs/_search", #"{"size":"many"}"#),
        ("GET", "/docs/_search", #"{"from":5,"search_after":[1]}"#),
        ("GET", "/docs/_search?source=%7B%22size%22%3A5%7D&source_content_type=application/json", nil),
        ("GET", "/docs/_search", "not json"),
        ("GET", "/docs/_count", nil),
        ("GET", "/_msearch", nil),
        ("GET", "/docs/_search/template", nil),
        ("PUT", "/docs/_search", nil),
    ] as [(String, String, String?)])
    func wholeReads(method: String, path: String, body: String?) {
        #expect(ElasticsearchSearchPaging(method: method, path: path, body: body) == nil)
    }
}
