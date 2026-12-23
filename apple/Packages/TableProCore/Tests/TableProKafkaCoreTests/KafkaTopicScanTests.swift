import Foundation
import TableProKafkaCore
import Testing

// A partition log given by the offsets that hold a record, answered a few records at a time, the way a broker does.
private struct FakePartition {
    var records: [Int64]
    var highWatermark: Int64
    var recordsPerReply = 100

    // `nextOffset` passes over markers and compacted records up to the next one, as a decoded reply does.
    func reply(from offset: Int64, end: Int64) -> (records: [Int64], next: Int64?, bytes: Int) {
        let found = Array(records.filter { $0 >= offset }.prefix(recordsPerReply))
        guard let last = found.last else { return ([], offset, 0) }
        return (found.filter { $0 < end }, last + 1, found.count * 10)
    }
}

private func readAll(_ log: [Int32: FakePartition], starts: [Int32: Int64], ends: [Int32: Int64]) throws -> [Int32: [Int64]] {
    var scan = try KafkaTopicScan(topic: "orders", starts: starts, ends: ends)
    var read: [Int32: [Int64]] = [:]
    var replies = 0
    while let target = scan.next {
        replies += 1
        try #require(replies < 10_000)
        let partition = try #require(log[target.partition])
        let reply = partition.reply(from: target.offset, end: target.end)
        read[target.partition, default: []] += reply.records
        try scan.advance(to: reply.next, bytesRead: reply.bytes, highWatermark: partition.highWatermark)
    }
    return read
}

struct KafkaTopicScanTests {
    @Test("Every message of every partition is read once, far past a page of the newest 100")
    func readsWholeTopic() throws {
        let log: [Int32: FakePartition] = [
            0: FakePartition(records: Array(0..<1_234), highWatermark: 1_234),
            1: FakePartition(records: Array(500..<560), highWatermark: 560),
            2: FakePartition(records: [], highWatermark: 40),
        ]
        let read = try readAll(log, starts: [0: 0, 1: 500, 2: 40], ends: [0: 1_234, 1: 560, 2: 40])

        #expect(read[0] == Array(0..<1_234))
        #expect(read[1] == Array(500..<560))
        #expect(read[2] == nil)
    }

    @Test("Partitions are read one after another, in order")
    func partitionOrder() throws {
        var scan = try KafkaTopicScan(topic: "orders", starts: [2: 0, 0: 0, 1: 0], ends: [0: 1, 1: 1, 2: 1])
        var order: [Int32] = []
        while let target = scan.next {
            order.append(target.partition)
            try scan.advance(to: 1, bytesRead: 10, highWatermark: 1)
        }
        #expect(order == [0, 1, 2])
    }

    @Test("Messages produced after the scan was planned are left out, so a busy topic ends")
    func stopsAtThePlannedEnd() throws {
        let log: [Int32: FakePartition] = [0: FakePartition(records: Array(0..<1_000), highWatermark: 1_000)]

        #expect(try readAll(log, starts: [0: 0], ends: [0: 250])[0] == Array(0..<250))
    }

    @Test("Offsets that hold no message, inside the log or at its end, do not stop the scan")
    func gapsArePassedOver() throws {
        let sparse = stride(from: Int64(0), to: 900, by: 7).map { $0 }
        let log: [Int32: FakePartition] = [
            // Compaction removed everything after the last of these.
            0: FakePartition(records: sparse, highWatermark: 1_000),
            1: FakePartition(records: [3], highWatermark: 4),
        ]
        let read = try readAll(log, starts: [0: 0, 1: 0], ends: [0: 1_000, 1: 4])

        #expect(read[0] == sparse)
        #expect(read[1] == [3])
    }

    @Test("A partition that cannot be read to its end is an error, never a shorter export", arguments: [
        (bytes: 0, highWatermark: Int64(5)), (bytes: 40, highWatermark: 10),
    ])
    func noProgressIsAnError(bytes: Int, highWatermark: Int64) throws {
        var scan = try KafkaTopicScan(topic: "orders", starts: [0: 5], ends: [0: 10])

        #expect(throws: KafkaError.self) {
            try scan.advance(to: 5, bytesRead: bytes, highWatermark: highWatermark)
        }
    }

    @Test("A partition whose start lies at or past its end is not read")
    func startPastTheEndReadsNothing() throws {
        var scan = try KafkaTopicScan(topic: "orders", starts: [0: 110, 1: 1_000, 2: 7], ends: [0: 100, 1: 1_005, 2: 7])

        #expect(scan.next?.partition == 1)
        #expect(scan.next?.offset == 1_000)
        try scan.advance(to: 1_005, bytesRead: 10, highWatermark: 1_005)
        #expect(scan.next == nil)
    }

    @Test("A partition with no known end is an error")
    func missingEndIsAnError() {
        #expect(throws: KafkaError.self) { try KafkaTopicScan(topic: "orders", starts: [0: 0, 1: 0], ends: [0: 4]) }
    }

    @Test("Messages retention removes during the scan are skipped, and only those")
    func expiredMessagesAreSkipped() throws {
        var scan = try KafkaTopicScan(topic: "orders", starts: [0: 10, 1: 10], ends: [0: 20, 1: 20])

        let skippedNothing = scan.skipExpired(to: 10)
        #expect(!skippedNothing)
        #expect(scan.next?.offset == 10)
        let skippedSome = scan.skipExpired(to: 15)
        #expect(skippedSome)
        #expect(scan.next?.offset == 15)
        let skippedAll = scan.skipExpired(to: 30)
        #expect(skippedAll)
        #expect(scan.next?.partition == 1)
        #expect(scan.next?.offset == 10)
    }
}
