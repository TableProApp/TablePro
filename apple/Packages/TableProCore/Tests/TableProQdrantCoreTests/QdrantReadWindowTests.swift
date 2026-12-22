import Foundation
@testable import TableProQdrantClient
@testable import TableProQdrantCore
import Testing

private struct CountingBudget: QdrantReadBudget {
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

private final class PageLog: @unchecked Sendable {
    var requests: [(offset: Int, limit: Int)] = []
}

// `total` points read from `start` the way a browse reads them, each `pointBytes` long.
private func fill(
    total: Int,
    start: Int = 0,
    limit: Int?,
    rowCap: Int? = nil,
    byteLimit: Int = 1_000_000,
    pointBytes: Int = 10
) async throws -> (items: [Int], log: PageLog, reachedByteLimit: Bool) {
    var window = QdrantReadWindow<Int, CountingBudget>(
        limit: limit, rowCap: rowCap, pageCeiling: 1_000, budget: CountingBudget(limit: byteLimit)
    )
    let log = PageLog()
    try await window.fill(from: start, read: { offset, limit in
        log.requests.append((offset, limit))
        return Array(offset ..< min(offset + limit, total))
    }, bytes: { _ in pointBytes })
    return (window.items, log, window.reachedByteLimit)
}

struct QdrantReadWindowTests {
    @Test("The point whose bytes pass the limit is the last one read")
    func byteLimitKeepsTheCrossingPoint() async throws {
        let read = try await fill(total: 100, limit: 100, byteLimit: 25)
        #expect(read.items == [0, 1, 2])
        #expect(read.reachedByteLimit)
        #expect(read.log.requests.count == 1)
    }

    @Test("Each page starts where the last one ended and never asks past the read's own limit")
    func pagesFollowTheOffset() async throws {
        let read = try await fill(total: 100, start: 40, limit: 10)
        #expect(read.items == Array(40 ..< 50))
        #expect(read.log.requests.map { $0.offset } == [40, 44, 48])
        #expect(read.log.requests.map { $0.limit } == [4, 4, 2])
        #expect(!read.reachedByteLimit)
    }

    @Test("A cap reads one point past it, and a read without a limit stops at a short page")
    func capAndShortPage() async throws {
        let capped = try await fill(total: 100, limit: nil, rowCap: 5)
        #expect(capped.items == Array(0 ..< 6))
        let short = try await fill(total: 6, limit: nil)
        #expect(short.items == Array(0 ..< 6))
        #expect(short.log.requests.count == 2)
    }

    @Test("A limit of zero reads nothing")
    func zeroLimit() async throws {
        let read = try await fill(total: 100, limit: 0)
        #expect(read.log.requests.isEmpty)
    }
}

struct QdrantScrollPagingTests {
    private func request(_ body: String?, path: String = "/collections/docs/points/scroll") -> QdrantConsoleRequest {
        QdrantConsoleRequest(method: "POST", path: path, body: body)
    }

    @Test("A scroll pages by the id the last answer named, keeping its own filter")
    func pagesByNextID() throws {
        let paging = try #require(QdrantScrollPaging(request(#"{"limit":500,"offset":7,"filter":{"must":[]}}"#)))
        #expect(paging.limit == 500)
        let first = try #require(QdrantJSON.parse(try paging.body(limit: 16, cursor: nil)) as? [String: Any])
        #expect(first["limit"] as? Int == 16)
        #expect(first["offset"] as? Int == 7)
        #expect(first["filter"] is [String: Any])
        let next = try #require(QdrantJSON.parse(try paging.body(limit: 16, cursor: "9b1e")) as? [String: Any])
        #expect(next["offset"] as? String == "9b1e")
    }

    @Test("A scroll without a limit takes the server's default")
    func defaultLimit() throws {
        #expect(try #require(QdrantScrollPaging(request(nil))).limit == QdrantScrollPaging.defaultLimit)
    }

    @Test("Only a plain scroll is paged", arguments: [
        (#"{"order_by":"n"}"#, "/collections/docs/points/scroll"),
        (#"{"limit":0}"#, "/collections/docs/points/scroll"),
        (#"{"limit":true}"#, "/collections/docs/points/scroll"),
        ("not json", "/collections/docs/points/scroll"),
        (#"{"limit":10}"#, "/collections/docs/points/query"),
    ] as [(String, String)])
    func otherRequests(body: String, path: String) {
        #expect(QdrantScrollPaging(request(body, path: path)) == nil)
    }

    @Test("The next id is the answer's next page offset, and nil once it is null")
    func nextCursor() {
        #expect(QdrantScrollPaging.nextCursor(in: ["result": ["next_page_offset": 42]]) as? Int == 42)
        #expect(QdrantScrollPaging.nextCursor(in: ["result": ["next_page_offset": NSNull()]]) == nil)
        #expect(QdrantScrollPaging.nextCursor(in: ["result": [String: Any]()]) == nil)
    }

    @Test("A point's bytes are the text of the cells it shows")
    func pointBytes() {
        let point = QdrantPoint(id: 12, payload: ["title": "héllo"], vector: nil, score: nil)
        #expect(point.cellBytes(columns: [QdrantSchema.idColumn, "title", "missing"]) == 2 + 6)
    }
}
