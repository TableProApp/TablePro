import Foundation
import TableProWeaviateCore
import Testing

private struct CountingBudget: WeaviateReadBudget {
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

struct WeaviateReadWindowTests {
    private func window(limit: Int, rowCap: Int? = nil, byteLimit: Int = 1_000_000) -> WeaviateReadWindow<Int, CountingBudget> {
        WeaviateReadWindow(limit: limit, rowCap: rowCap, pageCeiling: 1_000, budget: CountingBudget(limit: byteLimit))
    }

    @Test("The object whose bytes pass the limit is the last one kept")
    func byteLimitKeepsTheCrossingObject() {
        var read = window(limit: 100, byteLimit: 25)
        read.absorb([0, 1, 2, 3], asked: 4) { _ in 10 }
        #expect(read.items == [0, 1, 2])
        #expect(read.reachedByteLimit)
        #expect(read.isFinished)
    }

    @Test("Pages never ask past the list's own limit, and a cap reads one object past it")
    func pageSizes() {
        var own = window(limit: 6)
        #expect(own.nextPageSize == 4)
        own.absorb([0, 1, 2, 3], asked: 4) { _ in 1 }
        #expect(own.nextPageSize == 2)

        var capped = window(limit: 100, rowCap: 2)
        #expect(capped.nextPageSize == 3)
        capped.absorb([0, 1, 2], asked: 3) { _ in 1 }
        #expect(capped.items == [0, 1, 2])
        #expect(capped.isFinished)
    }

    @Test("A short page ends the read, and finishing ends it early")
    func endings() {
        var short = window(limit: 100)
        short.absorb([0, 1], asked: 4) { _ in 1 }
        #expect(short.isFinished)

        var open = window(limit: 100)
        open.absorb([0, 1, 2, 3], asked: 4) { _ in 1 }
        #expect(!open.isFinished)
        open.finish()
        #expect(open.isFinished)
    }
}

struct WeaviateObjectListPagingTests {
    private func items(_ path: String) -> [String: String] {
        let pairs = URLComponents(string: path)?.queryItems?.map { ($0.name, $0.value ?? "") } ?? []
        return Dictionary(pairs) { first, _ in first }
    }

    @Test("A list by offset pages from its own offset and keeps its other parameters")
    func pagesByOffset() throws {
        let paging = try #require(WeaviateObjectListPaging(
            method: "GET", path: "/v1/objects?class=Article&limit=500&offset=20&include=vector"
        ))
        #expect(paging.offset == 20)
        #expect(paging.limit == 500)
        #expect(!paging.continuesAfter)
        let page = paging.path(offset: 36, limit: 16, after: nil)
        #expect(page.hasPrefix("/v1/objects?"))
        #expect(items(page) == ["class": "Article", "include": "vector", "limit": "16", "offset": "36"])
    }

    @Test("A list by cursor pages past the last object's id")
    func pagesByCursor() throws {
        let paging = try #require(WeaviateObjectListPaging(
            method: "GET", path: "/v1/objects?class=Article&limit=100&after=a1"
        ))
        #expect(paging.continuesAfter)
        #expect(items(paging.path(offset: 0, limit: 16, after: nil))["after"] == "a1")
        #expect(items(paging.path(offset: 16, limit: 16, after: "b2"))["after"] == "b2")
        #expect(items(paging.path(offset: 16, limit: 16, after: "b2"))["offset"] == nil)
    }

    @Test("Only a list with a limit of its own is paged", arguments: [
        ("GET", "/v1/objects?class=Article"),
        ("GET", "/v1/objects?class=Article&limit=0"),
        ("GET", "/v1/objects?class=Article&limit=ten"),
        ("GET", "/v1/objects?class=Article&limit=10&offset=5&after=a1"),
        ("GET", "/v1/objects/Article/36ddd591-2dee-4e7e-a3cc-eb86d30a4303?limit=10"),
        ("GET", "/v1/schema?limit=10"),
        ("POST", "/v1/objects?limit=10"),
    ])
    func otherRequests(method: String, path: String) {
        #expect(WeaviateObjectListPaging(method: method, path: path) == nil)
    }
}
