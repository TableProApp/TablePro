import Foundation
import TableProKafkaCore
import Testing

// A read pinned to the leader epoch its metadata named is refused by a broker that moved on, rather than answered from
// a log the new leader may have cut back.
struct KafkaLeaderEpochTests {
    private static let pinned = [
        KafkaFetchTarget(partition: 0, startOffset: 10, leaderEpoch: 7),
        KafkaFetchTarget(partition: 3, startOffset: 20),
    ]

    private static func fetch(version: Int16, flexible: Bool) -> [UInt8] {
        var writer = KafkaProtocolWriter()
        KafkaFetchWire.writeRequest(
            into: &writer,
            version: version,
            flexible: flexible,
            topic: "orders",
            targets: pinned,
            partitionBytes: 64,
            responseBytes: 128
        )
        return writer.bytes
    }

    private static func listOffsets(version: Int16, flexible: Bool) -> [UInt8] {
        var writer = KafkaProtocolWriter()
        KafkaListOffsetsWire.writeRequest(
            into: &writer,
            version: version,
            flexible: flexible,
            topic: "orders",
            partitions: [0, 3],
            timestamp: -1,
            leaderEpochs: [0: 7]
        )
        return writer.bytes
    }

    @Test("A fetch names each partition's leader epoch from v9, and -1 for a partition with none")
    func fetchPinsTheEpoch() {
        var expected = KafkaProtocolWriter()
        expected.int32(-1)
        expected.int32(500)
        expected.int32(1)
        expected.int32(128)
        expected.int8(1)
        expected.int32(0)
        expected.int32(0)
        expected.compactArrayCount(1)
        expected.compactString("orders")
        expected.compactArrayCount(2)
        for (partition, epoch, offset) in [(Int32(0), Int32(7), Int64(10)), (3, -1, 20)] {
            expected.int32(partition)
            expected.int32(epoch)
            expected.int64(offset)
            expected.int32(-1)
            expected.int64(-1)
            expected.int32(64)
            expected.emptyTaggedFields()
        }
        expected.emptyTaggedFields()
        expected.compactArrayCount(0)
        expected.compactString("")
        expected.emptyTaggedFields()
        #expect(Self.fetch(version: 12, flexible: true) == expected.bytes)

        #expect(KafkaFetchWire.pinsLeaderEpoch(version: 9))
        #expect(!KafkaFetchWire.pinsLeaderEpoch(version: 8))
        #expect(Self.fetch(version: 8, flexible: false).count == Self.fetch(version: 9, flexible: false).count - 2 * 4)
    }

    @Test("The first reads of a browse carry the epoch of each partition")
    func firstReadsCarryTheEpoch() {
        let reads = KafkaFetchWire.firstReads(
            start: [0: 10, 3: 20], tail: [:], wanted: 10, partitionBytes: 1_024, leaderEpochs: [0: 7]
        )
        #expect(reads == Self.pinned)
    }

    @Test("ListOffsets names the leader epoch from v4, and -1 for a partition with none")
    func listOffsetsPinsTheEpoch() {
        var expected = KafkaProtocolWriter()
        expected.int32(-1)
        expected.int8(1)
        expected.compactArrayCount(1)
        expected.compactString("orders")
        expected.compactArrayCount(2)
        for (partition, epoch) in [(Int32(0), Int32(7)), (3, -1)] {
            expected.int32(partition)
            expected.int32(epoch)
            expected.int64(-1)
            expected.emptyTaggedFields()
        }
        expected.emptyTaggedFields()
        expected.emptyTaggedFields()
        #expect(Self.listOffsets(version: 7, flexible: true) == expected.bytes)

        var legacy = KafkaProtocolWriter()
        legacy.int32(-1)
        legacy.int8(1)
        legacy.legacyArrayCount(1)
        legacy.legacyString("orders")
        legacy.legacyArrayCount(2)
        for partition in [Int32(0), 3] {
            legacy.int32(partition)
            legacy.int64(-1)
        }
        #expect(Self.listOffsets(version: 3, flexible: false) == legacy.bytes)
    }

    @Test("A fenced or unknown leader epoch, for the request or a partition, says the metadata is stale")
    func staleEpochErrors() {
        let fenced = KafkaErrorCode.fencedLeaderEpoch
        let unknown = KafkaErrorCode.unknownLeaderEpoch
        #expect(KafkaError.broker(code: fenced, api: "Fetch").reportsStaleLeaderEpoch)
        #expect(KafkaError.partitionsRejected(topic: "orders", partitions: [0], api: "ListOffsets", code: unknown)
            .reportsStaleLeaderEpoch)
        #expect(!KafkaError.broker(code: KafkaErrorCode.notLeaderOrFollower, api: "Fetch").reportsStaleLeaderEpoch)
        #expect(!KafkaError.unknownTopic("orders").reportsStaleLeaderEpoch)
    }
}
