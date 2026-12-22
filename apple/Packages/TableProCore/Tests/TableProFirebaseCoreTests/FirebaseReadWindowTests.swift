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

struct FirebaseReadWindowTests {
    // `total` rows read from `start` the way a browse in key order reads them, each page from the row after the last
    // one. `asked` holds the size of each page.
    private func browse(
        total: Int,
        start: Int = 0,
        limit: Int?,
        rowCap: Int? = nil,
        byteLimit: Int = 1_000_000
    ) -> (window: FirebaseReadWindow<Int, CountingBudget>, asked: [Int]) {
        var window = FirebaseReadWindow<Int, CountingBudget>(
            limit: limit, rowCap: rowCap, pageCeiling: 1_000, budget: CountingBudget(limit: byteLimit)
        )
        var asked: [Int] = []
        var next = start
        while !window.isFinished {
            let size = window.nextPageSize
            asked.append(size)
            let page = Array(next ..< min(next + size, total))
            window.absorb(page, asked: size) { _ in 10 }
            next += page.count
        }
        return (window, asked)
    }

    @Test("The row whose bytes pass the limit is the last one read")
    func byteLimitKeepsTheCrossingRow() {
        let read = browse(total: 100, limit: nil, byteLimit: 25)
        #expect(read.window.items == [0, 1, 2])
        #expect(read.window.reachedByteLimit)
        #expect(read.asked.count == 1)
    }

    @Test("Pages stay inside the read's own limit and read one row past the cap")
    func pages() {
        let own = browse(total: 100, start: 30, limit: 6)
        #expect(own.window.items == Array(30 ..< 36))
        #expect(own.asked == [4, 2])

        let capped = browse(total: 100, limit: nil, rowCap: 5)
        #expect(capped.window.items == Array(0 ..< 6))

        let short = browse(total: 5, limit: nil)
        #expect(short.window.items == Array(0 ..< 5))
        #expect(!short.window.reachedByteLimit)
    }
}

struct FirestoreReadPagingTests {
    private static let root = "projects/p/databases/(default)/documents"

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
