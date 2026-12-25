import Foundation
import TableProKafkaCore
import Testing

struct KafkaBrowsePagingTests {
    private struct NotAConsume: Error {}

    private static let tab = "tab-a"
    private static let pageOne = KafkaBrowsePaging.firstPage(topic: "orders", limit: 100, browse: tab)

    private static func query(_ text: String) throws -> KafkaConsumeQuery {
        guard case .consume(let query) = try KafkaQL.parse(text) else { throw NotAConsume() }
        return query
    }

    // Runs `text` as the driver does on a topic that now ends at `ends`: what reads is the resolved statement, and the
    // browse records the one sent.
    @discardableResult
    private static func run(
        _ text: String,
        on paging: KafkaBrowsePaging,
        ends: [Int32: Int64],
        isIncomplete: Bool = false,
        topicId: KafkaUUID = .zero,
        earliest: [Int32: Int64]? = nil
    ) throws -> KafkaConsumeQuery {
        let sent = try query(text)
        let tail = KafkaBrowsePaging.Tail(topicId: topicId, earliest: earliest ?? ends.mapValues { _ in 0 }, latest: ends)
        let read = paging.resumes(sent) ? paging.resolved(sent, tail: tail) : sent
        let measured = if case .tail(let kept) = read.start { kept } else { ends }
        paging.record(sent, ends: measured, isIncomplete: isIncomplete, topicId: topicId)
        return read
    }

    private static func page(_ offset: Int, of paging: KafkaBrowsePaging, browse: String? = tab) -> String {
        paging.statement(topic: "orders", limit: 100, offset: offset, browse: browse)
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

    @Test("Only the read of the grid a browse belongs to moves its window")
    func onlyTheGridsReadFillsItsBrowse() throws {
        let grid = UUID()
        let statement = try Self.query(
            KafkaBrowsePaging.firstPage(topic: "orders", limit: 100, browse: KafkaBrowsePaging.name(of: grid))
        )

        #expect(KafkaBrowsePaging.fills(statement, gridBrowse: grid))
        // The same text run from History or a query tab, and another grid's read of it.
        #expect(!KafkaBrowsePaging.fills(statement, gridBrowse: nil))
        #expect(!KafkaBrowsePaging.fills(statement, gridBrowse: UUID()))
        // A statement naming no browse has no window to move.
        #expect(KafkaBrowsePaging.fills(try Self.query("CONSUME orders FROM NEWEST LIMIT 10"), gridBrowse: nil))
    }

    @Test("Page one reads the newest messages, and the pages after it read back from where page one ended")
    func laterPagesReadPageOnesWindow() throws {
        let paging = KafkaBrowsePaging()
        #expect(Self.page(0, of: paging) == Self.pageOne)
        let first = try Self.query(Self.pageOne)
        #expect(first.topic == "orders")
        #expect(first.start == .newest)
        #expect(first.limit == 100)
        #expect(first.skip == 0)
        #expect(first.browse == Self.tab)

        try Self.run(Self.pageOne, on: paging, ends: [0: 500, 1: 40])
        let second = try Self.query(Self.page(100, of: paging))
        #expect(second.start == .tail([0: 500, 1: 40]))
        #expect(second.limit == 100)
        #expect(second.skip == 100)
        #expect(second.browse == Self.tab)
    }

    @Test("Two tabs on one topic and page size keep their own windows")
    func tabsKeepTheirOwnWindows() throws {
        let paging = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: paging, ends: [0: 500])
        try Self.run(KafkaBrowsePaging.firstPage(topic: "orders", limit: 100, browse: "tab-b"), on: paging, ends: [0: 900])

        #expect(try Self.query(Self.page(300, of: paging)).start == .tail([0: 500]))
        #expect(try Self.query(Self.page(300, of: paging, browse: "tab-b")).start == .tail([0: 900]))
    }

    @Test("A query tab, or a read that names no tab, leaves every tab's window where it was")
    func readsWithoutATabMoveNothing() throws {
        let paging = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: paging, ends: [0: 500])
        try Self.run(KafkaBrowsePaging.firstPage(topic: "orders", limit: 100), on: paging, ends: [0: 900])
        try Self.run("CONSUME orders FROM OLDEST LIMIT 100 SKIP 0 BROWSE tab-a", on: paging, ends: [0: 900])
        try Self.run("CONSUME orders FROM TAIL (0:900) LIMIT 100 SKIP 100", on: paging, ends: [0: 900], isIncomplete: true)

        #expect(try Self.query(Self.page(100, of: paging)).start == .tail([0: 500]))
        #expect(try !Self.isRefused("CONSUME orders FROM TAIL (0:500) LIMIT 100 SKIP 200 BROWSE tab-a", on: paging))
        // With no tab there is no window, so a later page reads from the newest messages as they are.
        #expect(try Self.query(Self.page(100, of: paging, browse: nil)).start == .newest)
    }

    @Test("A tab that turns to another page size or topic starts a new window, and a dropped topic or a closed connection forgets")
    func tabStartsOverOnAnotherTopic() throws {
        let paging = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: paging, ends: [0: 500])
        #expect(try Self.query(paging.statement(topic: "orders", limit: 50, offset: 50, browse: Self.tab)).start == .newest)
        #expect(try Self.query(paging.statement(topic: "events", limit: 100, offset: 100, browse: Self.tab)).start == .newest)

        try Self.run(KafkaBrowsePaging.firstPage(topic: "events", limit: 100, browse: "tab-b"), on: paging, ends: [0: 7])
        paging.forget(topic: "orders")
        #expect(try Self.query(Self.page(100, of: paging)).start == .newest)
        #expect(try Self.query(paging.statement(topic: "events", limit: 100, offset: 100, browse: "tab-b")).start == .tail([0: 7]))
        paging.clear()
        #expect(try Self.query(paging.statement(topic: "events", limit: 100, offset: 100, browse: "tab-b")).start == .newest)
    }

    @Test("A page past one the read limit cut short is refused until a read of that page completes")
    func pagePastAnUnfinishedOneIsRefused() throws {
        let paging = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: paging, ends: [0: 500], isIncomplete: true)
        let pageTwo = Self.page(100, of: paging)
        #expect(try Self.isRefused(pageTwo, on: paging))

        try Self.run(Self.pageOne, on: paging, ends: [0: 500])
        #expect(try !Self.isRefused(pageTwo, on: paging))

        try Self.run(pageTwo, on: paging, ends: [0: 500], isIncomplete: true)
        let pageThree = Self.page(200, of: paging)
        #expect(try !Self.isRefused(pageTwo, on: paging))
        #expect(try Self.isRefused(pageThree, on: paging))

        try Self.run(pageTwo, on: paging, ends: [0: 500])
        #expect(try !Self.isRefused(pageThree, on: paging))
    }

    @Test("While page one is cut short a refresh reads its window again, and only a page one that completes moves to new ends")
    func unfinishedPageOneKeepsItsEnds() throws {
        let paging = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: paging, ends: [0: 500], isIncomplete: true)

        // The topic moved on to 600, but the refresh goes on with the scan that stopped below 500.
        let again = try Self.run(Self.pageOne, on: paging, ends: [0: 600], isIncomplete: true)
        #expect(again.start == .tail([0: 500]))
        #expect(again.skip == 0)
        let done = try Self.run(Self.pageOne, on: paging, ends: [0: 700])
        #expect(done.start == .tail([0: 500]))
        #expect(try Self.query(Self.page(100, of: paging)).start == .tail([0: 500]))

        let fresh = try Self.run(Self.pageOne, on: paging, ends: [0: 800])
        #expect(fresh.start == .newest)
        #expect(try Self.query(Self.page(100, of: paging)).start == .tail([0: 800]))
    }

    @Test("A cut page one measures new ends once the topic no longer holds its window")
    func staleWindowIsDropped() throws {
        let first = KafkaUUID(bytes: Array(repeating: 1, count: 16))
        let second = KafkaUUID(bytes: Array(repeating: 2, count: 16))

        let recreated = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: recreated, ends: [0: 500], isIncomplete: true, topicId: first)
        #expect(recreated.resumes(try Self.query(Self.pageOne)))
        #expect(try Self.run(Self.pageOne, on: recreated, ends: [0: 900], topicId: second).start == .newest)
        #expect(try Self.query(Self.page(100, of: recreated)).start == .tail([0: 900]))

        let shrunk = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: shrunk, ends: [0: 500], isIncomplete: true)
        #expect(try Self.run(Self.pageOne, on: shrunk, ends: [0: 20]).start == .newest)

        let repartitioned = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: repartitioned, ends: [0: 500], isIncomplete: true)
        #expect(try Self.run(Self.pageOne, on: repartitioned, ends: [0: 600, 1: 10]).start == .newest)

        let expired = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: expired, ends: [0: 500, 1: 0], isIncomplete: true)
        #expect(try Self.run(Self.pageOne, on: expired, ends: [0: 900, 1: 0], earliest: [0: 600, 1: 0]).start == .newest)

        let emptyPartition = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: emptyPartition, ends: [0: 500, 1: 0], isIncomplete: true)
        let resumed = try Self.run(Self.pageOne, on: emptyPartition, ends: [0: 900, 1: 0], isIncomplete: true)
        #expect(resumed.start == .tail([0: 500, 1: 0]))

        // A read of page one that never records leaves the window, and what it refuses, as they were.
        let failed = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: failed, ends: [0: 500], isIncomplete: true)
        let stale = KafkaBrowsePaging.Tail(topicId: .zero, earliest: [0: 0], latest: [0: 20])
        #expect(failed.resolved(try Self.query(Self.pageOne), tail: stale).start == .newest)
        #expect(try Self.query(Self.page(100, of: failed)).start == .tail([0: 500]))
        #expect(try Self.isRefused(Self.page(200, of: failed), on: failed))

        let held = KafkaBrowsePaging()
        try Self.run(Self.pageOne, on: held, ends: [0: 500], isIncomplete: true, topicId: first)
        #expect(try Self.run(Self.pageOne, on: held, ends: [0: 600], topicId: first).start == .tail([0: 500]))
        #expect(!held.resumes(try Self.query(Self.pageOne)))
    }

    @Test("Past its limit the paging lets go of the window used longest ago")
    func oldestWindowGoes() throws {
        let paging = KafkaBrowsePaging(maximumBrowses: 2)
        for (index, tab) in ["one", "two", "three"].enumerated() {
            try Self.run(KafkaBrowsePaging.firstPage(topic: "orders", limit: 100, browse: tab), on: paging, ends: [0: Int64(index + 1)])
        }
        #expect(try Self.query(Self.page(100, of: paging, browse: "one")).start == .newest)
        #expect(try Self.query(Self.page(100, of: paging, browse: "two")).start == .tail([0: 2]))
        #expect(try Self.query(Self.page(100, of: paging, browse: "three")).start == .tail([0: 3]))
    }

    @Test("A tab's name in a statement is its id, the same on every page")
    func browseNameIsTheTab() throws {
        let id = UUID()
        let again = try #require(UUID(uuidString: id.uuidString))
        #expect(KafkaBrowsePaging.name(of: id) == id.uuidString.lowercased())
        #expect(KafkaBrowsePaging.name(of: again) == KafkaBrowsePaging.name(of: id))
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
