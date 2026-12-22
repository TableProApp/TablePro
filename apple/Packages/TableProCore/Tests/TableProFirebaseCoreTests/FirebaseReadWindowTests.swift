import Foundation
import TableProFirebaseClient
import TableProFirebaseCore
import Testing

private struct CountingBudget: FirebaseReadBudget {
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

struct FirebaseReadWindowTests {
    private func fill(
        total: Int,
        start: Int = 0,
        limit: Int?,
        rowCap: Int? = nil,
        byteLimit: Int = 1_000_000
    ) async throws -> (window: FirebaseReadWindow<Int, CountingBudget>, log: PageLog) {
        var window = FirebaseReadWindow<Int, CountingBudget>(
            limit: limit, rowCap: rowCap, pageCeiling: 1_000, budget: CountingBudget(limit: byteLimit)
        )
        let log = PageLog()
        try await window.fill(from: start, read: { offset, limit in
            log.requests.append((offset, limit))
            return Array(offset ..< min(offset + limit, total))
        }, bytes: { _ in 10 })
        return (window, log)
    }

    @Test("The row whose bytes pass the limit is the last one read")
    func byteLimitKeepsTheCrossingRow() async throws {
        let read = try await fill(total: 100, limit: nil, byteLimit: 25)
        #expect(read.window.items == [0, 1, 2])
        #expect(read.window.reachedByteLimit)
        #expect(read.log.requests.count == 1)
    }

    @Test("Pages follow the offset, stay inside the read's own limit and read one row past the cap")
    func pages() async throws {
        let own = try await fill(total: 100, start: 30, limit: 6)
        #expect(own.window.items == Array(30 ..< 36))
        #expect(own.log.requests.map { $0.offset } == [30, 34])
        #expect(own.log.requests.map { $0.limit } == [4, 2])

        let capped = try await fill(total: 100, limit: nil, rowCap: 5)
        #expect(capped.window.items == Array(0 ..< 6))

        let short = try await fill(total: 5, limit: nil)
        #expect(short.window.items == Array(0 ..< 5))
        #expect(!short.window.reachedByteLimit)
    }
}

struct FirestoreReadPagingTests {
    private static let root = "projects/p/databases/(default)/documents"

    @Test("A query pages by its own offset and limit and keeps the rest of its body")
    func queryPages() throws {
        let body = try FirebaseJSON.parse(
            #"{"structuredQuery":{"from":[{"collectionId":"users"}],"offset":5,"limit":200},"readTime":"2026-01-01T00:00:00Z"}"#
        )
        let paging = try #require(FirestoreQueryPaging(body: body))
        #expect(paging.offset == 5)
        #expect(paging.limit == 200)
        let page = paging.body(offset: 21, limit: 16)
        #expect(page["structuredQuery"]?["offset"] == .int(21))
        #expect(page["structuredQuery"]?["limit"] == .int(16))
        #expect(page["structuredQuery"]?["from"] == body["structuredQuery"]?["from"])
        #expect(page["readTime"] == body["readTime"])
        #expect(paging.body(offset: 0, limit: 16)["structuredQuery"]?["offset"] == nil)
    }

    @Test("A query without a window reads from the start with no limit of its own")
    func openQuery() throws {
        let paging = try #require(FirestoreQueryPaging(
            body: try FirebaseJSON.parse(#"{"structuredQuery":{"from":[{"collectionId":"users"}]}}"#)
        ))
        #expect(paging.offset == 0)
        #expect(paging.limit == nil)
    }

    @Test("A query the server answers in one reply is not paged", arguments: [
        #"{"structuredQuery":{"findNearest":{"limit":5}}}"#,
        #"{"structuredQuery":{"limit":0}}"#,
        #"{"structuredQuery":{"limit":"many"}}"#,
        #"{"structuredQuery":{}, "newTransaction":{"readOnly":{}}}"#,
        #"{"structuredQuery":{}, "explainOptions":{"analyze":true}}"#,
        #"{"structuredAggregationQuery":{}}"#,
    ])
    func wholeReads(text: String) throws {
        #expect(FirestoreQueryPaging(body: try FirebaseJSON.parse(text)) == nil)
    }

    @Test("A page in name order starts after the last document it read")
    func startsAfterTheLastDocument() throws {
        let body = try FirebaseJSON.parse(#"{"structuredQuery":{"limit":16}}"#)
        let next = FirestoreQueryBuilder.startingAfter(body, documentPath: "users/alice", documentRoot: Self.root)
        let start = next["structuredQuery"]?["startAt"]
        #expect(start?["before"] == .bool(false))
        #expect(start?["values"]?.arrayValue?.first?["referenceValue"] == .string(Self.root + "/users/alice"))
        #expect(next["structuredQuery"]?["limit"] == .int(16))
    }

    @Test("A document's bytes are the cells of its row")
    func documentBytes() throws {
        let target = try FirestoreCollectionTarget(table: "users")
        let document = FirestoreDocument(path: "users/alice", fields: ["name": .string("Ann"), "age": .integer(41)])
        #expect(document.cellBytes(in: target) == "alice".utf8.count + 3 + 2)
    }
}

struct RealtimeDatabaseKeyPagingTests {
    @Test("The first page fetches and drops the rows before the offset")
    func firstPageSkips() {
        let plan = RealtimeDatabaseReadPlan.keyPage(ascending: true, after: nil, skipping: 20, count: 16)
        #expect(plan.fetchCount == 36)
        #expect(plan.dropCount == 20)
        #expect(plan.bounds.isEmpty)
        #expect(plan.order == .key)
    }

    @Test("A later page continues past the last key in the read's direction")
    func laterPagesContinue() {
        let forward = RealtimeDatabaseReadPlan.keyPage(ascending: true, after: "k9", skipping: 20, count: 16)
        #expect(forward.bounds == ["startAfter": #""k9""#])
        #expect(forward.fetchCount == 16)
        #expect(forward.dropCount == 0)
        #expect(forward.queryItems.contains(URLQueryItem(name: "limitToFirst", value: "16")))

        let backward = RealtimeDatabaseReadPlan.keyPage(ascending: false, after: "k9", skipping: 0, count: 16)
        #expect(backward.bounds == ["endBefore": #""k9""#])
        #expect(backward.queryItems.contains(URLQueryItem(name: "limitToLast", value: "16")))
    }

    @Test("A child's bytes are the cells of its row")
    func childBytes() {
        let child: (key: String, value: FirebaseJSON) = ("u1", .object(["name": .string("Ann")]))
        #expect(RealtimeDatabaseRowSet.cellBytes(of: child, nodePath: "users") == "u1".utf8.count + 3)
    }
}
