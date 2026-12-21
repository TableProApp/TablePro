import Foundation
import TableProKafkaCore
import TableProWireIO
import Testing

struct KafkaRecordOrderingTests {
    private static func records(_ offsets: Range<Int64>, partition: Int32, at time: Int64) throws -> [KafkaRecord] {
        let blob = offsets.reduce(into: Data()) { blob, offset in
            blob += KafkaBatchFixture.batch(
                baseOffset: offset, baseTimestamp: time + offset, payload: KafkaBatchFixture.record(value: nil)
            )
        }
        var budget = DecompressionBudget.standard
        return try KafkaRecordBatchDecoder.decode(blob: blob, partition: partition, skipAborted: true, budget: &budget).records
    }

    // What the host does: Next is on only after a full page, and it counts that page as shown.
    private static func canGoToNextPage(after page: [KafkaRecord], pageSize: Int) -> Bool {
        page.count >= pageSize
    }

    // Partition 1 holds 200 newer records behind an aborted stretch that ran page one out of its byte budget.
    @Test("Next never passes over records a page cut short did not reach")
    func incompletePageOffersNoNextPage() throws {
        let pageSize = 100
        let older = try Self.records(0 ..< 100, partition: 0, at: 0)
        let newer = try Self.records(0 ..< 200, partition: 1, at: 1_000)

        let cut = KafkaRecordOrdering.page(older, skip: 0, limit: pageSize, readsBackward: true, isIncomplete: true)
        #expect(!cut.isEmpty)
        #expect(!Self.canGoToNextPage(after: cut, pageSize: pageSize))

        let whole = older + newer
        let first = KafkaRecordOrdering.page(whole, skip: 0, limit: pageSize, readsBackward: true)
        let second = KafkaRecordOrdering.page(whole, skip: pageSize, limit: pageSize, readsBackward: true)
        #expect(Self.canGoToNextPage(after: first, pageSize: pageSize))
        #expect((second + first).map { $0.offset } == Array(0 ..< 200))
        #expect((second + first).allSatisfy { $0.partition == 1 })
    }

    @Test("A page cut short keeps its newest records, and one row leaves none")
    func incompletePageKeepsTheNewest() throws {
        let records = try Self.records(0 ..< 10, partition: 0, at: 0)
        let page = KafkaRecordOrdering.page(records, skip: 2, limit: 4, readsBackward: true, isIncomplete: true)
        #expect(page.map { $0.offset } == [5, 6, 7])
        #expect(KafkaRecordOrdering.page(records, skip: 0, limit: 1, readsBackward: true, isIncomplete: true).isEmpty)
    }

    @Test("A tail scan takes its page from the newest end, a forward one from the oldest")
    func pageEnds() throws {
        let records = try Self.records(0 ..< 10, partition: 0, at: 0)
        #expect(KafkaRecordOrdering.page(records, skip: 3, limit: 2, readsBackward: true).map { $0.offset } == [5, 6])
        #expect(KafkaRecordOrdering.page(records, skip: 3, limit: 2, readsBackward: false).map { $0.offset } == [3, 4])
    }

    private static func stamped(_ timestamps: [Int64], partition: Int32 = 0) -> [KafkaRecord] {
        timestamps.enumerated().map { offset, timestamp in
            KafkaRecord(offset: Int64(offset), timestamp: timestamp, partition: partition)
        }
    }

    // A producer may stamp its own times, so offset order and time order can disagree inside one partition. Page two
    // reads a wider tail than page one, and sorting that tail by time put page one's records back on page two.
    @Test("Pages of one tail never repeat a record when a partition's times run out of offset order")
    func pagesOfOutOfOrderTimesAreDisjoint() {
        let log = Self.stamped([3, 4, 1, 2])
        let first = KafkaRecordOrdering.page(Array(log.suffix(2)), skip: 0, limit: 2, readsBackward: true)
        let second = KafkaRecordOrdering.page(log, skip: 2, limit: 2, readsBackward: true)
        #expect(first.map(\.offset) == [2, 3])
        #expect(second.map(\.offset) == [0, 1])

        let forwardFirst = KafkaRecordOrdering.page(log, skip: 0, limit: 2, readsBackward: false)
        let forwardSecond = KafkaRecordOrdering.page(log, skip: 2, limit: 2, readsBackward: false)
        #expect(forwardFirst.map(\.offset) == [0, 1])
        #expect(forwardSecond.map(\.offset) == [2, 3])
    }

    @Test("Partitions are merged by time, each one read in offset order")
    func partitionsMergeByTime() {
        let merged = Self.stamped([1, 5], partition: 0) + Self.stamped([2, 3], partition: 1)
        let forward = KafkaRecordOrdering.page(merged, skip: 0, limit: 4, readsBackward: false)
        #expect(forward.map { [$0.partition, Int32($0.offset)] } == [[0, 0], [1, 0], [1, 1], [0, 1]])
        let backward = KafkaRecordOrdering.page(merged, skip: 1, limit: 2, readsBackward: true)
        #expect(backward.map { [$0.partition, Int32($0.offset)] } == [[1, 0], [1, 1]])
    }
}
