import Foundation
import TableProKafkaCore
import Testing

private func record(_ partition: Int32, _ offset: Int64, bytes: Int, at timestamp: Int64? = nil) -> KafkaRecord {
    KafkaRecord(offset: offset, timestamp: timestamp ?? offset, value: Data(count: bytes), partition: partition)
}

// The rows a host keeps of `page`: every row until their bytes pass the limit, the row that crossed it included.
private func kept(_ page: [KafkaRecord], byteLimit: Int) -> [KafkaRecord] {
    var bytes = 0
    var rows: [KafkaRecord] = []
    for record in page {
        rows.append(record)
        bytes += record.leastRowBytes
        if bytes > byteLimit { break }
    }
    return rows
}

struct KafkaPageReachTests {
    @Test("A partition holds the skipped records, then records until their bytes pass the limit")
    func reachCountsPastTheSkip() {
        let reach = KafkaPageReach(skip: 2, byteLimit: 10)
        #expect(reach.reach([100, 100, 4, 4]) == nil)
        #expect(reach.reach([100, 100, 4, 4, 4]) == 5)
        #expect(reach.reach([0, 0, 11, 1]) == 3)
        #expect(KafkaPageReach(skip: 0, byteLimit: 0).reach([1]) == 1)
    }

    @Test("What a partition already holds leaves the rest of the reach for the records after it")
    func reachAfterWhatIsHeld() {
        let reach = KafkaPageReach(skip: 2, byteLimit: 10)
        #expect(reach.after([1]) == KafkaPageReach(skip: 1, byteLimit: 10))
        #expect(reach.after([1, 1, 6]) == KafkaPageReach(skip: 0, byteLimit: 4))
        #expect(reach.after([1, 1, 11]) == nil)

        let sizes = [3, 3, 3, 3, 3, 3, 3]
        for split in 0 ... 4 {
            let rest = reach.after(sizes.prefix(split))
            #expect(rest.flatMap { $0.reach(sizes.dropFirst(split)) }.map { $0 + split } == reach.reach(sizes))
        }
    }

    @Test("Every record's key, value and headers count toward its row")
    func rowBytesFloor() {
        let held = KafkaRecord(
            offset: 0,
            timestamp: 0,
            key: Data(count: 3),
            value: Data(count: 5),
            headers: [KafkaRecordHeader(key: "trace", value: Data(count: 2)), KafkaRecordHeader(key: "id", value: nil)],
            partition: 0
        )
        #expect(held.leastRowBytes == 3 + 5 + 5 + 2 + 2)
        #expect(KafkaRecord(offset: 0, timestamp: 0, partition: 0).leastRowBytes == 0)
    }

    // Each partition is cut to its reach, then merged: the rows a host keeps are the same as from the whole read.
    @Test("A page merged from partitions cut to their reach keeps the rows the whole page would")
    func cutPartitionsKeepTheSameRows() {
        let partitions: [[KafkaRecord]] = [
            (0 ..< 40).map { record(0, Int64($0), bytes: 7, at: Int64($0) * 3) },
            (0 ..< 40).map { record(1, Int64($0), bytes: 30, at: Int64($0) * 5) },
            (0 ..< 40).map { record(2, Int64($0), bytes: 1, at: Int64($0) * 2 + 1) },
        ]
        for byteLimit in [0, 10, 64, 200] {
            for skip in [0, 5, 17] {
                for readsBackward in [false, true] {
                    let reach = KafkaPageReach(skip: skip, byteLimit: byteLimit)
                    let cut = partitions.flatMap { records -> [KafkaRecord] in
                        let inReadOrder = readsBackward ? records.reversed() : records
                        let count = reach.reach(inReadOrder.map(\.leastRowBytes)) ?? records.count
                        return readsBackward ? Array(records.suffix(count)) : Array(records.prefix(count))
                    }
                    let whole = KafkaRecordOrdering.page(
                        partitions.flatMap { $0 }, skip: skip, limit: 30, readsBackward: readsBackward, inReadOrder: true
                    )
                    let fromCut = KafkaRecordOrdering.page(cut, skip: skip, limit: 30, readsBackward: readsBackward, inReadOrder: true)
                    #expect(
                        kept(fromCut, byteLimit: byteLimit).map { [$0.partition, Int32($0.offset)] }
                            == kept(whole, byteLimit: byteLimit).map { [$0.partition, Int32($0.offset)] }
                    )
                }
            }
        }
    }

    @Test("A page read back from the end comes oldest first, or newest first in read order")
    func readOrder() {
        let records = (0 ..< 5).map { record(0, Int64($0), bytes: 1) }
        let shown = KafkaRecordOrdering.page(records, skip: 1, limit: 2, readsBackward: true)
        let read = KafkaRecordOrdering.page(records, skip: 1, limit: 2, readsBackward: true, inReadOrder: true)
        #expect(shown.map(\.offset) == [2, 3])
        #expect(read.map(\.offset) == [3, 2])
        #expect(KafkaRecordOrdering.page(records, skip: 1, limit: 2, readsBackward: false, inReadOrder: true).map(\.offset) == [1, 2])
    }

    @Test("A tail walk the page reaches no further down stops with the newest records it needs")
    func walkFinishes() {
        var walk = KafkaTailWalk<Int64>(wanted: 10, end: 100, firstStart: 90, floor: 0)
        walk.absorb([96, 97, 98, 99])
        #expect(walk.nextRange != nil)
        walk.finish(keepingNewest: 3)
        #expect(walk.records == [97, 98, 99])
        #expect(walk.nextRange == nil)
    }
}
