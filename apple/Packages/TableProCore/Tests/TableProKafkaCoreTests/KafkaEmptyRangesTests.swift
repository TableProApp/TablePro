import Foundation
import TableProKafkaCore
import Testing

private func topicId(_ byte: UInt8) -> KafkaUUID {
    KafkaUUID(bytes: [UInt8](repeating: byte, count: 16))
}

private func bounds(_ ranges: KafkaEmptyRanges) -> [[Int64]] {
    ranges.ranges.map { [$0.start, $0.end] }
}

private func hasScan(_ visit: KafkaEmptyRangeMemory.Visit, in partition: Int32 = 0, for key: KafkaTailScanKey) -> Bool {
    visit.interruptedScan(in: partition, for: key) != nil
}

private func known(_ ranges: [(Int64, Int64)]) -> KafkaEmptyRanges {
    var known = KafkaEmptyRanges()
    for (start, end) in ranges {
        known.insert(KafkaEmptyRange(start: start, end: end, bytes: 1))
    }
    return known
}

struct KafkaEmptyRangesTests {
    @Test("Ranges that touch or overlap become one, whichever came first")
    func mergesTouchingRanges() {
        #expect(bounds(known([(10, 20), (30, 40)])) == [[10, 20], [30, 40]])
        #expect(bounds(known([(30, 40), (10, 20), (20, 30)])) == [[10, 40]])
        #expect(bounds(known([(10, 25), (20, 30)])) == [[10, 30]])
        #expect(bounds(known([(10, 30), (15, 20)])) == [[10, 30]])
        #expect(bounds(known([(10, 10), (12, 11)])).isEmpty)
    }

    @Test("A merged range adds up what reading its parts cost, and one read twice is not counted twice")
    func mergedCost() {
        var ranges = KafkaEmptyRanges()
        ranges.insert(KafkaEmptyRange(start: 0, end: 10, bytes: 3))
        ranges.insert(KafkaEmptyRange(start: 10, end: 20, bytes: 4))
        ranges.insert(KafkaEmptyRange(start: 5, end: 15, bytes: 4))
        #expect(ranges.ranges == [KafkaEmptyRange(start: 0, end: 20, bytes: 7)])
    }

    @Test("Ranges below the earliest offset go, and one it falls in loses that part")
    func earliestOffsetTrims() {
        var ranges = known([(10, 20), (30, 40), (50, 60)])
        ranges.keep(from: 35)
        #expect(bounds(ranges) == [[35, 40], [50, 60]])
        ranges.keep(from: 60)
        #expect(ranges.ranges.isEmpty)
    }

    @Test("A log that now ends below a range it once held keeps nothing")
    func shorterLogKeepsNothing() {
        var ranges = known([(10, 20), (30, 40)])
        ranges.keep(from: 0, latest: 40)
        #expect(bounds(ranges) == [[10, 20], [30, 40]])
        ranges.keep(from: 0, latest: 39)
        #expect(ranges.ranges.isEmpty)
    }

    @Test("A read ends below a known range and starts above one")
    func boundsOfARead() {
        let ranges = known([(10, 20), (30, 40)])
        #expect(ranges.skipping(below: 40) == 30)
        #expect(ranges.skipping(below: 35) == 30)
        #expect(ranges.skipping(below: 30) == 30)
        #expect(ranges.skipping(below: 41) == 41)
        #expect(ranges.raising(5, below: 30) == 20)
        #expect(ranges.raising(25, below: 30) == 25)
        #expect(ranges.raising(0, below: 10) == 0)
    }
}

struct KafkaEmptyRunTrackerTests {
    @Test("Replies with no record join up to the first record and from the last one on")
    func runsReachTheRecordsAroundThem() {
        var tracker = KafkaEmptyRunTracker()
        tracker.follow(from: 0, records: (0, 4), next: 10, bytes: 7, lastStableOffset: 100)
        tracker.follow(from: 10, records: nil, next: 20, bytes: 5, lastStableOffset: 100)
        tracker.follow(from: 20, records: nil, next: 30, bytes: 6, lastStableOffset: 100)
        tracker.follow(from: 30, records: (33, 33), next: 34, bytes: 7, lastStableOffset: 100)
        tracker.close()
        #expect(tracker.runs == [KafkaEmptyRange(start: 5, end: 33, bytes: 11)])
    }

    @Test("Only offsets below the last stable offset are empty")
    func openTransactionIsNotEmpty() {
        var tracker = KafkaEmptyRunTracker()
        tracker.follow(from: 0, records: nil, next: 10, bytes: 5, lastStableOffset: 8)
        tracker.follow(from: 10, records: nil, next: 20, bytes: 5, lastStableOffset: 8)
        tracker.close()
        #expect(tracker.runs == [KafkaEmptyRange(start: 0, end: 8, bytes: 5)])
    }

    @Test("A broker that names no last stable offset leaves nothing to remember")
    func unknownStableOffset() {
        var tracker = KafkaEmptyRunTracker()
        tracker.follow(from: 0, records: nil, next: 10, bytes: 5, lastStableOffset: nil)
        tracker.close()
        #expect(tracker.runs.isEmpty)
    }

    @Test("A marker beside the records of one reply is not worth remembering, nor is a reply that moved nothing on")
    func edgesAloneAreNotRuns() {
        var tracker = KafkaEmptyRunTracker()
        tracker.follow(from: 0, records: (1, 8), next: 10, bytes: 5, lastStableOffset: 100)
        tracker.follow(from: 10, records: nil, next: nil, bytes: 0, lastStableOffset: 100)
        tracker.close()
        #expect(tracker.runs.isEmpty)
    }
}

struct KafkaEmptyRangeMemoryTests {
    private static let run = KafkaEmptyRange(start: 10, end: 20, bytes: 5)

    private static func filled() -> KafkaEmptyRangeMemory {
        let memory = KafkaEmptyRangeMemory()
        let visit = memory.visit(topic: "orders", id: topicId(1), epochs: [0: 1], earliest: [0: 0])
        memory.remember([run], in: 0, during: visit, readAt: 1)
        return memory
    }

    private static func walk(_ offsets: [Int64]) -> KafkaTailWalk<KafkaRecord> {
        var walk = KafkaTailWalk<KafkaRecord>(wanted: 10, end: 100, firstStart: 90, floor: 0)
        walk.absorb(offsets.map { KafkaRecord(offset: $0, timestamp: $0, partition: 0) })
        return walk
    }

    @Test("The next visit knows what the last one read, partition by partition")
    func laterVisitKnows() {
        let memory = Self.filled()
        let visit = memory.visit(
            topic: "orders", id: topicId(1), epochs: [0: 1, 1: 1], earliest: [0: 0, 1: 0], latest: [0: 20, 1: 5]
        )
        #expect(visit.ranges(in: 0).ranges == [Self.run])
        #expect(visit.ranges(in: 1).ranges.isEmpty)
    }

    @Test("A recreated topic, a deleted one and a closed connection are forgotten")
    func forgets() {
        let recreated = Self.filled()
        #expect(recreated.visit(topic: "orders", id: topicId(2), epochs: [0: 1], earliest: [0: 0]).ranges(in: 0).ranges.isEmpty)
        #expect(recreated.rangeCount == 0)

        let deleted = Self.filled()
        deleted.forget(topic: "orders")
        #expect(deleted.rangeCount == 0)

        let closed = Self.filled()
        closed.clear()
        #expect(closed.rangeCount == 0)
    }

    @Test("What the earliest offset has passed is forgotten")
    func earliestOffsetPassesTheRange() {
        let memory = Self.filled()
        _ = memory.visit(topic: "orders", id: topicId(1), epochs: [0: 1], earliest: [0: 20])
        #expect(memory.rangeCount == 0)
    }

    @Test("A read still running when the connection closed or the topic was recreated leaves nothing behind")
    func lateAnswersAreIgnored() {
        let closed = KafkaEmptyRangeMemory()
        let beforeClose = closed.visit(topic: "orders", id: topicId(1), epochs: [0: 1], earliest: [0: 0])
        closed.clear()
        closed.remember([Self.run], in: 0, during: beforeClose, readAt: 1)
        #expect(closed.rangeCount == 0)

        let recreated = KafkaEmptyRangeMemory()
        let old = recreated.visit(topic: "orders", id: topicId(1), epochs: [0: 1], earliest: [0: 0])
        let new = recreated.visit(topic: "orders", id: topicId(2), epochs: [0: 1], earliest: [0: 0])
        recreated.remember([KafkaEmptyRange(start: 0, end: 5, bytes: 1)], in: 0, during: new, readAt: 1)
        recreated.remember([Self.run], in: 0, during: old, readAt: 1)
        let visit = recreated.visit(topic: "orders", id: topicId(2), epochs: [0: 1], earliest: [0: 0])
        #expect(bounds(visit.ranges(in: 0)) == [[0, 5]])
    }

    @Test("A partition whose leader changed is read afresh, and the others are still known")
    func newLeaderEpochForgetsItsPartition() {
        let memory = KafkaEmptyRangeMemory()
        let visit = memory.visit(topic: "orders", id: topicId(1), epochs: [0: 4, 1: 4], earliest: [0: 0, 1: 0])
        memory.remember([Self.run], in: 0, during: visit, readAt: 4)
        memory.remember([Self.run], in: 1, during: visit, readAt: 4)

        let after = memory.visit(
            topic: "orders", id: topicId(1), epochs: [0: 5, 1: 4], earliest: [0: 0, 1: 0], latest: [0: 200, 1: 200]
        )
        #expect(after.ranges(in: 0).ranges.isEmpty)
        #expect(after.ranges(in: 1).ranges == [Self.run])
    }

    @Test("A read of the leader before leaves nothing a later visit uses")
    func lateReadOfTheOldLeaderIsIgnored() {
        let earliest: [Int32: Int64] = [0: 0]
        let newer = KafkaEmptyRange(start: 30, end: 40, bytes: 1)
        for remembersNewer in [true, false] {
            let memory = KafkaEmptyRangeMemory()
            let old = memory.visit(topic: "orders", id: topicId(1), epochs: [0: 4], earliest: earliest)
            let new = memory.visit(topic: "orders", id: topicId(1), epochs: [0: 5], earliest: earliest)
            if remembersNewer { memory.remember([newer], in: 0, during: new, readAt: 5) }
            memory.remember([Self.run], in: 0, during: old, readAt: 4)

            let visit = memory.visit(topic: "orders", id: topicId(1), epochs: [0: 5], earliest: earliest)
            #expect(visit.ranges(in: 0).ranges == (remembersNewer ? [newer] : []))
        }
    }

    // A visit trusts its metadata's epoch only as far as the reads it makes are pinned to it and the broker takes them.
    @Test("Only a read pinned to the leader epoch the visit started with is remembered")
    func onlyAPinnedReadTeaches() {
        let memory = KafkaEmptyRangeMemory()
        let visit = memory.visit(topic: "orders", id: topicId(1), epochs: [0: 4], earliest: [0: 0])
        memory.remember([Self.run], in: 0, during: visit, readAt: nil)
        memory.remember([Self.run], in: 0, during: visit, readAt: 5)
        #expect(memory.rangeCount == 0)
        memory.remember([Self.run], in: 0, during: visit, readAt: 4)
        #expect(memory.rangeCount == 1)
    }

    @Test("A partition the metadata names no leader epoch for is never remembered, and forgets what it knew")
    func partitionWithoutAnEpoch() {
        let memory = Self.filled()
        let visit = memory.visit(topic: "orders", id: topicId(1), epochs: [:], earliest: [0: 0])
        #expect(visit.ranges(in: 0).ranges.isEmpty)
        memory.remember([Self.run], in: 0, during: visit, readAt: nil)
        #expect(memory.rangeCount == 0)
    }

    @Test("A topic whose broker gives it no id is never remembered")
    func topicWithoutAnId() {
        let memory = KafkaEmptyRangeMemory()
        let visit = memory.visit(topic: "orders", id: .zero, epochs: [0: 1], earliest: [0: 0])
        memory.remember([Self.run], in: 0, during: visit, readAt: 1)
        #expect(memory.rangeCount == 0)
    }

    @Test("Past its limit the memory lets go of the ranges that were cheapest to read, across topics")
    func staysWithinItsLimit() {
        let memory = KafkaEmptyRangeMemory(maximumRanges: 3)
        for (topic, costs) in [("orders", [9, 1, 8]), ("events", [2, 7])] {
            let visit = memory.visit(topic: topic, id: topicId(1), epochs: [0: 1], earliest: [0: 0])
            let runs = costs.enumerated().map { index, cost in
                KafkaEmptyRange(start: Int64(index) * 10, end: Int64(index) * 10 + 5, bytes: cost)
            }
            memory.remember(runs, in: 0, during: visit, readAt: 1)
        }
        #expect(memory.rangeCount == 3)
        let orders = memory.visit(topic: "orders", id: topicId(1), epochs: [0: 1], earliest: [0: 0])
        #expect(bounds(orders.ranges(in: 0)) == [[0, 5], [20, 25]])
        let events = memory.visit(topic: "events", id: topicId(1), epochs: [0: 1], earliest: [0: 0])
        #expect(bounds(events.ranges(in: 0)) == [[10, 15]])
    }

    @Test("An interrupted scan is handed back for the same window only, and let go once a read finishes it")
    func interruptedScanForTheSameWindow() {
        let memory = KafkaEmptyRangeMemory()
        let key = KafkaTailScanKey(end: 100, floor: 0, wanted: 10)
        let visit = memory.visit(topic: "orders", id: topicId(1), epochs: [0: 1], earliest: [0: 0])
        memory.keep(interrupted: Self.walk([95, 97]), for: key, in: 0, during: visit, readAt: 1)
        #expect(memory.scanCount == 1)

        let again = memory.visit(topic: "orders", id: topicId(1), epochs: [0: 1], earliest: [0: 0], latest: [0: 100])
        #expect(again.interruptedScan(in: 0, for: key)?.records.map(\.offset) == [95, 97])
        #expect(!hasScan(again, for: KafkaTailScanKey(end: 120, floor: 0, wanted: 10)))
        #expect(!hasScan(again, for: KafkaTailScanKey(end: 100, floor: 0, wanted: 20)))

        memory.keep(interrupted: nil, for: key, in: 0, during: again, readAt: 1)
        #expect(memory.scanCount == 0)
    }

    @Test("An interrupted scan goes when the leader, the topic or the earliest offset changes, or the read was not pinned")
    func interruptedScanGoesWithItsLog() {
        let key = KafkaTailScanKey(end: 100, floor: 0, wanted: 10)
        func kept(readAt epoch: Int32? = 1) -> KafkaEmptyRangeMemory {
            let memory = KafkaEmptyRangeMemory()
            let visit = memory.visit(topic: "orders", id: topicId(1), epochs: [0: 1], earliest: [0: 0])
            memory.keep(interrupted: Self.walk([95]), for: key, in: 0, during: visit, readAt: epoch)
            return memory
        }
        #expect(kept(readAt: nil).scanCount == 0)
        #expect(kept(readAt: 2).scanCount == 0)

        let newLeader = kept()
        #expect(!hasScan(newLeader.visit(topic: "orders", id: topicId(1), epochs: [0: 2], earliest: [0: 0]), for: key))
        let recreated = kept()
        #expect(!hasScan(recreated.visit(topic: "orders", id: topicId(2), epochs: [0: 1], earliest: [0: 0]), for: key))
        let trimmed = kept()
        _ = trimmed.visit(topic: "orders", id: topicId(1), epochs: [0: 1], earliest: [0: 5])
        #expect(trimmed.scanCount == 0)
        let shorter = kept()
        _ = shorter.visit(topic: "orders", id: topicId(1), epochs: [0: 1], earliest: [0: 0], latest: [0: 90])
        #expect(shorter.scanCount == 0)
    }

    @Test("Past its limit the memory lets go of the oldest interrupted scans")
    func scansStayWithinTheirLimit() {
        let memory = KafkaEmptyRangeMemory(maximumScans: 2)
        let key = KafkaTailScanKey(end: 100, floor: 0, wanted: 10)
        let visit = memory.visit(topic: "orders", id: topicId(1), epochs: [0: 1, 1: 1, 2: 1], earliest: [0: 0, 1: 0, 2: 0])
        for partition in Int32(0) ..< 3 {
            memory.keep(interrupted: Self.walk([95]), for: key, in: partition, during: visit, readAt: 1)
        }
        #expect(memory.scanCount == 2)
        let later = memory.visit(topic: "orders", id: topicId(1), epochs: [0: 1, 1: 1, 2: 1], earliest: [0: 0, 1: 0, 2: 0])
        #expect(!hasScan(later, for: key))
        #expect(hasScan(later, in: 2, for: key))
    }
}

// A partition whose replies each cover `replyWidth` offsets and weigh `weight` bytes per offset, read as the browse
// engine reads it: the page's own range has no byte budget, every later range and a scan taken up again share one.
private struct AbortedStretchLog {
    let records: [Int64]
    let latest: Int64
    let stable: Int64
    let byteBudget: Int
    var weight: (Int64) -> Int = { _ in 1 }
    let replyWidth: Int64 = 50

    struct Page {
        var records: [Int64] = []
        var bytesRead = 0
        var isCutShort = false
    }

    // `pinned` false is a broker that takes no leader epoch on a fetch; `opensWindow` a browse's page one at new ends.
    func page(
        wanted: Int,
        remembering memory: KafkaEmptyRangeMemory,
        id: KafkaUUID = topicId(1),
        browse: String? = nil,
        pinned: Bool = true,
        opensWindow: Bool = false
    ) -> Page {
        let readAt: Int32? = pinned ? 1 : nil
        let visit = memory.visit(
            topic: "orders", id: id, epochs: [0: 1], earliest: [0: 0], latest: [0: latest], browse: browse, opensWindow: opensWindow
        )
        let key = KafkaTailScanKey(end: latest, floor: 0, wanted: wanted)
        let resumed = visit.interruptedScan(in: 0, for: key)
        var walk = resumed ?? KafkaTailWalk<KafkaRecord>(
            wanted: wanted,
            end: latest,
            firstStart: KafkaOffsetMath.stepBack(from: latest, by: Int64(wanted), floor: 0),
            floor: 0,
            knownEmpty: visit.ranges(in: 0)
        )
        var page = Page()
        var budget: Int? = resumed == nil ? nil : byteBudget
        while let range = walk.nextRange {
            var tracker = KafkaEmptyRunTracker()
            var offset = range.start
            var read = 0
            var found: [KafkaRecord] = []
            var isStopped = false
            while offset < min(range.end, stable) {
                let next = min(offset + replyWidth, stable)
                let held = records.filter { $0 >= offset && $0 < next }
                let cost = (offset ..< next).reduce(0) { $0 + weight($1) }
                read += cost
                tracker.follow(
                    from: offset,
                    records: held.first.flatMap { first in held.last.map { (first, $0) } },
                    next: next,
                    bytes: cost,
                    lastStableOffset: stable
                )
                found = Array((found + held.filter { $0 < range.end }.map { KafkaRecord(offset: $0, timestamp: $0, partition: 0) })
                    .suffix(walk.needed))
                offset = next
                if let budget, read > budget {
                    isStopped = true
                    break
                }
            }
            tracker.close()
            memory.remember(tracker.runs, in: 0, during: visit, readAt: readAt)
            page.bytesRead += read
            if isStopped {
                walk.interrupt(continuingAt: offset, holding: found)
                break
            }
            budget = budget.map { $0 - read } ?? byteBudget
            walk.absorb(found)
        }
        page.isCutShort = walk.nextRange != nil
        memory.keep(interrupted: page.isCutShort ? walk : nil, for: key, in: 0, during: visit, readAt: readAt)
        page.records = walk.records.map(\.offset)
        return page
    }
}

struct KafkaAbortedStretchTests {
    private static let wanted = 10

    @Test("Paging again gets past a run of aborted data that costs more than one page may read")
    func laterPagesGetPastTheStretch() {
        let log = AbortedStretchLog(records: Array(0 ..< 1_000), latest: 10_000, stable: 10_000, byteBudget: 2_000)
        let memory = KafkaEmptyRangeMemory()

        let first = log.page(wanted: Self.wanted, remembering: memory)
        #expect(first.isCutShort)
        #expect(first.records.isEmpty)

        var pages = 1
        var page = first
        while page.isCutShort, pages < 20 {
            page = log.page(wanted: Self.wanted, remembering: memory)
            pages += 1
        }
        #expect(page.records == Array(990 ..< 1_000))
        #expect(pages > 2)
        #expect(memory.rangeCount == 1)

        let again = log.page(wanted: Self.wanted, remembering: memory)
        #expect(again.records == page.records)
        #expect(again.bytesRead <= 100)
    }

    // Brokers before 2.8 send no topic id, and one that takes no pin reads unpinned: a browse keeps its own progress.
    @Test("A browse gets past the stretch on a broker with no topic id or no pin, and a read outside it does not")
    func browseGetsPastWithoutTopicIds() {
        let log = AbortedStretchLog(records: Array(0 ..< 1_000), latest: 10_000, stable: 10_000, byteBudget: 2_000)
        for pinned in [true, false] {
            let memory = KafkaEmptyRangeMemory()
            var page = log.page(wanted: Self.wanted, remembering: memory, id: .zero, browse: "tab", pinned: pinned, opensWindow: true)
            #expect(page.isCutShort)
            var pages = 1
            while page.isCutShort, pages < 20 {
                page = log.page(wanted: Self.wanted, remembering: memory, id: .zero, browse: "tab", pinned: pinned)
                pages += 1
            }
            #expect(page.records == Array(990 ..< 1_000))
            #expect(pages > 2)

            let outside = log.page(wanted: Self.wanted, remembering: memory, id: .zero, pinned: pinned)
            #expect(outside.isCutShort)
            #expect(outside.records.isEmpty)
            let otherTab = log.page(wanted: Self.wanted, remembering: memory, id: .zero, browse: "other", pinned: pinned)
            #expect(otherTab.isCutShort)
        }
    }

    @Test("Without a topic id a browse's progress lasts until its page one opens a new window; with one it carries on")
    func newWindowForgetsProgressWithoutAnId() {
        let log = AbortedStretchLog(records: Array(0 ..< 1_000), latest: 10_000, stable: 10_000, byteBudget: 2_000)
        for (id, carriesOn) in [(KafkaUUID.zero, false), (topicId(1), true)] {
            let memory = KafkaEmptyRangeMemory()
            var page = log.page(wanted: Self.wanted, remembering: memory, id: id, browse: "tab", opensWindow: true)
            for _ in 0 ..< 20 where page.isCutShort {
                page = log.page(wanted: Self.wanted, remembering: memory, id: id, browse: "tab")
            }
            #expect(!page.isCutShort)
            let reopened = log.page(wanted: Self.wanted, remembering: memory, id: id, browse: "tab", opensWindow: true)
            #expect(reopened.isCutShort != carriesOn)
        }
    }

    @Test("A browse lets go of an unpinned partition once the metadata names another leader epoch")
    func browseForgetsAfterLeaderChange() {
        let memory = KafkaEmptyRangeMemory()
        let visit = memory.visit(topic: "orders", id: .zero, epochs: [0: 4], earliest: [0: 0], browse: "tab")
        memory.remember([KafkaEmptyRange(start: 10, end: 20, bytes: 5)], in: 0, during: visit, readAt: nil)
        memory.remember([KafkaEmptyRange(start: 30, end: 40, bytes: 5)], in: 0, during: visit, readAt: 3)
        #expect(memory.rangeCount == 1)
        #expect(memory.visit(topic: "orders", id: .zero, epochs: [0: 4], earliest: [0: 0], browse: "tab").ranges(in: 0).ranges.count == 1)
        #expect(memory.visit(topic: "orders", id: .zero, epochs: [0: 5], earliest: [0: 0], browse: "tab").ranges(in: 0).ranges.isEmpty)
        #expect(memory.rangeCount == 0)
    }

    @Test("With nothing remembered every page stops at the same place")
    func withoutMemoryThePageNeverMoves() {
        let log = AbortedStretchLog(records: Array(0 ..< 1_000), latest: 10_000, stable: 10_000, byteBudget: 2_000)
        for _ in 0 ..< 20 {
            let page = log.page(wanted: Self.wanted, remembering: KafkaEmptyRangeMemory())
            #expect(page.isCutShort)
            #expect(page.records.isEmpty)
        }
    }

    @Test("Records between two aborted runs are not skipped")
    func recordsBetweenRunsAreRead() {
        let records = Array(Int64(0) ..< 100) + [4_000, 6_500]
        let log = AbortedStretchLog(records: records, latest: 10_000, stable: 10_000, byteBudget: 2_000)
        let memory = KafkaEmptyRangeMemory()
        var page = log.page(wanted: Self.wanted, remembering: memory)
        for _ in 0 ..< 20 where page.isCutShort {
            page = log.page(wanted: Self.wanted, remembering: memory)
        }
        #expect(page.records == Array(92 ..< 100) + [4_000, 6_500])
    }

    @Test("Records an open transaction held back are read once it commits")
    func committedTransactionIsRead() {
        let memory = KafkaEmptyRangeMemory()
        let open = AbortedStretchLog(records: [], latest: 1_000, stable: 600, byteBudget: 10_000)
        #expect(open.page(wanted: Self.wanted, remembering: memory).records.isEmpty)

        let committed = AbortedStretchLog(
            records: Array(600 ..< 1_000), latest: 1_000, stable: 1_000, byteBudget: 10_000
        )
        #expect(committed.page(wanted: Self.wanted, remembering: memory).records == Array(990 ..< 1_000))
    }

    // Page one reads the aborted run inside its own range; page two steps over it and must not read further down
    // in its place, where heavy records would spend the budget the page has left.
    @Test("A remembered run leaves the next page reading no more than the first did")
    func rememberedRunDoesNotWidenTheNextPage() {
        let heavy: (Int64) -> Int = { offset in offset < 400 || (1_000 ..< 1_299).contains(offset) ? 900 : 1 }
        var log = AbortedStretchLog(
            records: Array(0 ..< 1_000) + Array(1_300 ..< 2_000),
            latest: 2_000,
            stable: 2_000,
            byteBudget: 262_144
        )
        log.weight = heavy
        let memory = KafkaEmptyRangeMemory()

        let first = log.page(wanted: 1_000, remembering: memory)
        #expect(!first.isCutShort)
        #expect(memory.rangeCount == 1)

        let second = log.page(wanted: 1_000, remembering: memory)
        #expect(!second.isCutShort)
        #expect(second.records == first.records)
        #expect(second.records == Array(700 ..< 1_000) + Array(1_300 ..< 2_000))
    }

    // Every reply holds a record, so no run is ever found empty: only taking the read up where it stopped moves on.
    @Test("Reading again goes on where the read limit stopped when aborted batches sit between visible ones")
    func interleavedAbortsAreReadInSteps() {
        let visible = stride(from: Int64(1), to: 2_000, by: 2).map { $0 }
        var log = AbortedStretchLog(records: visible, latest: 2_000, stable: 2_000, byteBudget: 100_000)
        log.weight = { $0.isMultiple(of: 2) ? 1_000 : 1 }

        let memory = KafkaEmptyRangeMemory()
        var page = log.page(wanted: 1_000, remembering: memory)
        #expect(page.isCutShort)
        var pages = 1
        while page.isCutShort, pages < 20 {
            page = log.page(wanted: 1_000, remembering: memory)
            pages += 1
        }
        #expect(!page.isCutShort)
        #expect(page.records == visible)
        #expect(memory.rangeCount == 0)
        #expect(memory.scanCount == 0)

        for _ in 0 ..< 5 {
            #expect(log.page(wanted: 1_000, remembering: KafkaEmptyRangeMemory()).isCutShort)
        }
    }

    @Test("A read taken up again starts afresh once the topic's end moves")
    func newEndStartsAfresh() {
        let memory = KafkaEmptyRangeMemory()
        let visible = stride(from: Int64(1), to: 2_000, by: 2).map { $0 }
        var log = AbortedStretchLog(records: visible, latest: 2_000, stable: 2_000, byteBudget: 100_000)
        log.weight = { $0.isMultiple(of: 2) ? 1_000 : 1 }
        #expect(log.page(wanted: 1_000, remembering: memory).isCutShort)
        #expect(memory.scanCount == 1)

        var moved = AbortedStretchLog(records: visible + [2_001], latest: 2_002, stable: 2_002, byteBudget: 100_000)
        moved.weight = log.weight
        let page = moved.page(wanted: 1_000, remembering: memory)
        #expect(page.isCutShort)
        #expect(page.records == Array(visible.suffix(499)) + [2_001])
        #expect(memory.scanCount == 1)
    }

    @Test("A recreated topic is read from its own end")
    func recreatedTopicIsReadAfresh() {
        let memory = KafkaEmptyRangeMemory()
        let old = AbortedStretchLog(records: [], latest: 1_000, stable: 1_000, byteBudget: 10_000)
        _ = old.page(wanted: Self.wanted, remembering: memory)
        #expect(memory.rangeCount == 1)

        let new = AbortedStretchLog(records: Array(0 ..< 1_000), latest: 1_000, stable: 1_000, byteBudget: 10_000)
        #expect(new.page(wanted: Self.wanted, remembering: memory, id: topicId(2)).records == Array(990 ..< 1_000))
    }
}
