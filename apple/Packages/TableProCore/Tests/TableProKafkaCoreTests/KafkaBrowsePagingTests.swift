import Foundation
import TableProKafkaCore
import Testing

struct KafkaBrowsePagingTests {
    private struct NotAConsume: Error {}

    private static let pageOne = KafkaBrowsePaging.firstPage(topic: "orders", limit: 100)

    private static func query(_ text: String) throws -> KafkaConsumeQuery {
        guard case .consume(let query) = try KafkaQL.parse(text) else { throw NotAConsume() }
        return query
    }

    private static func run(_ text: String, on paging: KafkaBrowsePaging, ends: [Int32: Int64], isIncomplete: Bool = false) throws {
        paging.record(text, try query(text), ends: ends, isIncomplete: isIncomplete)
    }

    private static func isRefused(_ text: String, on paging: KafkaBrowsePaging) throws -> Bool {
        let query = try query(text)
        do {
            try paging.requireReachable(query)
            return false
        } catch KafkaError.refused {
            return true
        }
    }

    @Test("Page one reads the newest messages, and the pages after it read back from where page one ended")
    func laterPagesReadPageOnesWindow() throws {
        let paging = KafkaBrowsePaging()
        #expect(paging.statement(topic: "orders", limit: 100, offset: 0) == Self.pageOne)
        let first = try Self.query(Self.pageOne)
        #expect(first.topic == "orders")
        #expect(first.start == .newest)
        #expect(first.limit == 100)
        #expect(first.skip == 0)

        try Self.run(Self.pageOne, on: paging, ends: [0: 500, 1: 40])
        let second = try Self.query(paging.statement(topic: "orders", limit: 100, offset: 100))
        #expect(second.start == .tail([0: 500, 1: 40]))
        #expect(second.limit == 100)
        #expect(second.skip == 100)
    }

    @Test("A query tab reading the same topic leaves the grid's window where it was")
    func queryTabDoesNotMoveTheWindow() throws {
        let paging = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: paging, ends: [0: 500])
        try Self.run("CONSUME orders FROM NEWEST LIMIT 100", on: paging, ends: [0: 900])
        try Self.run("CONSUME orders FROM OLDEST LIMIT 100 SKIP 0", on: paging, ends: [0: 900])
        try Self.run("CONSUME orders FROM TAIL (0:900) LIMIT 100 SKIP 100", on: paging, ends: [0: 900], isIncomplete: true)

        #expect(try Self.query(paging.statement(topic: "orders", limit: 100, offset: 100)).start == .tail([0: 500]))
        #expect(try !Self.isRefused("CONSUME orders FROM TAIL (0:500) LIMIT 100 SKIP 200", on: paging))
    }

    @Test("A browse with another page size or of another topic keeps its own window")
    func browsesAreKeptApart() throws {
        let paging = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: paging, ends: [0: 500])
        try Self.run(KafkaBrowsePaging.firstPage(topic: "orders", limit: 50), on: paging, ends: [0: 900])
        try Self.run(KafkaBrowsePaging.firstPage(topic: "events", limit: 100), on: paging, ends: [0: 7])

        #expect(try Self.query(paging.statement(topic: "orders", limit: 100, offset: 100)).start == .tail([0: 500]))
        #expect(try Self.query(paging.statement(topic: "orders", limit: 50, offset: 50)).start == .tail([0: 900]))

        paging.forget(topic: "orders")
        #expect(try Self.query(paging.statement(topic: "orders", limit: 100, offset: 100)).start == .newest)
        #expect(try Self.query(paging.statement(topic: "events", limit: 100, offset: 100)).start == .tail([0: 7]))
        paging.clear()
        #expect(try Self.query(paging.statement(topic: "events", limit: 100, offset: 100)).start == .newest)
    }

    @Test("A page past one the read limit cut short is refused until a read of that page completes")
    func pagePastAnUnfinishedOneIsRefused() throws {
        let paging = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: paging, ends: [0: 500], isIncomplete: true)
        let pageTwo = paging.statement(topic: "orders", limit: 100, offset: 100)
        #expect(try Self.isRefused(pageTwo, on: paging))

        try Self.run(Self.pageOne, on: paging, ends: [0: 500])
        #expect(try !Self.isRefused(pageTwo, on: paging))

        try Self.run(pageTwo, on: paging, ends: [0: 500], isIncomplete: true)
        let pageThree = paging.statement(topic: "orders", limit: 100, offset: 200)
        #expect(try !Self.isRefused(pageTwo, on: paging))
        #expect(try Self.isRefused(pageThree, on: paging))

        try Self.run(pageTwo, on: paging, ends: [0: 500])
        #expect(try !Self.isRefused(pageThree, on: paging))
    }
}

struct KafkaReadLimitTests {
    @Test("A page the read limit cut short says so in the grid and fails an export")
    func cutPage() {
        #expect(KafkaReadLimit.statusMessage(isIncomplete: true) != nil)
        let error = #expect(throws: KafkaError.self) { try KafkaReadLimit.requireWhole(isIncomplete: true) }
        guard case .refused = error else {
            Issue.record("expected a refusal, got \(String(describing: error))")
            return
        }
    }

    @Test("A whole page has no status line and exports as it is")
    func wholePage() throws {
        #expect(KafkaReadLimit.statusMessage(isIncomplete: false) == nil)
        try KafkaReadLimit.requireWhole(isIncomplete: false)
    }
}
